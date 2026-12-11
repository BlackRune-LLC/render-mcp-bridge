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
    let error = "Could not start the Render Bridge uninstaller.";
    let current = std::env::current_exe().map_err(|_| error)?;
    let folder = tempfile::Builder::new()
        .prefix(HANDOFF_PREFIX)
        .tempdir()
        .map_err(|_| error)?;
    let copy = folder.path().join("RenderBridgeUninstall.exe");
    std::fs::copy(&current, &copy).map_err(|_| error)?;
    crate::setup::quiet_command(&copy)
        .arg("--uninstall")
        .arg("--data-dir")
        .arg(data)
        .arg(HANDOFF_FLAG)
        .current_dir(folder.path())
        .spawn()
        .map_err(|_| error)?;
    // The copy removes this folder when it closes.
    let _ = folder.keep();
    Ok(())
}

/// Remove the temporary folder of this copy after the process exits. Only a
/// folder directly in the temporary directory with the handoff prefix is removed.
fn remove_temporary_copy() {
    let Ok(current) = std::env::current_exe() else {
        return;
    };
    let Some(folder) = current.parent() else {
        return;
    };
    let temporary = std::env::temp_dir();
    let expected = folder.parent().is_some_and(|parent| {
        parent
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_lowercase()
            == temporary
                .to_string_lossy()
                .trim_end_matches('\\')
                .to_lowercase()
    }) && folder
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.starts_with(HANDOFF_PREFIX)
                && name.chars().all(|character| {
                    character.is_ascii_alphanumeric() || character == '-' || character == '_'
                })
        });
    if !expected {
        return;
    }
    // Inside quotes, cmd reads every character literally except a quote and a
    // percent sign, which a Windows user name can hold.
    let Some(folder) = folder.to_str().filter(|path| !path.contains(['"', '%'])) else {
        return;
    };
    // Run from the Windows system folder, by full path: cmd keeps its working
    // directory open, so a cleanup started inside the folder could never
    // remove it, and %TEMP% could hold a planted program named like ping.
    let Some(system) = crate::python_install::system_dir() else {
        return;
    };
    let Some(system_text) = system
        .to_str()
        .filter(|path| !path.contains(['"', '%', ' ', '&']))
    else {
        return;
    };
    use std::os::windows::process::CommandExt;
    // raw_arg keeps the quoting cmd expects; Rust's own quoting would escape
    // the inner quotes with backslashes, which cmd does not understand.
    let _ = crate::setup::quiet_command(system.join("cmd.exe"))
        .current_dir(&system)
        .raw_arg(format!(
            "/d /c \"{system_text}\\PING.EXE -n 3 127.0.0.1 >nul & rmdir /s /q \"{folder}\"\""
        ))
        .spawn();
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
    remove_temporary_copy();
    result.map_err(|_| "The uninstaller window could not open.".into())
}
