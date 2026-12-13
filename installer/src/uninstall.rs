use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{asset_folders, setup, shortcuts};

const INSTALL_OWNER: &str = "render-bridge-install.owner";
const RUNTIME_OWNER: &str = "render-bridge-runtime.owner";
const INSTALL_STAMP: &[u8] = b"Render Bridge installer v1\n";
const RUNTIME_STAMP: &[u8] = b"Render Bridge runtime v1\n";
const MAX_RUNTIME_INVENTORY: u64 = 16 * 1024 * 1024;
const UNOWNED: &str = "This folder has no verified Render Bridge installation. Repair an older installation with this installer first.";
const UNSAFE_FOLDER: &str =
    "Render Bridge could not verify the selected folder. Choose a regular local folder.";
const IN_USE: &str =
    "Exit Render Bridge from the notification area and stop its server, then retry.";
const REMOVE: &str =
    "Could not finish removing Render Bridge. Check that its files are writable, then retry.";

fn operation_name(data: &Path) -> windows::core::HSTRING {
    windows::core::HSTRING::from(format!(
        "Local\\BlackRune.RenderBridge.Uninstall.{}",
        crate::installation_tray_key(data)
    ))
}

fn begin(data: &Path) -> Result<OwnedHandle, String> {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;

    let mutex = unsafe { CreateMutexW(None, false, &operation_name(data)) }
        .map_err(|_| "Could not reserve this Render Bridge installation for removal.")?;
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let mutex = unsafe { OwnedHandle::from_raw_handle(mutex.0) };
    if existed {
        Err("An uninstall is already in progress for this installation.".into())
    } else {
        Ok(mutex)
    }
}

pub(crate) fn in_progress(data: &Path) -> bool {
    use windows::Win32::System::Threading::{MUTEX_MODIFY_STATE, OpenMutexW};
    let mutex = unsafe { OpenMutexW(MUTEX_MODIFY_STATE, false, &operation_name(data)) };
    mutex.is_ok_and(|mutex| {
        drop(unsafe { OwnedHandle::from_raw_handle(mutex.0) });
        true
    })
}

fn regular_directory(path: &Path) -> Result<(), String> {
    if !local_directory_path(path)
        || path
            .ancestors()
            .any(|path| asset_folders::check_directory(path).is_err())
    {
        return Err(UNSAFE_FOLDER.into());
    }
    Ok(())
}

fn local_directory_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && path.is_absolute()
        && path.parent().is_some()
        && !path
            .components()
            .any(|component| component == Component::ParentDir)
}

fn reparse(metadata: &Metadata) -> bool {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

fn open_regular(path: &Path, directory: bool, delete: bool) -> io::Result<File> {
    open_regular_entry(path, directory, delete, false)
}

fn open_regular_entry(
    path: &Path,
    directory: bool,
    delete: bool,
    allow_writes: bool,
) -> io::Result<File> {
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    // Attribute-only opens do not participate in Windows share checking.
    let directory_access = if directory { FILE_LIST_DIRECTORY.0 } else { 0 };
    let access = FILE_READ_ATTRIBUTES.0 | directory_access | if delete { DELETE.0 } else { 0 };
    let flags = FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0;
    // Keep the verified name pinned. Publishing a child by rename also
    // opens the directory for writing, so the install path shares writes.
    // The reparse flag still opens a junction itself instead of following it.
    let share = FILE_SHARE_READ.0 | if allow_writes { FILE_SHARE_WRITE.0 } else { 0 };
    let file = fs::OpenOptions::new()
        .access_mode(access)
        .custom_flags(flags)
        .share_mode(share)
        .open(path)?;
    let metadata = file.metadata()?;
    if reparse(&metadata)
        || (if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unexpected entry type",
        ));
    }
    Ok(file)
}

pub(crate) fn pin_local_directories(path: &Path) -> Result<Vec<File>, String> {
    pin_directories(path, false)
}

pub(crate) fn pin_install_directories(path: &Path) -> Result<Vec<File>, String> {
    pin_directories(path, true)
}

