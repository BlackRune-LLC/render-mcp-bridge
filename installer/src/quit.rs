use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, WM_CLOSE, WM_ENDSESSION, WM_PAINT, WM_QUERYENDSESSION,
};

use crate::{Installer, connection, jobs, server_lifecycle, setup};

const MAX_WAIT: Duration = Duration::from_secs(3600);
const INTERVAL: Duration = Duration::from_secs(2);
static END_SESSION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn ending_session() -> bool {
    END_SESSION.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn watch_session(window: isize) -> bool {
    unsafe { SetWindowSubclass(HWND(window as *mut _), Some(session_message), 1, 0).as_bool() }
}

unsafe extern "system" fn session_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if message == WM_QUERYENDSESSION {
        return LRESULT(1);
    }
    if message == WM_ENDSESSION && wparam.0 != 0 {
        END_SESSION.store(true, std::sync::atomic::Ordering::Release);
        unsafe {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Queue {
    Idle,
    Busy { running: usize, queued: usize },
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
struct Prompt {
    title: &'static str,
    buttons: &'static [&'static str],
    destructive: Option<usize>,
}

impl Queue {
    fn prompt(self) -> Option<Prompt> {
        let (buttons, destructive): (&[_], _) = match self {
            Self::Idle => return None,
            Self::Busy { .. } => (
                &[
                    "Keep running",
                    "Finish jobs, then quit",
                    "Stop jobs and quit",
                ],
                2,
            ),
            Self::Unknown => (&["Keep running", "Check again", "Quit anyway"], 2),
        };
        Some(Prompt {
            title: "Quit Render Bridge?",
            buttons,
            destructive: Some(destructive),
        })
    }
}

fn download_prompt() -> Prompt {
    Prompt {
        title: "Quit and pause the download?",
        buttons: &["Keep downloading", "Pause and quit"],
        destructive: None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Finish {
    Quit,
    AskAgain,
    Wait(Option<usize>),
}

fn finishing(deadline: Instant, now: Instant, queue: Option<Queue>) -> Finish {
    if queue == Some(Queue::Idle) {
        return Finish::Quit;
    }
    if now >= deadline {
        return Finish::AskAgain;
    }
    Finish::Wait(queue.and_then(|queue| match queue {
        Queue::Busy { running, queued } => Some(running.saturating_add(queued)),
        _ => None,
    }))
}

type Outside = BTreeSet<(&'static str, u16)>;

fn outside_notice(outside: &Outside) -> Option<String> {
    let servers: Vec<_> = outside
        .iter()
        .map(|(name, port)| format!("{name} server on port {port}"))
        .collect();
    match servers.as_slice() {
        [] => None,
        [server] => Some(format!(
            "Render Bridge closed. Your {server} is still running."
        )),
        _ => Some(format!(
            "Render Bridge closed. These servers are still running: {}.",
            servers.join(", ")
        )),
    }
}

#[derive(Default)]
struct Targets {
    engines: BTreeMap<String, bool>,
    bridges: BTreeMap<String, bool>,
}

fn add_target(targets: &mut BTreeMap<String, bool>, endpoint: &str, owned: bool) {
    if let Ok(origin) = setup::validate_comfy_url(endpoint.trim_end_matches("/mcp")) {
        *targets.entry(origin).or_default() |= owned;
    }
}

impl Targets {
    fn capture(app: &mut Installer) -> Self {
        let mut targets = Self::default();
        if let Some(bridge) = app
            .running
            .as_mut()
            .filter(|bridge| bridge.process.owns_shutdown())
        {
            let running = bridge.is_running();
            add_target(&mut targets.bridges, &bridge.mcp_url, running);
            add_target(&mut targets.engines, bridge.backend_url(), false);
        }
        if let Some(server) = &mut app.attached_process {
            add_target(
                &mut targets.bridges,
                &server.mcp_url,
                server.process.is_running(),
            );
            add_target(&mut targets.engines, &server.backend, false);
        }
        if let Some(server) = &mut app.comfy_process {
            add_target(
                &mut targets.engines,
                &server.backend,
                server.process.is_running(),
            );
            add_target(&mut targets.bridges, &server.mcp_url, false);
        }
        if let Some(installed) = &app.installed {
            add_target(&mut targets.bridges, &installed.mcp_url, false);
            if let Some(backend) = setup::installed_comfy_url(installed) {
                add_target(&mut targets.engines, &backend, false);
            }
        }
        if let Some(controls) = &app.controls {
            if let Some(backend) = &controls.backend_url {
                add_target(&mut targets.engines, backend, false);
            }
        } else {
            add_target(&mut targets.engines, &app.settings.comfy_url, false);
        }
        targets
    }

    fn check(self, inspect_queue: bool) -> Sample {
        let mut outside = Outside::new();
        let (mut running, mut queued) = (0_usize, 0_usize);
        let mut unknown = false;
        for (name, targets) in [("Render Bridge", self.bridges), ("ComfyUI", self.engines)] {
            for (origin, owned) in targets {
                let url = url::Url::parse(&origin).expect("validated loopback URL");
                if !owned && !server_lifecycle::port_answers(&url) {
                    continue;
                }
                if !owned && let Some(port) = url.port_or_known_default() {
                    outside.insert((name, port));
                }
                if !inspect_queue {
                    continue;
                }
                if name == "ComfyUI" {
                    match jobs::check(&origin) {
                        Ok(status) => {
                            running = running.saturating_add(status.running);
                            queued = queued.saturating_add(status.queued);
                        }
                        Err(_) => unknown = true,
                    }
                } else if owned && connection::jobs_active(&format!("{origin}/mcp")) != Ok(false) {
                    unknown = true;
                }
            }
        }
        let queue = if running != 0 || queued != 0 {
            Queue::Busy { running, queued }
        } else if unknown {
            Queue::Unknown
        } else {
            Queue::Idle
        };
        Sample { queue, outside }
    }
}

struct Sample {
    queue: Queue,
    outside: Outside,
}

#[derive(Default)]
enum State {
    #[default]
    Running,
    Checking(Receiver<Sample>),
    Stopping(Receiver<Sample>),
    Prompt(Sample),
    Download {
        stop_now: bool,
    },
    Pausing {
        stop_now: bool,
    },
    Finishing {
        deadline: Instant,
        sample: Receiver<Sample>,
    },
    Closing,
}

#[derive(Default)]
pub(crate) struct Quit {
    state: State,
    pub(crate) window: Option<isize>,
    focused: bool,
    timed_out: bool,
}

impl Quit {
    pub(crate) fn closing(&self) -> bool {
        matches!(self.state, State::Closing)
    }

    fn check(
        app: &mut Installer,
        ctx: &egui::Context,
        delay: Duration,
        inspect_queue: bool,
    ) -> Receiver<Sample> {
        let targets = Targets::capture(app);
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        let window = app.quit.window;
        let _ = std::thread::Builder::new()
            .name("check-queue-for-quit".into())
            .spawn(move || {
                std::thread::sleep(delay);
                let _ = send.send(targets.check(inspect_queue));
                if let Some(window) = window {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(window as *mut _)),
                            WM_PAINT,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
                ctx.request_repaint();
            });
        recv
    }

    pub(crate) fn request(app: &mut Installer, ctx: &egui::Context) {
        if !matches!(app.quit.state, State::Running) {
            return;
        }
        if app.update.blocks_controls() || app.uninstall.is_running() {
            return;
        }
        app.quit.timed_out = false;
        if app.model_manager.downloading() {
            Self::download(app, ctx, false);
        } else {
            app.quit.state = State::Checking(Self::check(app, ctx, Duration::ZERO, true));
            ctx.request_repaint_after(INTERVAL);
        }
    }

    fn reveal(app: &mut Installer, ctx: &egui::Context) {
        app.quit.focused = false;
        if let Some(tray) = &mut app.tray_panel {
            tray.hidden = false;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn download(app: &mut Installer, ctx: &egui::Context, stop_now: bool) {
        app.quit.state = State::Download { stop_now };
        Self::reveal(app, ctx);
    }

    fn close(app: &mut Installer, ctx: &egui::Context, outside: &Outside) {
        app.quit.state = State::Closing;
        app.stop_owned_servers();
        if let Some(message) = outside_notice(outside) {
            crate::quit_notice::show(&message);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn present(app: &mut Installer, ctx: &egui::Context, sample: Sample) {
        if app.model_manager.downloading() {
            Self::download(app, ctx, false);
        } else if sample.queue == Queue::Idle {
            Self::close(app, ctx, &sample.outside);
        } else {
            app.quit.state = State::Prompt(sample);
            Self::reveal(app, ctx);
        }
    }

    fn receive(sample: &Receiver<Sample>) -> Option<Sample> {
        match sample.try_recv() {
            Ok(sample) => Some(sample),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Sample {
                queue: Queue::Unknown,
                outside: Outside::new(),
            }),
        }
    }

    pub(crate) fn tick(app: &mut Installer, ctx: &egui::Context) {
        // Startup and maintenance workers may be transferring ownership to
        // the UI. Let receive_updates collect their result before deciding.
        if app.worker.is_some() || app.update.blocks_controls() || app.uninstall.is_running() {
            ctx.request_repaint_after(INTERVAL);
            return;
        }
        match &app.quit.state {
            State::Checking(sample) => {
                if let Some(sample) = Self::receive(sample) {
                    Self::present(app, ctx, sample);
                } else {
                    ctx.request_repaint_after(INTERVAL);
                }
            }
            State::Stopping(sample) => {
                if let Some(sample) = Self::receive(sample) {
                    if app.model_manager.downloading() {
                        Self::download(app, ctx, true);
                    } else {
                        Self::close(app, ctx, &sample.outside);
                    }
                } else {
                    ctx.request_repaint_after(INTERVAL);
                }
            }
            State::Pausing { stop_now } if !app.model_manager.downloading() => {
                let stop_now = *stop_now;
                app.quit.state = State::Running;
                if stop_now {
                    Self::stop_now(app, ctx);
                } else {
                    Self::request(app, ctx);
                }
            }
            State::Finishing { deadline, sample } => {
                let deadline = *deadline;
                let sample = Self::receive(sample);
                match finishing(
                    deadline,
                    Instant::now(),
                    sample.as_ref().map(|sample| sample.queue),
                ) {
                    Finish::Quit => Self::present(app, ctx, sample.unwrap()),
                    Finish::AskAgain => {
                        Self::cancel(app);
                        app.quit.timed_out = true;
                        Self::present(
                            app,
                            ctx,
                            sample.unwrap_or(Sample {
                                queue: Queue::Unknown,
                                outside: Outside::new(),
                            }),
                        );
                    }
                    Finish::Wait(count) if sample.is_some() => {
                        if let Some(tray) = &app.tray_panel {
                            tray.icon.finishing(Some(count));
                        }
                        app.quit.state = State::Finishing {
                            deadline,
                            sample: Self::check(app, ctx, INTERVAL, true),
                        };
                    }
                    Finish::Wait(_) => {}
                }
                ctx.request_repaint_after(INTERVAL);
            }
            _ => {}
        }
    }

    pub(crate) fn cancel(app: &mut Installer) {
        if let Some(tray) = &app.tray_panel {
            tray.icon.finishing(None);
        }
        app.quit.state = State::Running;
    }

    pub(crate) fn stop_now(app: &mut Installer, ctx: &egui::Context) {
        if app.model_manager.downloading() {
            Self::cancel(app);
            Self::download(app, ctx, true);
        } else {
            // Refresh notices before closing, including servers that appeared while waiting.
            Self::cancel(app);
            app.quit.state = State::Stopping(Self::check(app, ctx, Duration::ZERO, false));
            ctx.request_repaint_after(INTERVAL);
        }
    }

    pub(crate) fn show(app: &mut Installer, ctx: &egui::Context) -> bool {
        let (prompt, details) = match &app.quit.state {
            State::Prompt(sample) => {
                let Some(prompt) = sample.queue.prompt() else {
                    return false;
                };
                let mut details = match sample.queue {
                    Queue::Busy { running, queued } => vec![
                        format!("{running} job(s) rendering and {queued} queued."),
                        "Finish first keeps the tray icon until the queue is done, then stops everything. You can cancel it from the tray.".into(),
                    ],
                    _ => vec!["The engine did not answer, so a job may still be rendering.".into()],
                };
                if !sample.outside.is_empty() {
                    details.push("Servers started outside Render Bridge keep running.".into());
                }
                (prompt, details)
            }
            State::Download { .. } => {
                ctx.request_repaint_after(Duration::from_millis(250));
                let (name, done, total) = app.model_manager.quit_progress();
                let progress = if total == 0 {
                    "Checking download size…".into()
                } else {
                    format!("{:.2} of {:.2} GB", done as f64 / 1e9, total as f64 / 1e9)
                };
                (
                    download_prompt(),
                    vec![
                        name,
                        progress,
                        "The part already downloaded is kept. It resumes only when you ask.".into(),
                    ],
                )
            }
            State::Pausing { .. } => {
                crate::panel_modal(ctx, "quit-pausing").show(ctx, |ui| {
                    ui.heading("Pausing the download…");
                    ui.spinner();
                });
                ctx.request_repaint_after(INTERVAL);
                return true;
            }
            State::Finishing { .. } if app.tray_panel.is_none() => {
                let dialog = crate::panel_modal(ctx, "quit-finishing").show(ctx, |ui| {
                    ui.heading("Quitting after the queue is empty");
                    ui.horizontal(|ui| {
                        (
                            ui.button("Don't quit").clicked(),
                            ui.button("Stop jobs and quit now").clicked(),
                        )
                    })
                    .inner
                });
                if dialog.should_close() || dialog.inner.0 {
                    Self::cancel(app);
                } else if dialog.inner.1 {
                    Self::stop_now(app, ctx);
                }
                return true;
            }
            _ => return false,
        };
        let first = !std::mem::replace(&mut app.quit.focused, true);
        let modal = crate::panel_modal(ctx, "quit-render-bridge").show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 40.0).clamp(250.0, 460.0));
            ui.heading(prompt.title);
            if app.quit.timed_out {
                ui.label("The one-hour wait ended. Render Bridge is still running.");
            }
            for line in details {
                ui.label(line);
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let mut answer = None;
                for (index, label) in prompt.buttons.iter().enumerate() {
                    let mut button = egui::Button::new(*label);
                    if prompt.destructive == Some(index) {
                        button = egui::Button::new(
                            egui::RichText::new(*label)
                                .color(crate::theme::color(ctx, crate::ERROR)),
                        );
                    }
                    let response = ui.add_enabled(index == 0 || !first, button);
                    if first && index == 0 {
                        response.request_focus();
                    }
                    if response.clicked() {
                        answer = Some(index);
                    }
                }
                answer
            })
            .inner
        });
        let answer = if modal.should_close() {
            Some(0)
        } else {
            modal.inner
        };
        if let Some(answer) = answer {
            let state = std::mem::take(&mut app.quit.state);
            match (answer, state) {
                (0, _) => {
                    app.open_monitor_after_finish = false;
                    Self::cancel(app);
                }
                (1, State::Download { stop_now }) => {
                    app.model_manager.cancel();
                    app.quit.state = State::Pausing { stop_now };
                }
                (
                    1,
                    State::Prompt(Sample {
                        queue: Queue::Busy { running, queued },
                        ..
                    }),
                ) => {
                    if let Some(tray) = &app.tray_panel {
                        tray.icon
                            .finishing(Some(Some(running.saturating_add(queued))));
                    }
                    let deadline = Instant::now() + MAX_WAIT;
                    app.quit.state = State::Finishing {
                        deadline,
                        sample: Self::check(app, ctx, Duration::ZERO, true),
                    };
                }
                (1, State::Prompt(_)) => Self::request(app, ctx),
                (2, State::Prompt(_)) => Self::stop_now(app, ctx),
                _ => {}
            }
            ctx.request_repaint();
        }
        true
    }
}

#[cfg(test)]
#[path = "quit_tests.rs"]
mod tests;
