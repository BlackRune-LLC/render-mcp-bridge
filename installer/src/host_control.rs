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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Start,
    Stop,
    Restart,
    Status,
    Catalog(crate::catalog_control::Operation),
    Desktop(crate::desktop_actions::Operation),
    Preferences(crate::app_preferences::Operation),
}

pub(crate) struct Request {
    action: Action,
    reply: Reply,
}

pub(crate) struct Reply {
    stream: TcpStream,
    received: Instant,
}

impl Request {
    pub(crate) fn dispatch(self, run: impl FnOnce(Action, Reply)) {
        if self.reply.received.elapsed() < Duration::from_secs(2) {
            run(self.action, self.reply);
        } else {
            self.reply.send(Err(
                "The desktop app did not accept the request in time.".into()
            ));
        }
    }
}

impl Reply {
    pub(crate) fn send(self, result: Result<Value, String>) {
        let reply = match result {
            Ok(value) => value,
            Err(message) => json!({ "error": message }),
        };
        write_reply(self.stream, reply);
    }
}

pub(crate) struct Channel {
    address: SocketAddr,
    closed: Arc<AtomicBool>,
    receiver: Receiver<Request>,
    #[cfg(windows)]
    credentials: ChannelCredentials,
}

#[cfg(windows)]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct ChannelCredentials {
    port: u16,
    secret: [u8; 32],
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
        Ok((Self::listen(ctx, listener, secret)?, config))
    }

    #[cfg(windows)]
    pub(crate) fn credentials(&self) -> ChannelCredentials {
        self.credentials.clone()
    }

    #[cfg(windows)]
    pub(crate) fn restore(ctx: egui::Context, credentials: ChannelCredentials) -> io::Result<Self> {
        if credentials.port == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, credentials.port))?;
        Self::listen(ctx, listener, credentials.secret)
    }

    fn listen(ctx: egui::Context, listener: TcpListener, secret: [u8; 32]) -> io::Result<Self> {
        let address = listener.local_addr()?;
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
                        reply: Reply {
                            stream,
                            received: Instant::now(),
                        },
                    };
                    match sender.try_send(request) {
                        Ok(()) => ctx.request_repaint(),
                        Err(mpsc::TrySendError::Full(request)) => write_reply(
                            request.reply.stream,
                            json!({ "error": "The desktop app is handling another request." }),
                        ),
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    }
                }
            })?;
        Ok(Self {
            address,
            closed,
            receiver,
            #[cfg(windows)]
            credentials: ChannelCredentials {
                port: address.port(),
                secret,
            },
        })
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
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut frame = [0_u8; 33];
    read_before(stream, &mut frame, deadline)?;
    let mut message = Vec::from(nonce);
    message.push(frame[0]);
    if matches!(frame[0], b'C' | b'P' | b'G') {
        let mut length = [0_u8; 4];
        let offset = if frame[0] == b'G' { 0 } else { 2 };
        read_before(stream, &mut length[offset..], deadline)?;
        let size = u32::from_be_bytes(length) as usize;
        let limit = match frame[0] {
            b'G' => crate::workflow_editor::MAX_WORKFLOW_BYTES as usize + 8192,
            b'P' => 20 * 1024,
            _ => 1024,
        };
        if size > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        message.extend_from_slice(&length[offset..]);
        let body = message.len();
        message.resize(body + size, 0);
        read_before(stream, &mut message[body..], deadline)?;
        hmac::verify(key, &message, &frame[1..]).map_err(|_| io::ErrorKind::PermissionDenied)?;
        return match frame[0] {
            b'C' => serde_json::from_slice(&message[body..]).map(Action::Catalog),
            b'G' => serde_json::from_slice(&message[body..]).map(Action::Desktop),
            _ => serde_json::from_slice(&message[body..]).map(Action::Preferences),
        }
        .map_err(io::Error::other);
    }
    hmac::verify(key, &message, &frame[1..]).map_err(|_| io::ErrorKind::PermissionDenied)?;
    match frame[0] {
        b'S' => Ok(Action::Start),
        b'T' => Ok(Action::Stop),
        b'R' => Ok(Action::Restart),
        b'Q' => Ok(Action::Status),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn read_before(
    stream: &mut TcpStream,
    mut remaining: &mut [u8],
    deadline: Instant,
) -> io::Result<()> {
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
    Ok(())
}

fn write_reply(mut stream: TcpStream, reply: Value) {
    const MAX_REPLY: usize = 4 * 1024 * 1024;
    if stream
        .set_write_timeout(Some(Duration::from_millis(250)))
        .is_ok()
    {
        let encoded = reply.to_string();
        if encoded.len() < MAX_REPLY {
            let _ = writeln!(stream, "{encoded}");
        } else {
            let _ = writeln!(
                stream,
                r#"{{"error":"Desktop app reply exceeds the size limit."}}"#
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn restores_the_private_channel_for_an_existing_server() {
        let ctx = egui::Context::default();
        let (channel, _) = Channel::open(ctx.clone()).unwrap();
        let credentials = channel.credentials();
        let installation = tempfile::tempdir().unwrap();
        let different_installation = tempfile::tempdir().unwrap();
        let plain = serde_json::to_vec(&credentials).unwrap();
        let sealed =
            crate::server_lifecycle::protect_recovery(installation.path(), &plain, true).unwrap();
        assert!(
            crate::server_lifecycle::protect_recovery(
                different_installation.path(),
                &sealed,
                false
            )
            .is_err()
        );
        assert!(Channel::restore(ctx.clone(), credentials.clone()).is_err());
        drop(channel);

        let unsealed =
            crate::server_lifecycle::protect_recovery(installation.path(), &sealed, false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let reopened = loop {
            match Channel::restore(ctx.clone(), serde_json::from_slice(&unsealed).unwrap()) {
                Ok(channel) => break channel,
                Err(error) if Instant::now() >= deadline => panic!("{error}"),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let mut stream = TcpStream::connect(reopened.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut message = [0; 17];
        stream.read_exact(&mut message[..16]).unwrap();
        message[16] = b'T';
        let key = hmac::Key::new(hmac::HMAC_SHA256, &credentials.secret);
        stream.write_all(b"T").unwrap();
        stream
            .write_all(hmac::sign(&key, &message).as_ref())
            .unwrap();
        reopened
            .receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .dispatch(|action, reply| {
                assert_eq!(action, Action::Stop);
                reply.send(Ok(json!({"comfyui":"stopped"})));
            });
        assert_eq!(
            serde_json::from_reader::<_, Value>(stream).unwrap()["comfyui"],
            "stopped"
        );
    }

    #[test]
    fn json_proofs_cover_the_payload_and_reject_invalid_operations() {
        let (channel, config) = Channel::open(egui::Context::default()).unwrap();
        let secret: Vec<_> = config
            .split_once(':')
            .unwrap()
            .1
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        let send = |action: &[u8; 1], body: &[u8], alter_proof: bool| {
            let mut stream = TcpStream::connect(channel.address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut nonce = [0; 16];
            stream.read_exact(&mut nonce).unwrap();
            let length = (body.len() as u32).to_be_bytes();
            let length = if action == b"G" {
                &length[..]
            } else {
                &length[2..]
            };
            let mut message = [nonce.as_slice(), action, length, body].concat();
            if alter_proof {
                *message.last_mut().unwrap() ^= 1;
            }
            let proof = hmac::sign(&key, &message);
            stream
                .write_all(&[action, proof.as_ref(), length, body].concat())
                .unwrap();
            stream
        };
        let valid = br#"{"operation":"list_model_packs"}"#;
        let preference = br#"{"operation":"set_appearance","theme":"system"}"#;
        for mut rejected in [
            send(b"C", valid, true),
            send(b"C", br#"{"operation":"download_model_pack","name":"Z-Image Turbo","path":"../outside"}"#, false),
            send(b"P", preference, true),
            send(b"P", br#"{"operation":"set_appearance","theme":"neon"}"#, false),
            send(b"P", br#"{"operation":"set_start_at_sign_in","enabled":"true"}"#, false),
            send(b"P", br#"{"operation":"check_app_update","url":"https://example.invalid"}"#, false),
            send(b"P", br#"{"operation":"get_storage_folders","path":"../outside"}"#, false),
            send(b"P", br#"{"operation":"apply_custom_theme","theme":{"version":1,"name":"Fixture","dark":{"text":"blue"}}}"#, false),
            send(b"P", br#"{"operation":"apply_custom_theme","theme":{"version":1,"name":"Fixture","token":"fixture-secret"}}"#, false),
            send(b"P", br#"{"operation":"get_network_state","active_address":"http://fixture:secret@localhost","network_listening":true,"public_urls_overridden":true}"#, false),
            send(b"C", br#"{"operation":"verify_model_pack","name":"Fixture","repair":true}"#, false),
            send(b"C", br#"{"operation":"list_installed_models","offset":-5}"#, false),
            send(b"G", br#"{"operation":"open_pipeline","name":"Fixture"}"#, true),
            send(b"G", br#"{"operation":"copy_finished_assets","destination":"library","path":"../outside"}"#, false),
            send(b"G", br#"{"operation":"test_pipeline","name":"Fixture","revision":"abc","url":"https://example.invalid"}"#, false),
        ] {
            assert_eq!(rejected.read(&mut [0]).unwrap(), 0);
            assert!(channel.pending().is_none());
        }
        let mut body = br#"{"operation":"open_pipeline","name":"Fixture"}"#.to_vec();
        body.resize(70_000, b' ');
        let client = send(b"G", &body, false);
        channel
            .receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .dispatch(|action, reply| {
                assert_eq!(
                    action,
                    Action::Desktop(crate::desktop_actions::Operation::OpenPipeline {
                        name: "Fixture".into()
                    })
                );
                reply.send(Ok(json!({"name": "Fixture"})));
            });
        assert_eq!(
            serde_json::from_reader::<_, Value>(client).unwrap(),
            json!({"name": "Fixture"})
        );
        let client = send(b"C", valid, false);
        channel
            .receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .dispatch(|action, reply| {
                assert_eq!(
                    action,
                    Action::Catalog(crate::catalog_control::Operation::ListModelPacks)
                );
                reply.send(Ok(json!({"packs": []})));
            });
        assert_eq!(
            serde_json::from_reader::<_, Value>(client).unwrap(),
            json!({"packs": []})
        );
        let client = send(b"P", preference, false);
        channel
            .receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .dispatch(|action, reply| {
                use crate::app_preferences::{Operation, Theme};
                assert_eq!(
                    action,
                    Action::Preferences(Operation::SetAppearance {
                        theme: Theme::System
                    })
                );
                reply.send(Ok(json!({"theme": "system"})));
            });
        assert_eq!(
            serde_json::from_reader::<_, Value>(client).unwrap(),
            json!({"theme": "system"})
        );
    }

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
        request.dispatch(|action, reply| {
            assert_eq!(action, Action::Stop);
            reply.send(Ok(json!({"comfyui": "stopped"})));
        });
        let response: Value = serde_json::from_reader(client).unwrap();
        assert_eq!(response, json!({ "comfyui": "stopped" }));

        let (mut replay, _) = connect();
        send(&mut replay);
        assert_eq!(replay.read(&mut [0]).unwrap(), 0);
        assert!(channel.pending().is_none());
    }
}
