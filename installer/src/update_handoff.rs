use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_DIR_NOT_EMPTY, ERROR_INVALID_PARAMETER, GENERIC_READ, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::core::PWSTR;

use crate::setup::{Installed, quiet_command};
use crate::setup_cleanup::{self, Identity};
use crate::shortcuts::{install_current_app, installed_or_legacy_app};

const STAGE_PREFIX: &str = "render-bridge-update-";
const INSTALLER_NAME: &str = "RenderBridgeSetup.exe";
const HANDOFF_MARKER: &str = "render-bridge-update.handoff";
const PROCESS_WAIT_MS: u32 = 12_000;
const MARKER_LIMIT: u64 = 128 * 1024;
const INVALID: &str = "This Render Bridge update handoff could not be verified.";
const CLEANUP_ERROR: &str = "Could not remove the verified temporary Render Bridge installer.";

pub struct UpdateRequest {
    pub data_dir: PathBuf,
    pub cleanup_stage: PathBuf,
    previous_pid: u32,
}

impl UpdateRequest {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let current = std::env::current_exe().map_err(|_| INVALID)?;
        Self::parse_at(
            args,
            &current,
            &std::env::temp_dir(),
            env!("CARGO_PKG_VERSION"),
        )
    }

    fn parse_at(
        args: impl IntoIterator<Item = OsString>,
        current: &Path,
        temp_root: &Path,
        version: &str,
    ) -> Result<Self, String> {
        let [data, pid, advertised] = three_args(args)?;
        if advertised != version {
            return Err("The downloaded installer did not match the advertised version.".into());
        }
        let data_dir = existing_directory(&data)?;
        let previous_pid = other_pid(&pid)?;
        let cleanup_stage = stage_for_installer(current, temp_root)?;
        Ok(Self {
            data_dir,
            cleanup_stage,
            previous_pid,
        })
    }

    pub fn wait_for_previous(&self) -> Result<(), String> {
        let images: Vec<_> = [
            crate::app_image::installed(&self.data_dir).ok(),
            crate::shortcuts::existing_monitor_executable(&self.data_dir).ok(),
        ]
        .into_iter()
        .flatten()
        .collect();
        if images.is_empty() {
            return Err(INVALID.into());
        }
        wait_for_images(self.previous_pid, &images, PROCESS_WAIT_MS)
    }
}

pub struct FinishRequest {
    pub data_dir: PathBuf,
    cleanup_stage: PathBuf,
    helper_pid: u32,
    identity: Identity,
}

impl FinishRequest {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let [data, pid, stage, identity] = args
            .into_iter()
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| INVALID)?;
        let identity = Identity::parse(&identity).ok_or(INVALID)?;
        let data_dir = existing_directory(&data)?;
        if !is_installed_monitor(&data_dir) {
            return Err(INVALID.into());
        }
        let helper_pid = other_pid(&pid)?;
        let cleanup_stage = checked_stage(Path::new(&stage), &std::env::temp_dir())?;
        let marker = fs::File::open(cleanup_stage.join(HANDOFF_MARKER)).map_err(|_| INVALID)?;
        if !owned_marker(&marker, &data_dir, helper_pid, &identity) {
            return Err(INVALID.into());
        }
        Ok(Self {
            data_dir,
            cleanup_stage,
            helper_pid,
            identity,
        })
    }

    pub fn cleanup_after_helper(&self) -> crate::update_ui::Completion {
        let executable = self.cleanup_stage.join(INSTALLER_NAME);
        let cleanup_warning = (|| {
            wait_for_image(self.helper_pid, &executable, PROCESS_WAIT_MS)?;
            let app = std::env::current_exe().map_err(|_| INVALID)?;
            clean_stage(
                &self.cleanup_stage,
                &std::env::temp_dir(),
                &self.data_dir,
                self.helper_pid,
                &self.identity,
                |file| setup_cleanup::same_contents(file, &app),
            )
        })()
        .map_err(|error| {
            format!(
                "{error} Check the retained update files at {}.",
                self.cleanup_stage.display()
            )
        })
        .err();
        let (start_entry, monitor_removed) = crate::windows_migration::completion(&self.data_dir);
        crate::update_ui::Completion {
            start_entry,
            monitor_removed,
            download_removed: matches!(executable.try_exists(), Ok(false)),
            cleanup_warning,
        }
    }
}

pub fn is_installed_monitor(data: &Path) -> bool {
    std::env::current_exe().is_ok_and(|current| {
        installed_or_legacy_app(data).is_ok_and(|expected| same_image(&current, &expected))
    })
}

