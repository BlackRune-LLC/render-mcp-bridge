use crate::server_lifecycle::OwnedProcess;
use crate::{
    host_control,
    setup::{self, Installed},
};
use eframe::egui;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PIPELINE_DATA_DIR: &str = "RENDER_BRIDGE_PIPELINE_DATA_DIR";

#[derive(Clone, Copy, PartialEq)]
pub enum Client {
    Claude,
    Codex,
}

impl Client {
    pub fn key(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
        }
    }
}

pub struct RunningBridge {
    pub(crate) process: OwnedProcess,
    pub(crate) mcp_url: String,
    _marker: Option<tempfile::NamedTempFile>,
    id: String,
    app_dir: PathBuf,
    settings: setup::Settings,
    pub(crate) control: Option<host_control::Channel>,
    #[cfg(windows)]
    saved_control: Option<host_control::ChannelCredentials>,
}

impl RunningBridge {
    fn start(
        installed: &Installed,
        settings: &setup::Settings,
        panel: Option<&egui::Context>,
    ) -> Result<Self, String> {
        require_managed_server(installed)?;
        let port = available_port(installed)?;
        let marker = tempfile::NamedTempFile::new_in(&installed.app_dir)
            .map_err(|_| "Could not prepare the Bridge startup check.")?;
        let id = marker
            .path()
            .file_name()
            .ok_or("Could not prepare a Bridge session ID.")?;
        let mut command = managed_server_command(installed, settings, id, port);
        let control = if let Some(ctx) = panel {
            let (channel, config) = host_control::Channel::open(ctx.clone())
                .map_err(|_| "Could not open the desktop app's local control channel.")?;
            command.env(host_control::CONTROL_ENV, config);
            Some(channel)
        } else {
            None
        };
        let process = OwnedProcess::spawn(&mut command)
            .map_err(|_| "Could not start Render Bridge. Run the copied start command in a terminal for details.")?;
        Ok(Self {
            process,
            mcp_url: installed.mcp_url.clone(),
            id: id.to_string_lossy().into_owned(),
            _marker: Some(marker),
            app_dir: installed.app_dir.clone(),
            settings: settings.clone(),
            control,
            #[cfg(windows)]
            saved_control: None,
        })
    }

    pub fn id(&self) -> String {
        self.id.clone()
    }

    #[cfg(windows)]
    pub(crate) fn recovery(&self) -> Option<RecoverableBridge> {
        Some(RecoverableBridge {
            identity: self.process.identity()?,
            mcp_url: self.mcp_url.clone(),
            app_dir: self.app_dir.clone(),
            settings: self.settings.clone(),
            id: self.id.clone(),
            control: self
                .control
                .as_ref()
                .map(host_control::Channel::credentials)
                .or_else(|| self.saved_control.clone()),
        })
    }

    pub fn is_running(&mut self) -> bool {
        self.process.is_running()
    }

    pub fn backend_url(&self) -> &str {
        &self.settings.comfy_url
    }

    pub(crate) fn matches_settings(&self, settings: &setup::Settings) -> bool {
        &self.settings == settings
    }

    pub(crate) fn matches_installation(
        &self,
        installed: &Installed,
        settings: &setup::Settings,
    ) -> bool {
        self.app_dir == installed.app_dir
            && self.mcp_url == installed.mcp_url
            && self.matches_settings(settings)
    }
}

#[cfg(windows)]
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct RecoverableBridge {
    identity: crate::server_lifecycle::JobKeeper,
    mcp_url: String,
    app_dir: PathBuf,
    settings: setup::Settings,
    id: String,
    control: Option<host_control::ChannelCredentials>,
}

#[cfg(windows)]
impl RecoverableBridge {
    pub(crate) fn reopen(self, ctx: &egui::Context) -> Option<RunningBridge> {
        let process = OwnedProcess::recover(self.identity)?;
        let control = self
            .control
            .clone()
            .and_then(|credentials| host_control::Channel::restore(ctx.clone(), credentials).ok());
        Some(RunningBridge {
            process,
            mcp_url: self.mcp_url,
            _marker: None,
            id: self.id,
            app_dir: self.app_dir,
            settings: self.settings,
            control,
            saved_control: self.control,
        })
    }
}

/// Listen variables cleared for the app's launches, so the installation's
/// server.json decides where its server listens. Limits and PUBLIC_URLS set
/// in the environment still win over server.json, as the docs say.
pub(crate) const SERVER_VARIABLES: [&str; 2] = ["MCP_HOST", "MCP_ALLOW_REMOTE"];

