use crate::setup::{Installed, venv_python};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

#[cfg(windows)]
const MONITOR_LINK_NAME: &str = "Render Bridge.lnk";
#[cfg(windows)]
const DESKTOP_LINK_NAME: &str = "Render Bridge Gaming Mode.lnk";
#[cfg(windows)]
pub(crate) const MONITOR_DIR: &str = "monitor";
#[cfg(windows)]
const MONITOR_EXECUTABLE: &str = "RenderBridgeMonitor.exe";

/// Where setup installs the app for the installation in `data`.
#[cfg(windows)]
pub(crate) fn monitor_executable(data: &Path) -> PathBuf {
    data.join(MONITOR_DIR).join(MONITOR_EXECUTABLE)
}
#[cfg(windows)]
const MONITOR_OWNER: &str = "render-bridge-monitor.owner";
#[cfg(windows)]
const MONITOR_OWNER_CONTENTS: &[u8] = b"Render Bridge monitor directory v1\n";
#[cfg(windows)]
const MONITOR_CONFLICT: &str = "Existing files in the Render Bridge monitor location could not be verified. The files were kept.";

pub fn create_gaming_shortcut(installed: &Installed) -> Result<PathBuf, String> {
    let app_dir = &installed.app_dir;
    let data_dir = &installed.data_dir;
    let python = venv_python(app_dir);
    let launcher = app_dir.join("setup_render_bridge.py");
    if !python.is_file() || !launcher.is_file() {
        return Err(
            "Finish installing Render Bridge before creating its Gaming Mode shortcut.".into(),
        );
    }
    #[cfg(windows)]
    {
        let executable = installed_or_legacy_app(data_dir)?;
        create_native_shortcut(
            data_dir,
            &[
                path_text(&executable)?,
                "--job-monitor",
                "--data-dir",
                path_text(data_dir)?,
            ],
        )
    }
    #[cfg(not(windows))]
    {
        let source = std::env::current_exe()
            .map_err(|_| "The running Render Bridge app could not be located.")?;
        stage_monitor(app_dir, data_dir, &source, create_native_shortcut)
    }
}

#[cfg(any(not(windows), test))]
fn stage_monitor(
    app_dir: &Path,
    data_dir: &Path,
    source: &Path,
    create_shortcut: impl FnOnce(&Path, &[&str]) -> Result<PathBuf, String>,
) -> Result<PathBuf, String> {
    let state = path_text(data_dir)?;
    let stage_error = "The Render Bridge controls could not be copied into this installation.";
    let staging = tempfile::Builder::new()
        .prefix("controls-")
        .tempdir_in(app_dir)
        .map_err(|_| stage_error)?;
    let executable = staging.path().join(format!(
        "render-bridge-controls{}",
        std::env::consts::EXE_SUFFIX
    ));
    std::fs::copy(source, &executable).map_err(|_| stage_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| stage_error)?;
    }
    let command = [
        path_text(&executable)?,
        "--job-monitor",
        "--data-dir",
        state,
    ];
    let shortcut = create_shortcut(app_dir, &command)?;
    // A saved shortcut owns this copy. Failure leaves the previous shortcut
    // untouched and drops the newly staged directory.
    let _ = staging.keep();
    Ok(shortcut)
}

#[cfg(windows)]
pub fn create_monitor_shortcut(installed: &Installed) -> Result<PathBuf, String> {
    use windows::Win32::UI::Shell::FOLDERID_Programs;

    let programs = windows_known_folder(
        &FOLDERID_Programs,
        "The current user's Windows app menu could not be located.",
    )?;
    let executable = installed_or_legacy_app(&installed.data_dir)?;
    app_menu_link_at(&programs, &installed.data_dir, &executable)
}

#[cfg(windows)]
pub fn open_monitor(installed: &Installed) -> Result<(), String> {
    launch_monitor(installed, None)
}

#[cfg(windows)]
pub fn start_monitor(installed: &Installed) -> Result<(), String> {
    launch_monitor(installed, Some("--start-bridge-in-tray"))
}

#[cfg(windows)]
fn launch_monitor(installed: &Installed, option: Option<&str>) -> Result<(), String> {
    let executable = installed_or_legacy_app(&installed.data_dir)?;
    crate::setup::quiet_command(&executable)
        .args(["--job-monitor", "--data-dir"])
        .arg(&installed.data_dir)
        .args(option)
        .current_dir(&installed.data_dir)
        .spawn()
        .map_err(|_| "Could not open Render Bridge. Try again from setup.".to_owned())?;
    Ok(())
}

