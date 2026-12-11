use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Stdio;
use std::time::Instant;

#[test]
fn occupied_comfy_port_skips_the_launcher() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let settings = Settings {
        comfy_url: format!("http://{}", listener.local_addr().unwrap()),
        ..Settings::default()
    };
    assert!(start_comfy(&settings).unwrap().is_none());
}

#[test]
fn stopping_comfy_refuses_running_pending_and_unverifiable_queues() {
    let mut owned = OwnedProcess::spawn(&mut fixture_command()).unwrap();
    for status in ["in_progress", "pending"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let result = std::thread::scope(|threads| {
            threads.spawn(move || {
                use std::io::BufRead;
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut reader = std::io::BufReader::new(&mut stream);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() != 0 && line != "\r\n" {
                    line.clear();
                }
                let body = serde_json::json!({
                    "jobs": [{"id": "fixture", "status": status}],
                    "pagination": {"offset": 0, "total": 1, "has_more": false}
                }).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            });
            stop_if_idle(&mut owned, || {
                crate::jobs::check(&origin).map(|queue| queue.is_idle())
            })
        });
        assert!(result.unwrap_err().contains("running or queued"));
        assert!(owned.is_running());
        assert!(owned.owns_shutdown());
    }
    assert!(stop_if_idle(&mut owned, || Err("Queue unavailable".into())).is_err());
    assert!(owned.is_running());
    stop_if_idle(&mut owned, || Ok(true)).unwrap();
    assert!(!owned.is_running());
}

#[test]
fn starting_comfy_runs_the_selected_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let mut process = start_if_available(&origin, || Ok(fixture_command()))
        .unwrap()
        .unwrap();
    assert!(process.is_running());
    process.stop().unwrap();
}

#[test]
fn launch_command_uses_the_saved_port_and_folders() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("Comfy checkout");
    let python = if cfg!(windows) {
        root.join(".venv/Scripts/python.exe")
    } else {
        root.join(".venv/bin/python")
    };
    std::fs::create_dir_all(python.parent().unwrap()).unwrap();
    std::fs::write(&python, []).unwrap();
    std::fs::write(root.join("main.py"), []).unwrap();
    let input = directory.path().join("Custom input");
    let output = directory.path().join("Custom output");
    let settings = Settings {
        comfy_root: root.to_str().unwrap().into(),
        comfy_url: "http://[::1]:29100".into(),
        comfy_input: input.to_str().unwrap().into(),
        comfy_output: output.to_str().unwrap().into(),
        ..Settings::default()
    };
    let command = comfy_command(&settings).unwrap();
    assert_eq!(command.get_program(), python);
    assert_eq!(command.get_current_dir(), Some(root.as_path()));
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [
            root.join("main.py").as_os_str(),
            "--listen".as_ref(),
            "::1".as_ref(),
            "--port".as_ref(),
            "29100".as_ref(),
            "--input-directory".as_ref(),
            input.as_os_str(),
            "--output-directory".as_ref(),
            output.as_os_str(),
            "--disable-auto-launch".as_ref(),
        ]
    );
}

#[test]
fn idle_quit_stops_only_owned_processes() {
    let mut external = OwnedProcess::spawn(&mut fixture_command()).unwrap();
    let mut owned = OwnedProcess::spawn(&mut fixture_command()).unwrap();
    let mut servers = [&mut owned];
    assert_eq!(
        finish_servers(&mut servers, || Ok(true)),
        QuitOutcome::Stopped
    );
    assert!(!owned.is_running());
    assert!(external.is_running());
}

#[test]
fn busy_or_unverified_quit_leaves_owned_processes_running() {
    for status in [Ok(false), Err("Queue unavailable".to_string())] {
        let mut owned = OwnedProcess::spawn(&mut fixture_command()).unwrap();
        assert_ne!(
            finish_servers(&mut [&mut owned], || status),
            QuitOutcome::Stopped
        );
        assert!(owned.is_running());
        owned.stop().unwrap();
    }
}

