//! Handoff from a completed setup to its installed image on Windows.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, GENERIC_READ, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_DELETE, FILE_SHARE_READ, GetFileInformationByHandle,
};

use crate::{app_image, setup, startup, uninstall, update_handoff};

pub(crate) const FINISH: &str = "--finish-setup";
const HANDOFF_ERROR: &str = "Could not verify the setup that just completed.";
const READY: u8 = 1;
const NOTICE_FILE: &str = "render-bridge-setup-cleanup.txt";
const NOTICE_HEADER: &str = "Render Bridge setup cleanup v1\n";
const NOTICE_LIMIT: u64 = 256 * 1024;
const IMAGE_RELEASE_WAIT: Duration = Duration::from_secs(2);
const IMAGE_RELEASE_POLL: Duration = Duration::from_millis(20);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    volume: u32,
    index_high: u32,
    index_low: u32,
}

impl Identity {
    pub(crate) fn read(file: &File) -> io::Result<Self> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // The handle remains open while Windows reads its volume and file IDs.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
        if info.nNumberOfLinks != 1
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || !file.metadata()?.is_file()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected one regular file link",
            ));
        }
        Ok(Self {
            volume: info.dwVolumeSerialNumber,
            index_high: info.nFileIndexHigh,
            index_low: info.nFileIndexLow,
        })
    }

    pub(crate) fn parse(value: &OsStr) -> Option<Self> {
        let mut parts = value.to_str()?.split('-');
        let mut number = || u32::from_str_radix(parts.next()?, 16).ok();
        let result = Self {
            volume: number()?,
            index_high: number()?,
            index_low: number()?,
        };
        parts.next().is_none().then_some(result)
    }

    pub(crate) fn encode(&self) -> String {
        format!(
            "{:x}-{:x}-{:x}",
            self.volume, self.index_high, self.index_low
        )
    }
}

pub(crate) struct SetupSource {
    path: PathBuf,
    identity: Identity,
    installed_copy: bool,
    _image: File,
}

impl SetupSource {
    pub(crate) fn capture() -> Result<Self, String> {
        let path = std::env::current_exe().map_err(|_| HANDOFF_ERROR)?;
        let image = app_image::open_image(&path, FILE_SHARE_READ.0).map_err(|_| retained(&path))?;
        let identity = Identity::read(&image).map_err(|_| retained(&path))?;
        let installed_copy = is_installed_copy(&path);
        Ok(Self {
            path,
            identity,
            installed_copy,
            _image: image,
        })
    }

    pub(crate) fn is_download(&self) -> bool {
        !self.installed_copy
    }

    /// The installed child acknowledges the verified request before the source
    /// exits. Opening the app after cleanup follows the setup checkbox.
    pub(crate) fn finish(&self, data: &Path, open: bool) -> Result<(), String> {
        let app = app_image::installed(data).map_err(|_| retained(&self.path))?;
        if self.installed_copy || update_handoff::same_image(&self.path, &app) {
            if open {
                setup::quiet_command(app)
                    .current_dir(data)
                    .spawn()
                    .map_err(|_| {
                        "Could not reopen Render Bridge. Open it from Windows Start.".to_owned()
                    })?;
            }
            return Ok(());
        }
        let mut child = setup::quiet_command(&app)
            .arg(FINISH)
            .arg(data)
            .arg(std::process::id().to_string())
            .arg(&self.path)
            .arg(self.identity.encode())
            .arg(if open { "open" } else { "close" })
            .current_dir(data)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| retained(&self.path))?;

        let mut stdout = child.stdout.take().ok_or_else(|| retained(&self.path))?;
        let (sender, ready) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut byte = [0];
            let _ = sender.send(stdout.read_exact(&mut byte).is_ok() && byte == [READY]);
        });
        if ready.recv_timeout(Duration::from_secs(5)) != Ok(true) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(retained(&self.path));
        }
        Ok(())
    }
}

/// A setup cleanup request is accepted only while the exact source process is
/// alive and both copies contain the verified installed image.
pub(crate) fn finish(args: impl Iterator<Item = OsString>) -> Result<Option<PathBuf>, String> {
    let args: [OsString; 5] = args
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| HANDOFF_ERROR)?;
    let [data, pid, source, identity, action] = args;
    let data = PathBuf::from(data);
    let source = PathBuf::from(source);
    let identity = Identity::parse(&identity).ok_or(HANDOFF_ERROR)?;
    let pid = update_handoff::other_pid(&pid)?;
    let open = match action.to_str() {
        Some("open") => true,
        Some("close") => false,
        _ => return Err(HANDOFF_ERROR.into()),
    };
    let current = std::env::current_exe().map_err(|_| HANDOFF_ERROR)?;
    if !app_image::belongs_to(&data, &current)
        || update_handoff::same_image(&source, &current)
        || is_installed_copy(&source)
    {
        return Err(HANDOFF_ERROR.into());
    }
    let parents = uninstall::pin_local_directories(source.parent().ok_or(HANDOFF_ERROR)?)?;
    let process = update_handoff::open_running_image(pid, &source)?;
    let held = app_image::open_image(&source, FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
        .map_err(|_| HANDOFF_ERROR)?;
    if Identity::read(&held).ok().as_ref() != Some(&identity) || !same_contents(&held, &current) {
        return Err(HANDOFF_ERROR.into());
    }
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(&[READY])
        .and_then(|()| stdout.flush())
        .map_err(|_| HANDOFF_ERROR)?;
    drop(stdout);

    let exited = process.wait();
    drop(process);
    let cleanup = exited.and_then(|()| {
        retry_image_operation(|| remove_exact(&source, &held)).map_err(|error| error.to_string())
    });
    if let Err(error) = cleanup {
        let message = format!("{} {error}", retained(&source));
        let _ = writeln!(io::stderr().lock(), "{message}");
        let recorded = record_notice(&data, &message).is_ok();
        if !open || !recorded {
            return Err(message);
        }
    }
    drop(parents);
    Ok(open.then_some(data))
}

