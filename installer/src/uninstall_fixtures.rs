use super::*;
use crate::app_registration;
use crate::windows_migration::{LEGACY_STARTUP, legacy_startup_args, open_args};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW,
};
use windows::core::HSTRING;

struct Registry(String);

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str())) };
    }
}

impl Registry {
    fn value(&self, data: &Path, name: &str) -> String {
        let path = HSTRING::from(app_registration::key_path_in(&self.0, data));
        let mut buffer = [0u16; 1024];
        let mut size = size_of_val(&buffer) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &path,
                &HSTRING::from(name),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        String::from_utf16(&buffer[..(size as usize / 2 - 1)]).unwrap()
    }
}

struct Fixture {
    registry: Registry,
    _profile: tempfile::TempDir,
    data: PathBuf,
    app: PathBuf,
    runtime: PathBuf,
    folders: [PathBuf; 3],
    user_files: Vec<PathBuf>,
}

impl Fixture {
    fn install() -> Self {
        let profile = tempfile::Builder::new()
            .prefix("rb-uninstall-")
            .tempdir()
            .unwrap();
        let registry = Registry(format!(
            r"Software\BlackRune.RenderBridge.Test.{}",
            profile.path().file_name().unwrap().to_str().unwrap()
        ));
        let folders = ["Programs", "Desktop", "Startup"].map(|name| profile.path().join(name));
        for folder in &folders {
            fs::create_dir(folder).unwrap();
        }
        let data = profile.path().join("Render Bridge, Fixture");
        let runtime = data.join("app-uninstall");
        fs::create_dir_all(runtime.join(".venv")).unwrap();
        fs::write(runtime.join("comfy_mcp_server.py"), "inert engine").unwrap();
        fs::write(runtime.join(".venv/installed-package"), "owned").unwrap();
        mark_install(&data).unwrap();
        mark_runtime(&runtime).unwrap();
        let app = shortcuts::install_current_app(&data).unwrap();
        app_registration::register_in(&registry.0, &data, &app).unwrap();
        let [programs, _, startup] = &folders;
        let _apartment = shortcuts::ComApartment::initialize().unwrap();
        for (path, args) in [
            (programs.join("Render Bridge.lnk"), open_args(&data, false)),
            (startup.join("Render Bridge.lnk"), open_args(&data, true)),
            (startup.join(LEGACY_STARTUP), legacy_startup_args(&data)),
        ] {
            let args = args
                .iter()
                .map(|arg| shortcuts::windows_argument(arg.to_str().unwrap()))
                .collect::<Vec<_>>()
                .join(" ");
            shortcuts::write_windows_link(&path, &app, &data, &args, "Render Bridge fixture")
                .unwrap();
        }
        let user_files = [
            data.join("models/model.safetensors"),
            data.join("output/image.png"),
            data.join("pipelines/workflow.json"),
            profile.path().join("ComfyUI/output/image.png"),
            profile.path().join("ComfyUI/models/model.safetensors"),
            profile.path().join("ComfyUI/workflows/workflow.json"),
            runtime.join(".venv/custom-configuration"),
        ]
        .into_iter()
        .collect::<Vec<_>>();
        for file in &user_files {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "keep").unwrap();
        }
        for path in [
            data.join("settings.json"),
            data.join("server.json"),
            data.join("mcp-port"),
            runtime.join("settings.json"),
            data.join("crash-logs/desktop.json"),
            data.join("crash-logs/server.json"),
            data.join("crash-logs/user-notes.json"),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "fixture preferences").unwrap();
        }
        Self {
            registry,
            _profile: profile,
            data,
            app,
            runtime,
            folders,
            user_files,
        }
    }

    fn uninstall(&self, delete_preferences: bool) -> Result<(), String> {
        let _apartment = shortcuts::ComApartment::initialize().unwrap();
        uninstall_with(
            &self.data,
            delete_preferences,
            &self.registry.0,
            |data, executables| {
                shortcuts::monitor_links_for_removal_in(
                    data,
                    executables,
                    self.folders.each_ref().map(|folder| Some(folder.as_path())),
                )
            },
        )
    }

    fn check_removed(&self, delete_preferences: bool) {
        assert!(!self.app.exists());
        assert!(!self.runtime.join("comfy_mcp_server.py").exists());
        assert!(!self.runtime.join(".venv/installed-package").exists());
        assert!(!app_registration::check_unregister_in(&self.registry.0, &self.data).unwrap());
        assert!(!self.folders[0].join("Render Bridge.lnk").exists());
        assert!(!self.folders[2].join("Render Bridge.lnk").exists());
        assert!(!self.folders[2].join(LEGACY_STARTUP).exists());
        for file in &self.user_files {
            assert_eq!(fs::read(file).unwrap(), b"keep");
        }
        for path in [
            self.data.join("settings.json"),
            self.data.join("server.json"),
            self.data.join("mcp-port"),
            self.runtime.join("settings.json"),
            self.data.join("crash-logs/desktop.json"),
            self.data.join("crash-logs/server.json"),
        ] {
            assert_eq!(path.exists(), !delete_preferences, "{}", path.display());
        }
        assert!(self.data.join("crash-logs/user-notes.json").exists());
    }
}

