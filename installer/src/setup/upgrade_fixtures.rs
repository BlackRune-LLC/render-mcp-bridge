//! Source-shaped Windows installations for issue #5. The executable files are
//! inert stand-ins. All links are written to directories inside the fixture.

use super::*;
use crate::{LaunchMode, MonitorTarget, launch_mode, shortcuts, startup, uninstall};
use std::ffi::OsString;
use std::net::TcpListener;

const BRIDGE_TOKEN: &[u8] = b"fixture-managed-token\n";
const PIPELINE: &[u8] = br#"{"1":{"class_type":"FixtureNode","inputs":{}}}"#;

struct Fixture {
    scratch: tempfile::TempDir,
    data: PathBuf,
    runtime: PathBuf,
    settings: Settings,
    monitor: PathBuf,
    legacy_version: String,
}

impl Fixture {
    fn new(folder: &str, release: &str, pause_flag: Option<&Path>) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let data = scratch.path().join("Installations").join(folder);
        fs::create_dir_all(&data).unwrap();
        let runtime = data.join("app-fixturePrevious");
        stage_fixture_runtime(&runtime);
        uninstall::mark_install(&data).unwrap();

        let comfy_root = scratch.path().join("ComfyUI fixture");
        let comfy_input = scratch.path().join("Inputs");
        let comfy_output = scratch.path().join("Outputs");
        for path in [&comfy_root, &comfy_input, &comfy_output] {
            fs::create_dir(path).unwrap();
        }
        let settings = Settings {
            comfy_root: comfy_root.to_str().unwrap().into(),
            comfy_url: "http://127.0.0.1:8188".into(),
            comfy_input: comfy_input.to_str().unwrap().into(),
            comfy_output: comfy_output.to_str().unwrap().into(),
            pause_flag: pause_flag
                .unwrap_or(&data.join(GAMING_FLAG))
                .to_str()
                .unwrap()
                .into(),
        };
        publish_runtime(&data, &runtime, &settings).unwrap();
        fs::write(&settings.pause_flag, b"gaming fixture\n").unwrap();
        fs::create_dir(data.join("pipelines")).unwrap();
        fs::write(data.join("pipelines/saved.json"), PIPELINE).unwrap();

        let monitor = shortcuts::monitor_executable(&data);
        let monitor_dir = monitor.parent().unwrap();
        fs::create_dir(monitor_dir).unwrap();
        fs::write(&monitor, release).unwrap();
        fs::write(
            monitor_dir.join("render-bridge-monitor.owner"),
            b"Render Bridge monitor directory v1\n",
        )
        .unwrap();

