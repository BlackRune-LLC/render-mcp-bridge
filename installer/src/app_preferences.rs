use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    GetAppDiagnostics {},
    GetAppearance {},
    SetAppearance { theme: Theme },
    GetStartAtSignIn {},
    SetStartAtSignIn { enabled: bool },
    CheckAppUpdate {},
    GetStorageFolders {},
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Theme {
    Dark,
    Light,
    System,
}

impl From<egui::ThemePreference> for Theme {
    fn from(preference: egui::ThemePreference) -> Self {
        match preference {
            egui::ThemePreference::Dark => Self::Dark,
            egui::ThemePreference::Light => Self::Light,
            egui::ThemePreference::System => Self::System,
        }
    }
}

impl From<Theme> for egui::ThemePreference {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self::Dark,
            Theme::Light => Self::Light,
            Theme::System => Self::System,
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{Operation, Theme};
    use crate::{
        Installer, asset_folders, diagnostics, host_control, jobs, model_library, setup, updates,
    };
    use eframe::egui;
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};

    impl Installer {
        pub(crate) fn handle_app_preferences(
            &mut self,
            operation: Operation,
            ctx: &egui::Context,
            reply: host_control::Reply,
        ) {
            if self.worker.is_some() || self.update_in_progress() {
                reply.send(Err(
                    "The desktop app is busy. Try again after it finishes.".into()
                ));
                return;
            }
            let Ok((installed, settings)) = self.active_control_installation() else {
                reply.send(Err(
                    "The desktop setup could not be verified. Reconnect its Bridge and try again."
                        .into(),
                ));
                return;
            };
            match operation {
                Operation::GetAppDiagnostics {} => self.run_app_check(reply, move || {
                    Ok(diagnostic_summary(
                        jobs::check(&settings.comfy_url),
                        diagnostics::existing_directory().is_some(),
                    ))
                }),
                Operation::CheckAppUpdate {} => {
                    if self
                        .controls
                        .as_ref()
                        .is_some_and(|controls| controls.update_available_here)
                    {
                        self.run_app_check(reply, || updates::check().map(update_summary));
                    } else {
                        reply.send(Err(
                            "Update checks require the installed desktop app.".into()
                        ));
                    }
                }
                Operation::GetStorageFolders {} => {
                    reply.send(storage_folders(&installed.data_dir, &settings))
                }
                Operation::GetAppearance {} => {
                    reply.send(Ok(json!({"theme": Theme::from(self.appearance)})))
                }
                Operation::SetAppearance { theme } => reply.send(
                    crate::apply_appearance(
                        ctx,
                        &mut self.appearance,
                        Some(&installed.data_dir),
                        theme.into(),
                    )
                    .map(|()| json!({"theme": theme}))
                    .map_err(|_| "Could not save the desktop theme preference.".into()),
                ),
                Operation::GetStartAtSignIn {} | Operation::SetStartAtSignIn { .. } => {
                    let result = self
                        .startup_setting
                        .as_mut()
                        .ok_or_else(|| {
                            "Start-at-sign-in requires the installed desktop app.".to_owned()
                        })
                        .and_then(|setting| match operation {
                            Operation::SetStartAtSignIn { enabled } => {
                                setting.set_startup_enabled(enabled).map(|()| enabled)
                            }
                            _ => setting.refresh_startup_enabled(),
                        });
                    reply.send(result.map(|enabled| json!({"enabled": enabled})));
                }
            }
        }

        fn run_app_check(
            &mut self,
            reply: host_control::Reply,
            check: impl FnOnce() -> Result<Value, String> + Send + 'static,
        ) {
            if self
                .app_check
                .as_ref()
                .is_some_and(|worker| !worker.is_finished())
            {
                reply.send(Err(
                    "The desktop app is already running an MCP status or update check.".into(),
                ));
                return;
            }
            // A failed spawn drops the closure and closes the reply stream.
            self.app_check = std::thread::Builder::new()
                .name("render-bridge-app-check".into())
                .spawn(move || reply.send(check()))
                .ok();
        }
    }

    fn diagnostic_summary(queue: Result<jobs::QueueStatus, String>, logs_available: bool) -> Value {
        let queue = queue.ok();
        json!({
            "app_version": env!("CARGO_PKG_VERSION"),
            "bridge": "connected",
            "comfyui": if queue.is_some() { "responding" } else { "unverified" },
            "queue": queue.map(|status| json!({"running": status.running, "queued": status.queued})),
            "crash_logs_available": logs_available,
        })
    }

    fn update_summary(release: Option<updates::Release>) -> Value {
        json!({
            "installed_version": env!("CARGO_PKG_VERSION"),
            "update_available": release.is_some(),
            "available_version": release.as_ref().map(|release| &release.version),
            "same_version": release.is_some_and(|release| release.is_installed_version()),
        })
    }

    fn storage_folders(data_dir: &Path, settings: &setup::Settings) -> Result<Value, String> {
        let assets =
            asset_folders::load(data_dir).map_err(|_| "Could not read the saved asset folders.")?;
        let comfy_root = PathBuf::from(&settings.comfy_root);
        Ok(json!({
            "bridge_data": data_dir,
            "comfy_root": comfy_root,
            "comfy_input": setup::folder(settings, "input"),
            "comfy_output": setup::folder(settings, "output"),
            "default_models_root": comfy_root.join("models"),
            "selected_models_root": model_library::load_destination(data_dir),
            "asset_library": assets.library,
            "asset_backup": assets.backup,
        }))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn diagnostics_allowlist_keeps_counts_and_drops_private_fields() {
            let snapshot = diagnostic_summary(
                Ok(jobs::QueueStatus {
                    running: 1,
                    queued: 2,
                    running_ids: vec!["fixture-private-job-id".into()],
                    pending_ids: vec!["fixture-private-pending-id".into()],
                }),
                true,
            );
            assert_eq!(
                snapshot,
                json!({
                    "app_version": env!("CARGO_PKG_VERSION"),
                    "bridge": "connected",
                    "comfyui": "responding",
                    "queue": {"running": 1, "queued": 2},
                    "crash_logs_available": true,
                })
            );
            let failed = diagnostic_summary(Err("fixture-private-url?token=secret".into()), false);
            assert_eq!(
                failed,
                json!({
                    "app_version": env!("CARGO_PKG_VERSION"),
                    "bridge": "connected",
                    "comfyui": "unverified",
                    "queue": null,
                    "crash_logs_available": false,
                })
            );
        }

        #[test]
        fn only_configured_folders_are_returned() {
            let temp = tempfile::tempdir().unwrap();
            let data = temp.path().join("data");
            std::fs::create_dir(&data).unwrap();
            let root = temp.path().join("comfy");
            let output = temp.path().join("output");
            let library = temp.path().join("library");
            let models = temp.path().join("models");
            std::fs::create_dir(&library).unwrap();
            std::fs::create_dir(&models).unwrap();
            model_library::save_destination(&data, Some(&models)).unwrap();
            asset_folders::save(
                &data,
                &asset_folders::AssetFolders {
                    library: Some(library.clone()),
                    backup: None,
                },
            )
            .unwrap();
            let settings = setup::Settings {
                comfy_root: root.to_string_lossy().into_owned(),
                comfy_url: "fixture-private-url".into(),
                comfy_input: String::new(),
                comfy_output: output.to_string_lossy().into_owned(),
                pause_flag: "fixture-private-flag".into(),
            };
            assert_eq!(
                storage_folders(&data, &settings).unwrap(),
                json!({
                    "bridge_data": data,
                    "comfy_root": root,
                    "comfy_input": root.join("input"),
                    "comfy_output": output,
                    "default_models_root": root.join("models"),
                    "selected_models_root": models.canonicalize().unwrap(),
                    "asset_library": library,
                    "asset_backup": null,
                })
            );
        }
    }
}
