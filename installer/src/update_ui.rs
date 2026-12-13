use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::{process, thread};

use eframe::egui;

use crate::setup::{self, Installed};
use crate::theme;
use crate::update_handoff::{self, UpdateRequest};
use crate::updates::{self, Release, StagedInstaller};
use crate::utility_ui::{self, UtilityIcon};
use crate::{
    CAUTION, CREAM, RAIL, activity, bridge_mark, caption, panel_modal, primary, secondary, status,
};

enum UpdateEvent {
    Checked(Result<Option<Release>, String>),
    Downloaded(Result<(Release, StagedInstaller), String>),
}

#[derive(Default)]
pub struct UpdateDialog {
    open: bool,
    cancel_download: Option<Arc<AtomicBool>>,
    result: Option<Result<Option<Release>, String>>,
    worker: Option<Receiver<UpdateEvent>>,
}

impl UpdateDialog {
    #[cfg(test)]
    pub(crate) fn review_fixture(screen: &str) -> Self {
        let result = match screen {
            "update" => Some(Ok(Some(Release::review_fixture()))),
            "update-current" => Some(Ok(None)),
            "update-error" => Some(Err(
                "The release service did not answer. Check the connection and try again.".into(),
            )),
            "update-checking" | "update-downloading" | "update-cancelling" => None,
            _ => unreachable!("Unknown update review state"),
        };
        Self {
            open: true,
            result,
            cancel_download: match screen {
                "update-downloading" => Some(Arc::new(AtomicBool::new(false))),
                "update-cancelling" => Some(Arc::new(AtomicBool::new(true))),
                _ => None,
            },
            ..Self::default()
        }
    }

    pub fn check(&mut self, ctx: &egui::Context) {
        if self.open {
            return;
        }
        self.open = true;
        self.start_check(ctx);
    }

    fn start_check(&mut self, ctx: &egui::Context) {
        self.result = None;
        self.run(ctx, || UpdateEvent::Checked(updates::check()));
    }

    fn run(&mut self, ctx: &egui::Context, action: impl FnOnce() -> UpdateEvent + Send + 'static) {
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("render-bridge-update".into())
            .spawn(move || {
                let _ = send.send(action());
                ctx.request_repaint();
            }) {
            Ok(_) => self.worker = Some(receive),
            Err(_) => self.fail("The update worker could not start.".into()),
        }
    }

    fn fail(&mut self, message: String) {
        self.cancel_download = None;
        self.result = Some(Err(message));
    }

    pub fn blocks_controls(&self) -> bool {
        self.cancel_download.is_some()
    }