#[cfg(windows)]
pub(crate) fn installed_or_legacy_app(data: &Path) -> Result<PathBuf, String> {
    crate::app_image::installed(data).or_else(|_| existing_monitor_executable(data))
}

#[cfg(windows)]
pub(crate) fn install_current_app(data: &Path) -> Result<PathBuf, String> {
    let source = std::env::current_exe()
        .map_err(|_| "The running Render Bridge app could not be located.")?;
    crate::app_image::install(data, &source)
}

#[cfg(windows)]
pub(crate) fn existing_monitor_executable(data: &Path) -> Result<PathBuf, String> {
    if !data.is_absolute() {
        return Err(MONITOR_CONFLICT.into());
    }
    let directory = data.join(MONITOR_DIR);
    verify_monitor_directory(&directory)?;
    let executable = directory.join(MONITOR_EXECUTABLE);
    let metadata = std::fs::symlink_metadata(&executable).map_err(|_| MONITOR_CONFLICT)?;
    if !metadata.is_file() || is_reparse(&metadata) {
        return Err(MONITOR_CONFLICT.into());
    }
    Ok(executable)
}

#[cfg(windows)]
pub(crate) fn legacy_monitor_identity(
    path: &Path,
) -> Result<crate::setup_cleanup::Identity, String> {
    use windows::Win32::Storage::FileSystem::{
        FILE_SHARE_READ, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    use windows::core::HSTRING;

    let error = || {
        format!(
            "Could not verify the old Render Bridge executable at {}. The file was kept.",
            path.display()
        )
    };
    // Keep the path pinned while Version.dll reads its metadata.
    let file = crate::app_image::open_image(path, FILE_SHARE_READ.0).map_err(|_| error())?;
    let identity = crate::setup_cleanup::Identity::read(&file).map_err(|_| error())?;
    let path = HSTRING::from(path.as_os_str());
    // The path is an absolute, verified local executable path.
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 || size > 64 * 1024 {
        return Err(error());
    }
    let mut resource = vec![0_u32; (size as usize).div_ceil(4)];
    // The aligned buffer owns at least size bytes for both calls.
    unsafe { GetFileVersionInfoW(&path, None, size, resource.as_mut_ptr().cast()) }
        .map_err(|_| error())?;
    let read = |field| {
        let field = HSTRING::from(format!(r"\StringFileInfo\040904B0\{field}"));
        let mut pointer = std::ptr::null_mut();
        let mut count = 0;
        // Windows returns a UTF-16 string inside the owned resource data.
        let found =
            unsafe { VerQueryValueW(resource.as_ptr().cast(), &field, &mut pointer, &mut count) };
        let offset = (pointer as usize).checked_sub(resource.as_ptr() as usize)?;
        if !found.as_bool()
            || count == 0
            || offset % 2 != 0
            || offset.checked_add(count as usize * 2)? > size as usize
        {
            return None;
        }
        let units = unsafe { std::slice::from_raw_parts(pointer.cast::<u16>(), count as usize) };
        Some(
            String::from_utf16_lossy(units)
                .trim_end_matches('\0')
                .to_owned(),
        )
    };
    let company = read("CompanyName");
    let product = read("ProductName");
    let version = read("ProductVersion").ok_or_else(error)?;
    let mut components = version.split('.').map(str::parse::<u32>);
    let major = components.next();
    let minor = components.next();
    let patch = components.next();
    let name = read("OriginalFilename");
    let description = read("FileDescription");
    let legacy = match (major, minor, patch, components.next()) {
        (Some(Ok(0)), Some(Ok(2)), Some(Ok(0 | 1)), None) => {
            name.as_deref() == Some("RenderBridgeSetup.exe")
                && description.as_deref() == Some("Render Bridge Setup")
        }
        (Some(Ok(0)), Some(Ok(3 | 4)), Some(Ok(_)), None) => {
            name.as_deref() == Some("RenderBridgeMonitor.exe")
                && description.as_deref() == Some("Render Bridge")
        }
        _ => false,
    };
    if company.as_deref() != Some("BlackRune LLC")
        || product.as_deref() != Some("Render Bridge")
        || !legacy
    {
        return Err(error());
    }
    Ok(identity)
}

#[cfg(windows)]
pub(crate) fn legacy_monitor_marker(data: &Path) -> PathBuf {
    data.join(MONITOR_DIR).join(MONITOR_OWNER)
}

#[cfg(windows)]
pub(crate) fn retire_legacy_monitor(
    data: &Path,
    expected: &crate::setup_cleanup::Identity,
) -> Result<(), String> {
    use std::fs::{self, OpenOptions};
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Foundation::{ERROR_DIR_NOT_EMPTY, GENERIC_READ};
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    };

    let executable = monitor_executable(data);
    let owner = legacy_monitor_marker(data);
    let folder = data.join(MONITOR_DIR);
    let retained = || {
        format!(
            "The old Render Bridge monitor was kept at {}. Close it and run setup again.",
            executable.display()
        )
    };
    let missing = |path: &Path| {
        matches!(
            fs::symlink_metadata(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound
        )
    };
    if missing(&owner) && missing(&executable) {
        return Ok(());
    }

    let _data = crate::uninstall::pin_install_directories(data)?;
    verify_monitor_directory(&folder)?;
    let open = |path: &Path, flags: u32| {
        OpenOptions::new()
            .access_mode(GENERIC_READ.0 | DELETE.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | flags)
            .open(path)
    };
    let directory = open(&folder, FILE_FLAG_BACKUP_SEMANTICS.0).map_err(|_| retained())?;
    if !directory
        .metadata()
        .is_ok_and(|entry| entry.is_dir() && !is_reparse(&entry))
    {
        return Err(retained());
    }
    let marker = open(&owner, 0).map_err(|_| retained())?;
    crate::setup_cleanup::Identity::read(&marker).map_err(|_| retained())?;
    let mut stamp = Vec::new();
    (&marker)
        .take((MONITOR_OWNER_CONTENTS.len() + 1) as u64)
        .read_to_end(&mut stamp)
        .map_err(|_| retained())?;
    if stamp != MONITOR_OWNER_CONTENTS {
        return Err(retained());
    }
    match open(&executable, 0) {
        Ok(file) => {
            if crate::setup_cleanup::Identity::read(&file).map_err(|_| retained())? != *expected {
                return Err(retained());
            }
            crate::setup_cleanup::delete_staged_image(&file).map_err(|_| retained())?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(retained()),
    }
    startup_delete(&marker).map_err(|_| retained())?;
    drop(marker);
    match startup_delete(&directory) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == ERROR_DIR_NOT_EMPTY.to_hresult() => Ok(()),
        Err(_) => Err(retained()),
    }
}

#[cfg(windows)]
use crate::startup::delete_by_handle as startup_delete;

#[cfg(windows)]
pub(crate) fn remove_monitor_links(data: &Path, executable: &Path) -> Result<(), String> {
    use std::ffi::OsString;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_Startup};

    let mut arguments = vec![
        OsString::from("--job-monitor"),
        OsString::from("--data-dir"),
        data.as_os_str().to_owned(),
    ];
    for (folder, name, starts_hidden) in [
        (FOLDERID_Programs, MONITOR_LINK_NAME, false),
        (FOLDERID_Desktop, DESKTOP_LINK_NAME, false),
        (FOLDERID_Startup, MONITOR_LINK_NAME, true),
    ] {
        let Ok(folder) =
            windows_known_folder(&folder, "The per-user shortcut folder is unavailable.")
        else {
            continue;
        };
        let Ok(_parents) = crate::uninstall::pin_local_directories(&folder) else {
            continue;
        };
        if starts_hidden {
            arguments.push(OsString::from("--start-in-tray"));
        }
        crate::startup::remove_matching_link(&folder.join(name), executable, &arguments)?;
    }
    Ok(())
}

