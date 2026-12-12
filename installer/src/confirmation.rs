use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::Value;

use crate::{Installer, host_control::Reply};

const EXPIRY: Duration = Duration::from_secs(5 * 60);
const CAPACITY: usize = 6; // One visible request and five waiting.

type Run = Box<dyn FnOnce(&mut Installer, &egui::Context) -> Result<Value, String> + Send>;

pub(crate) struct Prompt {
    pub title: &'static str,
    pub button: &'static str,
    pub facts: Vec<(String, String)>,
    pub warning: Option<&'static str>,
    pub run: Run,
}

struct Pending {
    id: u64,
    reply: Reply,
    expiry: Instant,
    preparation: Receiver<Result<Prompt, String>>,
    prompt: Option<Prompt>,
    #[cfg(windows)]
    notified: bool,
    cancelled: Arc<AtomicBool>,
    requested_focus: bool,
}

fn prompt_details(ui: &mut egui::Ui, prompt: &Prompt, who: &str) {
    ui.heading(prompt.title);
    crate::caption(ui, &format!("Asked by {who}, through the agent connection"));
    egui::Frame::group(ui.style())
        .fill(crate::theme::color(ui.ctx(), crate::SURFACE))
        .show(ui, |ui| {
            for (label, value) in &prompt.facts {
                ui.label(egui::RichText::new(label).strong());
                ui.label(value);
                ui.add_space(5.0);
            }
        });
    if let Some(warning) = prompt.warning {
        ui.colored_label(crate::theme::color(ui.ctx(), crate::CAUTION), warning);
    }
}

fn prompt_actions(
    ui: &mut egui::Ui,
    prompt: &Prompt,
    first_frame: bool,
    countdown: u64,
) -> (bool, bool) {
    let answer = ui
        .horizontal_wrapped(|ui| {
            let deny = crate::secondary(ui, "Don't allow", true);
            if first_frame {
                deny.request_focus();
            }
            (
                deny.clicked(),
                crate::secondary(ui, prompt.button, !first_frame).clicked(),
            )
        })
        .inner;
    ui.label(
        egui::RichText::new(format!(
            "Nothing happens until you answer. No answer means no. {}:{:02}",
            countdown / 60,
            countdown % 60
        ))
        .small()
        .weak(),
    );
    answer
}

fn prompt_window(
    ctx: &egui::Context,
    prompt: &Prompt,
    who: &str,
    first_frame: bool,
    countdown: u64,
) -> (bool, bool) {
    if crate::utility_ui::room_for_centered_dialog(ctx) {
        egui::CentralPanel::default().show(ctx, |_| {});
        return crate::panel_modal(ctx, "agent-confirmation")
            .show(ctx, |ui| {
                ui.set_width(600.0);
                crate::utility_ui::scroll_body(ui, "agent-confirmation-details", 2, |ui| {
                    prompt_details(ui, prompt, who);
                });
                prompt_actions(ui, prompt, first_frame, countdown)
            })
            .inner;
    }
    let answer = egui::Panel::bottom("agent-confirmation-actions")
        .frame(
            egui::Frame::new()
                .fill(crate::theme::color(ctx, crate::SURFACE))
                .inner_margin(egui::Margin::same(10)),
        )
        .show(ctx, |ui| prompt_actions(ui, prompt, first_frame, countdown))
        .inner;
    egui::CentralPanel::default().show(ctx, |ui| {
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical().show(ui, |ui| prompt_details(ui, prompt, who));
    });
    answer
}

#[cfg(all(test, windows))]
pub(crate) fn review_fixture(ctx: &egui::Context) {
    let prompt = Prompt {
        title: "Download model?",
        button: "Allow download",
        facts: vec![
            ("Model".into(), "Example image model".into()),
            ("Download size".into(), "2.4 GB".into()),
            (
                "Destination".into(),
                "The model library on the render computer".into(),
            ),
            ("Source".into(), "Example model catalog".into()),
            (
                "Requested use".into(),
                "Make the model available for later workflows.".into(),
            ),
        ],
        warning: Some("This download uses disk space on the render computer."),
        run: Box::new(|_, _| Err("Review fixture".into())),
    };
    prompt_window(ctx, &prompt, "Example agent", false, 299);
}

impl Pending {
    fn reject(self, reason: String) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.reply.send(Err(reason));
    }
}