fn pin_directories(path: &Path, allow_writes: bool) -> Result<Vec<File>, String> {
    if !local_directory_path(path) {
        return Err(UNSAFE_FOLDER.into());
    }
    let mut ancestors: Vec<_> = path.ancestors().collect();
    ancestors.reverse();
    ancestors
        .into_iter()
        .map(|path| {
            open_regular_entry(path, true, false, allow_writes).map_err(|_| UNSAFE_FOLDER.into())
        })
        .collect()
}

fn open_owned_entry(root: &Path, path: &Path, directory: bool) -> io::Result<File> {
    use std::path::Component;

    let relative = path
        .strip_prefix(root)
        .ok()
        .filter(|relative| {
            relative.parent().is_some()
                && relative
                    .components()
                    .all(|component| matches!(component, Component::Normal(_)))
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "unexpected entry location"))?;
    let mut parent = root.to_path_buf();
    let mut pins = Vec::new();
    for component in relative.parent().unwrap_or(Path::new("")).components() {
        parent.push(component);
        pins.push(open_regular(&parent, true, false)?);
    }
    open_regular(path, directory, true)
}

fn remove_owned_entry(root: &Path, path: &Path, directory: bool) -> io::Result<()> {
    use windows::Win32::Foundation::ERROR_DIR_NOT_EMPTY;
    use windows::core::HRESULT;

    let entry = match open_owned_entry(root, path, directory) {
        Ok(entry) => entry,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    match crate::startup::delete_by_handle(&entry) {
        Ok(()) => Ok(()),
        // Only the empty directory itself is owned, and user files inside it
        // may remain after all managed files have been removed.
        Err(error) if directory && error.code() == HRESULT::from_win32(ERROR_DIR_NOT_EMPTY.0) => {
            Ok(())
        }
        Err(error) => Err(io::Error::other(error)),
    }
}

fn owned_file(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.is_file() && !reparse(&metadata) && metadata.len() <= limit)
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn marker_matches(path: &Path, stamp: &[u8]) -> bool {
    owned_file(path, stamp.len() as u64).as_deref() == Some(stamp)
}

fn mark(path: &Path, stamp: &[u8]) -> Result<(), String> {
    let error = "Could not record Render Bridge ownership. Existing files were kept.";
    if marker_matches(path, stamp) {
        return Ok(());
    }
    let parent = path.parent().ok_or(error)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(|_| error)?;
    staged.write_all(stamp).map_err(|_| error)?;
    staged.as_file().sync_all().map_err(|_| error)?;
    if staged.persist_noclobber(path).is_err() && !marker_matches(path, stamp) {
        return Err(error.into());
    }
    Ok(())
}

pub(crate) fn is_owned(data: &Path) -> bool {
    regular_directory(data).is_ok() && marker_matches(&data.join(INSTALL_OWNER), INSTALL_STAMP)
}

pub(crate) fn mark_install(data: &Path) -> Result<(), String> {
    regular_directory(data)?;
    mark(&data.join(INSTALL_OWNER), INSTALL_STAMP)
}

pub(crate) fn mark_runtime(runtime: &Path) -> Result<(), String> {
    let error = "Could not record ownership of the staged Render Bridge runtime.";
    let inventory = inventory_environment(runtime)?;
    let mut bytes = RUNTIME_STAMP.to_vec();
    serde_json::to_writer(&mut bytes, &inventory).map_err(|_| error)?;
    if bytes.len() as u64 > MAX_RUNTIME_INVENTORY {
        return Err(error.into());
    }
    mark(&runtime.join(RUNTIME_OWNER), &bytes)
}

struct Runtime {
    folder: PathBuf,
    _pin: File,
    files: Vec<PathBuf>,
    environment: EnvironmentInventory,
}

#[derive(Default, Deserialize, Serialize)]
struct EnvironmentInventory {
    files: Vec<PathBuf>,
    directories: Vec<PathBuf>,
}

struct Installation {
    data: PathBuf,
    runtimes: Vec<Runtime>,
    legacy_monitor: Option<Monitor>,
    app: Option<PathBuf>,
    rollback: bool,
}

struct Monitor {
    executable: PathBuf,
    _pin: File,
}

fn regular_file(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !reparse(&metadata) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(UNSAFE_FOLDER.into()),
    }
}