/// Point the Render Bridge shortcuts of a moved installation at its new
/// folder. Only links that exactly match what setup created for the old
/// folder are replaced; any other file is left alone.
#[cfg(windows)]
pub(crate) fn repoint_moved_links(old: &Path, new: &Path) -> Vec<String> {
    use std::ffi::OsString;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_Startup};

    let old_executable = old.join(MONITOR_DIR).join(MONITOR_EXECUTABLE);
    let new_executable = new.join(MONITOR_DIR).join(MONITOR_EXECUTABLE);
    let (Ok(old_text), Ok(new_text)) = (path_text(old), path_text(new)) else {
        return vec![
            "Render Bridge shortcuts could not be updated for the new folder. Run setup again."
                .into(),
        ];
    };
    let mut problems = Vec::new();
    for (folder, name, tray, dedicated) in [
        (FOLDERID_Programs, MONITOR_LINK_NAME, false, false),
        (FOLDERID_Desktop, DESKTOP_LINK_NAME, false, false),
        (FOLDERID_Startup, MONITOR_LINK_NAME, true, false),
        (
            FOLDERID_Startup,
            crate::windows_migration::LEGACY_STARTUP,
            true,
            true,
        ),
    ] {
        if dedicated && !crate::setup::attach_only(new) {
            continue;
        }
        let Ok(folder) = windows_known_folder(&folder, "") else {
            continue;
        };
        let link = folder.join(name);
        fn link_arguments(data: &str, tray: bool) -> Vec<&str> {
            let mut arguments = vec!["--job-monitor", "--data-dir", data];
            if tray {
                arguments.push("--start-in-tray");
            }
            arguments
        }
        let arguments = |data| {
            if dedicated {
                vec!["--start-attached-if-enabled", data]
            } else {
                link_arguments(data, tray)
            }
        };
        let old_arguments: Vec<OsString> = arguments(old_text)
            .into_iter()
            .map(OsString::from)
            .collect();
        if !crate::startup::matches_existing_link(&link, &old_executable, &old_arguments)
            .unwrap_or(false)
        {
            continue;
        }
        let failed = || {
            format!(
                "The shortcut {} could not be updated for the new Render Bridge folder.",
                link.display()
            )
        };
        let command = arguments(new_text)
            .into_iter()
            .map(windows_argument)
            .collect::<Vec<_>>()
            .join(" ");
        let directory = if tray {
            new_executable.parent().unwrap_or(new)
        } else {
            new
        };
        // Write the new link beside the old one first and set the old one
        // aside, so a failure restores the old link instead of leaving none.
        // The match above already checked that the old link is ours.
        let Ok(staging) = tempfile::tempdir_in(&folder) else {
            problems.push(failed());
            continue;
        };
        let staged = staging.path().join(name);
        let retired = staging.path().join("previous.lnk");
        let Ok(_parents) = crate::uninstall::pin_install_directories(&folder) else {
            problems.push(failed());
            continue;
        };
        let Ok(Some(old_link)) =
            crate::startup::open_owned_link_for_move(&link, &old_executable, &old_arguments)
        else {
            problems.push(failed());
            continue;
        };
        if write_windows_link(
            &staged,
            &new_executable,
            directory,
            &command,
            crate::APP_DESCRIPTION,
        )
        .is_err()
            || crate::app_image::rename_without_replacing(&old_link, &retired).is_err()
        {
            problems.push(failed());
            continue;
        }
        if std::fs::rename(&staged, &link).is_err() {
            if crate::app_image::rename_without_replacing(&old_link, &link).is_err() {
                // Keep the exact old verified link if a different file now owns the destination.
                let _ = staging.keep();
                problems.push(format!(
                    "The previous shortcut was kept at {}.",
                    retired.display()
                ));
            }
            problems.push(failed());
        } else if crate::startup::delete_by_handle(&old_link).is_err() {
            let _ = staging.keep();
            problems.push(format!(
                "The previous shortcut was kept at {}.",
                retired.display()
            ));
        }
    }
    problems.extend(foreign_startup_links(old, new));
    problems
}