#[derive(Default)]
pub(crate) struct Queue {
    requests: VecDeque<Pending>,
    preparing: Vec<std::thread::JoinHandle<()>>,
    next_id: u64,
}

impl Drop for Queue {
    fn drop(&mut self) {
        for pending in &self.requests {
            pending.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::host_control::reply_fixture;

    fn submit(queue: &mut Queue, name: String) -> std::net::TcpStream {
        let (reply, client) = reply_fixture();
        queue.submit(&egui::Context::default(), reply, move |_| {
            Ok(Prompt {
                title: "Download a model?",
                button: "Download",
                facts: vec![("Model".into(), name.clone())],
                warning: None,
                run: Box::new(move |_, _| Ok(serde_json::json!({"name": name}))),
            })
        });
        client
    }

    #[test]
    fn rejects_queue_overflow_and_expires_without_running() {
        let mut queue = Queue::default();
        let clients: Vec<_> = (0..CAPACITY)
            .map(|n| submit(&mut queue, n.to_string()))
            .collect();
        let rejected = submit(&mut queue, "excess".into());
        let response: Value = serde_json::from_reader(rejected).unwrap();
        assert_eq!(
            response["error"],
            "The confirmation queue is full. Try again later."
        );
        assert_eq!(queue.requests.len(), CAPACITY);
        assert!(queue.requests.front().unwrap().expiry - Instant::now() <= EXPIRY);
        queue.remove_unavailable(Instant::now() + EXPIRY);
        assert!(queue.requests.is_empty());
        for client in clients {
            let response: Value = serde_json::from_reader(client).unwrap();
            assert_eq!(response["error"], "The confirmation expired.");
        }
    }

    #[test]
    fn closing_or_dropping_the_app_discards_every_pending_answer() {
        use std::io::Read;
        let mut queue = Queue::default();
        let client = submit(&mut queue, "close fixture".into());
        queue.dismiss("The desktop app is closing.");
        let response: Value = serde_json::from_reader(client).unwrap();
        assert_eq!(response["error"], "The desktop app is closing.");
        let mut crash = submit(&mut queue, "crash fixture".into());
        drop(queue);
        assert_eq!(crash.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn disconnected_call_cannot_leave_an_approvable_request() {
        let mut queue = Queue::default();
        let client = submit(&mut queue, "disconnect fixture".into());
        client.shutdown(std::net::Shutdown::Both).unwrap();
        queue.remove_unavailable(Instant::now());
        assert!(queue.requests.is_empty());
    }

    #[test]
    fn close_and_expiry_win_over_allow() {
        assert_eq!(decision(true, false, true, false), Decision::Deny);
        assert_eq!(decision(false, false, true, true), Decision::Expire);
        assert_eq!(decision(false, false, false, false), Decision::Wait);
        assert_eq!(decision(false, false, true, false), Decision::Allow);
    }
}
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Wait,
    Allow,
    Deny,
    Expire,
}

fn decision(close: bool, deny: bool, allow: bool, expired: bool) -> Decision {
    if expired {
        Decision::Expire
    } else if close || deny {
        Decision::Deny
    } else if allow {
        Decision::Allow
    } else {
        Decision::Wait
    }
}

impl Queue {
    pub(crate) fn has_capacity(&mut self) -> bool {
        self.preparing.retain(|worker| !worker.is_finished());
        self.requests.len() < CAPACITY && self.preparing.len() < CAPACITY
    }

    pub(crate) fn submit(
        &mut self,
        ctx: &egui::Context,
        reply: Reply,
        prepare: impl FnOnce(&AtomicBool) -> Result<Prompt, String> + Send + 'static,
    ) {
        if !self.has_capacity() {
            reply.send(Err(
                "The confirmation queue is full. Try again later.".into()
            ));
            return;
        }
        let (sender, preparation) = mpsc::channel();
        let wake = ctx.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_preparation = cancelled.clone();
        let Ok(worker) = std::thread::Builder::new()
            .name("prepare-agent-confirmation".into())
            .spawn(move || {
                let _ = sender.send(prepare(&cancel_preparation));
                wake.request_repaint();
            })
        else {
            reply.send(Err(
                "The desktop app could not prepare the confirmation.".into()
            ));
            return;
        };
        self.preparing.push(worker);
        self.next_id += 1;
        self.requests.push_back(Pending {
            id: self.next_id,
            reply,
            expiry: Instant::now() + EXPIRY,
            preparation,
            prompt: None,
            #[cfg(windows)]
            notified: false,
            cancelled,
            requested_focus: false,
        });
        ctx.request_repaint();
    }

    pub(crate) fn dismiss(&mut self, reason: &str) {
        for pending in self.requests.drain(..) {
            pending.reject(reason.into());
        }
    }

    fn remove_unavailable(&mut self, now: Instant) {
        let mut index = 0;
        while index < self.requests.len() {
            let pending = &mut self.requests[index];
            let error = if now >= pending.expiry {
                Some("The confirmation expired.".into())
            } else if !pending.reply.waiting() {
                Some("The agent disconnected.".into())
            } else if pending.prompt.is_none() {
                match pending.preparation.try_recv() {
                    Ok(Ok(prompt)) => {
                        pending.prompt = Some(prompt);
                        None
                    }
                    Ok(Err(error)) => Some(error),
                    Err(TryRecvError::Disconnected) => {
                        Some("The desktop app could not prepare the confirmation.".into())
                    }
                    Err(TryRecvError::Empty) => None,
                }
            } else {
                None
            };
            if let Some(error) = error {
                self.requests.remove(index).unwrap().reject(error);
            } else {
                index += 1;
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn update_hidden(&mut self, ctx: &egui::Context, tray: Option<&crate::TrayPanel>) {
        self.remove_unavailable(Instant::now());
        if let Some(pending) = self.requests.front_mut() {
            ctx.request_repaint_after(Duration::from_secs(1));
            if !pending.notified
                && let (Some(prompt), Some(tray)) = (&pending.prompt, tray)
            {
                tray.icon.confirmation_notice(prompt.title);
                pending.notified = true;
            }
            pending.requested_focus = false;
        }
    }

    pub(crate) fn update(app: &mut Installer, ctx: &egui::Context) {
        let now = Instant::now();
        let queue = &mut app.confirmations;
        queue.remove_unavailable(now);
        let Some(pending) = queue.requests.front_mut() else {
            return;
        };
        ctx.request_repaint_after(Duration::from_secs(1));
        let Some(prompt) = &pending.prompt else {
            return;
        };
        let first_frame = !std::mem::replace(&mut pending.requested_focus, true);
        let countdown = pending.expiry.saturating_duration_since(now).as_secs() + 1;
        let who = pending.reply.agent_name().unwrap_or("an agent");
        let answer = ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of(("agent-confirmation", pending.id)),
            egui::ViewportBuilder::default()
                .with_title(prompt.title)
                .with_icon(crate::icons::window_icon())
                .with_inner_size([520.0, 410.0])
                .with_min_inner_size([340.0, 330.0])
                .with_clamp_size_to_monitor_size(true)
                .with_always_on_top()
                .with_active(true),
            |viewport_ui, class| {
                let ctx = viewport_ui.ctx();
                let (deny, allow, close) = if class == egui::ViewportClass::EmbeddedWindow {
                    let dialog = crate::panel_modal(ctx, "agent-confirmation").show(ctx, |ui| {
                        ui.set_width((ctx.content_rect().width() - 48.0).clamp(120.0, 460.0));
                        crate::utility_ui::scroll_body(ui, "agent-confirmation-details", 2, |ui| {
                            prompt_details(ui, prompt, who);
                        });
                        prompt_actions(ui, prompt, first_frame, countdown)
                    });
                    (dialog.inner.0, dialog.inner.1, dialog.should_close())
                } else {
                    let (deny, allow) = prompt_window(ctx, prompt, who, first_frame, countdown);
                    (
                        deny,
                        allow,
                        ctx.input(|input| {
                            input.viewport().close_requested()
                                || input.key_pressed(egui::Key::Escape)
                        }),
                    )
                };
                decision(close, deny, allow, Instant::now() >= pending.expiry)
            },
        );
        if answer == Decision::Wait {
            return;
        }

        let mut pending = queue.requests.pop_front().unwrap();
        let result = match answer {
            Decision::Allow if pending.reply.waiting() => {
                (pending.prompt.take().unwrap().run)(app, ctx)
            }
            Decision::Allow => Err("The agent disconnected.".into()),
            Decision::Deny => Err("Denied by the user.".into()),
            Decision::Expire => Err("The confirmation expired.".into()),
            Decision::Wait => unreachable!(),
        };
        pending.reply.send(result);
        ctx.request_repaint();
    }
}
