use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use eframe::egui;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, WM_CLOSE, WM_ENDSESSION, WM_NCDESTROY, WM_PAINT, WM_QUERYENDSESSION,
};

use crate::{Installer, connection, jobs, setup};

#[path = "quit_listeners.rs"]
mod listeners;

const MAX_WAIT: Duration = Duration::from_secs(3600);
const INTERVAL: Duration = Duration::from_secs(2);
const NOTICE_DURATION: Duration = Duration::from_secs(3);
fn watch_session(window: isize, ending_session: Arc<AtomicBool>) -> bool {
    let data = Arc::into_raw(ending_session);
    let watching = unsafe {
        SetWindowSubclass(
            HWND(window as *mut _),
            Some(session_message),
            1,
            data as usize,
        )
        .as_bool()
    };
    if !watching {
        drop(unsafe { Arc::from_raw(data) });
    }
    watching
}

unsafe extern "system" fn session_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    if message == WM_QUERYENDSESSION {
        return LRESULT(1);
    }
    if message == WM_ENDSESSION && wparam.0 != 0 {
        unsafe { &*(data as *const AtomicBool) }.store(true, Ordering::Release);
        unsafe {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return LRESULT(0);
    }
    if message == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(window, Some(session_message), id);
            drop(Arc::from_raw(data as *const AtomicBool));
        }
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

