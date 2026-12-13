//! The Server options shown in setup and in the app's Settings.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};

use crate::server_options::{self, LIMITS, ServerOptions};
use crate::{CAUTION, GREEN, caption, code_label, field_label, primary, secondary, status};

#[derive(Default)]
pub(crate) struct ServerEditor {
    /// The folder the options were loaded from.
    loaded: Option<PathBuf>,
    options: ServerOptions,
    /// Text being typed for each number, in `LIMITS` order.
    numbers: [String; 7],
    ram_fallback: bool,
    /// The ComfyUI memory mode shown, for its launch flags: 0 normal,
    /// 1 low VRAM, 2 reserve VRAM.
    offload: u8,
    reserve_gb: String,
    network: bool,
    address: String,
    unload_local_llms: bool,
    #[cfg(windows)]
    detected: Option<Vec<server_options::LocalAddress>>,
    #[cfg(windows)]
    tailscale: TailscalePanel,
    pub(crate) error: Option<String>,
}

/// Tailscale's state on this computer, read and changed off the interface
/// thread.
#[cfg(windows)]
#[derive(Default)]
struct TailscalePanel {
    status: Option<crate::tailscale::Status>,
    pending: Option<std::sync::mpsc::Receiver<(crate::tailscale::Status, Option<String>)>>,
    /// What is running, such as "Checking Tailscale".
    working: &'static str,
    message: Option<String>,
}

#[cfg(windows)]
impl TailscalePanel {
    /// Run `job` on another thread, then read Tailscale's state again.
    fn start(
        &mut self,
        ctx: &egui::Context,
        working: &'static str,
        job: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        if self.pending.is_some() {
            return;
        }
        let (send, receive) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let message = job().err();
            let _ = send.send((crate::tailscale::status(), message));
            ctx.request_repaint();
        });
        self.pending = Some(receive);
        self.working = working;
        self.message = None;
    }

    fn poll(&mut self) {
        if let Some(receive) = &self.pending {
            match receive.try_recv() {
                Ok((status, message)) => {
                    self.status = Some(status);
                    self.message = message;
                    self.pending = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pending = None,
            }
        }
    }
}

impl ServerEditor {
    /// Load the options saved in `data`, unless they are loaded already.
    pub(crate) fn load(&mut self, data: &Path) {
        if self.loaded.as_deref() == Some(data) {
            return;
        }
        self.loaded = Some(data.to_owned());
        match server_options::load(data) {
            Ok(options) => {
                self.error = None;
                self.show(options);
            }
            Err(error) => {
                self.show(ServerOptions::default());
                self.error = Some(error);
            }
        }
    }

    /// Load the options saved in `data` again.
    pub(crate) fn reload(&mut self, data: &Path) {
        self.loaded = None;
        self.load(data);
    }

    /// The options last loaded or saved.
    pub(crate) fn saved(&self) -> &ServerOptions {
        &self.options
    }

    fn show(&mut self, options: ServerOptions) {
        for (index, (name, ..)) in LIMITS.iter().enumerate() {
            self.numbers[index] = options.value(name).map(format_number).unwrap_or_default();
        }
        self.network = !options.network_address.is_empty();
        self.address = options.network_address.clone();
        self.unload_local_llms = options.unload_local_llms;
        self.ram_fallback = options.ram_fallback.unwrap_or(true);
        self.options = options;
    }

    /// The options as typed, or why they cannot be saved.
    pub(crate) fn edited(&self) -> Result<ServerOptions, String> {
        let mut options = ServerOptions {
            idle_stop_min: self.options.idle_stop_min,
            ..ServerOptions::default()
        };
        for (index, (name, ..)) in LIMITS.iter().enumerate() {
            let text = self.numbers[index].trim();
            if text.is_empty() {
                continue;
            }
            let value = text
                .parse::<f64>()
                .map_err(|_| format!("{} must be a number.", server_options::label(name)))?;
            if let Some(slot) = options.value_mut(name) {
                *slot = Some(value);
            }
        }
        options.unload_local_llms = self.unload_local_llms;
        options.ram_fallback = if self.ram_fallback {
            self.options.ram_fallback.filter(|enabled| *enabled)
        } else {
            Some(false)
        };
        if self.network {
            options.network_address = self.address.trim().to_owned();
            if options.network_address.is_empty() {
                return Err("Choose this computer's network address for other devices.".into());
            }
        }
        options.validate()?;
        Ok(options)
    }