#[test]
fn isolated_install_and_remove_twice() {
    for delete_preferences in [false, true] {
        let fixture = Fixture::install();
        let entry = |name| fixture.registry.value(&fixture.data, name);
        assert_eq!(entry("DisplayName"), "Render Bridge");
        assert_eq!(entry("DisplayVersion"), env!("CARGO_PKG_VERSION"));
        assert_eq!(entry("Publisher"), "BlackRune LLC");
        assert_eq!(entry("InstallLocation"), fixture.data.to_str().unwrap());
        let app = shortcuts::windows_argument(fixture.app.to_str().unwrap());
        let data = shortcuts::windows_argument(fixture.data.to_str().unwrap());
        assert_eq!(entry("DisplayIcon"), format!("{app},0"));
        assert_eq!(
            entry("UninstallString"),
            format!("{app} --uninstall --data-dir {data}")
        );
        // A blocked runtime file must leave the registration, links and image in place.
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(fixture.runtime.join(".venv/installed-package"))
            .unwrap();
        assert!(fixture.uninstall(delete_preferences).is_err());
        assert_eq!(entry("DisplayName"), "Render Bridge");
        assert!(fixture.app.exists());
        assert!(fixture.folders[0].join("Render Bridge.lnk").exists());
        assert!(fixture.data.join("settings.json").exists());
        drop(locked);
        for _ in 0..2 {
            fixture.uninstall(delete_preferences).unwrap();
            fixture.check_removed(delete_preferences);
        }
    }
}

#[test]
#[ignore = "launch through tools/test-uninstall.ps1 on a private Windows desktop"]
fn remove_while_app_and_engine_are_running() {
    let fixture = Fixture::install();
    let mut app = setup::quiet_command(&fixture.app)
        .args(["--ignored", "--exact", "uninstall::fixtures::app_process"])
        .env("RB_UNINSTALL_APP_FIXTURE", &fixture.data)
        .spawn()
        .unwrap();
    let result = std::panic::catch_unwind(|| {
        let ready = fixture.data.join("test-app-ready");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !ready.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "fixture app did not start"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        fixture.uninstall(true).unwrap();
    });
    if result.is_err() {
        let _ = app.kill();
    }
    let status = app.wait().unwrap();
    drop(app);
    result.unwrap();
    assert!(status.success());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while fixture.app.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    fixture.check_removed(true);
}

#[test]
#[ignore = "child of the isolated uninstall fixture"]
fn app_process() {
    let Some(directory) = std::env::var_os("RB_UNINSTALL_APP_FIXTURE") else {
        return;
    };
    let directory = PathBuf::from(directory);
    let ctx = eframe::egui::Context::default();
    let mut app = crate::Installer::new(
        &ctx,
        crate::LaunchMode::Controls {
            target: crate::MonitorTarget::Installation(directory.clone()),
            start_hidden: true,
            start_server: false,
        },
    );
    let mut command = setup::quiet_command(std::env::current_exe().unwrap());
    command.args([
        "--ignored",
        "--exact",
        "uninstall::fixtures::engine_process",
    ]);
    let mut process = crate::server_lifecycle::OwnedProcess::spawn(&mut command).unwrap();
    assert!(process.is_running());
    app.comfy_process = Some(crate::TrackedServer {
        process,
        backend: String::new(),
        mcp_url: String::new(),
    });
    crate::tray::receive_uninstall_in_fixture(
        &crate::installation_tray_key(&directory),
        ctx.clone(),
        || {
            fs::write(directory.join("test-app-ready"), []).unwrap();
        },
    )
    .unwrap();
    crate::quit::Quit::uninstall(&mut app, &ctx);
    assert!(app.quit.closing());
    assert!(!app.comfy_process.as_mut().unwrap().process.is_running());
}

#[test]
#[ignore = "inert child of the isolated uninstall fixture"]
fn engine_process() {
    if std::env::var_os("RB_UNINSTALL_APP_FIXTURE").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
}