    fn cancelling(&self) -> bool {
        self.cancel_download
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    fn dismiss(&mut self) {
        if let Some(cancel) = &self.cancel_download {
            cancel.store(true, Ordering::Relaxed);
        } else {
            self.open = false;
            self.worker = None;
        }
    }

    fn poll(&mut self, installed: Option<&Installed>, blocked: Option<&str>) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };
        let event = worker.try_recv();
        if matches!(event, Err(TryRecvError::Empty)) {
            return false;
        }
        self.worker = None;
        let cancelled = self.cancelling();
        self.cancel_download = None;
        if cancelled {
            // Discard any late installer. Its temporary directory is cleaned on drop.
            self.open = false;
            return false;
        }
        match event {
            Ok(UpdateEvent::Checked(result)) => self.result = Some(result),
            Ok(UpdateEvent::Downloaded(result)) => match result.and_then(|(release, staging)| {
                installed
                    .filter(|installed| {
                        blocked.is_none()
                            && update_handoff::is_installed_monitor(&installed.data_dir)
                    })
                    .ok_or_else(|| {
                        blocked
                            .unwrap_or("Open the installed panel before updating.")
                            .to_owned()
                    })
                    .and_then(|installed| start_installer(&installed.data_dir, &release, staging))
            }) {
                Ok(()) => return true,
                Err(error) => self.fail(error),
            },
            Err(_) => self.fail("The update worker did not finish. Try again.".into()),
        }
        false
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        installed: Option<&Installed>,
        blocked: Option<&str>,
    ) -> bool {
        if !self.open {
            return false;
        }
        let downloading = self.blocks_controls();
        let cancelling = self.cancelling();
        let response = panel_modal(ctx, "render-bridge-update").show(ctx, |ui| {
            let viewport = ctx.content_rect();
            let cap = if utility_ui::room_for_centered_dialog(ctx) { 530.0 } else { 394.0 };
            ui.set_width((viewport.width() - 48.0).clamp(120.0, cap));
            let detail = if cancelling {
                "Cancelling the download".to_owned()
            } else if downloading {
                "Preparing the installer".to_owned()
            } else {
                match &self.result {
                    Some(Ok(Some(release))) if release.is_installed_version() => {
                        "Published build available".to_owned()
                    }
                    Some(Ok(Some(release))) => format!("Version {} is available", release.version),
                    Some(Ok(None)) => "Render Bridge is up to date".to_owned(),
                    Some(Err(_)) => "Could not check for updates".to_owned(),
                    None => "Check for the latest release".to_owned(),
                }
            };
            utility_ui::scroll_body(ui, "update-dialog-body", 2, |ui| {
                    utility_ui::heading(ui, UtilityIcon::Download, "Render Bridge Update", Some(&detail));
                    caption(ui, concat!("Installed version ", env!("CARGO_PKG_VERSION")));
                    if cancelling {
                        activity(ui, "Waiting for the transfer to stop…");
                    } else if downloading {
                        activity(ui, "Downloading and verifying the installer…");
                    } else {
                        match &self.result {
                            None => activity(ui, "Checking for updates…"),
                            Some(Ok(None)) => {}
                            Some(Ok(Some(_))) => {
                                caption(ui, "Your settings, connection token, pipelines and models stay where they are.");
                                caption(ui, "Install unsigned build downloads the installer from this GitHub release, checks that its size and SHA-256 match the release, and runs it. Release builds are not signed, so Windows cannot name the publisher. You can also download it from GitHub and run setup with the same folder.");
                                if let Some(reason) = blocked {
                                    caption(ui, reason);
                                }
                            }
                            Some(Err(error)) => {
                                status(ui, "Update unavailable", error, CAUTION);
                                ui.hyperlink_to("Open GitHub downloads", updates::RELEASES_URL);
                            }
                        }
                    }
            });
            utility_ui::footer(ui);
            let mut install = false;
            let mut retry = false;
            let mut close = false;
            ui.horizontal_wrapped(|ui| {
                if !downloading
                    && let Some(Ok(Some(release))) = &self.result
                {
                    install = primary(ui, "Install unsigned build", blocked.is_none()).clicked();
                    if secondary(ui, "Open GitHub download", true).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(&release.url));
                    }
                } else if matches!(self.result, Some(Err(_))) {
                    retry = primary(ui, "Check again", true).clicked();
                }
                close = secondary(ui, if downloading { "Cancel" } else { "Close" }, !cancelling)
                    .clicked();
            });
            (install, retry, close)
        });
        let (install, retry, close) = response.inner;
        if close || (!downloading && response.should_close()) {
            self.dismiss();
        } else if retry {
            self.start_check(ctx);
        } else if install
            && let Some(Ok(Some(release))) = self.result.take()
            && let Some(installed) = installed
        {
            let url = setup::installed_comfy_url(installed);
            let cancelled = Arc::new(AtomicBool::new(false));
            self.cancel_download = Some(Arc::clone(&cancelled));
            self.run(ctx, move || {
                let result = (|| {
                    ensure_queue_idle(url.as_deref())?;
                    let staged = updates::download(&release, &cancelled)?;
                    if !cancelled.load(Ordering::Relaxed) {
                        ensure_queue_idle(url.as_deref())?;
                    }
                    Ok((release, staged))
                })();
                UpdateEvent::Downloaded(result)
            });
        }
        self.poll(installed, blocked)
    }
}

fn ensure_queue_idle(url: Option<&str>) -> Result<(), String> {
    if url
        .and_then(|url| crate::jobs::check(url).ok())
        .is_some_and(|queue| !queue.is_idle())
    {
        return Err(
            "Wait for running and queued jobs to finish before installing the update.".into(),
        );
    }
    Ok(())
}

fn start_installer(data: &Path, release: &Release, staging: StagedInstaller) -> Result<(), String> {
    let mut command = setup::quiet_command(&staging.path);
    // Keep the installation folder free of open handles so setup can move it.
    if let Some(system) = crate::python_install::system_dir() {
        command.current_dir(system);
    }
    command
        .arg("--apply-update")
        .arg(data)
        .arg(process::id().to_string())
        .arg(&release.version)
        .spawn()
        .map_err(|_| "Windows could not open the verified installer.".to_owned())?;
    let _ = staging.directory.keep();
    Ok(())
}

pub(crate) struct Completion {
    pub(crate) start_entry: bool,
    pub(crate) monitor_removed: bool,
    pub(crate) download_removed: bool,
    pub(crate) cleanup_warning: Option<String>,
}

impl Completion {
    pub(crate) fn show(&self, ctx: &egui::Context) -> bool {
        panel_modal(ctx, "render-bridge-update-complete")
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 48.0).clamp(120.0, 394.0));
                utility_ui::scroll_body(ui, "update-completion-body", 1, |ui| {
                    utility_ui::heading(ui, UtilityIcon::Download, "Updated", None);
                    caption(ui, "✓ Settings, token and pipelines kept");
                    if self.start_entry {
                        caption(ui, "✓ One Start menu entry");
                    }
                    if self.monitor_removed {
                        caption(ui, "✓ Old monitor program removed");
                    }
                    if self.download_removed {
                        caption(ui, "✓ Downloaded setup file removed");
                    }
                    if let Some(warning) = &self.cleanup_warning {
                        status(ui, "Check the update files", warning, CAUTION);
                    }
                });
                utility_ui::footer(ui);
                primary(ui, "Open Render Bridge", true).clicked()
            })
            .inner
    }
}