pub fn replace_monitor(installed: &Installed) -> Result<Vec<String>, String> {
    let executable = install_current_app(&installed.data_dir)?;
    crate::windows_migration::apply(installed, &executable)
}

pub fn launch_installed_monitor(data: &Path, cleanup_stage: &Path) -> Result<(), String> {
    let data = existing_directory(data.as_os_str())?;
    let executable = installed_or_legacy_app(&data)?;
    let current = std::env::current_exe().map_err(|_| INVALID)?;
    let stage = stage_for_installer(&current, &std::env::temp_dir())?;
    if checked_stage(cleanup_stage, &std::env::temp_dir())? != stage {
        return Err(INVALID.into());
    }
    let source = crate::app_image::open_image(&current, FILE_SHARE_READ.0).map_err(|_| INVALID)?;
    let identity = Identity::read(&source).map_err(|_| INVALID)?;
    let pid = std::process::id();
    let marker = stage.join(HANDOFF_MARKER);
    match OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&marker)
    {
        Ok(mut file) => file
            .write_all(&marker_data(&data, pid, &identity)?)
            .map_err(|_| INVALID)?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if !File::open(marker).is_ok_and(|file| owned_marker(&file, &data, pid, &identity)) {
                return Err(INVALID.into());
            }
        }
        Err(_) => return Err(INVALID.into()),
    }
    quiet_command(&executable)
        .arg("--finish-update")
        .arg(&data)
        .arg(pid.to_string())
        .arg(stage)
        .arg(identity.encode())
        .current_dir(&data)
        .spawn()
        .map(drop)
        .map_err(|_| "Could not reopen Render Bridge. Open it from Windows Start.".into())
}

fn three_args(args: impl IntoIterator<Item = OsString>) -> Result<[OsString; 3], String> {
    let mut args = args.into_iter();
    let values = [
        args.next().ok_or(INVALID)?,
        args.next().ok_or(INVALID)?,
        args.next().ok_or(INVALID)?,
    ];
    if args.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(values)
}

fn existing_directory(path: &OsStr) -> Result<PathBuf, String> {
    let path = Path::new(path);
    if !path.is_absolute() || !path.is_dir() {
        return Err(INVALID.into());
    }
    // Preserve the spelling in the existing Start and Startup arguments.
    Ok(path.to_owned())
}

pub(crate) fn other_pid(pid: &OsStr) -> Result<u32, String> {
    pid.to_str()
        .and_then(|pid| pid.parse().ok())
        .filter(|pid| *pid != 0 && *pid != std::process::id())
        .ok_or_else(|| INVALID.into())
}

fn plain_file(metadata: &fs::Metadata) -> bool {
    metadata.is_file() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
}

fn checked_stage(stage: &Path, temp_root: &Path) -> Result<PathBuf, String> {
    let valid_name = stage
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| {
            name.strip_prefix(STAGE_PREFIX).is_some_and(|suffix| {
                (1..=32).contains(&suffix.len())
                    && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
        });
    if !stage.is_absolute() || !valid_name {
        return Err(INVALID.into());
    }
    let metadata = fs::symlink_metadata(stage).map_err(|_| INVALID)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(INVALID.into());
    }
    let stage = fs::canonicalize(stage).map_err(|_| INVALID)?;
    let root = fs::canonicalize(temp_root).map_err(|_| INVALID)?;
    if stage.parent() != Some(root.as_path()) {
        return Err(INVALID.into());
    }
    Ok(stage)
}

fn stage_for_installer(executable: &Path, temp_root: &Path) -> Result<PathBuf, String> {
    if executable.file_name() != Some(OsStr::new(INSTALLER_NAME))
        || !fs::symlink_metadata(executable).is_ok_and(|entry| plain_file(&entry))
    {
        return Err(INVALID.into());
    }
    checked_stage(executable.parent().ok_or(INVALID)?, temp_root)
}

pub(crate) fn same_image(actual: &Path, expected: &Path) -> bool {
    match (fs::canonicalize(actual), fs::canonicalize(expected)) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => false,
    }
}

pub(crate) struct Process(HANDLE);

impl Process {
    pub(crate) fn wait(&self) -> Result<(), String> {
        self.wait_for_exit(PROCESS_WAIT_MS)
    }

    fn exited(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }

    fn wait_for_exit(&self, timeout: u32) -> Result<(), String> {
        if unsafe { WaitForSingleObject(self.0, timeout) } != WAIT_OBJECT_0 {
            return Err("Render Bridge is still closing. Exit it from the notification area, then try again.".into());
        }
        Ok(())
    }