fn managed_server_command(
    installed: &Installed,
    settings: &setup::Settings,
    id: &OsStr,
    port: u16,
) -> Command {
    let mut command = setup::quiet_command(setup::venv_python(&installed.app_dir));
    command
        .arg(installed.app_dir.join("comfy_mcp_server.py"))
        .current_dir(&installed.app_dir)
        .stdin(Stdio::piped())
        .env(setup::DATA_DIR_VARIABLE, &installed.data_dir)
        .env("PAUSE_FLAG", &installed.pause_flag)
        .env("COMFY_ROOT", &settings.comfy_root)
        .env("COMFY_URL", &settings.comfy_url)
        .env("COMFY_INPUT_DIR", setup::folder(settings, "input"))
        .env("COMFY_OUTPUT_DIR", setup::folder(settings, "output"))
        .env("MCP_PORT", port.to_string())
        .env("MCP_TOKEN_FILE", &installed.token_path)
        .env("RENDER_BRIDGE_MANAGED_ID", id)
        .env(
            "RENDER_BRIDGE_PANEL_MANAGED",
            if cfg!(windows) { "1" } else { "0" },
        )
        .env_remove(host_control::CONTROL_ENV)
        .env_remove(PIPELINE_DATA_DIR);
    // The installation's server.json decides where a managed server listens.
    for variable in SERVER_VARIABLES {
        command.env_remove(variable);
    }
    #[cfg(windows)]
    if crate::shortcuts::existing_monitor_executable(&installed.data_dir).is_ok() {
        command.env(PIPELINE_DATA_DIR, &installed.data_dir);
    }
    command
}

impl Drop for RunningBridge {
    fn drop(&mut self) {
        if !self.process.owns_shutdown() {
            return;
        }
        if let Some(child) = &mut self.process.child {
            drop(child.stdin.take());
        } else {
            let _ = self.process.stop();
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.is_running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(40));
        }
        let _ = self.process.stop();
    }
}

fn origin(installed: &Installed) -> Result<&str, String> {
    installed
        .mcp_url
        .strip_suffix("/mcp")
        .ok_or_else(|| "The Bridge MCP URL is invalid.".into())
}

fn available_port(installed: &Installed) -> Result<u16, String> {
    let port = url::Url::parse(origin(installed)?)
        .ok()
        .and_then(|url| url.port_or_known_default())
        .ok_or("The Bridge port is missing.")?;
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|error| {
        if error.kind() == ErrorKind::AddrInUse {
            format!("Port {port} is already in use. Stop the other listener or reopen setup with a different MCP_PORT.")
        } else {
            format!("Could not listen on port {port}. Check your permissions or reopen setup with a different MCP_PORT.")
        }
    })?;
    Ok(port)
}

pub fn bridge_is_listening(installed: &Installed) -> bool {
    let Ok(origin) = origin(installed).and_then(setup::validate_comfy_url) else {
        return false;
    };
    let agent = setup::loopback_agent(Duration::from_secs(4));
    setup::fetch_json(&agent, &origin, "/health").is_some_and(|health| {
        health["mcp"] == "ok"
            && matches!(
                health["comfyui"].as_str(),
                Some("ok" | "stopped" | "paused")
            )
    })
}

pub(crate) fn jobs_active(endpoint: &str) -> Result<bool, String> {
    let origin = endpoint
        .strip_suffix("/mcp")
        .ok_or("The Bridge MCP URL is invalid.")?;
    let origin = setup::validate_comfy_url(origin)?;
    let agent = setup::loopback_agent(Duration::from_secs(2));
    let health = setup::fetch_json(&agent, &origin, "/health")
        .filter(|health| health["mcp"] == "ok")
        .ok_or("Could not check the Bridge job status.")?;
    health["jobs_active"]
        .as_bool()
        .ok_or_else(|| "The Bridge runtime did not report active job status.".into())
}

pub fn start_and_verify(
    installed: &Installed,
    running: &mut Option<RunningBridge>,
    clients: &[Client],
    codex_profile: &str,
    panel: Option<&egui::Context>,
) -> Result<serde_json::Value, String> {
    require_managed_server(installed)?;
    validate_client_options(clients, codex_profile)?;
    let settings = setup::saved_install_settings(installed)?;
    let paired = match setup::recheck_folders(&settings) {
        Ok(paired) => paired,
        Err(message) => {
            *running = None;
            return Err(message);
        }
    };
    if !running
        .as_mut()
        .is_some_and(|bridge| bridge.settings == settings && bridge.is_running())
    {
        *running = None;
        *running = Some(RunningBridge::start(installed, &settings, panel)?);
    }
    let bridge = running.as_ref().ok_or("Render Bridge did not start.")?;
    let mut result =
        verify_started_child(installed, &settings, &bridge.id(), clients, codex_profile)?;
    result["folders"] = paired.into();
    Ok(result)
}