        Self {
            scratch,
            data,
            runtime,
            settings,
            monitor,
            legacy_version: release.into(),
        }
    }

    fn link_path(&self, folder: &str, name: &str) -> PathBuf {
        let directory = self.scratch.path().join(folder);
        fs::create_dir_all(&directory).unwrap();
        directory.join(name)
    }

    fn write_link(&self, path: &Path, args: &[OsString]) {
        let arguments = args
            .iter()
            .map(|argument| shortcuts::windows_argument(argument.to_str().unwrap()))
            .collect::<Vec<_>>()
            .join(" ");
        shortcuts::write_windows_link(path, &self.monitor, &self.data, &arguments, "Fixture")
            .unwrap();
    }

    fn open_args(&self) -> Vec<OsString> {
        vec![
            "--job-monitor".into(),
            "--data-dir".into(),
            self.data.clone().into_os_string(),
        ]
    }

    fn fixture_identity(&self, path: &Path) -> Result<crate::setup_cleanup::Identity, String> {
        use std::io::Read;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let error = "unrecognized legacy monitor fixture";
        let mut file = crate::app_image::open_image(path, FILE_SHARE_READ.0).map_err(|_| error)?;
        let mut contents = Vec::new();
        file.read_to_end(&mut contents).map_err(|_| error)?;
        if contents != self.legacy_version.as_bytes() {
            return Err(error.into());
        }
        crate::setup_cleanup::Identity::read(&file).map_err(|_| error.into())
    }

    fn shell_folders(&self) -> crate::windows_migration::ShellFolders {
        let directory = |name| {
            self.link_path(name, "placeholder")
                .parent()
                .unwrap()
                .to_path_buf()
        };
        crate::windows_migration::ShellFolders {
            programs: directory("Programs"),
            desktop: directory("Desktop"),
            startup: directory("Startup"),
        }
    }

    fn upgrade_runtime(&self) -> Installed {
        // Exercise the same locked activation step setup and the updater share.
        // Venv creation, pip, shell registration and process handoff are outside this fixture.
        let _lock = lock_install(&self.data).unwrap();
        let before = existing_install_at(&self.data).unwrap();
        assert_eq!(before.app_dir, self.runtime);
        let reviewed = settings_for_setup(&self.data, &Settings::default()).unwrap();
        let settings = confirm_setup_settings(&self.data, &reviewed).unwrap();
        assert!(settings == self.settings);
        let staging = tempfile::Builder::new()
            .prefix(RUNTIME_PREFIX)
            .tempdir_in(&self.data)
            .unwrap();
        stage_fixture_runtime(staging.path());
        let staged = staging.path().to_path_buf();
        activate_windows_runtime(&self.data, staging, &settings, || {
            assert_eq!(active_runtime(&self.data).unwrap(), staged);
            assert_eq!(
                shortcuts::existing_monitor_executable(&self.data).unwrap(),
                self.monitor
            );
            let executable = shortcuts::install_current_app(&self.data)?;
            let folders = self.shell_folders();
            let warnings = crate::windows_migration::apply_to(
                &self.data,
                &executable,
                &folders,
                before.attach_only,
                |legacy| self.fixture_identity(legacy),
                || {
                    fs::write(
                        self.data.join("fixture-installed-apps"),
                        executable.as_os_str().as_encoded_bytes(),
                    )
                    .map_err(|error| error.to_string())
                },
            )?;
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(
                fs::read(self.data.join("fixture-installed-apps")).unwrap(),
                executable.as_os_str().as_encoded_bytes()
            );
            Ok(())
        })
        .unwrap();

        let after = existing_install_at(&self.data).unwrap();
        assert_eq!(after.app_dir, staged);
        assert_eq!(after.data_dir, self.data);
        let token = self.data.join("token.txt");
        assert!(
            before.token_path == token && after.token_path == token,
            "the fixture requires its own token path; unset MCP_TOKEN_FILE"
        );
        assert_eq!(after.mcp_url, before.mcp_url);
        assert_eq!(after.attach_only, before.attach_only);
        assert!(saved_install_settings(&after).unwrap() == self.settings);
        assert!(
            after.pause_flag == Path::new(&self.settings.pause_flag),
            "the fixture requires its own pause flag; unset PAUSE_FLAG"
        );
        assert_eq!(
            fs::read(after.pause_flag.as_path()).unwrap(),
            b"gaming fixture\n"
        );
        assert_eq!(
            fs::read(self.data.join("pipelines/saved.json")).unwrap(),
            PIPELINE
        );
        let installations = fs::read_dir(self.data.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(installations, [self.data.clone()]);
        after
    }
}

fn stage_fixture_runtime(runtime: &Path) {
    let python = venv_python(runtime);
    fs::create_dir_all(python.parent().unwrap()).unwrap();
    fs::write(python, b"fixture, never executed").unwrap();
    for (name, _) in RUNTIME_FILES {
        fs::write(runtime.join(name), b"fixture").unwrap();
    }
    uninstall::mark_runtime(runtime).unwrap();
}

