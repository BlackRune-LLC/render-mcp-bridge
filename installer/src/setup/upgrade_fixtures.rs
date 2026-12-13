//! Source-shaped Windows installations for issue #5. The executable files are
//! inert stand-ins. All links are written to directories inside the fixture.

use super::*;
use crate::{LaunchMode, MonitorTarget, launch_mode, shortcuts, startup, uninstall};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::net::TcpListener;

const BRIDGE_TOKEN: &[u8] = b"fixture-managed-token\n";
const PIPELINE: &[u8] = br#"{"1":{"class_type":"FixtureNode","inputs":{}}}"#;

pub(super) struct Fixture {
    pub(super) scratch: tempfile::TempDir,
    pub(super) data: PathBuf,
    pub(super) runtime: PathBuf,
    pub(super) settings: Settings,
    pub(super) monitor: PathBuf,
    legacy_version: String,
}

impl Fixture {
    pub(super) fn new(folder: &str, release: &str, pause_flag: Option<&Path>) -> Self {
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

    pub(super) fn link_path(&self, folder: &str, name: &str) -> PathBuf {
        let directory = self.scratch.path().join(folder);
        fs::create_dir_all(&directory).unwrap();
        directory.join(name)
    }

    pub(super) fn write_link(&self, path: &Path, args: &[OsString]) {
        let arguments = args
            .iter()
            .map(|argument| shortcuts::windows_argument(argument.to_str().unwrap()))
            .collect::<Vec<_>>()
            .join(" ");
        shortcuts::write_windows_link(path, &self.monitor, &self.data, &arguments, "Fixture")
            .unwrap();
    }

    pub(super) fn open_args(&self) -> Vec<OsString> {
        vec![
            "--job-monitor".into(),
            "--data-dir".into(),
            self.data.clone().into_os_string(),
        ]
    }

    /// Stands in for the version-resource check on the fixture's plain bytes.
    pub(super) fn fixture_image(
        &self,
        path: &Path,
    ) -> Result<crate::windows_migration::LegacyImage, String> {
        use std::io::Read;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let error = "unrecognized legacy monitor fixture";
        let mut file = crate::app_image::open_image(path, FILE_SHARE_READ.0).map_err(|_| error)?;
        let mut contents = Vec::new();
        file.read_to_end(&mut contents).map_err(|_| error)?;
        if contents != self.legacy_version.as_bytes() {
            return Err(error.into());
        }
        crate::windows_migration::LegacyImage::measure(&file).map_err(|_| error.into())
    }

    pub(super) fn migrate(
        &self,
        app: &Path,
        attached: bool,
        register: impl FnOnce() -> Result<(), String>,
    ) -> Result<Vec<String>, String> {
        crate::windows_migration::apply_to(
            &self.data,
            app,
            attached,
            || Ok(self.shell_folders()),
            Vec::new,
            |legacy| self.fixture_image(legacy),
            register,
        )
    }

    pub(super) fn shell_folders(&self) -> crate::windows_migration::ShellFolders {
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
            pinned: Some(directory("Pinned")),
            moved: Vec::new(),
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
            let warnings = self.migrate(&executable, before.attach_only, || {
                fs::write(
                    self.data.join("fixture-installed-apps"),
                    executable.as_os_str().as_encoded_bytes(),
                )
                .map_err(|error| error.to_string())
            })?;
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

pub(super) fn stage_fixture_runtime(runtime: &Path) {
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

fn sign_in_args(fixture: &Fixture) -> Vec<OsString> {
    let mut args = fixture.open_args();
    args.push("--start-in-tray".into());
    args
}

fn record_installed_apps(fixture: &Fixture, app: &Path) -> Result<(), String> {
    fs::write(
        fixture.data.join("fixture-installed-apps"),
        app.as_os_str().as_encoded_bytes(),
    )
    .map_err(|error| error.to_string())
}

#[test]
fn failed_registration_keeps_the_commit_and_defers_retirement() {
    let fixture = Fixture::new("Interrupted registration", "0.4.1", None);
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let args = fixture.open_args();
    let sign_in = sign_in_args(&fixture);
    fixture.write_link(&start, &args);
    fixture.write_link(&startup_link, &sign_in);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();

    // Installed apps is written after the commit, so its failure only warns.
    let warnings = fixture
        .migrate(&app, false, || {
            Err("fixture registration interrupted".into())
        })
        .unwrap();
    assert!(warnings.contains(&"fixture registration interrupted".to_owned()));
    assert!(startup::matches_existing_link(&start, &app, &args).unwrap());
    assert!(startup::matches_existing_link(&startup_link, &app, &sign_in).unwrap());
    assert!(fixture.monitor.exists(), "Installed apps may still name it");

    assert!(fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
    assert!(startup::matches_existing_link(&start, &app, &args).unwrap());
    assert!(!fixture.monitor.exists());
}

#[test]
fn locked_monitor_is_deferred_without_reinstating_a_later_sign_in_choice() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let fixture = Fixture::new("Locked retirement", "0.4.1", None);
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let sign_in = sign_in_args(&fixture);
    fixture.write_link(&startup_link, &sign_in);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&fixture.monitor)
        .unwrap();
    let warning = fixture.migrate(&app, false, || Ok(())).unwrap();
    assert!(
        warning
            .iter()
            .any(|warning| warning.contains(fixture.monitor.to_str().unwrap()))
    );
    assert!(fixture.monitor.exists());
    assert!(startup::matches_existing_link(&startup_link, &app, &sign_in).unwrap());
    startup::remove_matching_link(&startup_link, &app, &sign_in).unwrap();
    drop(locked);

    assert!(fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
    assert!(!fixture.monitor.exists());
    assert!(!startup_link.exists());
}

#[test]
fn an_unrelated_start_entry_skips_the_migration_before_any_change() {
    let fixture = Fixture::new("Conflicting entry", "0.2.1", None);
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let startup_link = fixture.link_path("Startup", "Render Bridge.lnk");
    let sign_in = sign_in_args(&fixture);
    fixture.write_link(&startup_link, &sign_in);
    fs::write(&start, b"an unrelated shortcut").unwrap();
    assert_skipped(
        &fixture,
        || Ok(fixture.shell_folders()),
        Vec::new,
        start.to_str().unwrap(),
    );
    assert_eq!(fs::read(&start).unwrap(), b"an unrelated shortcut");
    assert!(startup::matches_existing_link(&startup_link, &fixture.monitor, &sign_in).unwrap());
}

const SKIPPED: &str = "Render Bridge kept the old app layout.";

/// Every file and link under the fixture's scratch folder outside its
/// installations. A link or junction is listed, not followed.
fn shell_tree(fixture: &Fixture) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let installations = fixture.data.parent().unwrap();
    let mut found = BTreeMap::new();
    let mut folders = vec![fixture.scratch.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                found.insert(path, None);
            } else if kind.is_dir() {
                if path != installations {
                    folders.push(path);
                }
            } else {
                let bytes = fs::read(&path).unwrap();
                found.insert(path, Some(bytes));
            }
        }
    }
    found
}

/// One update in which the migration is skipped. It says so in one line,
/// changes no shortcut, writes no record and keeps the old app, and the
/// update itself goes on: the new runtime is active and Installed apps lists
/// the new app, as an update did before the migration existed.
fn assert_skipped(
    fixture: &Fixture,
    folders: impl Fn() -> Result<crate::windows_migration::ShellFolders, String>,
    others: impl FnOnce() -> Vec<PathBuf>,
    cause: &str,
) {
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let shell = shell_tree(fixture);
    let monitor = fs::read(&fixture.monitor).unwrap();
    let _lock = lock_install(&fixture.data).unwrap();
    let staging = tempfile::Builder::new()
        .prefix(RUNTIME_PREFIX)
        .tempdir_in(&fixture.data)
        .unwrap();
    stage_fixture_runtime(staging.path());
    let staged = staging.path().to_path_buf();
    let mut warnings = Vec::new();
    activate_windows_runtime(&fixture.data, staging, &fixture.settings, || {
        warnings = crate::windows_migration::apply_to(
            &fixture.data,
            &app,
            false,
            folders,
            others,
            |legacy| fixture.fixture_image(legacy),
            || record_installed_apps(fixture, &app),
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let line = &warnings[0];
    assert!(line.starts_with(SKIPPED), "{line}");
    assert!(line.contains(cause), "{line}");
    assert!(line.contains("\"Finish the move by hand\""), "{line}");
    assert_eq!(active_runtime(&fixture.data).unwrap(), staged);
    assert_eq!(shell_tree(fixture), shell, "a shortcut changed");
    assert!(
        !fixture
            .data
            .join("render-bridge-legacy-migration.json")
            .exists()
    );
    assert_eq!(fs::read(&fixture.monitor).unwrap(), monitor);
    assert!(shortcuts::legacy_monitor_marker(&fixture.data).exists());
    assert_eq!(
        fs::read(fixture.data.join("fixture-installed-apps")).unwrap(),
        app.as_os_str().as_encoded_bytes()
    );
}

/// Make `link` a junction to the folder `target`. Creating one needs no
/// privilege. The console window is suppressed.
pub(super) fn junction(link: &Path, target: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let shell = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
    let status = std::process::Command::new(shell)
        .raw_arg(format!(
            "/d /c mklink /J \"{}\" \"{}\"",
            link.display(),
            target.display()
        ))
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "could not link {}", link.display());
}

/// A 0.4.1 installation with Start, Gaming Mode and sign-in links.
fn linked_fixture(name: &str) -> Fixture {
    let fixture = Fixture::new(name, "0.4.1", None);
    let args = fixture.open_args();
    fixture.write_link(&fixture.link_path("Programs", "Render Bridge.lnk"), &args);
    fixture.write_link(
        &fixture.link_path("Desktop", "Render Bridge Gaming Mode.lnk"),
        &args,
    );
    fixture.write_link(
        &fixture.link_path("Startup", "Render Bridge.lnk"),
        &sign_in_args(&fixture),
    );
    fixture.shell_folders();
    fixture
}

#[test]
fn a_linked_shell_folder_skips_the_migration_before_any_change() {
    for name in ["Programs", "Desktop", "Startup", "Pinned"] {
        let fixture = linked_fixture(&format!("Linked {name}"));
        let folder = fixture.scratch.path().join(name);
        let target = fixture.scratch.path().join(format!("{name} target"));
        fs::rename(&folder, &target).unwrap();
        junction(&folder, &target);
        assert_skipped(
            &fixture,
            || Ok(fixture.shell_folders()),
            Vec::new,
            folder.to_str().unwrap(),
        );
    }

    // A folder inside a linked one, as a profile moved by a junction.
    let fixture = linked_fixture("Inside a linked folder");
    let profile = fixture.scratch.path().join("Profile");
    let target = fixture.scratch.path().join("Profile target");
    fs::create_dir(&target).unwrap();
    fs::rename(
        fixture.scratch.path().join("Desktop"),
        target.join("Desktop"),
    )
    .unwrap();
    junction(&profile, &target);
    let desktop = profile.join("Desktop");
    assert_skipped(
        &fixture,
        || {
            let mut folders = fixture.shell_folders();
            folders.desktop = desktop.clone();
            Ok(folders)
        },
        Vec::new,
        desktop.to_str().unwrap(),
    );

    // A symbolic link, where this account may create one.
    let fixture = linked_fixture("Symbolic Programs");
    let folder = fixture.scratch.path().join("Programs");
    let target = fixture.scratch.path().join("Programs target");
    fs::rename(&folder, &target).unwrap();
    match std::os::windows::fs::symlink_dir(&target, &folder) {
        Ok(()) => assert_skipped(
            &fixture,
            || Ok(fixture.shell_folders()),
            Vec::new,
            folder.to_str().unwrap(),
        ),
        Err(error) => eprintln!("Skipped the symbolic link case: {error}"),
    }
}

#[test]
fn a_folder_linked_during_the_switch_leaves_no_record_or_staged_link() {
    // The Programs case fails on its first staged link. The Desktop case
    // fails after the Start link was staged in Programs, which the rollback
    // must then remove.
    for name in ["Programs", "Desktop"] {
        let fixture = linked_fixture(&format!("Relinked {name}"));
        let app = shortcuts::install_current_app(&fixture.data).unwrap();
        let shell = shell_tree(&fixture);
        let folder = fixture.scratch.path().join(name);
        let target = fixture.scratch.path().join(format!("{name} target"));
        let _lock = lock_install(&fixture.data).unwrap();
        let previous = active_runtime(&fixture.data).unwrap();
        let staging = tempfile::Builder::new()
            .prefix(RUNTIME_PREFIX)
            .tempdir_in(&fixture.data)
            .unwrap();
        stage_fixture_runtime(staging.path());
        let error = activate_windows_runtime(&fixture.data, staging, &fixture.settings, || {
            crate::windows_migration::apply_to(
                &fixture.data,
                &app,
                false,
                || Ok(fixture.shell_folders()),
                Vec::new,
                |legacy| {
                    // The folder becomes a junction after it was checked.
                    fs::rename(&folder, &target).unwrap();
                    junction(&folder, &target);
                    fixture.fixture_image(legacy)
                },
                || panic!("registered without a commit"),
            )
            .map(drop)
        })
        .unwrap_err();
        assert!(error.contains(folder.to_str().unwrap()), "{error}");
        assert!(!error.contains("could not undo"), "{error}");
        assert_eq!(active_runtime(&fixture.data).unwrap(), previous);
        assert!(
            !fixture
                .data
                .join("render-bridge-legacy-migration.json")
                .exists(),
            "{name}: the record was kept"
        );
        fs::remove_dir(&folder).unwrap();
        fs::rename(&target, &folder).unwrap();
        assert_eq!(shell_tree(&fixture), shell, "{name}: a shortcut changed");
        assert!(fixture.monitor.exists());
    }
}

#[test]
fn another_old_installation_skips_the_migration() {
    // One that setup finds through Installed apps or its own folders.
    let fixture = linked_fixture("First of two");
    let other = fixture.data.with_file_name("Second of two");
    assert_skipped(
        &fixture,
        || Ok(fixture.shell_folders()),
        || vec![other.clone()],
        other.to_str().unwrap(),
    );

    // One whose Start entry replaced this installation's.
    let fixture = Fixture::new("Start opens another", "0.4.1", None);
    let second = Fixture::new("Owner of Start", "0.4.1", None);
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    second.write_link(&start, &second.open_args());
    fixture.write_link(
        &fixture.link_path("Desktop", "Render Bridge Gaming Mode.lnk"),
        &fixture.open_args(),
    );
    assert_skipped(
        &fixture,
        || Ok(fixture.shell_folders()),
        Vec::new,
        start.to_str().unwrap(),
    );
}

#[test]
fn a_redirected_or_network_shell_folder_skips_the_migration() {
    // Redirected away from its usual place by a policy.
    let fixture = linked_fixture("Redirected Desktop");
    let desktop = fixture.shell_folders().desktop;
    assert_skipped(
        &fixture,
        || {
            let mut folders = fixture.shell_folders();
            folders.moved = vec![folders.desktop.clone()];
            Ok(folders)
        },
        Vec::new,
        desktop.to_str().unwrap(),
    );

    // A network profile. The share is never opened: the path alone decides.
    let fixture = linked_fixture("Network profile");
    let share = Path::new(r"\\fixture-host\profile");
    let programs = share.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs");
    assert_skipped(
        &fixture,
        || {
            let mut folders = fixture.shell_folders();
            folders.programs = programs.clone();
            folders.desktop = share.join("Desktop");
            folders.moved = vec![folders.programs.clone(), folders.desktop.clone()];
            Ok(folders)
        },
        || panic!("looked for installations in an unsupported profile"),
        programs.to_str().unwrap(),
    );
}

#[test]
fn a_cloud_backed_desktop_skips_the_migration() {
    // OneDrive backup moves the Desktop into the OneDrive folder.
    let fixture = linked_fixture("Cloud Desktop");
    let desktop = fixture.scratch.path().join("OneDrive").join("Desktop");
    fs::create_dir_all(&desktop).unwrap();
    fs::rename(
        fixture.link_path("Desktop", "Render Bridge Gaming Mode.lnk"),
        desktop.join("Render Bridge Gaming Mode.lnk"),
    )
    .unwrap();
    assert_skipped(
        &fixture,
        || {
            let mut folders = fixture.shell_folders();
            folders.desktop = desktop.clone();
            folders.moved = vec![desktop.clone()];
            Ok(folders)
        },
        || panic!("looked for installations in an unsupported profile"),
        desktop.to_str().unwrap(),
    );
}

#[test]
fn an_odd_shortcut_file_skips_the_migration_before_any_change() {
    let odd: [(&str, &str, &dyn Fn(&Path)); 3] = [
        ("Programs", r"Tools\Nested\Damaged.lnk", &|path| {
            fs::write(path, b"not a shell link").unwrap()
        }),
        ("Desktop", "Oversized.lnk", &|path| {
            fs::write(path, vec![0; 256 * 1024]).unwrap()
        }),
        ("Startup", "Linked.lnk", &|path| {
            let elsewhere = path.with_file_name("Elsewhere.lnk.target");
            fs::write(&elsewhere, b"elsewhere").unwrap();
            if let Err(error) = std::os::windows::fs::symlink_file(&elsewhere, path) {
                eprintln!("Used a damaged file for the linked shortcut case: {error}");
                fs::write(path, b"not a shell link").unwrap();
            }
        }),
    ];
    for (folder, name, write) in odd {
        let fixture = linked_fixture(&format!("Odd {folder}"));
        let path = fixture.link_path(folder, name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        write(&path);
        assert_skipped(
            &fixture,
            || Ok(fixture.shell_folders()),
            Vec::new,
            path.to_str().unwrap(),
        );
    }

    // A linked folder inside Programs cannot be searched without following it.
    let fixture = linked_fixture("Linked Programs subfolder");
    let target = fixture.scratch.path().join("Tools elsewhere");
    fs::create_dir(&target).unwrap();
    let nested = fixture
        .link_path("Programs", "placeholder")
        .with_file_name("Tools");
    junction(&nested, &target);
    assert_skipped(
        &fixture,
        || Ok(fixture.shell_folders()),
        Vec::new,
        nested.to_str().unwrap(),
    );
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
    let result = fixture.migrate(&app, true, || {
        panic!("registered before securing the legacy sign-in link")
    });
    assert!(result.is_err());
    assert!(dedicated.exists());
    assert!(!folders.startup.join("Render Bridge.lnk").exists());
    assert!(!folders.programs.join("Render Bridge.lnk").exists());
    assert_eq!(fs::read_dir(&folders.startup).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&folders.programs).unwrap().count(), 0);
    drop(lock);
    assert!(fixture.migrate(&app, true, || Ok(())).unwrap().is_empty());
    assert!(!dedicated.exists());
    assert!(folders.startup.join("Render Bridge.lnk").exists());
}

#[test]
fn retirement_keeps_an_unrelated_file_at_the_old_monitor_name() {
    let fixture = Fixture::new("Replaced retired image", "0.4.1", None);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    assert!(
        shortcuts::legacy_monitor_image(&fixture.monitor).is_err(),
        "plain fixture bytes cannot prove production identity"
    );
    let verified = fixture.data.join("fixture-original-monitor.exe");
    let content = b"other executable";
    let warnings = fixture
        .migrate(&app, false, || {
            fs::rename(&fixture.monitor, &verified).map_err(|error| error.to_string())?;
            fs::write(&fixture.monitor, content).map_err(|error| error.to_string())
        })
        .unwrap();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains(fixture.monitor.to_str().unwrap()))
    );
    assert_eq!(fs::read(&fixture.monitor).unwrap(), content);
    assert!(verified.exists());
}

/// Rewrite the old executable through its own file, which keeps its Windows
/// file ID, after the migration recorded it.
fn rewrite_in_place(path: &Path, contents: &[u8]) -> Result<(), String> {
    use std::io::Write;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(contents).map_err(|error| error.to_string())
}

#[test]
fn retirement_keeps_an_old_executable_rewritten_in_place() {
    for (case, contents) in [
        ("same size", b"0.4.9".as_slice()),
        ("other size", b"a longer rewritten image".as_slice()),
    ] {
        let fixture = Fixture::new(case, "0.4.1", None);
        let app = shortcuts::install_current_app(&fixture.data).unwrap();
        let identity = || {
            use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
            crate::setup_cleanup::Identity::read(
                &crate::app_image::open_image(&fixture.monitor, FILE_SHARE_READ.0).unwrap(),
            )
            .unwrap()
        };
        let original = identity();
        let warnings = fixture
            .migrate(&app, false, || rewrite_in_place(&fixture.monitor, contents))
            .unwrap();
        assert_eq!(identity(), original, "{case}: the rewrite kept the file ID");
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains(fixture.monitor.to_str().unwrap())),
            "{case}: {warnings:?}"
        );
        assert_eq!(fs::read(&fixture.monitor).unwrap(), contents, "{case}");
        // A later run still refuses the changed bytes.
        assert!(!fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
        assert_eq!(fs::read(&fixture.monitor).unwrap(), contents, "{case}");
    }
}

