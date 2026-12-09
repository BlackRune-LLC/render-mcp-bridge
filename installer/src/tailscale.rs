//! Find Tailscale on this computer, read whether it is signed in and its
//! address, and help the user install it or sign in. Render Bridge never
//! signs in for the user and never changes Tailscale's settings.

use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;

use crate::server_options::private_network_address;

pub(crate) const DOWNLOAD_URL: &str = "https://tailscale.com/download/windows";
const MAX_STATUS_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// Tailscale is not installed.
    Missing,
    /// Installed, but not signed in. `auth_url` opens the sign-in page when
    /// Tailscale has prepared one.
    NeedsLogin { auth_url: Option<String> },
    /// Installed and signed in, but switched off or its service is stopped.
    Stopped,
    /// Connected. `address` is this computer's Tailscale IPv4 address.
    Running {
        address: String,
        name: Option<String>,
    },
    /// Tailscale did not answer as expected.
    Unknown(String),
}

fn program(name: &str) -> Option<PathBuf> {
    let folder = crate::shortcuts::windows_known_folder(&FOLDERID_ProgramFiles, "").ok()?;
    let path = folder.join("Tailscale").join(name);
    path.is_file().then_some(path)
}

/// Read Tailscale's state with `tailscale status --json`. Runs a local
/// program; call it off the interface thread.
pub(crate) fn status() -> Status {
    let Some(cli) = program("tailscale.exe") else {
        return Status::Missing;
    };
    let mut child = match crate::setup::quiet_command(&cli)
        .args(["status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Status::Unknown("Tailscale could not be started.".into()),
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Status::Unknown("Tailscale did not answer.".into());
    };
    // Read on another thread so a hung command cannot hold this one.
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.take(MAX_STATUS_BYTES + 1).read_to_end(&mut output);
        output
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    if matches!(child.try_wait(), Ok(None)) {
        let _ = child.kill();
        let _ = child.wait();
        return Status::Unknown("Tailscale did not answer in time.".into());
    }
    let Ok(output) = reader.join() else {
        return Status::Unknown("Tailscale did not answer.".into());
    };
    if output.len() as u64 > MAX_STATUS_BYTES {
        return Status::Unknown("Tailscale's answer was too large.".into());
    }
    parse_status(&output)
}

fn parse_status(output: &[u8]) -> Status {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(output) else {
        // `status --json` fails when the Tailscale service is not running.
        return Status::Stopped;
    };
    let text = |pointer: &str| {
        value
            .pointer(pointer)
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    match text("/BackendState").as_deref() {
        Some("Running") => {
            let address = value
                .pointer("/Self/TailscaleIPs")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .find(|address| private_network_address(address))
                .map(str::to_owned);
            match address {
                Some(address) => Status::Running {
                    address,
                    name: text("/Self/DNSName").map(|name| name.trim_end_matches('.').to_owned()),
                },
                None => Status::Unknown("Tailscale has no IPv4 address for this computer.".into()),
            }
        }
        Some("NeedsLogin" | "NoState") => Status::NeedsLogin {
            auth_url: text("/AuthURL").filter(|url| url.starts_with("https://")),
        },
        Some("Stopped" | "Starting" | "NeedsMachineAuth") => Status::Stopped,
        Some(other) => Status::Unknown(format!("Tailscale reports {other}.")),
        None => Status::Stopped,
    }
}

/// Open the Tailscale app, where the user signs in or switches it on.
pub(crate) fn open_app() -> Result<(), String> {
    let gui = program("tailscale-ipn.exe").ok_or("The Tailscale app was not found.")?;
    crate::setup::quiet_command(&gui)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|_| "The Tailscale app could not be opened.".into())
}

/// Ask Tailscale to prepare a sign-in page; `status` then reports its
/// address. Tailscale itself shows the page in the browser for its app.
pub(crate) fn start_login() -> Result<(), String> {
    let cli = program("tailscale.exe").ok_or("Tailscale was not found.")?;
    crate::setup::quiet_command(&cli)
        .args(["login", "--timeout=10m"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|_| "Tailscale sign-in could not be started.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_states_tailscale_reports() {
        let running = br#"{"BackendState":"Running","Self":{"TailscaleIPs":["fd7a:115c:a1e0::1","100.101.102.103"],"DNSName":"pc.tail1.ts.net."}}"#;
        assert_eq!(
            parse_status(running),
            Status::Running {
                address: "100.101.102.103".into(),
                name: Some("pc.tail1.ts.net".into())
            }
        );
        assert_eq!(
            parse_status(
                br#"{"BackendState":"NeedsLogin","AuthURL":"https://login.tailscale.com/a/x"}"#
            ),
            Status::NeedsLogin {
                auth_url: Some("https://login.tailscale.com/a/x".into())
            }
        );
        assert_eq!(
            parse_status(br#"{"BackendState":"NeedsLogin","AuthURL":"javascript:x"}"#),
            Status::NeedsLogin { auth_url: None }
        );
        assert_eq!(
            parse_status(br#"{"BackendState":"Stopped"}"#),
            Status::Stopped
        );
        assert_eq!(
            parse_status(b"failed to connect to local tailscaled"),
            Status::Stopped
        );
        assert!(matches!(
            parse_status(br#"{"BackendState":"Running","Self":{"TailscaleIPs":["8.8.8.8"]}}"#),
            Status::Unknown(_)
        ));
    }

    #[test]
    #[ignore = "runs this computer's Tailscale"]
    fn print_this_computers_status() {
        println!("{:?}", status());
    }
}