/// Sign-in shortcuts that setup did not make but that still start something
/// in, or pass a path inside, the old folder: for example one made for an
/// attached server. Setup names them instead of changing them.
#[cfg(windows)]
fn foreign_startup_links(old: &Path, new: &Path) -> Vec<String> {
    use windows::Win32::UI::Shell::FOLDERID_Startup;

    let Ok(folder) = windows_known_folder(&FOLDERID_Startup, "") else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
                && crate::startup::link_mentions(path, old)
        })
        .filter_map(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            format!(
                "The sign-in shortcut \"{name}\" still points to the old folder {}. Point it at {}.",
                old.display(),
                new.display()
            )
        })
        .collect()
}

/// Render Bridge installations on this computer for the current user, most
/// certain first: Installed apps entries (0.3.0 and newer), then the folders
/// the app's Start menu, sign-in and Gaming Mode shortcuts open (0.2.x), then
/// the default folder. Only folders that hold a verified installation count.
#[cfg(windows)]
pub(crate) fn existing_installations() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_Startup};

    let mut candidates = crate::app_registration::registered_folders();
    for (folder, name) in [
        (FOLDERID_Programs, MONITOR_LINK_NAME),
        (FOLDERID_Startup, MONITOR_LINK_NAME),
        (FOLDERID_Desktop, DESKTOP_LINK_NAME),
    ] {
        if let Ok(folder) = windows_known_folder(&folder, "") {
            candidates.extend(crate::startup::linked_installation(&folder.join(name)));
        }
    }
    if let Ok(folder) = windows_known_folder(&FOLDERID_Startup, "") {
        candidates.extend(crate::startup::linked_installation(
            &folder.join(crate::windows_migration::LEGACY_STARTUP),
        ));
    }
    candidates.extend(crate::setup::data_dir().ok());
    candidates.extend(crate::setup::default_data_dir().ok());
    let mut found: Vec<PathBuf> = Vec::new();
    for candidate in candidates {
        let key = candidate
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_lowercase();
        if found.iter().any(|known| {
            known
                .to_string_lossy()
                .trim_end_matches('\\')
                .to_lowercase()
                == key
        }) {
            continue;
        }
        if crate::setup::existing_install_at(&candidate).is_some()
            || crate::setup::existing_legacy_install_for_repair(&candidate)
        {
            found.push(candidate);
        }
    }
    found
}