enum ApplyEvent {
    Progress(String),
    /// The installation folder after the update. A pre-0.3.0 default folder
    /// may have moved to the current default name.
    Moved(PathBuf),
    /// A problem the move left behind, shown when the update finishes.
    Warning(String),
    Done(Result<PathBuf, String>),
}

struct ApplyWindow {
    worker: Option<Receiver<ApplyEvent>>,
    target: Option<(PathBuf, PathBuf)>,
    progress: String,
    error: Option<String>,
    warnings: Vec<String>,
    finished: bool,
    reopened: bool,
    cancel: Arc<AtomicBool>,
}

impl ApplyWindow {
    fn new(ctx: &egui::Context, request: Result<UpdateRequest, String>) -> Self {
        crate::ui_scale::install(ctx, APPLY_MIN_SIZE);
        let data_dir = request
            .as_ref()
            .ok()
            .map(|request| request.data_dir.as_path());
        theme::configure_for(ctx, theme::load(data_dir), data_dir);
        let mut app = Self {
            worker: None,
            target: None,
            progress: "Waiting for Render Bridge to close…".into(),
            error: None,
            warnings: Vec::new(),
            finished: false,
            reopened: false,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                app.error = Some(error);
                return app;
            }
        };
        app.target = Some((request.data_dir.clone(), request.cleanup_stage.clone()));
        let cancel = Arc::clone(&app.cancel);
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("apply-render-bridge-update".into())
            .spawn(move || {
                let result = request.wait_for_previous().and_then(|()| {
                    let report = |message: &str| {
                        let _ = send.send(ApplyEvent::Warning(message.into()));
                        ctx.request_repaint();
                    };
                    // Move an old-style folder first, so the window points at
                    // the new folder even if the update then fails.
                    let data_dir = setup::relocate_legacy_install(&request.data_dir, report);
                    let _ = send.send(ApplyEvent::Moved(data_dir.clone()));
                    setup::upgrade_existing(
                        &data_dir,
                        &cancel,
                        |message| {
                            let _ = send.send(ApplyEvent::Progress(message.into()));
                            ctx.request_repaint();
                        },
                        |installed| {
                            for warning in update_handoff::replace_monitor(installed)? {
                                report(&warning);
                            }
                            Ok(())
                        },
                    )
                    .map(|installed| installed.data_dir)
                });
                let _ = send.send(ApplyEvent::Done(result));
                ctx.request_repaint();
            }) {
            Ok(_) => app.worker = Some(receive),
            Err(_) => {
                app.error =
                    Some("The installer could not start. Open Render Bridge and try again.".into())
            }
        }
        app
    }

    fn reopen(&mut self, ctx: &egui::Context) {
        let Some((data, stage)) = &self.target else {
            return;
        };
        let result = if self.finished {
            update_handoff::launch_installed_monitor(data, stage)
        } else {
            // After a failed or cancelled update, reopen without authorizing cleanup.
            setup::existing_install_at(data)
                .ok_or_else(|| "Could not find the previous installation. Open Render Bridge from Windows Start.".to_owned())
                .and_then(|installed| crate::shortcuts::open_monitor(&installed))
        };
        match result {
            Ok(()) => {
                self.reopened = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(error) => {
                self.error = Some(if self.finished {
                    format!(
                        "{error} The downloaded setup was kept at {}.",
                        stage.display()
                    )
                } else {
                    error
                });
            }
        }
    }
}