#[test]
fn an_unavailable_desktop_after_the_commit_keeps_the_new_runtime_and_entries() {
    use std::cell::Cell;

    let fixture = Fixture::new("Desktop offline", "0.4.1", None);
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let gaming = fixture.link_path("Desktop", "Render Bridge Gaming Mode.lnk");
    let args = fixture.open_args();
    fixture.write_link(&start, &args);
    fixture.write_link(&gaming, &args);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let _lock = lock_install(&fixture.data).unwrap();
    let staging = tempfile::Builder::new()
        .prefix(RUNTIME_PREFIX)
        .tempdir_in(&fixture.data)
        .unwrap();
    stage_fixture_runtime(staging.path());
    let staged = staging.path().to_path_buf();
    let lookups = Cell::new(0);
    let mut warnings = Vec::new();
    activate_windows_runtime(&fixture.data, staging, &fixture.settings, || {
        warnings = crate::windows_migration::apply_to(
            &fixture.data,
            &app,
            false,
            || {
                lookups.set(lookups.get() + 1);
                if lookups.get() > 1 {
                    // The Desktop folder went offline after the links switched.
                    return Err("Could not locate the Windows shortcut folders.".into());
                }
                Ok(fixture.shell_folders())
            },
            Vec::new,
            |legacy| fixture.fixture_image(legacy),
            || record_installed_apps(&fixture, &app),
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(active_runtime(&fixture.data).unwrap(), staged);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("shortcut folders"))
    );
    assert!(startup::matches_existing_link(&start, &app, &args).unwrap());
    assert!(startup::matches_existing_link(&gaming, &app, &args).unwrap());
    assert!(fixture.monitor.exists());

    // A Desktop folder that cannot be listed also defers retirement.
    let deferred = crate::windows_migration::apply_to(
        &fixture.data,
        &app,
        false,
        || {
            let mut folders = fixture.shell_folders();
            folders.desktop = fixture.scratch.path().join("Desktop offline");
            Ok(folders)
        },
        || panic!("the committed migration does not look for installations"),
        |_| panic!("the committed migration does not measure again"),
        || Ok(()),
    )
    .unwrap();
    assert!(
        deferred
            .iter()
            .any(|warning| warning.contains("Desktop offline")),
        "{deferred:?}"
    );
    assert!(fixture.monitor.exists());

    assert!(fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
    assert!(!fixture.monitor.exists());
}

#[test]
fn remaining_links_in_subfolders_and_taskbar_pins_defer_retirement() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new("Remaining links", "0.4.1", None);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let nested = fixture
        .link_path("Programs", "placeholder")
        .with_file_name("Tools")
        .join("Render Bridge (old).lnk");
    fs::create_dir_all(nested.parent().unwrap()).unwrap();
    fixture.write_link(&nested, &[]);
    let pin = fixture.link_path("Pinned", "Render Bridge.lnk");
    fixture.write_link(&pin, &fixture.open_args());

    for remaining in [&nested, &pin] {
        let warnings = fixture.migrate(&app, false, || Ok(())).unwrap();
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains(remaining.to_str().unwrap())),
            "{warnings:?}"
        );
        assert!(fixture.monitor.exists());
        fs::remove_file(remaining).unwrap();
    }

    // A shortcut that cannot be read might still point at the old monitor.
    let unrelated = fixture.link_path("Desktop", "Unrelated.lnk");
    shortcuts::write_windows_link(&unrelated, &app, &fixture.data, "", "").unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&unrelated)
        .unwrap();
    assert!(!fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
    assert!(fixture.monitor.exists());
    drop(locked);

    // A shortcut file that is not a plain shell link might still start it:
    // one that does not parse, one too large to be a link, and, where this
    // account may create symbolic links, a linked shortcut and a linked
    // Programs folder holding one. Each is checked alone, since the first
    // one found defers retirement.
    let defers = |path: &Path| {
        let warnings = fixture.migrate(&app, false, || Ok(())).unwrap();
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains(path.to_str().unwrap())),
            "{}: {warnings:?}",
            path.display()
        );
        assert!(fixture.monitor.exists(), "{}", path.display());
    };
    let corrupt = fixture.link_path("Desktop", "Corrupt.lnk");
    fs::write(&corrupt, b"not a shell link").unwrap();
    defers(&corrupt);
    fs::remove_file(&corrupt).unwrap();
    let oversized = fixture.link_path("Startup", "Oversized.lnk");
    fs::write(&oversized, vec![0; 256 * 1024]).unwrap();
    defers(&oversized);
    fs::remove_file(&oversized).unwrap();
    let elsewhere = fixture.link_path("Elsewhere", "Render Bridge.lnk");
    fixture.write_link(&elsewhere, &fixture.open_args());
    let linked = fixture.link_path("Desktop", "Linked.lnk");
    match std::os::windows::fs::symlink_file(&elsewhere, &linked) {
        Ok(()) => {
            defers(&linked);
            fs::remove_file(&linked).unwrap();
            let folder = fixture
                .link_path("Programs", "placeholder")
                .with_file_name("Linked folder");
            std::os::windows::fs::symlink_dir(elsewhere.parent().unwrap(), &folder).unwrap();
            defers(&folder);
            fs::remove_dir(&folder).unwrap();
        }
        Err(error) => eprintln!("Skipped the linked shortcut cases: {error}"),
    }
    assert!(elsewhere.exists());

    assert!(fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
    assert!(!fixture.monitor.exists());
    assert!(unrelated.exists());
}