    fn image_matches(&self, expected: &Path) -> bool {
        let mut path = vec![0; 32_768];
        let mut len = path.len() as u32;
        // The process and destination buffer are live for the query.
        let queried = unsafe {
            QueryFullProcessImageNameW(
                self.0,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut len,
            )
        };
        queried.is_ok()
            && same_image(
                &PathBuf::from(OsString::from_wide(&path[..len as usize])),
                expected,
            )
    }
}

const UNVERIFIED_PROCESS: &str =
    "The Render Bridge process could not be verified. Close it and try again.";

fn open_process(pid: u32) -> windows::core::Result<Process> {
    // This opens only a read/wait handle and never signals or terminates a process.
    unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    }
    .map(Process)
}

pub(crate) fn open_running_image(pid: u32, expected: &Path) -> Result<Process, String> {
    let process = open_process(pid).map_err(|_| UNVERIFIED_PROCESS)?;
    if !process.image_matches(expected) || process.exited() {
        return Err(UNVERIFIED_PROCESS.into());
    }
    Ok(process)
}

impl Drop for Process {
    fn drop(&mut self) {
        // The handle is owned here, regardless of whether the process exited.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn wait_for_image(pid: u32, expected: &Path, wait_ms: u32) -> Result<(), String> {
    wait_for_images(pid, &[expected.to_path_buf()], wait_ms)
}

fn wait_for_images(pid: u32, expected: &[PathBuf], wait_ms: u32) -> Result<(), String> {
    let process = match open_process(pid) {
        Ok(process) => process,
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
        Err(_) => return Err(UNVERIFIED_PROCESS.into()),
    };
    if process.exited() {
        return Ok(());
    }
    let matches = expected.iter().any(|image| process.image_matches(image));
    if process.exited() {
        return Ok(());
    }
    if !matches {
        return Err(UNVERIFIED_PROCESS.into());
    }
    process.wait_for_exit(wait_ms)
}

fn marker_data(data: &Path, pid: u32, identity: &Identity) -> Result<Vec<u8>, String> {
    let canonical = fs::canonicalize(data).map_err(|_| INVALID)?;
    let data = canonical.to_str().ok_or(INVALID)?;
    Ok(format!(
        "Render Bridge update handoff v2\n{pid}\n{}\n{data}",
        identity.encode()
    )
    .into_bytes())
}

fn owned_marker(file: &File, data: &Path, pid: u32, identity: &Identity) -> bool {
    let Ok(expected) = marker_data(data, pid, identity) else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|metadata| plain_file(&metadata) && metadata.len() == expected.len() as u64)
    {
        return false;
    }
    let mut actual = Vec::new();
    file.take(MARKER_LIMIT).read_to_end(&mut actual).is_ok() && actual == expected
}

fn clean_stage(
    stage: &Path,
    root: &Path,
    data: &Path,
    pid: u32,
    identity: &Identity,
    verify_image: impl FnOnce(&File) -> bool,
) -> Result<(), String> {
    let stage = checked_stage(stage, root)?;
    let _parent = crate::uninstall::pin_local_directories(stage.parent().ok_or(INVALID)?)?;
    let open = |path: &Path, flags: u32| {
        OpenOptions::new()
            .access_mode(GENERIC_READ.0 | DELETE.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | flags)
            .open(path)
    };
    // Holding the directory without delete sharing prevents it being renamed
    // while we open the exact two files. No recursive cleanup is performed.
    let directory =
        setup_cleanup::retry_image_operation(|| open(&stage, FILE_FLAG_BACKUP_SEMANTICS.0))
            .map_err(|_| CLEANUP_ERROR)?;
    let metadata = directory.metadata().map_err(|_| CLEANUP_ERROR)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(INVALID.into());
    }
    let marker = open(&stage.join(HANDOFF_MARKER), 0).map_err(|_| CLEANUP_ERROR)?;
    let executable = setup_cleanup::retry_image_operation(|| open(&stage.join(INSTALLER_NAME), 0))
        .map_err(|_| CLEANUP_ERROR)?;
    if !owned_marker(&marker, data, pid, identity)
        || Identity::read(&executable).ok().as_ref() != Some(identity)
        || !verify_image(&executable)
    {
        return Err(INVALID.into());
    }
    setup_cleanup::delete_staged_image(&executable).map_err(|_| CLEANUP_ERROR)?;
    drop(executable);
    crate::startup::delete_by_handle(&marker).map_err(|_| CLEANUP_ERROR)?;
    drop(marker);
    remove_empty_stage(&stage, &directory)
}