#[test]
fn upgrade_fixture_020_attach_only_preserves_external_state_and_stop() {
    let external = tempfile::tempdir().unwrap();
    let launcher = external.path().join("start_mcp_server.bat");
    let token = external.path().join("token.txt");
    let pause = external.path().join(GAMING_FLAG);
    let launcher_contents = b"rem Fixture launcher; never executed\n";
    fs::write(&launcher, launcher_contents).unwrap();
    fs::write(&token, b"fixture-attached-token\n").unwrap();
    let fixture = Fixture::new("Attached Bridge", "0.2.0", Some(&pause));

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    fs::write(fixture.data.join(MCP_PORT_FILE), format!("{port}\n")).unwrap();
    fs::write(fixture.data.join(ATTACH_ONLY), []).unwrap();
    let manifest = fixture.data.join("attached-mcp.json");
    let registration = serde_json::json!({"port": port, "launcher": launcher}).to_string();
    fs::write(&manifest, &registration).unwrap();
    let stopped = fixture.data.join(format!("attached-mcp-{port}.stopped"));
    fs::write(&stopped, []).unwrap();
    let profile = fixture.data.join("private-monitor-record.json");
    fs::write(&profile, b"fixture retained record").unwrap();

    let legacy_link = fixture.link_path("Startup", "ComfyUI MCP server.lnk");
    let legacy_args = [
        "--start-attached-if-enabled".into(),
        fixture.data.clone().into_os_string(),
    ];
    fixture.write_link(&legacy_link, &legacy_args);
    // The historical positional command must discover its verified installation.
    assert!(startup::link_mentions(&legacy_link, &fixture.data));
    assert_eq!(
        startup::linked_installation(&legacy_link),
        Some(fixture.data.clone())
    );

    let after = fixture.upgrade_runtime();
    assert!(crate::attached_mcp::configured(&after));
    assert_eq!(fs::read(&manifest).unwrap(), registration.as_bytes());
    assert_eq!(fs::read(&stopped).unwrap(), b"");
    assert_eq!(fs::read(launcher).unwrap(), launcher_contents);
    assert_eq!(fs::read(&token).unwrap(), b"fixture-attached-token\n");
    assert_eq!(fs::read(&profile).unwrap(), b"fixture retained record");
    assert!(!after.token_path.exists());
    let app = fixture.data.join("RenderBridge.exe");
    assert!(!legacy_link.exists());
    let mut standard = fixture.open_args();
    standard.push("--start-in-tray".into());
    assert!(
        startup::matches_existing_link(
            &legacy_link.with_file_name("Render Bridge.lnk"),
            &app,
            &standard
        )
        .unwrap()
    );
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    assert!(startup::matches_existing_link(&start, &app, &fixture.open_args()).unwrap());
    assert!(!fixture.monitor.exists());

    let mut request = fixture.open_args();
    request.push("--start-bridge-in-tray".into());
    assert!(matches!(
        launch_mode(request.into_iter()),
        LaunchMode::Controls {
            target: MonitorTarget::Installation(data),
            start_hidden: true,
            start_server: false,
        } if data == fixture.data
    ));
}