fn inventory_environment(runtime: &Path) -> Result<EnvironmentInventory, String> {
    let path = runtime.join(".venv");
    let mut inventory = EnvironmentInventory::default();
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(inventory),
        Ok(metadata) if metadata.is_dir() && !reparse(&metadata) => (),
        _ => return Err(UNSAFE_FOLDER.into()),
    }
    let mut directories = vec![path];
    while let Some(directory) = directories.pop() {
        inventory.directories.push(
            directory
                .strip_prefix(runtime)
                .map_err(|_| UNSAFE_FOLDER)?
                .to_path_buf(),
        );
        for child in fs::read_dir(directory).map_err(|_| UNSAFE_FOLDER)? {
            let child = child.map_err(|_| UNSAFE_FOLDER)?;
            let path = child.path();
            let metadata = fs::symlink_metadata(&path).map_err(|_| UNSAFE_FOLDER)?;
            if reparse(&metadata) {
                return Err(UNSAFE_FOLDER.into());
            }
            if metadata.is_dir() {
                directories.push(path);
            } else if metadata.is_file() {
                inventory.files.push(
                    path.strip_prefix(runtime)
                        .map_err(|_| UNSAFE_FOLDER)?
                        .to_path_buf(),
                );
            } else {
                return Err(UNSAFE_FOLDER.into());
            }
        }
    }
    Ok(inventory)
}

fn installed_environment(folder: &Path, inventory: &[u8]) -> Result<EnvironmentInventory, String> {
    use std::collections::HashSet;
    use std::path::Component;

    let recorded: EnvironmentInventory =
        serde_json::from_slice(inventory).map_err(|_| UNSAFE_FOLDER)?;
    let valid_path = |path: &Path| {
        path.starts_with(".venv")
            && path.components().all(|component| {
                matches!(component, Component::Normal(name)
                    if name.to_str().is_some_and(|name| !name.contains([':', '\0'])))
            })
    };
    if !recorded
        .files
        .iter()
        .chain(&recorded.directories)
        .all(|path| valid_path(path))
    {
        return Err(UNSAFE_FOLDER.into());
    }
    let recorded_files: HashSet<_> = recorded.files.into_iter().collect();
    let recorded_directories: HashSet<_> = recorded.directories.into_iter().collect();
    let mut current = inventory_environment(folder)?;
    current.files.retain(|path| recorded_files.contains(path));
    current
        .directories
        .retain(|path| recorded_directories.contains(path));
    current.directories.reverse();
    Ok(current)
}

fn installation(data: &Path) -> Result<Installation, String> {
    if !is_owned(data) {
        return Err(UNOWNED.into());
    }
    let mut runtimes = Vec::new();
    for entry in fs::read_dir(data).map_err(|_| UNSAFE_FOLDER)? {
        let entry = entry.map_err(|_| UNSAFE_FOLDER)?;
        let folder = entry.path();
        let name = entry.file_name();
        if !name.to_str().is_some_and(setup::is_runtime_name) {
            continue;
        }
        let Ok(pin) = open_regular(&folder, true, false) else {
            continue;
        };
        let Some(inventory) = owned_file(&folder.join(RUNTIME_OWNER), MAX_RUNTIME_INVENTORY) else {
            continue;
        };
        let Some(inventory) = inventory.strip_prefix(RUNTIME_STAMP) else {
            continue;
        };
        let mut files = Vec::new();
        for (name, _) in setup::RUNTIME_FILES {
            let path = folder.join(name);
            if regular_file(&path)? {
                files.push(path);
            }
        }
        let environment = installed_environment(&folder, inventory)?;
        runtimes.push(Runtime {
            folder,
            _pin: pin,
            files,
            environment,
        });
    }
    let legacy_monitor = open_regular(&data.join(shortcuts::MONITOR_DIR), true, false)
        .ok()
        .and_then(|pin| {
            shortcuts::existing_monitor_executable(data)
                .ok()
                .map(|executable| Monitor {
                    executable,
                    _pin: pin,
                })
        });
    Ok(Installation {
        data: data.to_path_buf(),
        runtimes,
        legacy_monitor,
        app: if regular_file(&data.join(crate::app_image::NAME))? {
            Some(crate::app_image::installed(data)?)
        } else {
            None
        },
        rollback: crate::app_image::has_owned_rollback(data)?,
    })
}

