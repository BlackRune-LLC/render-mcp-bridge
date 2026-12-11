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
        ..Targets::default()
    };
    drop(closed);
    assert_eq!(Targets::default().check(true).queue, Queue::Idle);
    assert_eq!(targets(false).check(true).queue, Queue::Idle);
    assert_eq!(targets(true).check(true).queue, Queue::Unknown);
    let mut known = targets(false);
    known.known_engines.insert(origin);
    assert_eq!(known.check(true).queue, Queue::Unknown);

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
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&mut stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 {
                continue;
            }
            let is_queue = line.starts_with("GET /api/jobs?");
            while line != "\r\n" {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
            }
            if !is_queue {
                let _ = write!(
                    stream,
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                continue;
            }
            let body = r#"{"jobs":[],"pagination":{"offset":0,"total":0,"has_more":false}}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            return;
        }
        panic!("the queue fixture was never checked");
    });
    let ctx = egui::Context::default();
    let mut app = standalone_app(&ctx, port);
    app.load_controls(&ctx);
    let sample = Targets::capture(&mut app).check(true);
    worker.join().unwrap();
    assert_eq!(sample.queue, Queue::Idle);
    assert_eq!(sample.outside, BTreeSet::from([("ComfyUI", port)]));
}

#[test]
fn listener_inventory_distinguishes_loopback_and_absent_ports() {
    for host in ["127.0.0.1", "::1"] {
        let listener = TcpListener::bind((host, 0)).unwrap();
        let url = url::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        assert!(matches!(listeners::state(&url), listeners::Listener::Open));
        drop(listener);
        assert!(matches!(
            listeners::state(&url),
            listeners::Listener::Absent
        ));
    }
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
    send.send(Sample::new(Queue::Idle)).ok().unwrap();
    app.quit.state = State::Finishing {
        deadline: Instant::now() + MAX_WAIT,
        check: Some(Check {
            targets: Targets::default(),
            sample,
        }),
    };
    Quit::cancel(&mut app);
    Quit::tick(&mut app, &ctx);
    assert!(matches!(app.quit.state, State::Running));
}

#[test]
fn enter_selects_the_safe_button_in_each_quit_dialog() {
    let states = [
        State::Prompt(Sample::new(Queue::Busy {
            running: 1,
            queued: 2,
        })),
        State::Prompt(Sample::new(Queue::Unknown)),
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

fn standalone_app(ctx: &egui::Context, port: u16) -> Installer {
    Installer::new(
        ctx,
        crate::LaunchMode::Controls {
            target: crate::MonitorTarget::ComfyUrl(format!("http://127.0.0.1:{port}")),
            start_hidden: false,
            start_server: false,
        },
    )
}

#[test]
fn checks_wait_for_startup_and_discard_stale_idle_samples() {
    let ctx = egui::Context::default();
    let unused = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut app = standalone_app(&ctx, unused.local_addr().unwrap().port());
    drop(unused);
    let (_startup, worker) = mpsc::channel();
    app.worker = Some(worker);
    Quit::request(&mut app, &ctx);
    Quit::tick(&mut app, &ctx);
    assert!(matches!(
        app.quit.state,
        State::Checking { check: None, .. }
    ));
    app.worker = None;

    let (send, sample) = mpsc::channel();
    send.send(Sample::new(Queue::Idle)).ok().unwrap();
    app.quit.state = State::Checking {
        force: false,
        check: Some(Check {
            targets: Targets::default(),
            sample,
        }),
    };
    Quit::tick(&mut app, &ctx);
    assert!(matches!(
        app.quit.state,
        State::Checking { check: Some(_), .. }
    ));
}

#[test]
fn windows_session_messages_allow_shutdown_and_close_without_a_prompt() {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, SendMessageW,
        WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };
    use windows::core::w;
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Render Bridge session fixture"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    };
    let ending_session = Arc::new(AtomicBool::new(false));
    let mut message = MSG::default();
    let (watched, allowed, cancelled, ended, posted_close) = unsafe {
        let watched = watch_session(window.0 as isize, ending_session.clone());
        let allowed = SendMessageW(window, WM_QUERYENDSESSION, None, None).0;
        SendMessageW(window, WM_ENDSESSION, Some(WPARAM(0)), None);
        let cancelled = ending_session.load(Ordering::Acquire);
        SendMessageW(window, WM_ENDSESSION, Some(WPARAM(1)), None);
        let ended = ending_session.load(Ordering::Acquire);
        let posted =
            PeekMessageW(&mut message, Some(window), WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool();
        DestroyWindow(window).unwrap();
        (watched, allowed, cancelled, ended, posted)
    };
    assert_eq!(
        (watched, allowed, cancelled, ended, posted_close),
        (true, 1, false, true, true)
    );
    assert_eq!(Arc::strong_count(&ending_session), 1);
}

#[test]
fn fallback_notice_exits_without_an_answer() {
    let ctx = egui::Context::default();
    let mut app = standalone_app(&ctx, 8188);
    app.quit.state = State::LeavingNotice {
        message: "External server notice".into(),
        until: Instant::now(),
    };
    let output = ctx.run_ui(egui::RawInput::default(), |ui| app.desktop_logic(ui.ctx()));
    assert!(app.quit.closing());
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Close))
    );
}
