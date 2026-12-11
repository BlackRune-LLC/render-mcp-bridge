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
    Confirm(PathBuf),
    Removing(Receiver<Result<(), String>>),
    Finished(Result<(), String>),
}

impl UninstallDialog {
    /// Open the confirmation for a known installation folder.
    pub(crate) fn confirm(&mut self, folder: PathBuf) {
        self.state = Some(match uninstall::inspect(&folder) {
            Ok(()) => State::Confirm(folder),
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
            self.state = Some(match uninstall::inspect(&folder) {
                Ok(()) => State::Confirm(folder),
                Err(message) => State::Finished(Err(message)),
            });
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
        let Some(state) = self.state.take() else {
            return;
        };
        let response = panel_modal(ctx, "uninstall-render-bridge").show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(120.0, 394.0));
            let detail = match &state {
                State::Confirm(_) => "Review the selected installation",
                State::Removing(_) => "Removing program files",
                State::Finished(Ok(())) => "Program files removed",
                State::Finished(Err(_)) => "Uninstall could not finish",
            };
            utility_ui::heading(ui, UtilityIcon::Maintenance, "Uninstall Render Bridge", Some(detail));
            utility_ui::scroll_body(ui, "uninstall-dialog-body", |ui| match &state {
                State::Confirm(folder) => {
                    field_label(ui, "Installation folder");
                    code_label(ui, &folder.to_string_lossy());
                    ui.separator();
                    caption(ui, "Exit Render Bridge from the tray and stop its server first. Uninstall removes verified program files and matching shortcuts. Your saved settings, token, project records, and ComfyUI assets stay on disk.");
                }
                State::Removing(_) => activity(ui, "Removing the selected installation…"),
                State::Finished(Ok(())) => caption(ui, "Your saved data is available for reinstalling."),
                State::Finished(Err(message)) => status(ui, "Check the installation", message, CAUTION),
            });
            utility_ui::footer(ui);
            match &state {
                State::Confirm(_) => ui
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
            State::Confirm(folder) if response.inner.1 => Some(start(ctx, folder)),
            State::Removing(_) => Some(state),
            _ if response.inner.0 || response.should_close() => None,
            _ => Some(state),
        };
    }
}

fn start(ctx: &egui::Context, folder: PathBuf) -> State {
    let (sender, receiver) = mpsc::channel();
    let ctx = ctx.clone();
    match thread::Builder::new()
        .name("uninstall-render-bridge".into())
        .spawn(move || {
            let _ = sender.send(uninstall::uninstall(&folder));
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
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn start_temporary_copy(data: &std::path::Path) -> Result<(), String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let error = "Could not start the Render Bridge uninstaller.";
    uninstall::inspect(data)?;
    let current = std::env::current_exe().map_err(|_| error)?;
    let installed = crate::shortcuts::installed_or_legacy_app(data)?;
    if !crate::update_handoff::same_image(&current, &installed) {
        return Err(error.into());
    }
    let system = crate::python_install::system_dir().ok_or(error)?;
    let folder = tempfile::Builder::new()
        .prefix(HANDOFF_PREFIX)
        .tempdir()
        .map_err(|_| error)?;
    let copy = folder.path().join("RenderBridgeUninstall.exe");
    std::fs::copy(&current, &copy).map_err(|_| error)?;
    let identity = crate::app_image::open_image(&copy, FILE_SHARE_READ.0)
        .and_then(|file| crate::setup_cleanup::Identity::read(&file))
        .map_err(|_| error)?;
    let args = format!(
        "--uninstall --data-dir {} {HANDOFF_FLAG}",
        crate::shortcuts::windows_argument(data.to_str().ok_or(error)?)
    );
    let script = include_str!("uninstall_cleanup.ps1");
    let encoded = STANDARD.encode(script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    crate::setup::quiet_command(system.join("WindowsPowerShell/v1.0/powershell.exe"))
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
    let _ = folder.keep();
    Ok(())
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
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_icon(crate::icons::window_icon())
                .with_inner_size(egui::vec2(460.0, 340.0))
                .with_min_inner_size(egui::vec2(340.0, 260.0)),
            ..Default::default()
        },
        Box::new(move |creation| {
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