impl Installation {
    fn settings_and_logs(&self) -> Result<Vec<PathBuf>, String> {
        // This list covers Render Bridge's own settings. Never follow saved paths
        // or enumerate user asset or project directories.
        let mut candidates: Vec<_> = [
            "settings.json",
            "server.json",
            "asset-folders.json",
            "model-destination.json",
            "appearance-theme",
            "appearance-palette.json",
            "gaming_mode.flag",
            "mcp-port",
        ]
        .iter()
        .map(|name| self.data.join(name))
        .collect();
        candidates.extend(
            self.runtimes
                .iter()
                .map(|runtime| runtime.folder.join("settings.json")),
        );
        let logs = self.data.join("crash-logs");
        if let Ok(metadata) = fs::symlink_metadata(&logs)
            && metadata.is_dir()
            && !reparse(&metadata)
        {
            candidates.extend(
                ["desktop.json", "server-lifecycle.json", "server.json"]
                    .map(|name| logs.join(name)),
            );
        }
        candidates
            .into_iter()
            .filter_map(|path| match regular_file(&path) {
                Ok(true) => Some(Ok(path)),
                Ok(false) => None,
                Err(error) => Some(Err(error)),
            })
            .collect()
    }

    fn files_for_removal(&self, preferences: &[PathBuf]) -> Result<Vec<File>, String> {
        let paths = self
            .runtimes
            .iter()
            .flat_map(|runtime| {
                runtime
                    .environment
                    .files
                    .iter()
                    .map(|file| runtime.folder.join(file))
                    .chain(runtime.files.iter().cloned())
                    .chain(std::iter::once(runtime.folder.join(RUNTIME_OWNER)))
            })
            .chain(
                self.legacy_monitor
                    .iter()
                    .map(|monitor| monitor.executable.clone()),
            )
            .chain(preferences.iter().cloned());
        let mut files = Vec::new();
        if self.app.is_some() {
            files.push(crate::app_image::open_for_removal(&self.data)?);
        }
        if self.rollback {
            files.push(crate::app_image::open_rollback_for_removal(&self.data)?);
        }
        for path in paths {
            files.push(open_owned_entry(&self.data, &path, false).map_err(|_| REMOVE)?);
        }
        Ok(files)
    }

    fn remove_empty_folders(self) {
        for runtime in self.runtimes {
            for folder in &runtime.environment.directories {
                let _ = remove_owned_entry(&runtime.folder, &runtime.folder.join(folder), true);
            }
            drop(runtime._pin);
            let _ = remove_owned_entry(&self.data, &runtime.folder, true);
        }
    }
}

// Check the explicit selection before enabling removal. No files are changed.
pub(crate) fn inspect(data: &Path) -> Result<(), String> {
    is_owned(data).then_some(()).ok_or_else(|| UNOWNED.into())
}

pub(crate) fn uninstall(data: &Path, delete_preferences: bool) -> Result<(), String> {
    uninstall_with(
        data,
        delete_preferences,
        crate::app_registration::UNINSTALL_ROOT,
        shortcuts::monitor_links_for_removal,
    )
}