#[cfg(windows)]
fn app_menu_link_at(programs: &Path, data: &Path, executable: &Path) -> Result<PathBuf, String> {
    let destination = programs.join(MONITOR_LINK_NAME);
    let command = ["--job-monitor", "--data-dir", path_text(data)?];
    let expected = command.map(std::ffi::OsString::from);
    if crate::startup::matches_existing_link(&destination, executable, &expected)? {
        return Ok(destination);
    }
    let arguments = command.map(windows_argument).join(" ");
    let written = write_windows_link(
        &destination,
        executable,
        data,
        &arguments,
        crate::APP_DESCRIPTION,
    );
    if written.is_err()
        && crate::startup::matches_existing_link(&destination, executable, &expected)?
    {
        // Another setup can finish the same per-user link while this one stages it.
        return Ok(destination);
    }
    written
}

#[cfg(windows)]
fn verify_monitor_directory(directory: &Path) -> Result<(), String> {
    use std::fs;

    let metadata = fs::symlink_metadata(directory).map_err(|_| MONITOR_CONFLICT)?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        return Err(MONITOR_CONFLICT.into());
    }
    let owner = directory.join(MONITOR_OWNER);
    let marker = fs::symlink_metadata(&owner).map_err(|_| MONITOR_CONFLICT)?;
    if !marker.is_file()
        || is_reparse(&marker)
        || marker.len() != MONITOR_OWNER_CONTENTS.len() as u64
        || fs::read(owner).map_err(|_| MONITOR_CONFLICT)? != MONITOR_OWNER_CONTENTS
    {
        return Err(MONITOR_CONFLICT.into());
    }
    Ok(())
}

#[cfg(windows)]
fn is_reparse(entry: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

fn path_text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| "Render Bridge shortcuts require Unicode installation paths.".into())
}

fn save_shortcut(destination: &Path, contents: &[u8], executable: bool) -> Result<PathBuf, String> {
    let create_error = || {
        format!(
            "Render Bridge shortcut could not be saved to {}.",
            destination.display()
        )
    };
    let directory = destination.parent().ok_or_else(create_error)?;
    let mut file = NamedTempFile::new_in(directory).map_err(|_| create_error())?;
    file.write_all(contents).map_err(|_| create_error())?;
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .map_err(|_| create_error())?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    file.persist_noclobber(destination).map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            format!(
                "A shortcut already exists at {}. Rename or remove it to create another.",
                destination.display()
            )
        } else {
            create_error()
        }
    })?;
    Ok(destination.to_owned())
}

#[cfg(windows)]
pub(crate) struct ComApartment(bool);

#[cfg(windows)]
impl ComApartment {
    pub(crate) fn initialize() -> Result<Self, String> {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

        // An existing apartment remains usable with its original threading model.
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if result == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        result
            .ok()
            .map_err(|_| "Windows shortcuts are unavailable.")?;
        Ok(Self(true))
    }
}

#[cfg(windows)]
impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            // This guard stays on the thread that initialized the apartment.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
pub(crate) fn windows_known_folder(
    id: &windows::core::GUID,
    error: &str,
) -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    // The known-folder API allocates a NUL-terminated path. Copy it before freeing it.
    let directory = unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|_| error.to_owned())?;
        let directory = PathBuf::from(std::ffi::OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        directory
    };
    if !directory.is_dir() {
        return Err(error.into());
    }
    Ok(directory)
}