#[test]
fn busy_quit_preserves_the_managed_server_after_dropping_its_handle() {
    let mut command = fixture_command();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .env("RB_FIXTURE_STDIN", "1");
    let mut owned = OwnedProcess::spawn(&mut command).unwrap();
    let mut output = std::io::BufReader::new(owned.child.as_mut().unwrap().stdout.take().unwrap());
    let port = read_fixture_port(&mut output);
    assert_eq!(
        finish_servers(&mut [&mut owned], || Ok(false)),
        QuitOutcome::Busy
    );
    // Keep a cleanup handle, then drop all real controls and the original pipe writer.
    let address = (Ipv4Addr::LOCALHOST, port);
    drop(owned.child.as_mut().unwrap().stdin.take());
    let mut connection =
        TcpStream::connect_timeout(&address.into(), Duration::from_secs(2)).unwrap();
    connection
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reply = [0; 2];
    connection.read_exact(&mut reply).unwrap();
    assert_eq!(&reply, b"ok");
    owned.stop().unwrap();
}

#[test]
fn idle_quit_stops_a_descendant_after_its_launcher_exits() {
    let mut command = fixture_command();
    command
        .stdout(Stdio::piped())
        .env("RB_FIXTURE_LAUNCHER", "1");
    let mut owned = OwnedProcess::spawn(&mut command).unwrap();
    let mut output = std::io::BufReader::new(owned.child.as_mut().unwrap().stdout.take().unwrap());
    let port = read_fixture_port(&mut output);
    assert!(owned.child.as_mut().unwrap().wait().unwrap().success());
    let url = url::Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    assert!(port_answers(&url));
    assert_eq!(
        finish_servers(&mut [&mut owned], || Ok(true)),
        QuitOutcome::Stopped
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while port_answers(&url) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!port_answers(&url));
}

fn read_fixture_port(output: &mut impl std::io::BufRead) -> u16 {
    let mut line = String::new();
    loop {
        line.clear();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "fixture did not start"
        );
        if let Some(port) = line
            .split_whitespace()
            .find_map(|word| word.strip_prefix("RB_PORT="))
        {
            return port.parse().unwrap();
        }
    }
}

fn fixture_command() -> Command {
    let mut command = crate::setup::quiet_command(std::env::current_exe().unwrap());
    command.args([
        "--nocapture",
        "--exact",
        "server_lifecycle::tests::process_fixture",
    ]);
    command.env("RB_LIFECYCLE_FIXTURE", "1");
    command
}