fn uninstall_with(
    data: &Path,
    delete_preferences: bool,
    registry_root: &str,
    links_for_removal: impl Fn(&Path, &[&Path]) -> Result<Vec<File>, String>,
) -> Result<(), String> {
    let _parents = pin_local_directories(data)?;
    inspect(data)?;
    let _operation = begin(data)?;
    let registered = crate::app_registration::check_unregister_in(registry_root, data)?;
    let _lock = setup::lock_install(data)?;
    let install = installation(data)?;
    let executables: Vec<_> = install
        .app
        .as_deref()
        .into_iter()
        .chain(
            install
                .legacy_monitor
                .as_ref()
                .map(|monitor| monitor.executable.as_path()),
        )
        .collect();
    if !executables.is_empty() {
        crate::tray::close_for_uninstall(&crate::installation_tray_key(data), &executables)?;
    }
    stop_detached(data)?;
    let exit_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match verify_stopped(&install.data) {
            Ok(()) => break,
            Err(error) if error == IN_USE && std::time::Instant::now() < exit_deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(error) => return Err(error),
        }
    }
    let preferences = if delete_preferences {
        install.settings_and_logs()?
    } else {
        Vec::new()
    };
    let mut files = install.files_for_removal(&preferences)?;
    if !executables.is_empty() {
        files.extend(links_for_removal(data, &executables)?);
    }
    commit_removal(&files, || {
        if registered {
            crate::app_registration::unregister_in(registry_root, data)?;
        }
        Ok(())
    })?;
    drop(files);
    install.remove_empty_folders();
    Ok(())
}

fn commit_removal(
    files: &[File],
    finish: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    use crate::startup::set_delete_on_close;

    // Pending deletions can be canceled until the verified file handles close.
    // Leave the image, runtime, settings and shortcuts together if any step fails.
    let mut marked = 0;
    let result = (|| {
        for file in files {
            set_delete_on_close(file, true).map_err(|_| REMOVE)?;
            marked += 1;
        }
        finish()
    })();
    if let Err(error) = result {
        let restored = files[..marked].iter().rev().fold(true, |ok, file| {
            set_delete_on_close(file, false).is_ok() && ok
        });
        return if restored {
            Err(error)
        } else {
            Err(format!(
                "{error} Windows could not restore every pending deletion. Run setup again to repair the installation."
            ))
        };
    }
    Ok(())
}