fn remove_empty_stage(stage: &Path, directory: &File) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match crate::startup::delete_by_handle(directory) {
            Ok(()) => return Ok(()),
            Err(error) if error.code() == ERROR_DIR_NOT_EMPTY.to_hresult() => {
                // The marked executable can remain visible until the filesystem
                // releases it. Never remove other entries from the stage.
                let has_other_files =
                    fs::read_dir(stage)
                        .map_err(|_| CLEANUP_ERROR)?
                        .any(|entry| {
                            entry.map_or(true, |entry| {
                                !matches!(
                                    entry.file_name().to_str(),
                                    Some(INSTALLER_NAME | HANDOFF_MARKER)
                                )
                            })
                        });
                if has_other_files || Instant::now() >= deadline {
                    return Err(format!(
                        "The update folder was kept at {}.",
                        stage.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return Err(CLEANUP_ERROR.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_expected_installer_at_a_direct_stage_with_matching_version() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("Saved Render Bridge");
        fs::create_dir(&data).unwrap();
        let stage = root.path().join("render-bridge-update-123AbC");
        fs::create_dir(&stage).unwrap();
        let executable = stage.join(INSTALLER_NAME);
        fs::write(&executable, b"fixture").unwrap();
        let arguments = |version: &str| {
            [
                data.as_os_str().to_owned(),
                OsString::from("123"),
                OsString::from(version),
            ]
        };
        let request =
            UpdateRequest::parse_at(arguments("1.2.3"), &executable, root.path(), "1.2.3").unwrap();
        assert_eq!(request.data_dir, data);
        assert_eq!(request.cleanup_stage, fs::canonicalize(&stage).unwrap());
        assert!(
            UpdateRequest::parse_at(arguments("1.2.2"), &executable, root.path(), "1.2.3").is_err()
        );
        assert!(
            UpdateRequest::parse_at(arguments("1.2.3"), &executable, data.as_path(), "1.2.3")
                .is_err()
        );
        let wrong_name = stage.join("other.exe");
        fs::write(&wrong_name, b"fixture").unwrap();
        assert!(
            UpdateRequest::parse_at(arguments("1.2.3"), &wrong_name, root.path(), "1.2.3").is_err()
        );
    }

    #[test]
    fn cleanup_removes_only_its_owned_stage_files() {
        let root = tempfile::tempdir().unwrap();
        let stage = root.path().join("render-bridge-update-A1B2C3");
        let marker = stage.join(HANDOFF_MARKER);
        let executable = stage.join(INSTALLER_NAME);
        let personal = stage.join("unrelated.txt");
        fs::create_dir(&stage).unwrap();
        fs::write(&executable, b"installer fixture").unwrap();
        fs::write(&personal, b"keep me").unwrap();
        let identity_for = |path: &Path| Identity::read(&File::open(path).unwrap()).unwrap();
        let identity = identity_for(&executable);
        assert!(clean_stage(&stage, root.path(), root.path(), 123, &identity, |_| true).is_err());
        assert_eq!(fs::read(&executable).unwrap(), b"installer fixture");
        fs::write(&marker, marker_data(root.path(), 123, &identity).unwrap()).unwrap();
        assert!(clean_stage(&stage, root.path(), root.path(), 456, &identity, |_| true).is_err());
        let retained =
            clean_stage(&stage, root.path(), root.path(), 123, &identity, |_| true).unwrap_err();
        assert!(retained.contains(&stage.to_string_lossy().to_string()));
        assert!(!marker.exists());
        assert!(!executable.exists());
        assert_eq!(fs::read(personal).unwrap(), b"keep me");

        fs::create_dir(root.path().join("render-bridge-update-Finished123")).unwrap();
        let stage = root.path().join("render-bridge-update-Finished123");
        fs::write(stage.join(INSTALLER_NAME), b"installer fixture").unwrap();
        let identity = identity_for(&stage.join(INSTALLER_NAME));
        fs::write(
            stage.join(HANDOFF_MARKER),
            marker_data(root.path(), 123, &identity).unwrap(),
        )
        .unwrap();
        clean_stage(&stage, root.path(), root.path(), 123, &identity, |_| true).unwrap();
        assert!(!stage.exists());
    }

    #[test]
    fn process_wait_checks_path_and_has_a_deadline() {
        let running = std::env::current_exe().unwrap();
        let pid = std::process::id();
        let wrong = running.with_file_name("different-process-fixture.exe");
        let mismatch = wait_for_image(pid, &wrong, 1).unwrap_err();
        assert!(mismatch.contains("could not be verified"));
        let timeout = wait_for_image(pid, &running, 1).unwrap_err();
        assert!(timeout.contains("still closing"));
    }
}
