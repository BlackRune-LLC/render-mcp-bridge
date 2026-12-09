//! The Server options shown in setup and in the app's Settings.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};

use crate::server_options::{self, LIMITS, ServerOptions};
use crate::{CAUTION, caption, code_label, field_label, secondary, status};

#[derive(Default)]
pub(crate) struct ServerEditor {
    /// The folder the options were loaded from.
    loaded: Option<PathBuf>,
    options: ServerOptions,
    /// Text being typed for each number, in `LIMITS` order.
    numbers: [String; 5],
    network: bool,
    address: String,
    #[cfg(windows)]
    detected: Option<Vec<server_options::LocalAddress>>,
    pub(crate) error: Option<String>,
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
        self.options = options;
    }

    /// The options as typed, or why they cannot be saved.
    pub(crate) fn edited(&self) -> Result<ServerOptions, String> {
        let mut options = ServerOptions::default();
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
            ui.separator();
            field_label(ui, "Limits");
            caption(ui, "Leave a field empty to use its default.");
            egui::Grid::new("server-limits")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    for (index, (name, unit, default, ..)) in LIMITS.iter().enumerate() {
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
    }
}