#[cfg(windows)]
fn create_native_shortcut(app_dir: &Path, command: &[&str]) -> Result<PathBuf, String> {
    use windows::Win32::UI::Shell::FOLDERID_Desktop;

    let desktop = windows_known_folder(
        &FOLDERID_Desktop,
        "The Windows Desktop folder could not be located.",
    )?;
    write_windows_shortcut(&desktop, app_dir, command)
}

#[cfg(windows)]
fn write_windows_shortcut(
    desktop: &Path,
    app_dir: &Path,
    command: &[&str],
) -> Result<PathBuf, String> {
    let arguments = command[1..]
        .iter()
        .map(|argument| windows_argument(argument))
        .collect::<Vec<_>>()
        .join(" ");
    write_windows_link(
        &desktop.join(DESKTOP_LINK_NAME),
        Path::new(command[0]),
        app_dir,
        &arguments,
        crate::APP_DESCRIPTION,
    )
}

#[cfg(windows)]
pub(crate) fn write_windows_link(
    destination: &Path,
    executable: &Path,
    working_directory: &Path,
    arguments: &str,
    description: &str,
) -> Result<PathBuf, String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};

    let _apartment = ComApartment::initialize()?;
    let save_error = "Windows could not create the Render Bridge shortcut.";
    let directory = destination.parent().ok_or(save_error)?;
    let staging = tempfile::tempdir_in(directory).map_err(|_| save_error)?;
    let shortcut = staging.path().join("Render Bridge.lnk");
    let native = |error: windows::core::Error| format!("{save_error} ({})", error.code());
    // This thread owns a COM apartment. Each HSTRING is NUL-terminated.
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(native)?;
        link.SetPath(&HSTRING::from(executable.as_os_str()))
            .map_err(native)?;
        link.SetArguments(&HSTRING::from(arguments))
            .map_err(native)?;
        link.SetWorkingDirectory(&HSTRING::from(working_directory.as_os_str()))
            .map_err(native)?;
        link.SetDescription(&HSTRING::from(description))
            .map_err(native)?;
        link.cast::<IPersistFile>()
            .map_err(native)?
            .Save(&HSTRING::from(shortcut.as_os_str()), true)
            .map_err(native)?;
    };
    let contents = std::fs::read(shortcut).map_err(|_| save_error)?;
    save_shortcut(destination, &contents, false)
}

#[cfg(any(windows, test))]
pub(crate) fn windows_argument(argument: &str) -> String {
    let mut quoted = String::from("\"");
    let mut slashes = 0;
    for character in argument.chars() {
        if character == '\\' {
            slashes += 1;
            continue;
        }
        let count = if character == '"' {
            slashes * 2 + 1
        } else {
            slashes
        };
        quoted.extend(std::iter::repeat_n('\\', count));
        quoted.push(character);
        slashes = 0;
    }
    quoted.extend(std::iter::repeat_n('\\', slashes * 2));
    quoted.push('"');
    quoted
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn user_directory(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(target_os = "macos")]
fn create_native_shortcut(_app_dir: &Path, command: &[&str]) -> Result<PathBuf, String> {
    let desktop = user_directory("HOME")
        .map(|path| path.join("Desktop"))
        .filter(|path| path.is_dir())
        .ok_or("The macOS Desktop folder could not be located.")?;
    let command = command
        .iter()
        .map(|argument| shell_argument(argument))
        .collect::<Vec<_>>()
        .join(" ");
    let script = format!("#!/bin/sh\nexec {command}\n");
    save_shortcut(
        &desktop.join("Render Bridge Gaming Mode.command"),
        script.as_bytes(),
        true,
    )
}

#[cfg(any(target_os = "macos", test))]
fn shell_argument(argument: &str) -> String {
    format!("'{}'", argument.replace('\'', "'\"'\"'"))
}

#[cfg(target_os = "linux")]
fn create_native_shortcut(_app_dir: &Path, command: &[&str]) -> Result<PathBuf, String> {
    let directory = user_directory("XDG_DATA_HOME")
        .or_else(|| user_directory("HOME").map(|path| path.join(".local/share")))
        .ok_or("The Linux applications folder could not be located.")?
        .join("applications");
    let command = command
        .iter()
        .map(|argument| desktop_argument(argument))
        .collect::<Result<Vec<_>, _>>()?
        .join(" ");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Render Bridge Gaming Mode\n\
         Comment=Check ComfyUI jobs and control Render Bridge Gaming Mode\nTerminal=false\nExec={command}\n\
         Categories=Utility;\n"
    );
    std::fs::create_dir_all(&directory)
        .map_err(|_| "The Linux applications folder could not be created.")?;
    save_shortcut(
        &directory.join("render-bridge-gaming-mode.desktop"),
        entry.as_bytes(),
        false,
    )
}