#[cfg(windows)]
pub fn start_installed_and_verify(
    installed: &Installed,
    clients: &[Client],
    codex_profile: &str,
) -> Result<serde_json::Value, String> {
    require_managed_server(installed)?;
    validate_client_options(clients, codex_profile)?;
    let settings = setup::saved_install_settings(installed)?;
    let paired = setup::recheck_folders(&settings)?;
    if !bridge_is_listening(installed) {
        available_port(installed)?;
        // Detect old verifier arguments before starting an outdated runtime in the tray.
        run_verifier(installed, &settings, &[], "")?;
        crate::shortcuts::start_monitor(installed)?;
        let deadline = Instant::now() + Duration::from_secs(24);
        while !bridge_is_listening(installed) {
            if Instant::now() >= deadline {
                return Err("The installed panel could not start Render Bridge. Open the panel to check the server status.".into());
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
    let mut result = verify_listener(installed, clients, codex_profile)?;
    result["folders"] = paired.into();
    Ok(result)
}

fn require_managed_server(installed: &Installed) -> Result<(), String> {
    installed
        .may_manage_server()
        .then_some(())
        .ok_or_else(|| "Use the external server's own launcher to manage it.".into())
}

fn validate_client_options(clients: &[Client], codex_profile: &str) -> Result<(), String> {
    if clients.contains(&Client::Codex)
        && (codex_profile.len() > 80
            || !codex_profile
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
    {
        return Err(
            "Use letters, numbers, hyphens, or underscores in the Codex profile name.".into(),
        );
    }
    Ok(())
}

fn verify_started_child(
    installed: &Installed,
    settings: &setup::Settings,
    id: &str,
    clients: &[Client],
    codex_profile: &str,
) -> Result<serde_json::Value, String> {
    let origin = origin(installed)?;
    let agent = setup::loopback_agent(Duration::from_secs(4));
    let deadline = Instant::now() + Duration::from_secs(14);
    loop {
        let result = setup::fetch_json(&agent, origin, "/health");
        if result
            .as_ref()
            .and_then(|health| health["wizard_session"].as_str())
            == Some(id)
        {
            break;
        }
        if Instant::now() >= deadline {
            return Err("The wizard could not confirm its Bridge is listening. Check the port or run the copied start command in a terminal for details.".into());
        }
        thread::sleep(Duration::from_millis(200));
    }
    run_verifier(installed, settings, clients, codex_profile)
}

pub fn verify_listener(
    installed: &Installed,
    clients: &[Client],
    codex_profile: &str,
) -> Result<serde_json::Value, String> {
    validate_client_options(clients, codex_profile)?;
    let settings = setup::saved_install_settings(installed)?;
    run_verifier(installed, &settings, clients, codex_profile)
}

fn run_verifier(
    installed: &Installed,
    settings: &setup::Settings,
    clients: &[Client],
    codex_profile: &str,
) -> Result<serde_json::Value, String> {
    let backend = setup::validate_comfy_url(&settings.comfy_url)?;
    let mut command = setup::quiet_command(setup::venv_python(&installed.app_dir));
    command
        .arg(installed.app_dir.join("verify_render_bridge.py"))
        .arg(&installed.mcp_url)
        .arg(&installed.token_path)
        .args(["--require-owner", "--expected-backend", &backend])
        .arg("--expected-folders")
        .arg(setup::folder(settings, "input"))
        .arg(setup::folder(settings, "output"));
    if clients.contains(&Client::Codex) && !codex_profile.is_empty() {
        command.args(["--codex-profile", codex_profile]);
    }
    let output = command
        .args(clients.iter().map(|client| client.key()))
        .current_dir(&installed.app_dir)
        .stdout(Stdio::piped())
        .output()
        .map_err(|_| "The connection check could not start.")?;
    if !output.status.success() {
        if output.status.code() == Some(2) {
            return Err("Repair this installation with the current setup before comparing server ownership.".into());
        }
        return Err("The connection check exited unexpectedly. Reopen setup and try again.".into());
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|_| "The connection check did not return a result.".into())
}

pub fn profile_path(client: Client) -> Option<std::path::PathBuf> {
    let (variable, subdir, file) = match client {
        Client::Claude => ("CLAUDE_CONFIG_DIR", "", ".claude.json"),
        Client::Codex => ("CODEX_HOME", ".codex", "config.toml"),
    };
    let root = std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(subdir)))?;
    Some(root.join(file))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn managed_servers_enable_pipeline_import_only_for_the_owned_monitor() {
        let state = tempfile::tempdir().unwrap();
        let installed = Installed {
            app_dir: state.path().join("app"),
            data_dir: state.path().into(),
            token_path: state.path().join("token.txt"),
            pause_flag: state.path().join("gaming_mode.flag"),
            attach_only: false,
            mcp_url: "http://127.0.0.1:8189/mcp".into(),
            start_command: String::new(),
            warnings: Vec::new(),
        };
        let pipeline_target = || {
            managed_server_command(
                &installed,
                &setup::Settings::default(),
                OsStr::new("fixture"),
                8189,
            )
            .get_envs()
            .find(|(name, _)| *name == OsStr::new(PIPELINE_DATA_DIR))
            .map(|(_, value)| value.map(OsStr::to_os_string))
        };

        assert_eq!(pipeline_target(), Some(None));
        crate::shortcuts::install_current_monitor(state.path()).unwrap();
        assert_eq!(
            pipeline_target(),
            Some(Some(state.path().as_os_str().to_os_string()))
        );
    }
}