impl eframe::App for ApplyWindow {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Some(worker) = &self.worker {
            match worker.try_recv() {
                Ok(ApplyEvent::Progress(progress)) => self.progress = progress,
                Ok(ApplyEvent::Moved(data)) => {
                    if let Some((target, _)) = &mut self.target {
                        *target = data;
                    }
                }
                Ok(ApplyEvent::Warning(warning)) => self.warnings.push(warning),
                Ok(ApplyEvent::Done(result)) => {
                    self.worker = None;
                    match result {
                        Ok(data) => {
                            if let Some((target, _)) = &mut self.target {
                                *target = data;
                            }
                            self.finished = true;
                            if self.warnings.is_empty() {
                                self.reopen(ctx);
                            }
                        }
                        Err(error) => {
                            self.error = Some(match &self.target {
                                Some((_, stage)) => format!(
                                    "{error} The downloaded setup was kept at {}.",
                                    stage.display()
                                ),
                                None => error,
                            });
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.error = Some("The installer closed before completing the update.".into());
                }
            }
        }
        if ctx.input(|input| input.viewport().close_requested()) {
            if self.worker.is_some() {
                self.cancel.store(true, Ordering::Relaxed);
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.finished && !self.reopened && self.error.is_none() {
                // A committed update still hands off after the window is dismissed.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.reopen(ctx);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.contents(ui.ctx());
    }
}

impl ApplyWindow {
    fn contents(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("update-banner")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::color(ctx, RAIL))
                    .inner_margin(egui::Margin::symmetric(16, 5)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    bridge_mark(ui);
                    ui.label(
                        egui::RichText::new("Render Bridge")
                            .size(20.0)
                            .strong()
                            .color(theme::on_fill(theme::color(ctx, RAIL))),
                    );
                });
            });
        let cancelling = self.cancel.load(Ordering::Relaxed);
        if utility_ui::room_for_centered_dialog(ctx) {
            egui::CentralPanel::default().show(ctx, |_| {});
            panel_modal(ctx, "update-apply-dialog").show(ctx, |ui| {
                ui.set_width(560.0);
                utility_ui::scroll_body(ui, "update-apply-details", 1, |ui| {
                    self.apply_details(ui, cancelling);
                });
                utility_ui::footer(ui);
                self.apply_actions(ui, cancelling);
            });
            return;
        }
        egui::TopBottomPanel::bottom("update-apply-actions")
            .frame(
                egui::Frame::new()
                    .fill(theme::color(ctx, crate::SURFACE))
                    .inner_margin(egui::Margin::symmetric(16, 8)),
            )
            .show(ctx, |ui| self.apply_actions(ui, cancelling));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::color(ctx, CREAM))
                    .inner_margin(egui::Margin::symmetric(20, 12)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.apply_details(ui, cancelling));
            });
    }

    fn apply_actions(&mut self, ui: &mut egui::Ui, cancelling: bool) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if self.error.is_some() || self.finished {
                if self.target.is_some() {
                    if secondary(ui, "Open Render Bridge", true).clicked() {
                        self.reopen(ui.ctx());
                    }
                } else if secondary(ui, "Close", true).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else if secondary(ui, "Cancel", !cancelling).clicked() {
                self.cancel.store(true, Ordering::Relaxed);
            }
        });
    }

    fn apply_details(&self, ui: &mut egui::Ui, cancelling: bool) {
        if ui.ctx().content_rect().height() < 300.0 && ui.available_width() < 380.0 {
            theme::heading(ui, "Updating Render Bridge", 22.0);
        } else {
            utility_ui::heading(ui, UtilityIcon::Download, "Updating Render Bridge", None);
        }
        if let Some(error) = &self.error {
            status(ui, "Update could not finish", error, CAUTION);
        }
        for warning in &self.warnings {
            status(ui, "Check after the update", warning, CAUTION);
        }
        if self.error.is_none() && !self.finished {
            crate::card(ui, |ui| {
                let message = if cancelling {
                    "Cancelling the update…"
                } else {
                    &self.progress
                };
                activity(ui, message);
            });
        }
    }
}

#[cfg(test)]
pub(crate) fn review_apply(ctx: &egui::Context) {
    ApplyWindow {
        worker: None,
        target: None,
        progress: "Preparing the Render Bridge runtime…".into(),
        error: None,
        warnings: Vec::new(),
        finished: false,
        reopened: false,
        cancel: Arc::new(AtomicBool::new(false)),
    }
    .contents(ctx);
}

pub fn apply(request: Result<UpdateRequest, String>) -> eframe::Result {
    eframe::run_native(
        "Render Bridge Update",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_icon(crate::icons::window_icon())
                .with_inner_size(egui::vec2(500.0, 270.0))
                .with_min_inner_size(APPLY_MIN_SIZE),
            ..Default::default()
        },
        Box::new(move |creation| Ok(Box::new(ApplyWindow::new(&creation.egui_ctx, request)))),
    )
}

pub(crate) const APPLY_MIN_SIZE: egui::Vec2 = egui::Vec2::new(340.0, 260.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_download_keeps_controls_blocked_until_worker_finishes() {
        let (send, receive) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut dialog = UpdateDialog {
            open: true,
            cancel_download: Some(Arc::clone(&cancelled)),
            worker: Some(receive),
            ..Default::default()
        };

        dialog.dismiss();
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(!dialog.poll(None, None));
        assert!(dialog.open && dialog.blocks_controls());

        send.send(UpdateEvent::Downloaded(Err("late result".into())))
            .ok()
            .unwrap();
        assert!(!dialog.poll(None, None));
        assert!(!dialog.open && !dialog.blocks_controls());
        assert!(dialog.result.is_none());
    }
}