#[derive(Clone, Default, PartialEq, Eq)]
struct Targets {
    engines: BTreeMap<String, bool>,
    bridges: BTreeMap<String, bool>,
    known_engines: BTreeSet<String>,
    known_bridges: BTreeSet<String>,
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
                if controls
                    .queue
                    .as_ref()
                    .is_some_and(|queue| queue.was_reachable())
                {
                    targets.known_engines.insert(backend.clone());
                }
            }
            if controls.bridge_online
                && let Some(installed) = &app.installed
            {
                if let Ok(origin) =
                    setup::validate_comfy_url(installed.mcp_url.trim_end_matches("/mcp"))
                {
                    targets.known_bridges.insert(origin);
                }
            }
        } else {
            add_target(&mut targets.engines, &app.settings.comfy_url, false);
            if app
                .instances
                .iter()
                .any(|instance| instance.url == app.settings.comfy_url)
                && let Ok(origin) = setup::validate_comfy_url(&app.settings.comfy_url)
            {
                targets.known_engines.insert(origin);
            }
        }
        targets
            .known_engines
            .extend(app.quit.known_engines.iter().cloned());
        targets
            .known_bridges
            .extend(app.quit.known_bridges.iter().cloned());
        if let Some(stopped) = &app.comfy_idle_stopped {
            targets.known_engines.remove(stopped);
        }
        targets
    }

    fn check(&self, inspect_queue: bool) -> Sample {
        let mut outside = Outside::new();
        let (mut running, mut queued) = (0_usize, 0_usize);
        let mut unknown = false;
        let mut reached_engines = BTreeSet::new();
        let mut reached_bridges = BTreeSet::new();
        for (name, targets, known, reached) in [
            (
                "Render Bridge",
                &self.bridges,
                &self.known_bridges,
                &mut reached_bridges,
            ),
            (
                "ComfyUI",
                &self.engines,
                &self.known_engines,
                &mut reached_engines,
            ),
        ] {
            for (origin, &owned) in targets {
                let url = url::Url::parse(origin).expect("validated loopback URL");
                if !owned {
                    match listeners::state(&url) {
                        listeners::Listener::Open => {
                            reached.insert(origin.clone());
                        }
                        listeners::Listener::Absent => {
                            unknown |= known.contains(origin);
                            continue;
                        }
                        listeners::Listener::Unverified => {
                            unknown = true;
                            continue;
                        }
                    }
                }
                if !owned && let Some(port) = url.port_or_known_default() {
                    outside.insert((name, port));
                }
                if !inspect_queue {
                    continue;
                }
                if name == "ComfyUI" {
                    match jobs::check(origin) {
                        Ok(status) => {
                            running = running.saturating_add(status.running);
                            queued = queued.saturating_add(status.queued);
                        }
                        Err(_) => unknown = true,
                    }
                } else if connection::jobs_active(&format!("{origin}/mcp")) != Ok(false) {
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
        Sample {
            queue,
            outside,
            reached_engines,
            reached_bridges,
        }
    }
}

struct Sample {
    queue: Queue,
    outside: Outside,
    reached_engines: BTreeSet<String>,
    reached_bridges: BTreeSet<String>,
}

impl Sample {
    fn new(queue: Queue) -> Self {
        Self {
            queue,
            outside: Outside::new(),
            reached_engines: BTreeSet::new(),
            reached_bridges: BTreeSet::new(),
        }
    }
}

struct Check {
    targets: Targets,
    sample: Receiver<Sample>,
}

#[derive(Default)]
enum State {
    #[default]
    Running,
    Checking {
        force: bool,
        check: Option<Check>,
    },
    Prompt(Sample),
    Download {
        stop_now: bool,
    },
    Pausing {
        stop_now: bool,
    },
    Finishing {
        deadline: Instant,
        check: Option<Check>,
    },
    LeavingNotice {
        message: String,
        until: Instant,
    },
    Closing,
}

#[derive(Default)]
pub(crate) struct Quit {
    state: State,
    pub(crate) window: Option<isize>,
    ending_session: Arc<AtomicBool>,
    focused: bool,
    timed_out: bool,
    known_engines: BTreeSet<String>,
    known_bridges: BTreeSet<String>,
}

impl Quit {
    #[cfg(all(test, windows))]
    pub(crate) fn review_fixture(screen: &str) -> Self {
        let state = match screen {
            "quit-unknown" => State::Prompt(Sample::new(Queue::Unknown)),
            "quit-download" => State::Download { stop_now: false },
            "quit-pausing" => State::Pausing { stop_now: false },
            "quit-finishing" => State::Finishing {
                deadline: Instant::now() + MAX_WAIT,
                check: None,
            },
            "quit-notice" => State::LeavingNotice {
                message: "Servers started outside Render Bridge keep running.".into(),
                until: Instant::now() + NOTICE_DURATION,
            },
            "quit" => State::Prompt(Sample::new(Queue::Busy {
                running: 1,
                queued: 2,
            })),
            _ => unreachable!("Unknown quit review state"),
        };
        Self {
            state,
            ..Self::default()
        }
    }
    pub(crate) fn watch_window(&mut self, window: isize) -> bool {
        self.window = Some(window);
        watch_session(window, self.ending_session.clone())
    }

    pub(crate) fn ending_session(&self) -> bool {
        self.ending_session.load(Ordering::Acquire)
    }

    pub(crate) fn closing(&self) -> bool {
        matches!(self.state, State::Closing)
    }

    pub(crate) fn leaving_notice(&self) -> bool {
        matches!(self.state, State::LeavingNotice { .. })
    }

    fn check(
        app: &mut Installer,
        ctx: &egui::Context,
        delay: Duration,
        inspect_queue: bool,
    ) -> Check {
        let targets = Targets::capture(app);
        let worker_targets = targets.clone();
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        let window = app.quit.window;
        let _ = std::thread::Builder::new()
            .name("check-queue-for-quit".into())
            .spawn(move || {
                std::thread::sleep(delay);
                let _ = send.send(worker_targets.check(inspect_queue));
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
        Check {
            targets,
            sample: recv,
        }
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
            app.quit.state = State::Checking {
                force: false,
                check: None,
            };
            ctx.request_repaint();
        }
    }

    pub(crate) fn uninstall(app: &mut Installer, ctx: &egui::Context) {
        let confirmed = app
            .controls
            .as_ref()
            .and_then(|controls| controls.data_dir.as_deref())
            .is_some_and(crate::uninstall::in_progress);
        if !confirmed {
            return;
        }
        if app.model_manager.downloading() {
            app.model_manager.cancel();
        }
        if app.worker.is_some() || app.update.blocks_controls() || app.model_manager.downloading() {
            if let Some(tray) = &mut app.tray_panel {
                tray.server_action = Some(crate::ServerAction::Uninstall);
            }
            ctx.request_repaint_after(INTERVAL);
            return;
        }
        if app.stop_owned_servers() {
            Self::exit_window(app, ctx);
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
        app.stop_owned_servers();
        if let Some(message) = outside_notice(outside)
            && !crate::quit_notice::show(&message)
        {
            crate::diagnostics::server_lifecycle("quit_toast_unavailable");
            app.quit.state = State::LeavingNotice {
                message,
                until: Instant::now() + NOTICE_DURATION,
            };
            Self::reveal(app, ctx);
            ctx.request_repaint_after(NOTICE_DURATION);
            return;
        }
        Self::exit_window(app, ctx);
    }

    fn exit_window(app: &mut Installer, ctx: &egui::Context) {
        app.quit.state = State::Closing;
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

    fn receive(check: &Check) -> Option<Sample> {
        match check.sample.try_recv() {
            Ok(sample) => Some(sample),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Sample::new(Queue::Unknown)),
        }
    }

    fn current(app: &mut Installer, targets: Targets, sample: Sample) -> Option<Sample> {
        if Targets::capture(app) != targets {
            return None;
        }
        app.quit
            .known_engines
            .extend(sample.reached_engines.iter().cloned());
        app.quit
            .known_bridges
            .extend(sample.reached_bridges.iter().cloned());
        Some(sample)
    }

    pub(crate) fn tick(app: &mut Installer, ctx: &egui::Context) {
        if let State::LeavingNotice { until, .. } = app.quit.state {
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() || ctx.input(|input| input.viewport().close_requested()) {
                Self::exit_window(app, ctx);
            } else {
                ctx.request_repaint_after(remaining);
            }
            return;
        }
        // Startup and maintenance workers may be transferring ownership to
        // the UI. Let receive_updates collect their result before deciding.
        if app.worker.is_some() || app.update.blocks_controls() || app.uninstall.is_running() {
            if matches!(app.quit.state, State::Finishing { deadline, .. } if Instant::now() >= deadline)
            {
                Self::cancel(app);
                app.quit.timed_out = true;
                Self::present(app, ctx, Sample::new(Queue::Unknown));
                return;
            }
            match &mut app.quit.state {
                State::Checking { check, .. } | State::Finishing { check, .. } => {
                    *check = None;
                    ctx.request_repaint_after(INTERVAL);
                }
                _ => {}
            }
            return;
        }
        let state = std::mem::take(&mut app.quit.state);
        app.quit.state = match state {
            State::Checking { force, mut check } => {
                if let Some(pending) = check.as_ref()
                    && let Some(sample) = Self::receive(pending)
                {
                    let targets = check.take().unwrap().targets;
                    if let Some(sample) = Self::current(app, targets, sample) {
                        if force && app.model_manager.downloading() {
                            Self::download(app, ctx, true);
                        } else if force {
                            Self::close(app, ctx, &sample.outside);
                        } else {
                            Self::present(app, ctx, sample);
                        }
                        return;
                    }
                }
                if check.is_none() {
                    check = Some(Self::check(app, ctx, Duration::ZERO, !force));
                }
                ctx.request_repaint_after(INTERVAL);
                State::Checking { force, check }
            }
            State::Pausing { stop_now } if !app.model_manager.downloading() => {
                if stop_now {
                    Self::stop_now(app, ctx);
                } else {
                    Self::request(app, ctx);
                }
                return;
            }
            State::Finishing {
                deadline,
                mut check,
            } => {
                let sample = if let Some(pending) = check.as_ref()
                    && let Some(sample) = Self::receive(pending)
                {
                    Self::current(app, check.take().unwrap().targets, sample)
                } else {
                    None
                };
                match finishing(
                    deadline,
                    Instant::now(),
                    sample.as_ref().map(|sample| sample.queue),
                ) {
                    Finish::Quit => {
                        Self::cancel(app);
                        Self::present(app, ctx, sample.unwrap());
                        return;
                    }
                    Finish::AskAgain => {
                        Self::cancel(app);
                        app.quit.timed_out = true;
                        Self::present(
                            app,
                            ctx,
                            sample.unwrap_or_else(|| Sample::new(Queue::Unknown)),
                        );
                        return;
                    }
                    Finish::Wait(count) if sample.is_some() => {
                        if let Some(tray) = &app.tray_panel {
                            tray.icon.finishing(Some(count));
                        }
                    }
                    Finish::Wait(_) => {}
                }
                if check.is_none() {
                    check = Some(Self::check(app, ctx, INTERVAL, true));
                }
                ctx.request_repaint_after(INTERVAL);
                State::Finishing { deadline, check }
            }
            state => state,
        };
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
            app.quit.state = State::Checking {
                force: true,
                check: None,
            };
            ctx.request_repaint();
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
                        if app.tray_panel.is_some() {
                            "Finish first keeps the tray icon until the queue is done, then stops everything. You can cancel it from the tray.".into()
                        } else {
                            "Finish first keeps this window open until the queue is done, then stops everything. You can cancel the wait here.".into()
                        },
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
            State::LeavingNotice { message, .. } => {
                crate::panel_modal(ctx, "quit-outside-notice").show(ctx, |ui| {
                    ui.set_max_width(440.0);
                    ui.label(message);
                });
                return true;
            }
            State::Finishing { .. } if app.tray_panel.is_none() => {
                let dialog = crate::panel_modal(ctx, "quit-finishing").show(ctx, |ui| {
                    ui.heading("Quitting after the queue is empty");
                    ui.horizontal_wrapped(|ui| {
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
            crate::utility_ui::scroll_body(ui, "quit-dialog-body", 2, |ui| {
                ui.heading(prompt.title);
                if app.quit.timed_out {
                    ui.label("The one-hour wait ended. Render Bridge is still running.");
                }
                for line in details {
                    crate::caption(ui, &line);
                }
            });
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
                    app.model_manager.pause_for_quit();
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
                        check: None,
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