#[test]
fn process_fixture() {
    #[cfg(windows)]
    if std::env::var_os("RB_JOB_KEEPER_FIXTURE").is_some() {
        hold_detached_job().unwrap();
        return;
    }
    if std::env::var_os("RB_LIFECYCLE_FIXTURE").is_some() {
        if std::env::var_os("RB_FIXTURE_LAUNCHER").is_some() {
            fixture_command()
                .env_remove("RB_FIXTURE_LAUNCHER")
                .stdout(Stdio::inherit())
                .spawn()
                .unwrap();
            return;
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        println!("RB_PORT={}", listener.local_addr().unwrap().port());
        std::io::stdout().flush().unwrap();
        if std::env::var_os("RB_FIXTURE_STDIN").is_some() {
            std::thread::spawn(|| {
                use std::io::BufRead;
                let mut line = String::new();
                if std::io::stdin().lock().read_line(&mut line).is_err() || line != "detach\n" {
                    std::process::exit(0);
                }
            });
        }
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok((mut client, _)) = listener.accept() {
                let _ = client.write_all(b"ok");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_quit_stops_managed_descendants_and_preserves_external_processes() {
    let data = tempfile::tempdir().unwrap();
    let mode = || crate::LaunchMode::Controls {
        target: crate::MonitorTarget::Installation(data.path().into()),
        start_hidden: false,
        start_server: false,
    };
    let ctx = eframe::egui::Context::default();
    let mut first = crate::Installer::new(&ctx, mode());
    let mut command = fixture_command();
    command
        .stdout(Stdio::piped())
        .env("RB_FIXTURE_LAUNCHER", "1");
    let mut process = OwnedProcess::spawn(&mut command).unwrap();
    let port = read_fixture_port(&mut std::io::BufReader::new(
        process.child.as_mut().unwrap().stdout.take().unwrap(),
    ));
    assert!(process.child.as_mut().unwrap().wait().unwrap().success());
    let backend = format!("http://127.0.0.1:{port}");
    let url = url::Url::parse(&backend).unwrap();
    first.comfy_process = Some(crate::TrackedServer {
        process,
        backend,
        mcp_url: String::new(),
    });

    let mut external_command = fixture_command();
    external_command.stdout(Stdio::piped());
    let mut external = OwnedProcess::spawn(&mut external_command).unwrap();
    let external_port = read_fixture_port(&mut std::io::BufReader::new(
        external.child.as_mut().unwrap().stdout.take().unwrap(),
    ));
    let external_url = url::Url::parse(&format!("http://127.0.0.1:{external_port}")).unwrap();
    assert!(port_answers(&url));
    assert!(port_answers(&external_url));

    // Final shutdown always tears down owned processes, even with an
    // unverified queue or a launcher that already exited.
    eframe::App::on_exit(&mut first, None);
    drop(first);
    let deadline = Instant::now() + Duration::from_secs(2);
    while port_answers(&url) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!port_answers(&url));
    assert!(port_answers(&external_url));
}

#[cfg(windows)]
#[test]
fn desktop_logic_stops_idle_engine_with_hidden_and_minimized_viewports() {
    use eframe::egui;
    use std::io::BufRead;
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let backend = format!("http://{}", listener.local_addr().unwrap());
    let unavailable_mcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let mcp_url = format!("http://{}/mcp", unavailable_mcp.local_addr().unwrap());
    drop(unavailable_mcp);
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_fixture = stop.clone();
    let fixture = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !stop_fixture.load(Ordering::Relaxed) && Instant::now() < deadline {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let body = if line.starts_with("GET /history?") {
                "{}"
            } else {
                r#"{"jobs":[],"pagination":{"offset":0,"total":0,"has_more":false}}"#
            };
            while line != "\r\n" {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
            }
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });

    // Simulate eframe's logic-only dispatch when it skips painting the root.
    let states = [(false, true), (true, false)].map(|(minimized, occluded)| {
        let ctx = egui::Context::default();
        let mut app = crate::Installer::new(
            &ctx,
            crate::LaunchMode::Controls {
                target: crate::MonitorTarget::Missing,
                start_hidden: false,
                start_server: false,
            },
        );
        app.comfy_process = Some(crate::TrackedServer {
            process: OwnedProcess::spawn(&mut fixture_command()).unwrap(),
            backend: backend.clone(),
            mcp_url: mcp_url.clone(),
        });
        app.comfy_idle_watch = Some(
            crate::engine_idle::Watch::start(
                backend.clone(),
                mcp_url.clone(),
                Duration::from_millis(5),
                ctx.clone(),
            )
            .unwrap(),
        );
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.minimized = Some(minimized);
        viewport.occluded = Some(occluded);
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.comfy_process.is_some() && Instant::now() < deadline {
            let _ = ctx.run_ui(input.clone(), |ui| app.desktop_logic(ui.ctx()));
            std::thread::sleep(Duration::from_millis(20));
        }
        app.comfy_idle_stopped.as_deref() == Some(&backend)
    });
    stop.store(true, Ordering::Relaxed);
    fixture.join().unwrap();
    assert_eq!(states, [true, true]);
}

#[cfg(windows)]
#[test]
fn detached_managed_server_reopens_only_the_original_job() {
    let mut command = fixture_command();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .env("RB_FIXTURE_STDIN", "1");
    let mut original = OwnedProcess::spawn(&mut command).unwrap();
    let port = read_fixture_port(&mut std::io::BufReader::new(
        original.child.as_mut().unwrap().stdout.take().unwrap(),
    ));
    assert_eq!(
        finish_servers(&mut [&mut original], || Ok(false)),
        QuitOutcome::Busy
    );
    let identity = original.identity().unwrap();
    drop(original);

    let mut changed = serde_json::to_value(identity).unwrap();
    changed["created"] = 0.into();
    assert!(OwnedProcess::recover(serde_json::from_value(changed).unwrap()).is_none());

    let mut external = OwnedProcess::spawn(&mut fixture_command()).unwrap();
    let mut restored = OwnedProcess::recover(identity).expect("managed job should survive");
    let url = url::Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    assert!(port_answers(&url));
    restored.stop().unwrap();
    assert!(OwnedProcess::recover(identity).is_none());
    assert!(external.is_running());
    external.stop().unwrap();
}
