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
fn restarted_monitor_retains_detached_process_tree() {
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

    // The fixture cannot verify the queue, so closing the monitor leaves it alive.
    eframe::App::on_exit(&mut first, None);
    drop(first);
    assert!(port_answers(&url));

    // An unrelated app exit for the same folder has no ownership to clear.
    let mut unrelated = crate::Installer::new(
        &ctx,
        crate::LaunchMode::Controls {
            target: crate::MonitorTarget::Missing,
            start_hidden: false,
            start_server: false,
        },
    );
    unrelated.installation_dir = Some(data.path().into());
    eframe::App::on_exit(&mut unrelated, None);

    let mut second = crate::Installer::new(&ctx, mode());
    let recovered = second
        .comfy_process
        .as_mut()
        .expect("monitor lost the process tree");
    stop_if_idle(&mut recovered.process, || Ok(true)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while port_answers(&url) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!port_answers(&url));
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