#[cfg(any(target_os = "linux", test))]
fn desktop_argument(argument: &str) -> Result<String, String> {
    if argument.chars().any(char::is_control) {
        return Err(
            "The installation path contains a control character that Linux shortcuts cannot use."
                .into(),
        );
    }
    let mut quoted = String::from("\"");
    for character in argument.chars() {
        match character {
            '\\' | '"' | '$' | '`' => {
                // Desktop entries decode string escapes before decoding the Exec argument.
                quoted.push_str("\\\\");
                if character == '\\' {
                    quoted.push('\\');
                }
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    Ok(quoted)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn create_native_shortcut(_app_dir: &Path, _command: &[&str]) -> Result<PathBuf, String> {
    Err("Gaming Mode shortcuts are supported on Windows, macOS, and Linux.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_a_shortcut_preserves_any_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Gaming Mode shortcut");
        assert_eq!(
            save_shortcut(&destination, b"original", false).unwrap(),
            destination
        );
        assert!(save_shortcut(&destination, b"replacement", false).is_err());
        assert_eq!(std::fs::read(destination).unwrap(), b"original");
    }

    #[test]
    fn staged_monitor_persists_only_if_its_shortcut_is_saved() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("installer");
        let data_dir = fixture.path().join("State with spaces");
        let app_dir = data_dir.join("app");
        let shortcut = fixture.path().join("shortcut");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(&source, b"installer bytes").unwrap();
        std::fs::write(&shortcut, b"existing shortcut").unwrap();

        let mut previous_copy = PathBuf::new();
        let existing = stage_monitor(&app_dir, &data_dir, &source, |directory, command| {
            assert_eq!(directory, app_dir);
            previous_copy = PathBuf::from(command[0]);
            assert_eq!(std::fs::read(&previous_copy).unwrap(), b"installer bytes");
            save_shortcut(&shortcut, b"would replace the existing shortcut", false)
        });
        assert!(existing.is_err());
        assert!(!previous_copy.exists());
        assert_eq!(std::fs::read(&shortcut).unwrap(), b"existing shortcut");

        let new_shortcut = fixture.path().join("new shortcut");
        let mut retained_copy = PathBuf::new();
        assert_eq!(
            stage_monitor(&app_dir, &data_dir, &source, |_, command| {
                retained_copy = PathBuf::from(command[0]);
                assert_eq!(
                    &command[1..],
                    &["--job-monitor", "--data-dir", path_text(&data_dir).unwrap()]
                );
                save_shortcut(&new_shortcut, command[0].as_bytes(), false)
            })
            .unwrap(),
            new_shortcut
        );
        assert!(retained_copy.starts_with(&app_dir));
        assert_eq!(std::fs::read(retained_copy).unwrap(), b"installer bytes");
    }

    #[cfg(windows)]
    #[test]
    fn public_monitor_has_one_stable_executable_and_an_idempotent_app_link() {
        let fixture = tempfile::tempdir().unwrap();
        let state = fixture.path().join("Render Bridge state");
        let programs = fixture.path().join("Programs");
        let source = fixture.path().join("setup.exe");
        std::fs::create_dir(&state).unwrap();
        crate::uninstall::mark_install(&state).unwrap();
        std::fs::create_dir(&programs).unwrap();
        std::fs::write(&source, b"version 1").unwrap();

        let first = crate::app_image::install(&state, &source).unwrap();
        assert_eq!(first, state.join("RenderBridge.exe"));
        assert!(!state.join("monitor").exists());
        let link = app_menu_link_at(&programs, &state, &first).unwrap();
        let original_link = std::fs::read(&link).unwrap();
        std::fs::write(&source, b"version 2").unwrap();
        assert_eq!(crate::app_image::install(&state, &source).unwrap(), first);
        assert_eq!(std::fs::read(&first).unwrap(), b"version 2");
        assert_eq!(app_menu_link_at(&programs, &state, &first).unwrap(), link);
        assert_eq!(std::fs::read(link).unwrap(), original_link);
    }

    #[cfg(windows)]
    #[test]
    fn public_monitor_keeps_unowned_paths_and_reports_a_locked_update() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let fixture = tempfile::tempdir().unwrap();
        let state = fixture.path().join("state");
        let source = fixture.path().join("setup.exe");
        std::fs::create_dir(&state).unwrap();
        crate::uninstall::mark_install(&state).unwrap();
        std::fs::write(state.join("RenderBridge.exe"), b"unrelated").unwrap();
        assert!(crate::app_image::install(&state, &source).is_err());
        assert_eq!(
            std::fs::read(state.join("RenderBridge.exe")).unwrap(),
            b"unrelated"
        );
        std::fs::remove_file(state.join("RenderBridge.exe")).unwrap();
        std::fs::write(&source, b"first version").unwrap();
        let executable = crate::app_image::install(&state, &source).unwrap();
        let unrelated_link = fixture.path().join(MONITOR_LINK_NAME);
        std::fs::write(&unrelated_link, b"personal shortcut").unwrap();
        assert!(app_menu_link_at(fixture.path(), &state, &executable).is_err());
        assert_eq!(std::fs::read(unrelated_link).unwrap(), b"personal shortcut");

        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&executable)
            .unwrap();
        std::fs::write(&source, b"updated version").unwrap();
        let error = crate::app_image::install(&state, &source).unwrap_err();
        assert!(error.contains("Exit Render Bridge"), "{error}");
        assert_eq!(std::fs::read(&executable).unwrap(), b"first version");
        drop(locked);

        std::fs::remove_file(state.join(crate::app_image::OWNER)).unwrap();
        assert!(crate::app_image::install(&state, &source).is_err());
        assert_eq!(std::fs::read(executable).unwrap(), b"first version");
    }

    #[test]
    fn windows_arguments_handle_spaces_quotes_and_trailing_slashes() {
        assert_eq!(
            windows_argument(r"C:\Render Bridge\根\"),
            r#""C:\Render Bridge\根\\""#
        );
        assert_eq!(
            windows_argument(r#"literal\"quote"#),
            r#""literal\\\"quote""#
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_shortcut_round_trips_target_and_arguments() {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{HSTRING, Interface};

        let _apartment = ComApartment::initialize().unwrap();
        let fixture = tempfile::tempdir().unwrap();
        let desktop = fixture.path().join("Desktop 试");
        std::fs::create_dir(&desktop).unwrap();
        let data_dir = fixture.path().join("State 试 O'Brien & 100%");
        let app_dir = data_dir.join("app");
        let monitor = app_dir.join("render-bridge-controls.exe");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(&monitor, []).unwrap();
        let command = [
            path_text(&monitor).unwrap(),
            "--job-monitor",
            "--data-dir",
            path_text(&data_dir).unwrap(),
        ];
        let shortcut = write_windows_shortcut(&desktop, &app_dir, &command).unwrap();

        let decode = |value: &[u16]| {
            String::from_utf16(value.split(|unit| *unit == 0).next().unwrap()).unwrap()
        };
        let mut path = vec![0; 32_768];
        let mut arguments = vec![0; 32_768];
        let mut working_directory = vec![0; 32_768];
        // The local test only loads a Shell Link and reads its stored fields.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Load(&HSTRING::from(shortcut.as_os_str()), STGM_READ)
                .unwrap();
            link.GetPath(&mut path, std::ptr::null_mut(), 0).unwrap();
            link.GetArguments(&mut arguments).unwrap();
            link.GetWorkingDirectory(&mut working_directory).unwrap();
        };
        assert_eq!(Path::new(&decode(&path)), monitor);
        assert_eq!(
            decode(&arguments),
            format!(
                "\"--job-monitor\" \"--data-dir\" \"{}\"",
                data_dir.display()
            )
        );
        assert_eq!(Path::new(&decode(&working_directory)), app_dir);
        let original = std::fs::read(&shortcut).unwrap();
        assert!(write_windows_shortcut(&desktop, &app_dir, &command).is_err());
        assert_eq!(std::fs::read(shortcut).unwrap(), original);
    }

    #[test]
    fn macos_arguments_quote_shell_metacharacters() {
        assert_eq!(
            shell_argument("/data/O'Brien $()"),
            "'/data/O'\"'\"'Brien $()'"
        );
    }

    #[test]
    fn desktop_arguments_escape_both_decoding_layers() {
        assert_eq!(
            desktop_argument(r#"/data/A $HOME `%f\""#).unwrap(),
            r#""/data/A \\$HOME \\`%%f\\\\\\"""#
        );
        assert!(desktop_argument("/data/line\nbreak").is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "reads this computer's shortcuts and Installed apps entries"]
    fn print_existing_installations() {
        for folder in super::existing_installations() {
            println!("found {}", folder.display());
        }
    }
}