#[test]
fn an_older_setup_over_a_migrated_folder_migrates_again() {
    let fixture = Fixture::new("Reinstalled", "0.4.1", None);
    let start = fixture.link_path("Programs", "Render Bridge.lnk");
    let args = fixture.open_args();
    fixture.write_link(&start, &args);
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    assert!(fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
    assert!(!fixture.monitor.exists());

    // An older setup recreates its monitor and points Start back at it.
    fs::create_dir_all(fixture.monitor.parent().unwrap()).unwrap();
    fs::write(&fixture.monitor, "0.4.1").unwrap();
    fs::write(
        shortcuts::legacy_monitor_marker(&fixture.data),
        b"Render Bridge monitor directory v1\n",
    )
    .unwrap();
    fs::remove_file(&start).unwrap();
    fixture.write_link(&start, &args);

    assert!(fixture.migrate(&app, false, || Ok(())).unwrap().is_empty());
    assert!(startup::matches_existing_link(&start, &app, &args).unwrap());
    assert!(!fixture.monitor.exists());
}

/// A shell link file built from its documented layout: a header with
/// `flags`, an optional ID list, and the given extra data blocks.
fn raw_link(flags: u32, id_list: &[u8], extra: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(0x4C_u32.to_le_bytes());
    // CLSID_ShellLink, 00021401-0000-0000-C000-000000000046.
    bytes.extend([
        0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ]);
    bytes.extend(flags.to_le_bytes());
    bytes.extend([0; 4 + 8 * 3 + 4 + 4]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 2 + 2 + 4 + 4]);
    if !id_list.is_empty() {
        bytes.extend((id_list.len() as u16).to_le_bytes());
        bytes.extend(id_list);
    }
    bytes.extend(extra);
    bytes.extend(0_u32.to_le_bytes());
    bytes
}

