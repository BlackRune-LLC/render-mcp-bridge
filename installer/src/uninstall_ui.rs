use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use eframe::egui;

use crate::utility_ui::{self, UtilityIcon};
use crate::{
    CAUTION, activity, caption, code_label, destructive, field_label, panel_modal, secondary,
    status, uninstall,
};

#[derive(Default)]
pub(crate) struct UninstallDialog {
    state: Option<State>,
}

enum State {
    Confirm {
        folder: PathBuf,
        delete_preferences: bool,
    },
    Removing(Receiver<Result<(), String>>),
    Finished(Result<(), String>),
}

impl UninstallDialog {
    #[cfg(test)]
    pub(crate) fn review_fixture(screen: &str) -> Self {
        let state = match screen {
            "uninstall-error" => State::Finished(Err(
                "Windows could not verify the Installed apps entry. Open Render Bridge and retry."
                    .into(),
            )),
            "uninstall-removing" => State::Removing(mpsc::channel().1),
            "uninstall-done" => State::Finished(Ok(())),
            "uninstall" => State::Confirm {
                folder: PathBuf::from(r"C:\Apps\Render Bridge"),
                delete_preferences: false,
            },
            _ => unreachable!("Unknown uninstall review state"),
        };
        Self { state: Some(state) }
    }

    /// Open the confirmation for a known installation folder.
    pub(crate) fn confirm(&mut self, folder: PathBuf) {
        self.state = Some(match uninstall::inspect(&folder) {
            Ok(()) => State::Confirm {
                folder,
                delete_preferences: false,
            },
            Err(message) => State::Finished(Err(message)),
        });
    }

    pub(crate) fn is_open(&self) -> bool {
        self.state.is_some()
    }

    pub(crate) fn choose(&mut self) {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Choose a Render Bridge installation to uninstall")
            .pick_folder()
        {
            self.confirm(folder);
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        matches!(self.state, Some(State::Removing(_)))
    }

    pub(crate) fn poll(&mut self) {
        let Some(State::Removing(receiver)) = &self.state else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => {
                Err("Uninstall did not finish. Open the installation again to retry.".into())
            }
            Err(TryRecvError::Empty) => return,
        };
        self.state = Some(State::Finished(result));
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.state.take() else {
            return;
        };
        let response = panel_modal(ctx, "uninstall-render-bridge").show(ctx, |ui| {
            let cap = if utility_ui::room_for_centered_dialog(ctx) { 530.0 } else { 394.0 };
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(120.0, cap));
            let detail = match &state {
                State::Confirm { .. } => "Review what will be removed",
                State::Removing(_) => "Removing program files",
                State::Finished(Ok(())) => "Program files removed",
                State::Finished(Err(_)) => "Uninstall could not finish",
            };
            utility_ui::scroll_body(ui, "uninstall-dialog-body", 1, |ui| {
                utility_ui::heading(ui, UtilityIcon::Maintenance, "Uninstall Render Bridge", Some(detail));
                match &mut state {
                State::Confirm { folder, delete_preferences } => {
                    field_label(ui, "Installation folder");
                    code_label(ui, &folder.to_string_lossy());
                    ui.separator();
                    caption(ui, "Render Bridge will close, stop the servers it started, and remove its program files, Windows shortcuts, and sign-in entry. Jobs on those servers will stop.");
                    ui.add_space(6.0);
                    ui.checkbox(delete_preferences, "Delete saved settings and logs");
                    ui.add_space(6.0);
                    caption(ui, "Your models, outputs, workflows, credentials, and ComfyUI folders will stay.");
                }
                State::Removing(_) => activity(ui, "Removing the selected installation…"),
                State::Finished(Ok(())) => caption(ui, "Render Bridge has been removed. Your models, outputs, workflows, and ComfyUI folders are still available."),
                State::Finished(Err(message)) => status(ui, "Check the installation", message, CAUTION),
                }
            });
            utility_ui::footer(ui);
            match &state {
                State::Confirm { .. } => ui
                    .horizontal_wrapped(|ui| {
                        let cancel = secondary(ui, "Cancel", true).clicked();
                        let confirm = destructive(ui, "Uninstall", true).clicked();
                        (cancel, confirm)
                    })
                    .inner,
                State::Removing(_) => (false, false),
                State::Finished(_) => (secondary(ui, "Done", true).clicked(), false),
            }
        });
        self.state = match state {
            State::Confirm {
                folder,
                delete_preferences,
            } if response.inner.1 => Some(start(ctx, folder, delete_preferences)),
            State::Removing(_) => Some(state),
            _ if response.inner.0 || response.should_close() => None,
            _ => Some(state),
        };
    }
}

