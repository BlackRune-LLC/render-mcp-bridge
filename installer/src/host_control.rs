//! Private channel from this app's MCP child to the app that owns ComfyUI.
use eframe::egui;
use ring::{hmac, rand};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};
use std::time::{Duration, Instant};

pub(crate) const CONTROL_ENV: &str = "RENDER_BRIDGE_APP_CONTROL";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Start,
    Stop,
    Restart,
}

pub(crate) struct Request {
    pub(crate) action: Action,
    stream: TcpStream,
    received: Instant,
}

impl Request {
    pub(crate) fn respond(self, run: impl FnOnce(Action) -> Result<&'static str, String>) {
        let result = if self.received.elapsed() < Duration::from_secs(2) {
            run(self.action)
        } else {
            Err("The desktop app did not accept the request in time.".into())
        };
        let reply = match result {
            Ok(status) => json!({ "comfyui": status }),
            Err(message) => json!({ "error": message }),
        };
        write_reply(self.stream, reply);
    }
}

pub(crate) struct Channel {
    address: SocketAddr,
    closed: Arc<AtomicBool>,
    receiver: Receiver<Request>,
}

impl Channel {
    pub(crate) fn open(ctx: egui::Context) -> io::Result<(Self, String)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let secret = rand::generate::<[u8; 32]>(&rand::SystemRandom::new())
            .map_err(|_| io::Error::other("Could not generate app control credentials"))?
            .expose();
        let mut config = format!("{}:", address.port());
        for byte in secret {
            let _ = write!(config, "{byte:02x}");
        }
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        let closed = Arc::new(AtomicBool::new(false));
        let shutdown = closed.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("render-bridge-host-control".into())
            .spawn(move || {
                while !shutdown.load(Ordering::Acquire) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        break;
                    };
                    if shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(action) = authenticate(&mut stream, &key) else {
                        continue;
                    };
                    let request = Request {
                        action,
                        stream,
                        received: Instant::now(),
                    };
                    match sender.try_send(request) {
                        Ok(()) => ctx.request_repaint(),
                        Err(mpsc::TrySendError::Full(request)) => write_reply(
                            request.stream,
                            json!({ "error": "The desktop app is handling another request." }),
                        ),
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    }
                }
            })?;
        Ok((
            Self {
                address,
                closed,
                receiver,
            },
            config,
        ))
    }

    pub(crate) fn pending(&self) -> Option<Request> {
        self.receiver.try_recv().ok()
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        // Wake accept so the listener releases its port.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
    }
}

fn authenticate(stream: &mut TcpStream, key: &hmac::Key) -> io::Result<Action> {
    let nonce = rand::generate::<[u8; 16]>(&rand::SystemRandom::new())
        .map_err(|_| io::Error::other("Could not generate a control challenge"))?
        .expose();
    stream.set_write_timeout(Some(Duration::from_millis(250)))?;
    stream.write_all(&nonce)?;
    let mut frame = [0_u8; 33];
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut remaining = frame.as_mut_slice();
    while !remaining.is_empty() {
        let timeout = deadline.saturating_duration_since(Instant::now());
        if timeout.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(timeout))?;
        let read = stream.read(remaining)?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        remaining = &mut remaining[read..];
    }
    let mut message = [0_u8; 17];
    message[..16].copy_from_slice(&nonce);
    message[16] = frame[0];
    hmac::verify(key, &message, &frame[1..]).map_err(|_| io::ErrorKind::PermissionDenied)?;
    match frame[0] {
        b'S' => Ok(Action::Start),
        b'T' => Ok(Action::Stop),
        b'R' => Ok(Action::Restart),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn write_reply(mut stream: TcpStream, reply: Value) {
    if stream
        .set_write_timeout(Some(Duration::from_millis(250)))
        .is_ok()
    {
        let _ = writeln!(stream, "{reply}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_invalid_and_replayed_proofs_and_dispatches_a_valid_request() {
        let (channel, config) = Channel::open(egui::Context::default()).unwrap();
        let (_, secret) = config.split_once(':').unwrap();
        let secret: Vec<u8> = secret
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        let connect = || {
            let mut stream = TcpStream::connect(channel.address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut message = [0_u8; 17];
            stream.read_exact(&mut message[..16]).unwrap();
            message[16] = b'T';
            (stream, message)
        };
        let (missing, _) = connect();
        drop(missing);
        let (mut invalid, _) = connect();
        invalid.write_all(&[0; 33]).unwrap();
        assert_eq!(invalid.read(&mut [0]).unwrap(), 0);
        assert!(channel.pending().is_none());

        let (mut client, message) = connect();
        let proof = hmac::sign(&key, &message);
        let send = |stream: &mut TcpStream| {
            stream.write_all(b"T").unwrap();
            stream.write_all(proof.as_ref()).unwrap();
        };
        send(&mut client);
        let request = channel
            .receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        request.respond(|action| {
            assert_eq!(action, Action::Stop);
            Ok("stopped")
        });
        let response: Value = serde_json::from_reader(client).unwrap();
        assert_eq!(response, json!({ "comfyui": "stopped" }));

        let (mut replay, _) = connect();
        send(&mut replay);
        assert_eq!(replay.read(&mut [0]).unwrap(), 0);
        assert!(channel.pending().is_none());
    }
}
