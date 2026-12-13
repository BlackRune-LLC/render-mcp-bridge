use crate::setup::{self, Settings};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command};
use std::time::Duration;

#[cfg(windows)]
#[path = "server_process_windows.rs"]
mod windows_process;
#[cfg(windows)]
pub(crate) use windows_process::{HOLD_JOB, JobKeeper, hold_detached_job, protect_recovery};

pub(crate) struct OwnedProcess {
    pub(crate) child: Option<Child>,
    #[cfg(windows)]
    job: windows_process::Job,
    owned: bool,
}

impl OwnedProcess {
    pub(crate) fn owns_shutdown(&self) -> bool {
        self.owned
    }

    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(windows)]
        let (child, job) = windows_process::Job::spawn(command)?;
        #[cfg(unix)]
        let child = {
            use std::os::unix::process::CommandExt;
            command.process_group(0).spawn()?
        };
        Ok(Self {
            child: Some(child),
            #[cfg(windows)]
            job,
            owned: true,
        })
    }

    #[cfg(windows)]
    pub(crate) fn identity(&self) -> Option<JobKeeper> {
        self.job.identity()
    }

    #[cfg(windows)]
    pub(crate) fn recover(identity: JobKeeper) -> Option<Self> {
        Some(Self {
            child: None,
            job: windows_process::Job::reopen(identity)?,
            owned: true,
        })
    }

    pub(crate) fn is_running(&mut self) -> bool {
        #[cfg(windows)]
        {
            self.job.is_running()
        }
        #[cfg(unix)]
        {
            // Hold the unreaped leader until shutdown so its process-group ID
            // cannot be recycled while this app still owns it.
            unsafe { libc::kill(-(self.child.as_ref().unwrap().id() as i32), 0) == 0 }
        }
    }

    pub(crate) fn stop(&mut self) -> io::Result<()> {
        if self.is_running() {
            #[cfg(windows)]
            self.job.terminate()?;
            #[cfg(unix)]
            unsafe {
                if libc::kill(-(self.child.as_ref().unwrap().id() as i32), libc::SIGKILL) == -1 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() != Some(libc::ESRCH) {
                        return Err(error);
                    }
                }
            }
        }
        if let Some(child) = &mut self.child {
            let _ = child.wait()?;
        }
        self.owned = false;
        Ok(())
    }

    fn leave_running(&mut self) -> io::Result<()> {
        self.owned = false;
        #[cfg(windows)]
        let retained = self.job.retain();
        if let Some(stdin) = self.child.as_mut().and_then(|child| child.stdin.as_mut()) {
            use std::io::Write;
            stdin.write_all(b"detach\n")?;
        }
        #[cfg(windows)]
        retained?;
        Ok(())
    }
}

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        if self.owned {
            let _ = self.stop();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum QuitOutcome {
    Stopped,
    Busy,
    QueueUnverified,
    DetachFailed,
    StopFailed,
}

pub(crate) fn finish_servers(
    servers: &mut [&mut OwnedProcess],
    check_idle: impl FnOnce() -> Result<bool, String>,
) -> QuitOutcome {
    if !servers.iter_mut().any(|server| server.is_running()) {
        return QuitOutcome::Stopped;
    }
    let outcome = match check_idle() {
        Ok(true) => {
            let mut outcome = QuitOutcome::Stopped;
            for server in servers {
                if server.stop().is_err() {
                    outcome = QuitOutcome::StopFailed;
                }
            }
            return outcome;
        }
        Ok(false) => QuitOutcome::Busy,
        Err(_) => QuitOutcome::QueueUnverified,
    };
    let mut outcome = outcome;
    for server in servers {
        if server.is_running() && server.leave_running().is_err() {
            outcome = QuitOutcome::DetachFailed;
        }
    }
    outcome
}

pub(crate) fn port_answers(url: &url::Url) -> bool {
    let Some(port) = url.port_or_known_default() else {
        return false;
    };
    let timeout = Duration::from_millis(200);
    let ipv4 = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let ipv6 = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
    match url.host() {
        Some(url::Host::Ipv4(address)) if address.is_loopback() => {
            TcpStream::connect_timeout(&(address, port).into(), timeout).is_ok()
        }
        Some(url::Host::Ipv6(address)) if address.is_loopback() => {
            TcpStream::connect_timeout(&(address, port).into(), timeout).is_ok()
        }
        Some(url::Host::Domain("localhost")) => [ipv4, ipv6]
            .iter()
            .any(|address| TcpStream::connect_timeout(address, timeout).is_ok()),
        _ => false,
    }
}

fn start_if_available(
    address: &str,
    command: impl FnOnce() -> Result<Command, String>,
) -> Result<Option<OwnedProcess>, String> {
    let url = setup::validate_comfy_url(address)?;
    let url = url::Url::parse(&url).map_err(|_| "The saved ComfyUI address is invalid.")?;
    if port_answers(&url) {
        return Ok(None);
    }
    OwnedProcess::spawn(&mut command()?)
        .map(Some)
        .map_err(|_| "Could not start the selected ComfyUI build.".into())
}

pub(crate) fn start_comfy(settings: &Settings) -> Result<Option<OwnedProcess>, String> {
    start_if_available(&settings.comfy_url, || comfy_command(settings))
}

pub(crate) fn stop_if_idle(
    process: &mut OwnedProcess,
    check_idle: impl FnOnce() -> Result<bool, String>,
) -> Result<(), String> {
    if !process.owns_shutdown() {
        return Err("The desktop app does not own this ComfyUI process.".into());
    }
    if process.is_running() && !check_idle()? {
        return Err("ComfyUI has running or queued work. Wait for the queue to finish.".into());
    }
    process.stop().map_err(|_| "Could not stop ComfyUI.".into())
}

pub(crate) fn comfy_command(settings: &Settings) -> Result<Command, String> {
    const UNSUPPORTED: &str = "Render Bridge could not find a launchable ComfyUI checkout and Python environment. Start the selected build using its own launcher.";
    let root = Path::new(&settings.comfy_root);
    let script = root.join("main.py");
    if !root.is_absolute() || !script.is_file() {
        return Err(UNSUPPORTED.into());
    }
    let url = url::Url::parse(&settings.comfy_url).map_err(|_| UNSUPPORTED)?;
    if url.scheme() != "http" {
        return Err("Start the selected HTTPS ComfyUI build using its own launcher.".into());
    }
    let host = match url.host() {
        Some(url::Host::Ipv4(address)) if address.is_loopback() => address.to_string(),
        Some(url::Host::Ipv6(address)) if address.is_loopback() => address.to_string(),
        Some(url::Host::Domain("localhost")) => Ipv4Addr::LOCALHOST.to_string(),
        _ => return Err(UNSUPPORTED.into()),
    };
    let port = url.port_or_known_default().ok_or(UNSUPPORTED)?;
    #[cfg(windows)]
    let portable = root
        .parent()
        .map(|parent| parent.join("python_embeded/python.exe"));
    #[cfg(unix)]
    let portable: Option<std::path::PathBuf> = None;
    let portable = portable.filter(|python| python.is_file());
    let mut command = if let Some(python) = portable {
        let mut command = setup::quiet_command(python);
        command
            .args(["-s"])
            .arg(&script)
            .arg("--windows-standalone-build");
        command
    } else {
        let executable = if cfg!(windows) {
            "Scripts/python.exe"
        } else {
            "bin/python"
        };
        let python = [".venv", "venv"]
            .iter()
            .map(|folder| root.join(folder).join(executable))
            .find(|python| python.is_file())
            .ok_or(UNSUPPORTED)?;
        let mut command = setup::quiet_command(python);
        command.arg(&script);
        command
    };
    command
        .current_dir(root)
        .arg("--listen")
        .arg(host)
        .arg("--port")
        .arg(port.to_string())
        .arg("--input-directory")
        .arg(setup::folder(settings, "input"))
        .arg("--output-directory")
        .arg(setup::folder(settings, "output"))
        .arg("--disable-auto-launch");
    Ok(command)
}

#[cfg(test)]
#[path = "server_lifecycle_tests.rs"]
mod tests;