/// A link to This PC, a shell folder with no file target, as Windows keeps
/// in Start menu and taskbar shortcuts to File Explorer or Control Panel.
fn namespace_link() -> Vec<u8> {
    let mut item = vec![0x14, 0x00, 0x1F, 0x50];
    // CLSID of This PC, 20D04FE0-3AEA-1069-A2D8-08002B30309D.
    item.extend([
        0xE0, 0x4F, 0xD0, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD8, 0x08, 0x00, 0x2B, 0x30, 0x30,
        0x9D,
    ]);
    item.extend([0, 0]);
    // HasLinkTargetIDList and IsUnicode.
    raw_link(0x81, &item, &[])
}

/// An installer-advertised link: a Windows Installer descriptor and no path.
fn advertised_link() -> Vec<u8> {
    let descriptor = "w_1q4G]E-@0!Cm2a9Ff>FixtureFeature>?ePj'n`}!2{2z9?TpO(s";
    let mut block = Vec::new();
    block.extend(0x314_u32.to_le_bytes());
    block.extend(0xA000_0006_u32.to_le_bytes());
    let mut ansi = descriptor.as_bytes().to_vec();
    ansi.resize(260, 0);
    block.extend(ansi);
    let mut wide: Vec<u8> = descriptor
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    wide.resize(520, 0);
    block.extend(wide);
    // HasDarwinID and IsUnicode.
    raw_link(0x1080, &[], &block)
}

#[test]
fn shortcuts_without_a_file_target_do_not_skip_the_migration() {
    // Windows keeps such links in Start menu folders and taskbar pins.
    let fixture = linked_fixture("Target-less shortcuts");
    let tools = fixture
        .link_path("Programs", "placeholder")
        .with_file_name("System Tools");
    fs::create_dir(&tools).unwrap();
    let kept = [
        (tools.join("This PC.lnk"), namespace_link()),
        (tools.join("Advertised.lnk"), advertised_link()),
        (
            fixture.link_path("Pinned", "File Explorer.lnk"),
            namespace_link(),
        ),
    ];
    for (path, bytes) in &kept {
        fs::write(path, bytes).unwrap();
        assert!(matches!(
            startup::read_entry(path).unwrap(),
            startup::Entry::Link(_)
        ));
    }
    let app = shortcuts::install_current_app(&fixture.data).unwrap();
    let warnings = fixture.migrate(&app, false, || Ok(())).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(!fixture.monitor.exists());
    for (path, bytes) in &kept {
        assert_eq!(&fs::read(path).unwrap(), bytes);
    }
}