fn start(ctx: &egui::Context, folder: PathBuf, delete_preferences: bool) -> State {
    let (sender, receiver) = mpsc::channel();
    let ctx = ctx.clone();
    match thread::Builder::new()
        .name("uninstall-render-bridge".into())
        .spawn(move || {
            let _ = sender.send(uninstall::uninstall(&folder, delete_preferences));
            ctx.request_repaint();
        }) {
        Ok(_) => State::Removing(receiver),
        Err(_) => State::Finished(Err("Could not start the uninstaller. Try again.".into())),
    }
}

const HANDOFF_FLAG: &str = "--from-temporary-copy";
const HANDOFF_PREFIX: &str = "render-bridge-uninstall-";

/// Uninstall started from Windows Installed apps.
///
/// The entry runs the installed app, which cannot remove its own folder.
/// It copies itself to a new temporary folder and starts that copy, which
/// shows the usual confirmation and removes the copy when it closes.
pub(crate) fn run_from_installed_apps(
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> std::process::ExitCode {
    use std::process::ExitCode;

    let data = match (args.next(), args.next()) {
        (Some(flag), Some(data)) if flag == "--data-dir" && PathBuf::from(&data).is_absolute() => {
            PathBuf::from(data)
        }
        _ => return ExitCode::FAILURE,
    };
    let handoff = match args.next() {
        None => false,
        Some(flag) if flag == HANDOFF_FLAG && args.next().is_none() => true,
        Some(_) => return ExitCode::FAILURE,
    };
    let result = if handoff {
        show_window(data)
    } else {
        start_temporary_copy(&data)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            crate::setup_cleanup::show_warning(&error);
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn start_temporary_copy(data: &std::path::Path) -> Result<(), String> {
    let error = "Could not start the Render Bridge uninstaller.";
    uninstall::inspect(data)?;
    let current = std::env::current_exe().map_err(|_| error)?;
    let installed = crate::shortcuts::installed_or_legacy_app(data)?;
    if !crate::update_handoff::same_image(&current, &installed) {
        return Err(error.into());
    }
    let args = format!(
        "--uninstall --data-dir {} {HANDOFF_FLAG}",
        crate::shortcuts::windows_argument(data.to_str().ok_or(error)?)
    );
    stage_copy(&current, args, &std::env::temp_dir()).map(|_| ())
}

fn stage_copy(
    current: &std::path::Path,
    args: String,
    temp_root: &std::path::Path,
) -> Result<(std::process::Child, PathBuf), String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let error = "Could not start the Render Bridge uninstaller.";
    let system = crate::python_install::system_dir().ok_or(error)?;
    let folder = tempfile::Builder::new()
        .prefix(HANDOFF_PREFIX)
        .tempdir_in(temp_root)
        .map_err(|_| error)?;
    let copy = folder.path().join("RenderBridgeUninstall.exe");
    std::fs::copy(current, &copy).map_err(|_| error)?;
    let identity = crate::app_image::open_image(&copy, FILE_SHARE_READ.0)
        .and_then(|file| crate::setup_cleanup::Identity::read(&file))
        .map_err(|_| error)?;
    let script = include_str!("uninstall_cleanup.ps1");
    let encoded = STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let process = crate::setup::quiet_command(system.join("WindowsPowerShell/v1.0/powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand"])
        .arg(encoded)
        .env("RENDER_BRIDGE_UNINSTALL_IMAGE", &copy)
        .env("RENDER_BRIDGE_UNINSTALL_ID", identity.encode())
        .env("RENDER_BRIDGE_UNINSTALL_ARGS", args)
        .current_dir(system)
        .spawn()
        .map_err(|_| error)?;
    // The Windows helper waits for the copy and removes the verified file
    // and its directory when it is empty.
    Ok((process, folder.keep()))
}

struct UninstallWindow {
    dialog: UninstallDialog,
}

impl eframe::App for UninstallWindow {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.dialog.poll();
        if self.dialog.is_running() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(crate::theme::color(ctx, crate::CREAM)))
            .show(ctx, |_| {});
        self.dialog.show(ctx);
        if !self.dialog.is_open() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn show_window(data: PathBuf) -> Result<(), String> {
    let result = eframe::run_native(
        "Uninstall Render Bridge",
        window_options(),
        Box::new(move |creation| {
            crate::ui_scale::install(&creation.egui_ctx, MIN_SIZE);
            crate::theme::configure_for(
                &creation.egui_ctx,
                crate::theme::load(Some(data.as_path())),
                Some(data.as_path()),
            );
            let mut dialog = UninstallDialog::default();
            dialog.confirm(data);
            Ok(Box::new(UninstallWindow { dialog }))
        }),
    );
    result.map_err(|_| "The uninstaller window could not open.".into())
}

const MIN_SIZE: egui::Vec2 = egui::Vec2::new(340.0, 330.0);

fn window_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(crate::icons::window_icon())
            .with_inner_size(egui::vec2(460.0, 400.0))
            .with_min_inner_size(MIN_SIZE),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use winit::platform::windows::EventLoopBuilderExtWindows;

    #[test]
    #[ignore = "launch through tools/test-uninstall.ps1 on a private Windows desktop"]
    fn temporary_uninstaller_removes_itself() {
        let temp = tempfile::tempdir().unwrap();
        let (mut helper, stage) = stage_copy(
            &std::env::current_exe().unwrap(),
            "--ignored --exact uninstall_ui::tests::temporary_child".to_owned(),
            temp.path(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        let status = loop {
            if let Some(status) = helper.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                helper.kill().unwrap();
                let _ = helper.wait();
                panic!("Temporary uninstaller cleanup timed out.");
            }
            thread::sleep(Duration::from_millis(50));
        };
        assert!(status.success());
        assert!(!stage.exists());
    }

    #[test]
    #[ignore = "child of the isolated self-cleanup test"]
    fn temporary_child() {}

    struct Capture {
        window: UninstallWindow,
        output: PathBuf,
        frames: usize,
    }

    impl eframe::App for Capture {
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            self.window.ui(ui, frame);
            let ctx = ui.ctx();
            if let Some(screenshot) = ctx.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            }) {
                image::save_buffer(
                    &self.output,
                    screenshot.as_raw(),
                    screenshot.width() as u32,
                    screenshot.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            self.frames += 1;
            if self.frames == 3 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            ctx.request_repaint();
        }
    }

    #[test]
    #[ignore = "launch through tools/test-uninstall.ps1 on a private Windows desktop"]
    fn capture_confirmation() {
        let output = PathBuf::from(std::env::var_os("RB_UNINSTALL_CAPTURE").unwrap());
        let mut options = window_options();
        options.event_loop_builder = Some(Box::new(|builder| {
            builder.with_any_thread(true);
        }));
        eframe::run_native(
            "Uninstall Render Bridge",
            options,
            Box::new(move |creation| {
                crate::theme::configure_for(&creation.egui_ctx, egui::ThemePreference::Dark, None);
                Ok(Box::new(Capture {
                    window: UninstallWindow {
                        dialog: UninstallDialog {
                            state: Some(State::Confirm {
                                folder: PathBuf::from(r"C:\Apps\Render Bridge"),
                                delete_preferences: false,
                            }),
                        },
                    },
                    output,
                    frames: 0,
                }))
            }),
        )
        .unwrap();
    }
}