fn is_installed_copy(path: &Path) -> bool {
    path.parent()
        .is_some_and(|data| app_image::belongs_to(data, path))
}

pub(crate) fn same_contents(source: &File, app: &Path) -> bool {
    let expected = app_image::open_image(app, FILE_SHARE_READ.0)
        .and_then(|file| app_image::fingerprint(&file));
    matches!(
        (app_image::fingerprint(source), expected),
        (Ok(source), Ok(app)) if source == app
    )
}

fn remove_exact(path: &Path, held: &File) -> io::Result<()> {
    let file = OpenOptions::new()
        .access_mode(GENERIC_READ.0 | DELETE.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    if Identity::read(&file)? != Identity::read(held)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "setup was replaced",
        ));
    }
    mark_image_for_deletion(&file)
}

pub(crate) fn delete_staged_image(file: &File) -> io::Result<()> {
    retry_image_operation(|| mark_image_for_deletion(file))
}

fn mark_image_for_deletion(file: &File) -> io::Result<()> {
    startup::delete_by_handle(file).map_err(|error| {
        for code in [
            ERROR_ACCESS_DENIED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ] {
            if error.code() == code.to_hresult() {
                return io::Error::from_raw_os_error(code.0 as i32);
            }
        }
        io::Error::other(error)
    })
}

pub(crate) fn retry_image_operation<T>(mut remove: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let deadline = Instant::now() + IMAGE_RELEASE_WAIT;
    loop {
        let result = remove();
        if !result
            .as_ref()
            .err()
            .is_some_and(|error| matches!(error.raw_os_error(), Some(5 | 32 | 33)))
            || Instant::now() >= deadline
        {
            return result;
        }
        // A signalled process can still have an executable image section that
        // Windows has not released. Retry the exact identity check and disposition.
        std::thread::sleep(IMAGE_RELEASE_POLL);
    }
}

pub(crate) fn read_notice(data: &Path) -> Option<String> {
    let mut notice = String::new();
    app_image::open_image(&data.join(NOTICE_FILE), FILE_SHARE_READ.0)
        .ok()?
        .take(NOTICE_LIMIT)
        .read_to_string(&mut notice)
        .ok()?;
    notice.strip_prefix(NOTICE_HEADER).map(str::to_owned)
}

pub(crate) fn record_notice(data: &Path, message: &str) -> io::Result<()> {
    let path = data.join(NOTICE_FILE);
    let opened = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&path);
    match opened {
        Ok(mut file) => {
            Identity::read(&file)?;
            let mut header = [0; NOTICE_HEADER.len()];
            file.read_exact(&mut header)?;
            if header != NOTICE_HEADER.as_bytes()
                || file.metadata()?.len() + message.len() as u64 + 1 > NOTICE_LIMIT
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid cleanup notice",
                ));
            }
            file.seek(SeekFrom::End(0))?;
            write!(file, "\n{message}")?;
            file.sync_all()?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut staged = tempfile::NamedTempFile::new_in(data)?;
            write!(staged, "{NOTICE_HEADER}{message}")?;
            staged.as_file().sync_all()?;
            staged
                .persist_noclobber(path)
                .map_err(|error| error.error)?;
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

fn retained(path: &Path) -> String {
    format!("Setup was kept at {}.", path.display())
}

pub(crate) fn show_warning(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
    use windows::core::{HSTRING, w};

    let message = HSTRING::from(message);
    // Both strings are NUL-terminated and live until the message box closes.
    unsafe { MessageBoxW(None, &message, w!("Render Bridge"), MB_OK | MB_ICONWARNING) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cleanup_deletes_only_the_opened_file_at_the_verified_path() {
        let root = tempfile::tempdir().unwrap();
        let download = root.path().join("Render Bridge (1).exe");
        let replacement = root.path().join("Restore.exe");
        fs::write(&download, b"same image").unwrap();
        fs::write(&replacement, b"same image").unwrap();
        let held =
            app_image::open_image(&download, FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0).unwrap();

        assert!(remove_exact(&replacement, &held).is_err());
        assert!(replacement.exists());
        remove_exact(&download, &held).unwrap();
        drop(held);
        assert!(!download.exists());
        assert!(replacement.exists());
    }

    #[test]
    fn cleanup_refuses_filename_aliases_and_locked_files() {
        let root = tempfile::tempdir().unwrap();
        let download = root.path().join("RenderBridgeSetup.exe");
        let alias = root.path().join("Other.exe");
        fs::write(&download, b"setup image").unwrap();
        fs::hard_link(&download, &alias).unwrap();
        let held =
            app_image::open_image(&download, FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0).unwrap();
        assert!(Identity::read(&held).is_err());
        assert!(remove_exact(&download, &held).is_err());
        assert!(download.exists());
        assert!(alias.exists());
        fs::remove_file(alias).unwrap();

        let lock = app_image::open_image(&download, FILE_SHARE_READ.0).unwrap();
        assert!(remove_exact(&download, &held).is_err());
        assert!(download.exists());
        drop(lock);
        remove_exact(&download, &held).unwrap();
    }
}