    /// Whether the typed options differ from the saved ones.
    pub(crate) fn changed(&self) -> bool {
        self.edited()
            .map_or(true, |options| options != self.options)
    }

    #[cfg(windows)]
    pub(crate) fn has_unsaved_changes(&self) -> bool {
        self.loaded.is_some() && self.changed()
    }

    /// Save the typed options to `data`.
    pub(crate) fn save(&mut self, data: &Path) -> Result<(), String> {
        let options = self.edited()?;
        server_options::save(data, &options)?;
        self.loaded = Some(data.to_owned());
        self.options = options;
        self.error = None;
        Ok(())
    }

    /// Draw the fields. `port` is the server's port, for the address shown to
    /// other devices.
    pub(crate) fn fields(&mut self, ui: &mut Ui, port: u16, enabled: bool) {
        ui.add_enabled_ui(enabled, |ui| {
            field_label(ui, "Network access");
            ui.checkbox(&mut self.network, "Let agents on other devices connect");
            if self.network {
                self.address_choice(ui);
                if server_options::private_network_address(self.address.trim()) {
                    code_label(ui, &format!("http://{}:{port}/mcp", self.address.trim()));
                    caption(
                        ui,
                        "Other devices use this address with the same connection token. Windows may ask to allow Python through the firewall the first time the server starts: allow it on private networks only.",
                    );
                    if !self.is_tailscale() {
                        status(
                            ui,
                            "Use a network you trust",
                            "Requests on a home or office network are not encrypted, so others on it could read the token. A Tailscale address encrypts the connection.",
                            CAUTION,
                        );
                    }
                }
            } else {
                caption(ui, "Only agents on this computer can connect.");
            }
            if self.network && std::env::var_os("PUBLIC_URLS").is_some() {
                caption(
                    ui,
                    "PUBLIC_URLS is set in your Windows environment, so signed file links use its addresses instead of the network address.",
                );
            }
            #[cfg(windows)]
            self.tailscale_section(ui, port);
            ui.separator();
            self.memory_fields(ui);
            ui.separator();
            field_label(ui, "Local LLMs");
            ui.checkbox(
                &mut self.unload_local_llms,
                "Unload local LLM models before each image job",
            );
            caption(
                ui,
                "For one GPU shared with Ollama or LM Studio on this computer. They load the model again on the next chat, which takes a moment. Local LLM Mode does the opposite: it keeps the GPU for language models.",
            );
            ui.separator();
            field_label(ui, "Limits");
            caption(ui, "Leave a field empty to use its default.");
            egui::Grid::new("server-limits")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    for (index, (name, unit, default, ..)) in LIMITS.iter().enumerate() {
                        if server_options::is_memory_option(name) {
                            continue;
                        }
                        ui.label(format!("{} ({unit})", server_options::label(name)));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.numbers[index])
                                .hint_text(format_number(*default))
                                .desired_width(90.0),
                        );
                        ui.end_row();
                    }
                });
            caption(ui, "Unload after idle: 0 keeps models loaded.");
            for (name, ..) in LIMITS {
                let variable = server_options::variable(name);
                if std::env::var_os(variable).is_some() {
                    caption(
                        ui,
                        &format!(
                            "{variable} is set in your Windows environment and wins over {}.",
                            server_options::label(name)
                        ),
                    );
                }
            }
        });
        if let Err(error) = self.edited() {
            caption(ui, &error);
        }
        if let Some(error) = &self.error {
            status(ui, "Server options unavailable", error, CAUTION);
        }
    }

    /// Find Tailscale, help install it or sign in, and use its address.
    #[cfg(windows)]
    fn tailscale_section(&mut self, ui: &mut Ui, port: u16) {
        use crate::tailscale::{self, Status};

        ui.separator();
        field_label(ui, "Tailscale");
        caption(
            ui,
            "Tailscale is a free private network for your own devices. With it, agents on your laptop or another PC reach this computer from anywhere, and the connection is encrypted.",
        );
        let panel = &mut self.tailscale;
        panel.poll();
        if panel.status.is_none() && panel.pending.is_none() {
            panel.start(ui.ctx(), "Checking Tailscale", || Ok(()));
        }
        let idle = panel.pending.is_none();
        if !idle {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{}…", panel.working));
            });
        }
        let mut use_address = None;
        match panel.status.clone() {
            None => {}
            Some(Status::Missing) => {
                caption(ui, "Tailscale is not installed on this computer.");
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, "Install Tailscale", idle).clicked() {
                        panel.start(ui.ctx(), "Installing Tailscale", || {
                            crate::python_install::install_package(
                                crate::python_install::Package::Tailscale,
                            )
                        });
                    }
                    ui.hyperlink_to("Download from tailscale.com", tailscale::DOWNLOAD_URL);
                });
                caption(
                    ui,
                    "Install uses Windows Package Manager and asks for administrator approval.",
                );
            }
            Some(Status::NeedsLogin { auth_url }) => {
                caption(ui, "Tailscale is installed but not signed in.");
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, "Sign in to Tailscale", idle).clicked() {
                        panel.start(ui.ctx(), "Opening Tailscale sign-in", || {
                            tailscale::start_login()?;
                            std::thread::sleep(std::time::Duration::from_secs(3));
                            Ok(())
                        });
                    }
                    if let Some(url) = auth_url
                        .as_deref()
                        .filter(|url| url.starts_with("https://login.tailscale.com/"))
                    {
                        ui.hyperlink_to("Open the sign-in page", url);
                    }
                });
                caption(
                    ui,
                    "Sign in in your browser with the same account you use on your other devices, then choose Check again.",
                );
            }
            Some(Status::Stopped) => {
                caption(
                    ui,
                    "Tailscale is installed but not connected. Open it and choose Connect.",
                );
                if secondary(ui, "Open Tailscale", idle).clicked() {
                    panel.start(ui.ctx(), "Opening Tailscale", tailscale::open_app);
                }
            }
            Some(Status::Running { address, name }) => {
                let detail = match &name {
                    Some(name) => format!("This computer is {name} at {address}."),
                    None => format!("This computer's Tailscale address is {address}."),
                };
                status(ui, "Tailscale is connected", &detail, GREEN);
                if self.network && self.address.trim() == address {
                    caption(ui, "Network access uses this Tailscale address.");
                } else if primary(ui, "Use the Tailscale address", true).clicked() {
                    use_address = Some(address.clone());
                }
                caption(
                    ui,
                    &format!(
                        "On the other device, install Tailscale and sign in with the same account. Its agent then connects to http://{address}:{port}/mcp with the connection token."
                    ),
                );
            }
            Some(Status::Unknown(problem)) => {
                status(ui, "Tailscale did not answer", &problem, CAUTION);
            }
        }
        if let Some(message) = &panel.message {
            status(ui, "Tailscale", message, CAUTION);
        }
        if secondary(ui, "Check again", idle).clicked() {
            panel.start(ui.ctx(), "Checking Tailscale", || Ok(()));
        }
        if let Some(address) = use_address {
            self.network = true;
            self.address = address;
            // Find addresses again so the new one is marked as Tailscale.
            self.detected = None;
        }
    }

    /// The memory safety net, the fallback to system RAM, and ComfyUI's own
    /// memory mode.
    fn memory_fields(&mut self, ui: &mut Ui) {
        field_label(ui, "Memory safety net");
        caption(
            ui,
            "Before each job, Render Bridge checks how much GPU memory other programs leave for ComfyUI (ComfyUI's own cached models count as free). Below the floor, it asks Ollama and LM Studio to unload and checks again. After an out-of-memory failure it frees memory, ComfyUI's cache included, and retries once. A floor of 0 turns this off.",
        );
        egui::Grid::new("server-memory")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for (index, (name, unit, default, ..)) in LIMITS.iter().enumerate() {
                    if !server_options::is_memory_option(name) {
                        continue;
                    }
                    ui.label(format!("{} ({unit})", server_options::label(name)));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.numbers[index])
                            .hint_text(format_number(*default))
                            .desired_width(90.0),
                    );
                    ui.end_row();
                }
            });
        ui.checkbox(
            &mut self.ram_fallback,
            "When the GPU is still short, run the job partly in system RAM",
        );
        caption(
            ui,
            if self.ram_fallback {
                "ComfyUI can offload weights if its mode supports it. The Bridge estimates spill above the RAM reserve."
            } else {
                "A job is refused when the GPU is still short, and the agent is told why."
            },
        );
        field_label(ui, "ComfyUI memory mode");
        caption(
            ui,
            "ComfyUI decides how much of a model stays on the GPU and how much goes to system RAM. Render Bridge does not start ComfyUI, so add the flag below to the command that starts it. server_status shows the mode ComfyUI runs with.",
        );
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.offload, 0, "Normal");
            ui.selectable_value(&mut self.offload, 1, "Low VRAM (more in RAM)");
            ui.selectable_value(&mut self.offload, 2, "Reserve VRAM for other apps");
        });
        let flags = match self.offload {
            1 => "--lowvram".to_owned(),
            2 => {
                ui.horizontal(|ui| {
                    ui.label("GB to leave for other apps");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.reserve_gb)
                            .hint_text("4")
                            .desired_width(60.0),
                    );
                });
                let gb = self
                    .reserve_gb
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|gb| gb.is_finite() && (0.0..=256.0).contains(gb))
                    .unwrap_or(4.0);
                format!("--reserve-vram {}", format_number(gb))
            }
            _ => String::new(),
        };
        if flags.is_empty() {
            caption(
                ui,
                "Normal needs no flag: ComfyUI moves model parts to system RAM on its own when the GPU fills up.",
            );
        } else {
            code_label(ui, &flags);
            if secondary(ui, "Copy flag", true).clicked() {
                ui.ctx().copy_text(flags);
            }
            caption(
                ui,
                "ComfyUI Portable: add it to the end of the python line in run_nvidia_gpu.bat. Comfy Desktop: set the matching VRAM option in its Settings, Server-Config. Restart ComfyUI afterwards.",
            );
        }
    }

    /// Whether the chosen address is on this computer's Tailscale adapter.
    fn is_tailscale(&self) -> bool {
        #[cfg(windows)]
        {
            let address = self.address.trim();
            self.detected
                .iter()
                .flatten()
                .any(|known| known.tailscale && known.address == address)
        }
        #[cfg(not(windows))]
        false
    }

    fn address_choice(&mut self, ui: &mut Ui) {
        #[cfg(windows)]
        {
            let first_look = self.detected.is_none();
            let detected = self
                .detected
                .get_or_insert_with(server_options::local_private_addresses)
                .clone();
            // Fill an empty field once, when addresses are first found, so
            // clearing it to type another address is not undone.
            if first_look && self.address.trim().is_empty() {
                let preferred = detected
                    .iter()
                    .find(|known| known.tailscale)
                    .or(detected.first());
                if let Some(known) = preferred {
                    self.address = known.address.clone();
                }
            }
            ui.horizontal_wrapped(|ui| {
                for known in &detected {
                    let label = if known.tailscale {
                        format!("{} (Tailscale)", known.address)
                    } else {
                        known.address.clone()
                    };
                    ui.selectable_value(&mut self.address, known.address.clone(), label);
                }
                if secondary(ui, "Find addresses again", true).clicked() {
                    self.detected = None;
                }
            });
            if detected.is_empty() {
                caption(
                    ui,
                    "No private network address was found on this computer. Type one below.",
                );
            }
        }
        ui.horizontal(|ui| {
            ui.label("Address");
            ui.add(
                egui::TextEdit::singleline(&mut self.address)
                    .hint_text("192.168.1.20")
                    .desired_width(140.0),
            );
        });
    }
}

