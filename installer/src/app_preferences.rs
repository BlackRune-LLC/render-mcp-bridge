use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    GetAppDiagnostics {},
    GetAppearance {},
    SetAppearance {
        theme: Theme,
    },
    GetStartAtSignIn {},
    SetStartAtSignIn {
        enabled: bool,
    },
    CheckAppUpdate {},
    GetStorageFolders {},
    CheckPrerequisites {},
    GetServerOptions {},
    SetMemoryOptions {
        ram_fallback: bool,
        min_free_ram_gb: Option<f64>,
    },
    GetNetworkState {
        active_address: Option<std::net::Ipv4Addr>,
        network_listening: bool,
        public_urls_overridden: bool,
    },
    ExportSetupConfig {},
    GetCustomTheme {},
    ApplyCustomTheme {
        theme: crate::theme::ThemePlugin,
    },
    ResetCustomTheme {},
    InspectComfyQueue {
        bridge_prompt_ids: Vec<String>,
    },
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
        Installer, asset_folders, diagnostics, discovery, host_control, jobs, model_library,
        server_lifecycle, server_options, setup, tailscale, theme, updates,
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
                Operation::CheckPrerequisites {} => {
                    let python = self.selected_python.clone();
                    self.run_app_check(reply, move || {
                        Ok(prerequisites(&settings, python.as_deref()))
                    });
                }
                Operation::GetServerOptions {} => reply.send(
                    server_options::load(&installed.data_dir).map(|saved| json!({"saved": saved})),
                ),
                Operation::SetMemoryOptions {
                    ram_fallback,
                    min_free_ram_gb,
                } => {
                    let data = &installed.data_dir;
                    if self.server_editor.has_unsaved_changes()
                        || self.startup_setting.as_ref().is_some_and(|setting| {
                            setting.open && setting.server.has_unsaved_changes()
                        })
                    {
                        reply.send(Err(
                            "Finish editing the server options in the app first.".into()
                        ));
                        return;
                    }
                    let result =
                        server_options::set_memory_options(data, ram_fallback, min_free_ram_gb)
                            .map(|saved| {
                                self.server_editor.reload(data);
                                if let Some(setting) = &mut self.startup_setting {
                                    setting.server.reload(data);
                                }
                                json!({"saved": saved, "applies_after_restart": true})
                            });
                    reply.send(result);
                }
                Operation::GetNetworkState {
                    active_address,
                    network_listening,
                    public_urls_overridden,
                } => self.run_app_check(reply, move || {
                    let saved = server_options::load(&installed.data_dir)?;
                    Ok(network_summary(
                        &saved,
                        active_address,
                        network_listening,
                        public_urls_overridden,
                        server_options::local_private_addresses(),
                        tailscale::status(),
                    ))
                }),
                Operation::ExportSetupConfig {} => reply.send(Ok(json!({"settings": settings}))),
                Operation::GetCustomTheme {} => reply.send(
                    theme::load_plugin(Some(&installed.data_dir))
                        .map(|theme| json!({"theme": theme})),
                ),
                Operation::ApplyCustomTheme { theme } => {
                    let result = theme::save_plugin(Some(&installed.data_dir), &theme).map(|()| {
                        theme::apply_plugin(ctx, Some(theme.clone()));
                        if let Some(setting) = &mut self.startup_setting {
                            setting.theme_editor = Default::default();
                        }
                        json!({"theme": theme})
                    });
                    reply.send(result);
                }
                Operation::ResetCustomTheme {} => {
                    let result = theme::reset_plugin(Some(&installed.data_dir)).map(|()| {
                        theme::apply_plugin(ctx, None);
                        if let Some(setting) = &mut self.startup_setting {
                            setting.theme_editor = Default::default();
                        }
                        json!({"theme": null})
                    });
                    reply.send(result);
                }
                Operation::InspectComfyQueue { bridge_prompt_ids } => {
                    if bridge_prompt_ids.len() > 128
                        || !bridge_prompt_ids.iter().all(|id| jobs::valid_prompt_id(id))
                    {
                        reply.send(Err("Invalid Bridge job identifiers.".into()));
                        return;
                    }
                    let progress = self
                        .controls
                        .as_ref()
                        .and_then(|controls| controls.queue.as_ref())
                        .filter(|queue| queue.is_for(&settings.comfy_url))
                        .and_then(|queue| queue.progress_reader());
                    self.run_app_check(reply, move || {
                        let queue = jobs::check_for_agent(&settings.comfy_url)?;
                        Ok(queue_summary(queue, &bridge_prompt_ids, |id| {
                            progress.as_ref().and_then(|read| read(id))
                        }))
                    });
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
                Operation::SetStartAtSignIn { enabled: true } => {
                    let Some(setting) = &self.startup_setting else {
                        return reply.send(Err(
                            "Start-at-sign-in requires the installed desktop app.".into(),
                        ));
                    };
                    let executable = setting.executable.clone();
                    let arguments = setting.arguments.clone();
                    let directory = installed.data_dir;
                    self.confirmations.submit(ctx, reply, move |_| {
                        Ok(crate::confirmation::Prompt {
                            title: "Start at sign-in?",
                            button: "Turn on",
                            facts: vec![
                                ("App".into(), executable.display().to_string()),
                                ("Installation".into(), directory.display().to_string()),
                                (
                                    "Launch".into(),
                                    "Open in the notification area at your next Windows sign-in."
                                        .into(),
                                ),
                            ],
                            warning: None,
                            run: Box::new(move |app, _| {
                                let (active, _) = app.active_control_installation()?;
                                let setting = app
                                    .startup_setting
                                    .as_mut()
                                    .filter(|setting| {
                                        active.data_dir == directory
                                            && setting.executable == executable
                                            && setting.arguments == arguments
                                    })
                                    .ok_or("The sign-in target changed. Ask again.")?;
                                setting.set_startup_enabled(true)?;
                                Ok(json!({"enabled": true, "confirmation": "allowed"}))
                            }),
                        })
                    });
                }
                Operation::GetStartAtSignIn {} | Operation::SetStartAtSignIn { enabled: false } => {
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

    fn prerequisites(settings: &setup::Settings, selected_python: Option<&Path>) -> Value {
        use setup::PythonReadiness::*;
        let (status, version) = match setup::check_python(selected_python) {
            Ready { version, .. } => ("ready", Some(version)),
            TooOld { version } => ("too_old", Some(version)),
            MissingVenv { version } => ("missing_venv", Some(version)),
            Missing => ("missing", None),
            InvalidSelection => ("invalid_selection", None),
        };
        let detected: Vec<_> = discovery::discover(&settings.comfy_url)
            .into_iter()
            .map(|instance| {
                let selected = instance.url == settings.comfy_url;
                json!({
                    "api_port": url::Url::parse(&instance.url).ok().and_then(|url| url.port_or_known_default()),
                    "selected": selected,
                    "conventional_folders": instance.root.is_some(),
                    "configured_folders_match": selected.then(|| setup::verify_folders(settings, Some(&instance)).is_ok_and(|matches| matches)),
                })
            })
            .collect();
        let probe = setup::probe(settings);
        let pairing = match &probe {
            Ok(info) => match setup::verify_folders(settings, info.reported.as_ref()) {
                Ok(true) => "verified",
                Ok(false) => "unverified",
                Err(_) => "mismatch",
            },
            Err(_) => "unverified",
        };
        json!({
            "python": {"status": status, "version": version},
            "winget_available": setup::winget_available(),
            "detected_builds": detected,
            "selected_build": {
                "api_responding": probe.is_ok(),
                "folder_pairing": pairing,
                "app_launch_supported": server_lifecycle::comfy_command(settings).is_ok(),
                "starter_models": probe.ok().map(|info| info.models.into_iter().map(|model|
                    json!({"filename": model.filename, "available": model.available})
                ).collect::<Vec<_>>()),
            }
        })
    }

    fn network_summary(
        saved: &server_options::ServerOptions,
        active_address: Option<std::net::Ipv4Addr>,
        listening: bool,
        public_urls_overridden: bool,
        eligible: Vec<server_options::LocalAddress>,
        tailscale: tailscale::Status,
    ) -> Value {
        let tailscale = match tailscale {
            tailscale::Status::Missing => "missing",
            tailscale::Status::NeedsLogin { .. } => "needs_login",
            tailscale::Status::Stopped => "stopped",
            tailscale::Status::Running { .. } => "running",
            tailscale::Status::Unknown(_) => "unknown",
        };
        let address = active_address
            .map(|address| address.to_string())
            .filter(|address| server_options::private_network_address(address));
        json!({
            "saved_address": (!saved.network_address.is_empty()).then_some(&saved.network_address),
            "effective": {
                "configured_address": address,
                "listening": address.is_some() && listening,
                "public_urls_overridden": public_urls_overridden,
            },
            "eligible_addresses": eligible.into_iter().take(64).map(|entry| json!({
                "address": entry.address, "tailscale": entry.tailscale
            })).collect::<Vec<_>>(),
            "tailscale": tailscale,
        })
    }

    fn queue_summary(
        queue: jobs::QueueStatus,
        known: &[String],
        progress: impl Fn(&str) -> Option<crate::job_progress::Progress>,
    ) -> Value {
        let rows = |ids: Vec<String>, running: bool| {
            ids.into_iter()
            .filter(|id| jobs::valid_prompt_id(id))
            .map(|id| {
                let sample = running.then(|| progress(&id)).flatten();
                json!({
                    "id": id,
                    "source": if known.contains(&id) { "bridge" } else { "external_or_untracked" },
                    "node_progress": sample.map(|sample| json!({"value": sample.value, "max": sample.max})),
                })
            }).collect::<Vec<_>>()
        };
        let running = rows(queue.running_ids, true);
        let pending = rows(queue.pending_ids, false);
        json!({
            "running_count": queue.running, "pending_count": queue.queued,
            "truncated": running.len() < queue.running || pending.len() < queue.queued,
            "running": running, "pending": pending
        })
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
        fn network_summary_excludes_tailscale_sign_in_url_and_account_name() {
            let saved = server_options::ServerOptions {
                network_address: "192.168.1.12".into(),
                ..Default::default()
            };
            let address = "100.64.1.2".parse().unwrap();
            for status in [
                tailscale::Status::NeedsLogin {
                    auth_url: Some("https://example.test/auth/fixture-secret".into()),
                },
                tailscale::Status::Running {
                    address: "100.64.1.2".into(),
                    name: Some("fixture-secret".into()),
                },
                tailscale::Status::Unknown("fixture-secret".into()),
            ] {
                let result = network_summary(&saved, Some(address), false, true, vec![], status);
                assert_eq!(result["saved_address"], "192.168.1.12");
                assert_eq!(result["effective"]["configured_address"], "100.64.1.2");
                assert_eq!(result["effective"]["listening"], false);
                assert_eq!(result["effective"]["public_urls_overridden"], true);
                assert!(!result.to_string().contains("fixture-secret"));
            }
        }

        #[test]
        fn queue_reports_only_valid_ids_and_progress_for_running_jobs() {
            let snapshot = jobs::QueueStatus {
                running: 2,
                queued: 1,
                running_ids: vec![
                    "bridge-fixture".into(),
                    "https://example.test/?token=fixture-secret".into(),
                ],
                pending_ids: vec!["another-job".into()],
            };
            let result = queue_summary(snapshot, &["bridge-fixture".into()], |_| {
                Some(crate::job_progress::Progress {
                    value: 1.0,
                    max: 4.0,
                })
            });
            assert_eq!(result["running_count"], 2);
            assert_eq!(
                result["running"],
                json!([{
                    "id": "bridge-fixture", "source": "bridge", "node_progress": {"value": 1.0, "max": 4.0}
                }])
            );
            assert_eq!(
                result["pending"],
                json!([{
                    "id": "another-job", "source": "external_or_untracked", "node_progress": null
                }])
            );
            assert_eq!(result["truncated"], true);
            assert!(!result.to_string().contains("fixture-secret"));
        }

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