#[test]
fn upgrade_fixture_021_managed_reuses_custom_folder_and_sign_in_link() {
    let fixture = Fixture::new("Custom Bridge Install", "0.2.1", None);
    fs::write(fixture.data.join("token.txt"), BRIDGE_TOKEN).unwrap();
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let mut startup_args = fixture.open_args();
    startup_args.push("--start-in-tray".into());
    fixture.write_link(&startup_link, &startup_args);
    assert_eq!(
        startup::linked_installation(&startup_link),
        Some(fixture.data.clone())
    );
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let open_args = fixture.open_args();
    fixture.write_link(&start, &open_args);

    let after = fixture.upgrade_runtime();
    assert!(!after.attach_only);
    assert_eq!(fs::read(after.token_path).unwrap(), BRIDGE_TOKEN);
    assert!(
        startup::matches_existing_link(
            &startup_link,
            &fixture.data.join("RenderBridge.exe"),
            &startup_args
        )
        .unwrap()
    );
    assert!(
        startup::matches_existing_link(&start, &fixture.data.join("RenderBridge.exe"), &open_args)
            .unwrap()
    );
    assert!(!fixture.monitor.exists());
    assert_eq!(fs::read_dir(start.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn upgrade_fixture_041_managed_keeps_server_options_and_sign_in_off() {
    let fixture = Fixture::new("Render Bridge", "0.4.1", None);
    fs::write(fixture.data.join("token.txt"), BRIDGE_TOKEN).unwrap();
    let server = fixture.data.join("server.json");
    let options = br#"{"idle_unload_min":9.0,"download_link_days":2.0,"upload_max_mb":32.0}"#;
    fs::write(&server, options).unwrap();
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let gaming = fixture.link_path("Desktop", "Render Bridge Gaming Mode.lnk");
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let open_args = fixture.open_args();
    fixture.write_link(&start, &open_args);
    fixture.write_link(&gaming, &open_args);

    let after = fixture.upgrade_runtime();
    assert!(!after.attach_only);
    assert_eq!(fs::read(after.token_path).unwrap(), BRIDGE_TOKEN);
    assert_eq!(fs::read(server).unwrap(), options);
    let app = fixture.data.join("RenderBridge.exe");
    assert!(startup::matches_existing_link(&start, &app, &open_args).unwrap());
    assert!(startup::matches_existing_link(&gaming, &app, &open_args).unwrap());
    let programs = start.parent().unwrap();
    assert!(crate::windows_migration::unique_start_entry(
        &fixture.data,
        programs,
        &app
    ));
    shortcuts::write_windows_link(
        &programs.join("Another Render Bridge.lnk"),
        &app,
        &fixture.data,
        "",
        "",
    )
    .unwrap();
    assert!(!crate::windows_migration::unique_start_entry(
        &fixture.data,
        programs,
        &app
    ));
    fs::remove_file(programs.join("Another Render Bridge.lnk")).unwrap();
    assert!(!fixture.monitor.exists());
    assert!(!startup_link.exists());
    assert_eq!(fs::read_dir(start.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn failed_registration_restores_previous_links_and_migration_can_retry() {
    let fixture = Fixture::new("Interrupted registration", "0.4.1", None);
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let args = fixture.open_args();
    let mut sign_in = args.clone();
    sign_in.push("--start-in-tray".into());
    fixture.write_link(&start, &args);
    fixture.write_link(&startup_link, &sign_in);
    let folders = fixture.shell_folders();
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let result = crate::windows_migration::apply_to(
        &fixture.data,
        &app,
        &folders,
        false,
        |legacy| fixture.fixture_identity(legacy),
        || Err("fixture registration interrupted".into()),
    );
    assert_eq!(result.unwrap_err(), "fixture registration interrupted");
    assert!(startup::matches_existing_link(&start, &fixture.monitor, &args).unwrap());
    assert!(startup::matches_existing_link(&startup_link, &fixture.monitor, &sign_in).unwrap());
    assert!(fixture.monitor.exists());
    assert!(
        crate::windows_migration::apply_to(
            &fixture.data,
            &app,
            &folders,
            false,
            |legacy| fixture.fixture_identity(legacy),
            || Ok(())
        )
        .unwrap()
        .is_empty()
    );
    assert!(startup::matches_existing_link(&start, &app, &args).unwrap());
    assert!(startup::matches_existing_link(&startup_link, &app, &sign_in).unwrap());
    assert!(!fixture.monitor.exists());
}

#[test]
fn locked_monitor_is_deferred_without_reinstating_a_later_sign_in_choice() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let fixture = Fixture::new("Locked retirement", "0.4.1", None);
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let mut sign_in = fixture.open_args();
    sign_in.push("--start-in-tray".into());
    fixture.write_link(&startup_link, &sign_in);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let folders = fixture.shell_folders();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&fixture.monitor)
        .unwrap();
    let warning = crate::windows_migration::apply_to(
        &fixture.data,
        &app,
        &folders,
        false,
        |legacy| fixture.fixture_identity(legacy),
        || Ok(()),
    )
    .unwrap();
    assert!(
        warning
            .iter()
            .any(|warning| warning.contains(fixture.monitor.to_str().unwrap()))
    );
    assert!(fixture.monitor.exists());
    assert!(startup::matches_existing_link(&startup_link, &app, &sign_in).unwrap());
    startup::remove_matching_link(&startup_link, &app, &sign_in).unwrap();
    drop(locked);

    assert!(
        crate::windows_migration::apply_to(
            &fixture.data,
            &app,
            &folders,
            false,
            |legacy| fixture.fixture_identity(legacy),
            || Ok(())
        )
        .unwrap()
        .is_empty()
    );
    assert!(!fixture.monitor.exists());
    assert!(!startup_link.exists());
}

#[test]
fn an_unrelated_start_entry_blocks_migration_before_mutating_other_entries() {
    let fixture = Fixture::new("Conflicting entry", "0.2.1", None);
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let mut sign_in = fixture.open_args();
    sign_in.push("--start-in-tray".into());
    fixture.write_link(&startup_link, &sign_in);
    fs::write(&start, b"an unrelated shortcut").unwrap();
    let folders = fixture.shell_folders();
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let result = crate::windows_migration::apply_to(
        &fixture.data,
        &app,
        &folders,
        false,
        |legacy| fixture.fixture_identity(legacy),
        || {
            panic!("registry should be untouched after preflight conflict");
        },
    );
    assert!(result.unwrap_err().contains(start.to_str().unwrap()));
    assert_eq!(fs::read(&start).unwrap(), b"an unrelated shortcut");
    assert!(startup::matches_existing_link(&startup_link, &fixture.monitor, &sign_in).unwrap());
    assert!(fixture.monitor.exists());
}

#[test]
fn a_locked_historical_sign_in_link_blocks_migration_before_registration() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let fixture = Fixture::new("Locked historical startup", "0.2.0", None);
    let dedicated = fixture.link_path("Startup", crate::windows_migration::LEGACY_STARTUP);
    let args = [
        "--start-attached-if-enabled".into(),
        fixture.data.clone().into_os_string(),
    ];
    fixture.write_link(&dedicated, &args);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&dedicated)
        .unwrap();
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let folders = fixture.shell_folders();
    let result = crate::windows_migration::apply_to(
        &fixture.data,
        &app,
        &folders,
        true,
        |legacy| fixture.fixture_identity(legacy),
        || panic!("registered before securing the legacy sign-in link"),
    );
    assert!(result.is_err());
    assert!(dedicated.exists());
    assert!(!folders.startup.join("Render Bridge.lnk").exists());
    assert!(!folders.programs.join("Render Bridge.lnk").exists());
    drop(lock);
    assert!(
        crate::windows_migration::apply_to(
            &fixture.data,
            &app,
            &folders,
            true,
            |legacy| fixture.fixture_identity(legacy),
            || Ok(()),
        )
        .unwrap()
        .is_empty()
    );
    assert!(!dedicated.exists());
    assert!(folders.startup.join("Render Bridge.lnk").exists());
}

#[test]
fn retirement_keeps_an_unrelated_file_at_the_old_monitor_name() {
    let fixture = Fixture::new("Replaced retired image", "0.4.1", None);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let folders = fixture.shell_folders();
    assert!(
        shortcuts::legacy_monitor_identity(&fixture.monitor).is_err(),
        "plain fixture bytes cannot prove production identity"
    );
    let verified = fixture.data.join("fixture-original-monitor.exe");
    let content = b"other executable";
    let warnings = crate::windows_migration::apply_to(
        &fixture.data,
        &app,
        &folders,
        false,
        |legacy| fixture.fixture_identity(legacy),
        || {
            fs::rename(&fixture.monitor, &verified).map_err(|error| error.to_string())?;
            fs::write(&fixture.monitor, content).map_err(|error| error.to_string())
        },
    )
    .unwrap();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains(fixture.monitor.to_str().unwrap()))
    );
    assert_eq!(fs::read(&fixture.monitor).unwrap(), content);
    assert!(verified.exists());
}