fn format_number(value: f64) -> String {
    let text = format!("{value}");
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_options_round_trip_and_refuse_bad_input() {
        let data = tempfile::tempdir().unwrap();
        let mut editor = ServerEditor::default();
        editor.load(data.path());
        assert!(!editor.changed());
        editor.numbers[0] = "0".into();
        editor.network = true;
        editor.address = "192.168.1.20".into();
        assert!(editor.changed());
        editor.save(data.path()).unwrap();
        assert!(!editor.changed());

        let mut reopened = ServerEditor::default();
        reopened.load(data.path());
        assert_eq!(reopened.numbers[0], "0");
        assert!(reopened.network);
        assert_eq!(reopened.address, "192.168.1.20");

        reopened.numbers[3] = "ten".into();
        assert!(reopened.save(data.path()).is_err());
        reopened.numbers[3] = String::new();
        reopened.address = "8.8.8.8".into();
        assert!(reopened.save(data.path()).is_err());
        reopened.network = false;
        reopened.numbers[0] = String::new();
        reopened.save(data.path()).unwrap();
        assert!(!data.path().join(server_options::FILE).exists());

        // The RAM fallback is on unless turned off, and only "off" is saved.
        assert!(reopened.ram_fallback);
        reopened.ram_fallback = false;
        reopened.numbers[5] = "3".into();
        reopened.save(data.path()).unwrap();
        let saved = server_options::load(data.path()).unwrap();
        assert_eq!(saved.ram_fallback, Some(false));
        assert_eq!(saved.min_free_vram_gb, Some(3.0));
        let mut again = ServerEditor::default();
        again.load(data.path());
        assert!(!again.ram_fallback);
        again.numbers[5] = "300".into();
        assert!(again.save(data.path()).is_err());
    }
}
