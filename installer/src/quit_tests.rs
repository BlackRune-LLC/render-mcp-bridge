use super::*;
use std::io::{BufRead, Write};
use std::net::TcpListener;

#[test]
fn quit_uses_safe_defaults_and_never_treats_an_unknown_queue_as_idle() {
    assert_eq!(Queue::Idle.prompt(), None);
    assert_eq!(Queue::Unknown.prompt().unwrap().buttons[0], "Keep running");
    assert_eq!(
        Queue::Busy {
            running: 2,
            queued: 3
        }
        .prompt()
        .unwrap()
        .buttons,
        &[
            "Keep running",
            "Finish jobs, then quit",
            "Stop jobs and quit"
        ]
    );
    assert_eq!(download_prompt().buttons[0], "Keep downloading");
}

#[test]
fn finishing_tracks_new_jobs_and_bounds_unverified_waits() {
    let start = Instant::now();
    let deadline = start + MAX_WAIT;
    assert_eq!(
        finishing(
            deadline,
            start,
            Some(Queue::Busy {
                running: 1,
                queued: 4
            })
        ),
        Finish::Wait(Some(5))
    );
    assert_eq!(finishing(deadline, start, Some(Queue::Idle)), Finish::Quit);
    assert_eq!(
        finishing(deadline, start, Some(Queue::Unknown)),
        Finish::Wait(None)
    );
    assert_eq!(finishing(deadline, deadline, None), Finish::AskAgain);
}

#[test]
fn notice_identifies_each_external_service_once() {
    let notices = BTreeSet::from([("ComfyUI", 8188), ("Render Bridge", 8765)]);
    assert_eq!(
        outside_notice(&BTreeSet::from([("ComfyUI", 8188)])).as_deref(),
        Some("Render Bridge closed. Your ComfyUI server on port 8188 is still running.")
    );
    let notice = outside_notice(&notices).unwrap();
    assert!(notice.contains("Render Bridge server on port 8765"));
    assert!(outside_notice(&BTreeSet::new()).is_none());
}

#[test]
fn empty_and_unavailable_queue_fixtures_take_different_paths() {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", closed.local_addr().unwrap());
    let targets = |owned| Targets {
        engines: BTreeMap::from([(origin.clone(), owned)]),
        bridges: BTreeMap::new(),
    };
    drop(closed);
    assert_eq!(targets(false).check(true).queue, Queue::Idle);
    assert_eq!(targets(true).check(true).queue, Queue::Unknown);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&mut stream);
            let mut line = String::new();
            // The first TCP probe sends no request.
            if reader.read_line(&mut line).unwrap() == 0 {
                continue;
            }
            assert!(line.starts_with("GET /api/jobs?"));
            while line != "\r\n" {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
            }
            let body = r#"{"jobs":[],"pagination":{"offset":0,"total":0,"has_more":false}}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            return;
        }
        panic!("the queue fixture was never checked");
    });
    let sample = Targets {
        engines: BTreeMap::from([(format!("http://127.0.0.1:{port}"), false)]),
        bridges: BTreeMap::new(),
    }
    .check(true);
    worker.join().unwrap();
    assert_eq!(sample.queue, Queue::Idle);
    assert_eq!(sample.outside, BTreeSet::from([("ComfyUI", port)]));
}

#[test]
fn cancelling_finish_discards_an_already_completed_idle_check() {
    let ctx = egui::Context::default();
    let mut app = Installer::new(
        &ctx,
        crate::LaunchMode::Controls {
            target: crate::MonitorTarget::Missing,
            start_hidden: false,
            start_server: false,
        },
    );
    let (send, sample) = mpsc::channel();
    send.send(Sample {
        queue: Queue::Idle,
        outside: Outside::new(),
    })
    .ok()
    .unwrap();
    app.quit.state = State::Finishing {
        deadline: Instant::now() + MAX_WAIT,
        sample,
    };
    Quit::cancel(&mut app);
    Quit::tick(&mut app, &ctx);
    assert!(matches!(app.quit.state, State::Running));
}

#[test]
fn enter_selects_the_safe_button_in_each_quit_dialog() {
    let states = [
        State::Prompt(Sample {
            queue: Queue::Busy {
                running: 1,
                queued: 2,
            },
            outside: Outside::new(),
        }),
        State::Prompt(Sample {
            queue: Queue::Unknown,
            outside: Outside::new(),
        }),
        State::Download { stop_now: false },
    ];
    for state in states {
        let ctx = egui::Context::default();
        let mut app = Installer::new(
            &ctx,
            crate::LaunchMode::Controls {
                target: crate::MonitorTarget::Missing,
                start_hidden: false,
                start_server: false,
            },
        );
        app.quit.state = state;
        let draw = |ui: &mut egui::Ui| {
            assert!(Quit::show(&mut app, ui.ctx()));
        };
        let _ = ctx.run_ui(egui::RawInput::default(), draw);
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            Quit::show(&mut app, ui.ctx());
        });
        assert!(matches!(app.quit.state, State::Running));
    }
}
