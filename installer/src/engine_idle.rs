use crate::{connection, jobs, server_lifecycle, setup};
use eframe::egui;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct IdleWindow {
    // A change in the latest completed prompt also catches short jobs submitted
    // directly to ComfyUI between queue checks. An empty string is empty history.
    history: Option<String>,
    since: Option<Instant>,
    checked: Option<Instant>,
}

impl IdleWindow {
    fn observe(&mut self, now: Instant, history: Option<String>) {
        if history.is_none()
            || history != self.history
            || self
                .checked
                .is_some_and(|checked| now.duration_since(checked) >= INTERVAL * 2)
        {
            self.since = history.as_ref().map(|_| now);
        }
        self.history = history;
        self.checked = Some(now);
    }

    fn elapsed(&self, now: Instant, last_demand: Instant, timeout: Duration) -> bool {
        self.checked
            .is_some_and(|checked| now.duration_since(checked) < INTERVAL * 2)
            && self
                .since
                .is_some_and(|since| now.duration_since(since.max(last_demand)) >= timeout)
    }

    fn should_repaint(&self, now: Instant, timeout: Duration) -> bool {
        self.since
            .is_some_and(|since| now.duration_since(since) >= timeout)
    }
}

pub(crate) struct Watch {
    window: Arc<Mutex<IdleWindow>>,
    _keep_running: mpsc::Sender<()>,
    timeout: Duration,
    last_demand: Instant,
}

impl Watch {
    pub(crate) fn start(
        backend: String,
        mcp_url: String,
        timeout: Duration,
        ctx: egui::Context,
    ) -> std::io::Result<Self> {
        let (keep_running, stop) = mpsc::channel();
        let window = Arc::new(Mutex::new(IdleWindow::default()));
        let samples = window.clone();
        std::thread::Builder::new()
            .name("check-engine-idle".into())
            .spawn(move || {
                let agent = setup::loopback_agent(INTERVAL);
                loop {
                    let history = idle_history(&agent, &backend, &mcp_url, true);
                    let now = Instant::now();
                    let mut result = samples.lock().unwrap();
                    result.observe(now, history);
                    if result.should_repaint(now, timeout) {
                        ctx.request_repaint();
                    }
                    drop(result);
                    if stop
                        .recv_timeout(INTERVAL)
                        .is_err_and(|error| error == mpsc::RecvTimeoutError::Disconnected)
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            window,
            _keep_running: keep_running,
            timeout,
            last_demand: Instant::now(),
        })
    }

    pub(crate) fn note_demand(&mut self) {
        self.last_demand = Instant::now();
    }

    pub(crate) fn history_if_due(&self) -> Option<String> {
        let window = self.window.lock().unwrap();
        if window.elapsed(Instant::now(), self.last_demand, self.timeout) {
            return window.history.clone();
        }
        None
    }
}

pub(crate) fn confirm_idle(
    backend: &str,
    mcp_url: &str,
    history: &str,
    bridge_can_wake: bool,
) -> Result<bool, String> {
    let agent = setup::loopback_agent(INTERVAL);
    Ok(idle_history(&agent, backend, mcp_url, bridge_can_wake).as_deref() == Some(history))
}

fn idle_history(
    agent: &ureq::Agent,
    backend: &str,
    mcp_url: &str,
    bridge_can_wake: bool,
) -> Option<String> {
    let origin = mcp_url.strip_suffix("/mcp")?;
    let origin = url::Url::parse(&setup::validate_comfy_url(origin).ok()?).ok()?;
    // A separately launched Bridge can report work but cannot wake our engine.
    if server_lifecycle::port_answers(&origin)
        && (!bridge_can_wake || connection::jobs_active(mcp_url) != Ok(false))
    {
        return None;
    }
    let history = setup::fetch_json(agent, backend, "/history?max_items=1")?;
    let latest = history
        .as_object()?
        .keys()
        .next()
        .cloned()
        .unwrap_or_default();
    jobs::check(backend).ok()?.is_idle().then_some(latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_continuously_verified_idle_time() {
        let start = Instant::now();
        let timeout = Duration::from_secs(600);
        let mut window = IdleWindow::default();
        window.observe(start, Some(String::new()));
        let due = start + timeout;
        for seconds in (2..=600).step_by(2) {
            window.observe(start + Duration::from_secs(seconds), Some(String::new()));
        }
        assert!(window.elapsed(due, start, timeout));
        assert!(!window.elapsed(due, due, timeout));
        assert!(!window.elapsed(due + INTERVAL * 2, start, timeout));

        for history in [None, Some("completed-between-checks".into())] {
            window.observe(due, history);
            assert!(!window.elapsed(due, start, timeout));
        }
    }
}