fn stop_detached(data: &Path) -> Result<(), String> {
    if let Some(record) = crate::DetachedServers::load(data) {
        for mut process in [
            record
                .comfy
                .and_then(|server| crate::server_lifecycle::OwnedProcess::recover(server.identity)),
            record
                .attached
                .and_then(|server| crate::server_lifecycle::OwnedProcess::recover(server.identity)),
            record
                .bridge
                .and_then(crate::connection::RecoverableBridge::recover_process),
        ]
        .into_iter()
        .flatten()
        {
            process.stop().map_err(|_| IN_USE)?;
        }
        remove_owned_entry(data, &data.join(crate::DetachedServers::FILE), false)
            .map_err(|_| REMOVE)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "uninstall_fixtures.rs"]
mod fixtures;

fn under_directory(image: &Path, directory: &Path) -> bool {
    // Both paths are case-insensitive Windows paths. Keep the component
    // boundary so another installation sharing a name prefix does not match.
    let image = image.to_string_lossy().to_lowercase();
    let directory = directory.to_string_lossy().to_lowercase();
    image == directory
        || image
            .strip_prefix(&directory)
            .is_some_and(|rest| rest.starts_with('\\'))
}

pub(crate) fn verify_stopped(data: &Path) -> Result<(), String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::{HRESULT, PWSTR};

    let unavailable =
        "Windows could not verify that Render Bridge is stopped. Retry after closing it.";
    let data = fs::canonicalize(data).map_err(|_| unavailable)?;
    let current = fs::canonicalize(std::env::current_exe().map_err(|_| unavailable)?)
        .map_err(|_| unavailable)?;
    if under_directory(&current, &data) {
        return Err(
            "Close this copy and open the installer from outside the selected folder.".into(),
        );
    }
    // Snapshot and image handles are owned until this read-only check ends.
    let snapshot = unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|_| unavailable)?;
        OwnedHandle::from_raw_handle(handle.0)
    };
    let handle = HANDLE(snapshot.as_raw_handle());
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut next = unsafe { Process32FirstW(handle, &mut entry) };
    let mut buffer = vec![0; 32_768];
    while next.is_ok() {
        // Protected and exited processes cannot belong to this user installation.
        if let Ok(process) = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                entry.th32ProcessID,
            )
        } {
            let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
            let mut length = buffer.len() as u32;
            if unsafe {
                QueryFullProcessImageNameW(
                    HANDLE(process.as_raw_handle()),
                    PROCESS_NAME_WIN32,
                    PWSTR(buffer.as_mut_ptr()),
                    &mut length,
                )
            }
            .is_ok()
            {
                let image = PathBuf::from(OsString::from_wide(&buffer[..length as usize]));
                if fs::canonicalize(image).is_ok_and(|image| under_directory(&image, &data)) {
                    return Err(IN_USE.into());
                }
            }
        }
        next = unsafe { Process32NextW(handle, &mut entry) };
    }
    if next.is_err_and(|error| error.code() != HRESULT::from_win32(ERROR_NO_MORE_FILES.0)) {
        return Err(unavailable.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_removes_a_verified_rollback_even_without_the_current_image() {
        let fixture = tempfile::tempdir().unwrap();
        let data = fixture.path().join("installed");
        fs::create_dir(&data).unwrap();
        mark_install(&data).unwrap();
        let source = fixture.path().join("setup.exe");
        fs::write(&source, b"fixture installer").unwrap();
        let installed = crate::app_image::install(&data, &source).unwrap();
        let rollback = data.join("render-bridge-app.rollback");
        fs::rename(installed, &rollback).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&rollback)
            .unwrap();
        let Err(message) = installation(&data) else {
            panic!("uninstall accepted an exclusively locked rollback");
        };
        assert!(message.contains(rollback.to_str().unwrap()));
        drop(lock);
        let plan = installation(&data).unwrap();
        commit_removal(&plan.files_for_removal(&[]).unwrap(), || Ok(())).unwrap();
        assert!(!rollback.exists());
    }

    #[test]
    fn removes_current_runtime_and_leaves_unrelated_and_retained_data() {
        let fixture = tempfile::tempdir().unwrap();
        let data = fixture.path().join("Render Bridge");
        fs::create_dir(&data).unwrap();
        let runtime = data.join("app-owned");
        fs::create_dir_all(runtime.join(".venv")).unwrap();
        fs::write(runtime.join(".venv/owned-package"), "runtime").unwrap();
        fs::write(runtime.join("comfy_mcp_server.py"), "runtime").unwrap();
        fs::write(runtime.join("settings.json"), "saved settings").unwrap();
        fs::write(runtime.join("keep.txt"), "user file").unwrap();
        fs::write(data.join("active-runtime"), "app-owned").unwrap();
        fs::create_dir(data.join("app-unknown")).unwrap();
        fs::write(data.join("app-unknown/comfy_mcp_server.py"), "other").unwrap();
        mark_install(&data).unwrap();
        mark_runtime(&runtime).unwrap();
        fs::write(runtime.join(".venv/keep.txt"), "unrelated venv file").unwrap();
        let monitor = shortcuts::install_current_app(&data).unwrap();
        let monitor_user_file = monitor.parent().unwrap().join("keep-app.txt");
        fs::write(&monitor_user_file, "another user file").unwrap();
        let _parents = pin_local_directories(&data).unwrap();
        let plan = installation(&data).unwrap();
        assert_eq!(plan.app.as_deref(), Some(monitor.as_path()));
        commit_removal(&plan.files_for_removal(&[]).unwrap(), || Ok(())).unwrap();
        plan.remove_empty_folders();
        assert!(!monitor.exists());
        assert_eq!(
            fs::read_to_string(monitor_user_file).unwrap(),
            "another user file"
        );
        assert!(!runtime.join(".venv/owned-package").exists());
        assert_eq!(
            fs::read_to_string(runtime.join(".venv/keep.txt")).unwrap(),
            "unrelated venv file"
        );
        assert!(!runtime.join("comfy_mcp_server.py").exists());
        assert!(!runtime.join(RUNTIME_OWNER).exists());
        assert_eq!(
            fs::read_to_string(runtime.join("keep.txt")).unwrap(),
            "user file"
        );
        assert_eq!(
            fs::read_to_string(runtime.join("settings.json")).unwrap(),
            "saved settings"
        );
        assert_eq!(
            fs::read_to_string(data.join("active-runtime")).unwrap(),
            "app-owned"
        );
        assert_eq!(
            fs::read_to_string(data.join("app-unknown/comfy_mcp_server.py")).unwrap(),
            "other"
        );
        assert!(is_owned(&data));
        assert!(installation(&data).unwrap().app.is_none());
    }

    #[test]
    fn rejects_unowned_or_malformed_installations_before_mutation() {
        let fixture = tempfile::tempdir().unwrap();
        let data = fixture.path();
        fs::write(data.join("user.txt"), "untouched").unwrap();
        assert!(inspect(data).is_err());
        fs::write(data.join(INSTALL_OWNER), "someone else").unwrap();
        assert!(mark_install(data).is_err());
        assert_eq!(
            fs::read_to_string(data.join(INSTALL_OWNER)).unwrap(),
            "someone else"
        );
        assert_eq!(
            fs::read_to_string(data.join("user.txt")).unwrap(),
            "untouched"
        );
    }

    #[test]
    fn refuses_to_remove_the_folder_containing_this_executable() {
        let current = std::env::current_exe().unwrap();
        let path = current.parent().unwrap();
        assert!(
            verify_stopped(path)
                .unwrap_err()
                .contains("Close this copy")
        );
    }

    #[test]
    fn rejects_a_runtime_with_an_unverified_environment_without_removing_files() {
        let fixture = tempfile::tempdir().unwrap();
        let data = fixture.path();
        let runtime = data.join("app-owned");
        fs::create_dir(&runtime).unwrap();
        fs::write(runtime.join("comfy_mcp_server.py"), "original").unwrap();
        mark_install(data).unwrap();
        mark_runtime(&runtime).unwrap();
        fs::write(runtime.join(".venv"), "unrelated file instead of a venv").unwrap();
        assert!(inspect(data).is_ok());
        let registry = r"Software\BlackRune.RenderBridge.Tests\Absent";
        assert!(uninstall_with(data, false, registry, |_, _| Ok(Vec::new())).is_err());
        assert_eq!(
            fs::read_to_string(runtime.join("comfy_mcp_server.py")).unwrap(),
            "original"
        );
        fs::remove_file(runtime.join(".venv")).unwrap();
        assert!(uninstall_with(data, false, registry, |_, _| Ok(Vec::new())).is_ok());
        assert!(!runtime.join("comfy_mcp_server.py").exists());
    }

    #[test]
    fn validated_directory_chain_cannot_be_renamed_during_removal() {
        let fixture = tempfile::tempdir().unwrap();
        let directory = fixture.path().join("installation");
        fs::create_dir(&directory).unwrap();
        let replacement = fixture.path().join("different name");
        let pins = pin_local_directories(&directory).unwrap();
        assert!(fs::rename(&directory, &replacement).is_err());
        drop(pins);
        fs::rename(&directory, &replacement).unwrap();
    }

    #[test]
    fn removal_checks_the_leaf_type_on_the_open_handle() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("installation");
        let leaf = root.join("app-owned").join("file");
        fs::create_dir_all(&leaf).unwrap();
        let _parents = pin_local_directories(&root).unwrap();
        let error = remove_owned_entry(&root, &leaf, false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(leaf.is_dir());
    }

    #[test]
    fn rolls_back_pending_files_when_the_registry_change_fails() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("app");
        fs::write(&path, "installed").unwrap();
        let handle = open_regular(&path, false, true).unwrap();
        let error =
            commit_removal(&[handle], || Err("Registry update blocked".into())).unwrap_err();
        assert_eq!(error, "Registry update blocked");
        assert_eq!(fs::read_to_string(&path).unwrap(), "installed");
    }
}
