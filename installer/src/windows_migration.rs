//! Journaled migration of a previous Windows installation's shell entries to
//! the installed `RenderBridge.exe`.
//!
//! One record in the data folder holds the state: none, prepared, committed or
//! retired. Each transition is one atomic operation on that record. Before the
//! commit, every change is a rename that a rollback driven by the record and
//! the files on disk can undo. After the commit, nothing returns an error or
//! undoes a link: each later step only warns, and the record tells the next
//! setup or update where to resume. Every delete checks identity on the handle
//! it deletes through.
//!
//! Only one installation with ordinary local shell folders and ordinary
//! shortcut files is supported. Anything else is found before the record is
//! written, and the migration is then skipped with one line for the user:
//! nothing in the shell changes and the update continues.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_DIR_NOT_EMPTY, GENERIC_READ, HANDLE};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, GETFINALPATHNAMEBYHANDLE_FLAGS,
    GetFinalPathNameByHandleW,
};

use crate::startup::{self, Entry};
use crate::{app_image, app_registration, setup::Installed, setup_cleanup::Identity, shortcuts};

const NAME: &str = "Render Bridge.lnk";
const GAMING: &str = "Render Bridge Gaming Mode.lnk";
pub(crate) const LEGACY_STARTUP: &str = "ComfyUI MCP server.lnk";
const JOURNAL: &str = "render-bridge-legacy-migration.json";
const JOURNAL_VERSION: u32 = 2;
const MAX_JOURNAL: u64 = 4096;
const BACKUP: &str = ".render-bridge-previous";
const STAGED: &str = ".render-bridge-next";
/// Folder levels below Start menu Programs searched for a remaining link.
const PROGRAMS_DEPTH: usize = 4;

pub(crate) struct ShellFolders {
    pub(crate) programs: PathBuf,
    pub(crate) desktop: PathBuf,
    pub(crate) startup: PathBuf,
    /// The taskbar pins, when this profile has them.
    pub(crate) pinned: Option<PathBuf>,
    /// Folders Windows keeps away from their usual place: redirected by a
    /// policy, a network profile or OneDrive backup.
    pub(crate) moved: Vec<PathBuf>,
}

impl ShellFolders {
    fn current_user() -> Result<Self, String> {
        use windows::Win32::UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_Startup, FOLDERID_UserPinned,
            KF_FLAG_DEFAULT_PATH, KF_FLAG_DONT_VERIFY, KF_FLAG_NOT_PARENT_RELATIVE,
        };

        // Only the paths are read here. Nothing in a folder is opened until
        // the folder is known to be an ordinary local one.
        let error = "Could not locate the Windows shortcut folders.";
        let mut moved = Vec::new();
        let mut folder = |id| -> Result<PathBuf, String> {
            let path = known_folder(id, KF_FLAG_DONT_VERIFY).map_err(|()| error.to_owned())?;
            let usual = known_folder(
                id,
                KF_FLAG_DEFAULT_PATH | KF_FLAG_NOT_PARENT_RELATIVE | KF_FLAG_DONT_VERIFY,
            );
            if !usual.is_ok_and(|usual| same_text(&usual, &path)) {
                moved.push(path.clone());
            }
            Ok(path)
        };
        let programs = folder(&FOLDERID_Programs)?;
        let desktop = folder(&FOLDERID_Desktop)?;
        let startup = folder(&FOLDERID_Startup)?;
        let pinned = folder(&FOLDERID_UserPinned)
            .ok()
            .map(|folder| folder.join("TaskBar"))
            .filter(|taskbar| {
                // A profile without taskbar pins has nothing to check. A
                // folder that is not local is kept, so the check names it.
                !on_fixed_drive(taskbar)
                    || !matches!(fs::symlink_metadata(taskbar),
                        Err(error) if error.kind() == io::ErrorKind::NotFound)
            });
        Ok(Self {
            programs,
            desktop,
            startup,
            pinned,
            moved,
        })
    }

    /// Every folder the migration reads or changes.
    fn all(&self) -> Vec<&Path> {
        let mut folders = vec![
            self.programs.as_path(),
            self.desktop.as_path(),
            self.startup.as_path(),
        ];
        folders.extend(self.pinned.as_deref());
        folders
    }

    /// The folders searched for shortcuts, with how many subfolder levels.
    fn searched(&self) -> Vec<(&Path, usize)> {
        self.all()
            .into_iter()
            .map(|folder| {
                let depth = if folder == self.programs {
                    PROGRAMS_DEPTH
                } else {
                    0
                };
                (folder, depth)
            })
            .collect()
    }
}

fn known_folder(
    id: &windows::core::GUID,
    flags: windows::Win32::UI::Shell::KNOWN_FOLDER_FLAG,
) -> Result<PathBuf, ()> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::SHGetKnownFolderPath;

    // The known-folder API allocates a NUL-terminated path. Copy it, then free it.
    unsafe {
        let path = SHGetKnownFolderPath(id, flags, None).map_err(|_| ())?;
        let folder = PathBuf::from(OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Ok(folder)
    }
}

fn same_text(left: &Path, right: &Path) -> bool {
    let text = |path: &Path| path.to_string_lossy().trim_end_matches('\\').to_lowercase();
    text(left) == text(right)
}

/// Whether `path` is an absolute path on a fixed local drive, decided from
/// the path and the drive type alone, without opening it. A network share,
/// including one mapped to a drive letter, is not.
pub(crate) fn on_fixed_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return false;
    }
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // DRIVE_FIXED. The root is a NUL-terminated drive root.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == 3 }
}

/// Why this profile's shell folders are not supported, if they are not. Each
/// must be in its usual place on a fixed local drive and be an ordinary
/// folder below ordinary folders. A folder is opened only after its path
/// passed the first two checks.
fn unsupported_folders(shell: &ShellFolders) -> Option<String> {
    let folders = shell.all();
    if let Some(folder) = folders.iter().find(|folder| !on_fixed_drive(folder)) {
        return Some(format!(
            "The shortcut folder {} is not on a local drive.",
            folder.display()
        ));
    }
    if let Some(folder) = shell.moved.first() {
        return Some(format!(
            "The shortcut folder {} was moved from its usual place, for example by OneDrive backup or a network profile.",
            folder.display()
        ));
    }
    for folder in folders {
        // The same check that guards each rename and delete in it later.
        let pinned = fault("check a shortcut folder")
            .and_then(|()| crate::uninstall::pin_install_directories(folder));
        if pinned.is_err() {
            return Some(format!(
                "The shortcut folder {} is missing, is a link, or is inside a linked folder.",
                folder.display()
            ));
        }
    }
    None
}

/// The previous executable as validated: its file ID, size and SHA-256,
/// measured on one handle that denied writes and renames for the whole check.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyImage {
    file_id: String,
    size: u64,
    sha256: String,
}

impl LegacyImage {
    pub(crate) fn measure(file: &File) -> io::Result<Self> {
        let identity = Identity::read(file)?;
        let size = file.metadata()?.len();
        Ok(Self {
            file_id: identity.encode(),
            size,
            sha256: digest_text(file)?,
        })
    }

    /// Whether `file`, opened in `directory` as `name`, is still this image.
    fn is(&self, file: &File, directory: &File, name: &str) -> io::Result<bool> {
        if Identity::read(file)?.encode() != self.file_id
            || file.metadata()?.len() != self.size
            || digest_text(file)? != self.sha256
        {
            return Ok(false);
        }
        let expected = final_path(directory)?.join(name);
        Ok(final_path(file)?.to_string_lossy().to_lowercase()
            == expected.to_string_lossy().to_lowercase())
    }
}

fn digest_text(file: &File) -> io::Result<String> {
    let mut reader = file;
    reader.seek(SeekFrom::Start(0))?;
    Ok(app_image::fingerprint(file)?
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// The normalized path Windows reports for an open handle.
fn final_path(file: &File) -> io::Result<PathBuf> {
    let handle = HANDLE(file.as_raw_handle());
    let mut buffer = vec![0_u16; 512];
    loop {
        // The call writes at most the buffer's length, which it is given.
        let length = unsafe {
            GetFinalPathNameByHandleW(handle, &mut buffer, GETFINALPATHNAMEBYHANDLE_FLAGS(0))
        } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < buffer.len() {
            buffer.truncate(length);
            return Ok(PathBuf::from(OsString::from_wide(&buffer)));
        }
        buffer.resize(length, 0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Before {
    Absent,
    Old,
    New,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Prepared,
    Committed,
    Retired,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u32,
    phase: Phase,
    legacy: LegacyImage,
    start: Before,
    desktop: Before,
    sign_in: Before,
    /// The historical attached sign-in link: `old` only when it converts to
    /// the standard sign-in entry.
    attached_sign_in: Before,
}

#[cfg(not(test))]
#[inline(always)]
fn fault(_: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
use faults::point as fault;

/// Test-only fault points at every fallible effect of the migration.
#[cfg(test)]
pub(crate) mod faults {
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Mode {
        /// The effect fails with an error.
        Fail,
        /// The run stops by unwinding, as if the process ended there.
        Stop,
    }

    struct Stopped;

    struct Plan {
        targets: Vec<usize>,
        mode: Mode,
        passed: Vec<String>,
        hits: Vec<String>,
    }

    thread_local! {
        static PLAN: RefCell<Option<Plan>> = const { RefCell::new(None) };
    }

    pub(crate) fn point(name: &str) -> Result<(), String> {
        let mode = PLAN.with_borrow_mut(|plan| {
            let plan = plan.as_mut()?;
            let index = plan.passed.len();
            plan.passed.push(name.to_owned());
            plan.targets.contains(&index).then(|| {
                plan.hits.push(name.to_owned());
                plan.mode
            })
        });
        match mode {
            None => Ok(()),
            Some(Mode::Fail) => Err(format!("Injected fault: {name}.")),
            Some(Mode::Stop) => std::panic::resume_unwind(Box::new(Stopped)),
        }
    }

    pub(crate) struct Outcome<T> {
        /// `None` when the run stopped.
        pub(crate) result: Option<T>,
        /// The fault points the run passed, in order.
        pub(crate) passed: Vec<String>,
        pub(crate) hits: Vec<String>,
    }

    /// Run `body` with a fault at each of the given point indexes.
    pub(crate) fn run<T>(targets: &[usize], mode: Mode, body: impl FnOnce() -> T) -> Outcome<T> {
        PLAN.set(Some(Plan {
            targets: targets.to_vec(),
            mode,
            passed: Vec::new(),
            hits: Vec::new(),
        }));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
        let plan = PLAN.take().expect("fault plan");
        let result = match result {
            Ok(value) => Some(value),
            Err(payload) if payload.is::<Stopped>() => None,
            Err(payload) => std::panic::resume_unwind(payload),
        };
        Outcome {
            result,
            passed: plan.passed,
            hits: plan.hits,
        }
    }
}

pub(crate) fn open_args(data: &Path, tray: bool) -> Vec<OsString> {
    let mut args = vec![
        "--job-monitor".into(),
        "--data-dir".into(),
        data.as_os_str().into(),
    ];
    if tray {
        args.push("--start-in-tray".into());
    }
    args
}

pub(crate) fn legacy_startup_args(data: &Path) -> Vec<OsString> {
    vec![
        "--start-attached-if-enabled".into(),
        data.as_os_str().into(),
    ]
}

fn matches_entry(path: &Path, target: &Path, arguments: &[OsString]) -> bool {
    startup::matches_existing_link(path, target, arguments).unwrap_or(false)
}

fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(format!("Could not check {}.", path.display())),
    }
}

fn read_record(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match app_image::open_image(path, FILE_SHARE_READ.0) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(unreadable_record(path)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_JOURNAL + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable_record(path))?;
    if bytes.len() as u64 > MAX_JOURNAL {
        return Err(unreadable_record(path));
    }
    Ok(Some(bytes))
}

fn unreadable_record(path: &Path) -> String {
    format!(
        "Could not verify the migration record at {}.",
        path.display()
    )
}

/// Write `bytes` beside `path` and move them into place in one rename.
fn publish(
    path: &Path,
    bytes: &[u8],
    replace: bool,
    error: impl Fn() -> String,
) -> Result<(), String> {
    let mut staged =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(&error)?).map_err(|_| error())?;
    staged.write_all(bytes).map_err(|_| error())?;
    staged.as_file().sync_all().map_err(|_| error())?;
    if replace {
        staged.persist(path).map_err(|_| error())?;
    } else {
        staged.persist_noclobber(path).map_err(|_| error())?;
    }
    Ok(())
}

/// The migration record and the exact bytes this run read or wrote.
struct Record {
    path: PathBuf,
    bytes: Vec<u8>,
    journal: Journal,
}

impl Record {
    fn load(data: &Path) -> Result<Option<Self>, String> {
        fault("read the migration record")?;
        let path = data.join(JOURNAL);
        let Some(bytes) = read_record(&path)? else {
            return Ok(None);
        };
        let journal = serde_json::from_slice::<Journal>(&bytes)
            .ok()
            .filter(|journal| journal.version == JOURNAL_VERSION)
            .ok_or_else(|| unreadable_record(&path))?;
        Ok(Some(Self {
            path,
            bytes,
            journal,
        }))
    }

    fn create(data: &Path, journal: Journal) -> Result<Self, String> {
        let path = data.join(JOURNAL);
        let bytes = serde_json::to_vec(&journal).map_err(|_| unreadable_record(&path))?;
        fault("create the migration record")?;
        publish(&path, &bytes, false, || {
            format!("Could not record the migration at {}.", path.display())
        })?;
        Ok(Self {
            path,
            bytes,
            journal,
        })
    }

    fn advance(&mut self, phase: Phase) -> Result<(), String> {
        let mut journal = self.journal.clone();
        journal.phase = phase;
        let bytes = serde_json::to_vec(&journal).map_err(|_| unreadable_record(&self.path))?;
        fault("advance the migration record")?;
        // Replace only the record this run read or wrote.
        if read_record(&self.path)?.as_deref() != Some(self.bytes.as_slice()) {
            return Err(unreadable_record(&self.path));
        }
        publish(&self.path, &bytes, true, || {
            format!("Could not record the migration at {}.", self.path.display())
        })?;
        self.bytes = bytes;
        self.journal = journal;
        Ok(())
    }

    fn delete(self) -> Result<(), String> {
        let kept = || format!("The migration record was kept at {}.", self.path.display());
        fault("delete the migration record")?;
        let _parents =
            crate::uninstall::pin_install_directories(self.path.parent().ok_or_else(kept)?)?;
        let mut file = OpenOptions::new()
            .access_mode(GENERIC_READ.0 | DELETE.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&self.path)
            .map_err(|_| kept())?;
        Identity::read(&file).map_err(|_| kept())?;
        let mut bytes = Vec::new();
        (&mut file)
            .take(MAX_JOURNAL + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| kept())?;
        if bytes != self.bytes {
            return Err(kept());
        }
        startup::delete_by_handle(&file).map_err(|_| kept())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Absent,
    Old,
    New,
    Other,
}

/// A link, its backup (only ever the verified old link) and its staged
/// replacement (only ever the verified new link).
struct Disk {
    path: At,
    backup: bool,
    staged: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Start,
    Desktop,
    SignIn,
    AttachedSignIn,
}

struct Link {
    kind: Kind,
    label: &'static str,
    path: PathBuf,
    args: Vec<OsString>,
}

fn conflict(path: &Path) -> String {
    format!("A different shortcut was kept at {}.", path.display())
}

impl Link {
    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = self
            .path
            .file_name()
            .expect("fixed shortcut name")
            .to_os_string();
        name.push(suffix);
        self.path.with_file_name(name)
    }

    fn backup(&self) -> PathBuf {
        self.sibling(BACKUP)
    }

    fn staged(&self) -> PathBuf {
        self.sibling(STAGED)
    }

    fn at(&self, path: &Path, old: &Path, new: Option<&Path>) -> Result<At, String> {
        Ok(match startup::read_entry(path)? {
            Entry::Missing => At::Absent,
            entry if entry.is(old, &self.args) => At::Old,
            entry if new.is_some_and(|new| entry.is(new, &self.args)) => At::New,
            _ => At::Other,
        })
    }

    fn disk(&self, old: &Path, new: Option<&Path>) -> Result<Disk, String> {
        fault(&format!("read the {} shortcut", self.label))?;
        let path = self.at(&self.path, old, new)?;
        let backup = match self.at(&self.backup(), old, None)? {
            At::Absent => false,
            At::Old => true,
            _ => return Err(conflict(&self.backup())),
        };
        let staged = match new {
            None => false,
            Some(new) => match self.at(&self.staged(), old, Some(new))? {
                At::Absent => false,
                At::New => true,
                _ => return Err(conflict(&self.staged())),
            },
        };
        Ok(Disk {
            path,
            backup,
            staged,
        })
    }

    /// Move the verified link at `from` to the free name `to`.
    fn rename(&self, step: &str, from: &Path, target: &Path, to: &Path) -> Result<(), String> {
        let error = || format!("Could not move the shortcut at {}.", from.display());
        fault(&format!("{step} the {} shortcut", self.label))?;
        let _parents = from
            .parent()
            .and_then(|parent| crate::uninstall::pin_install_directories(parent).ok())
            .ok_or_else(error)?;
        let file =
            startup::open_owned_link_for_move(from, target, &self.args)?.ok_or_else(error)?;
        app_image::rename_without_replacing(&file, to).map_err(|_| error())
    }

    fn remove(&self, step: &str, path: &Path, target: &Path) -> Result<(), String> {
        fault(&format!("{step} the {} shortcut", self.label))?;
        remove_exact_link(path, target, &self.args)
    }

    /// Write the new link beside its destination, and read it back.
    fn stage(&self, data: &Path, new: &Path) -> Result<(), String> {
        let staged = self.staged();
        let error = || format!("Could not prepare the shortcut at {}.", self.path.display());
        let command = self
            .args
            .iter()
            .map(|argument| {
                argument
                    .to_str()
                    .map(shortcuts::windows_argument)
                    .ok_or_else(error)
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        fault(&format!("build the {} shortcut", self.label))?;
        let bytes =
            shortcuts::windows_link_bytes(data, new, data, &command, crate::APP_DESCRIPTION)?;
        fault(&format!("stage the {} shortcut", self.label))?;
        let _parents = staged
            .parent()
            .and_then(|parent| crate::uninstall::pin_install_directories(parent).ok())
            .ok_or_else(error)?;
        publish(&staged, &bytes, false, error)?;
        if !startup::read_entry(&staged)?.is(new, &self.args) {
            return Err(conflict(&staged));
        }
        Ok(())
    }

    /// Return this link to its state before the migration.
    fn restore(&self, old: &Path, new: &Path, before: Before) -> Result<(), String> {
        let disk = self.disk(old, Some(new))?;
        if disk.backup {
            match disk.path {
                At::New => {
                    self.remove("remove", &self.path, new)?;
                    self.rename("restore", &self.backup(), old, &self.path)?;
                }
                At::Absent => self.rename("restore", &self.backup(), old, &self.path)?,
                At::Old => self.remove("drop the extra backup of", &self.backup(), old)?,
                At::Other => {
                    return Err(format!(
                        "{} The previous shortcut was kept at {}.",
                        conflict(&self.path),
                        self.backup().display()
                    ));
                }
            }
        } else if disk.path == At::New && before == Before::Absent {
            self.remove("remove", &self.path, new)?;
        }
        if disk.staged {
            self.remove("drop the staged", &self.staged(), new)?;
        }
        Ok(())
    }

    /// Delete the verified backup and staged files after the commit.
    fn clean(&self, old: &Path, new: Option<&Path>) -> Result<(), String> {
        fault(&format!("check the {} shortcut leftovers", self.label))?;
        match self.at(&self.backup(), old, None)? {
            At::Absent => {}
            At::Old => self.remove("delete the backup of", &self.backup(), old)?,
            _ => return Err(conflict(&self.backup())),
        }
        if let Some(new) = new {
            match self.at(&self.staged(), old, Some(new))? {
                At::Absent => {}
                At::New => self.remove("delete the staged", &self.staged(), new)?,
                _ => return Err(conflict(&self.staged())),
            }
        }
        Ok(())
    }
}

fn remove_exact_link(path: &Path, target: &Path, args: &[OsString]) -> Result<(), String> {
    let _parents = path
        .parent()
        .and_then(|parent| crate::uninstall::pin_local_directories(parent).ok())
        .ok_or_else(|| format!("Could not remove the shortcut at {}.", path.display()))?;
    if let Some(file) = startup::open_owned_link_for_move(path, target, args)? {
        startup::delete_by_handle(&file)
            .map_err(|_| format!("The verified shortcut was kept at {}.", path.display()))?;
    }
    Ok(())
}

struct Links {
    start: Link,
    desktop: Link,
    sign_in: Link,
    attached: Link,
    legacy: PathBuf,
    app: PathBuf,
}

impl Links {
    fn new(data: &Path, app: &Path, folders: &ShellFolders) -> Self {
        Self {
            start: Link {
                kind: Kind::Start,
                label: "Start",
                path: folders.programs.join(NAME),
                args: open_args(data, false),
            },
            desktop: Link {
                kind: Kind::Desktop,
                label: "Gaming Mode desktop",
                path: folders.desktop.join(GAMING),
                args: open_args(data, false),
            },
            sign_in: Link {
                kind: Kind::SignIn,
                label: "sign-in",
                path: folders.startup.join(NAME),
                args: open_args(data, true),
            },
            attached: Link {
                kind: Kind::AttachedSignIn,
                label: "attached sign-in",
                path: folders.startup.join(LEGACY_STARTUP),
                args: legacy_startup_args(data),
            },
            legacy: shortcuts::monitor_executable(data),
            app: app.to_path_buf(),
        }
    }

    /// The links that move to the new app, each with its state before.
    fn standard(&self, journal: &Journal) -> [(&Link, Before); 3] {
        [
            (&self.start, journal.start),
            (&self.desktop, journal.desktop),
            (&self.sign_in, journal.sign_in),
        ]
    }
}

pub(crate) fn apply(installed: &Installed, executable: &Path) -> Result<Vec<String>, String> {
    let data = &installed.data_dir;
    apply_to(
        data,
        executable,
        crate::attached_mcp::configured(installed),
        ShellFolders::current_user,
        || other_installations(data),
        shortcuts::legacy_monitor_image,
        || app_registration::register(data, executable),
    )
}

/// Other installations on this computer whose old monitor is still there.
/// Their shortcuts have the same names, so this run cannot tell them apart.
fn other_installations(data: &Path) -> Vec<PathBuf> {
    shortcuts::existing_installations()
        .into_iter()
        .filter(|folder| !same_folder(folder, data))
        .filter(|folder| !matches!(exists(&shortcuts::monitor_executable(folder)), Ok(false)))
        .collect()
}

/// Whether two paths name the same folder, also through another spelling.
fn same_folder(left: &Path, right: &Path) -> bool {
    let open = |path: &Path| {
        OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
    };
    same_text(left, right)
        || matches!((open(left), open(right)), (Ok(left), Ok(right))
            if matches!((final_path(&left), final_path(&right)), (Ok(left), Ok(right))
                if same_text(&left, &right)))
}

/// The one line shown when the migration is skipped. It links the manual
/// steps in the settings guide for this version.
pub(crate) fn skip_line(cause: &str) -> String {
    format!(
        "Render Bridge kept the old app layout. {cause} To finish the move by hand, follow \"Finish the move by hand\" at {}#finish-the-move-by-hand",
        crate::SETTINGS_GUIDE
    )
}

/// The line shown when an earlier run's changes could not all be undone yet.
pub(crate) fn unfinished_line(problem: &str) -> String {
    format!(
        "Render Bridge could not finish undoing an earlier change to its shortcuts. {problem} It will try again the next time setup or an update runs."
    )
}

/// Installed apps only adds a way to uninstall, so a failure only warns.
fn register_only(register: impl FnOnce() -> Result<(), String>) -> Vec<String> {
    fault("register Installed apps")
        .and_then(|()| register())
        .err()
        .into_iter()
        .collect()
}

/// Run the migration for the installation in `data`. An error means nothing
/// was committed in this run and its own changes were rolled back as far as
/// the message says. A setup this migration does not support, or an earlier
/// run it cannot finish undoing, gives one line instead and changes nothing
/// more. Once this run commits, it returns only warnings.
pub(crate) fn apply_to(
    data: &Path,
    executable: &Path,
    attached: bool,
    folders: impl Fn() -> Result<ShellFolders, String>,
    others: impl FnOnce() -> Vec<PathBuf>,
    measure_legacy: impl FnOnce(&Path) -> Result<LegacyImage, String>,
    register: impl FnOnce() -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let mut record = Record::load(data)?;
    if record
        .as_ref()
        .is_some_and(|record| record.journal.phase == Phase::Retired)
        && legacy_present(data)?
    {
        // An older setup ran over this folder after it migrated. Start again.
        record.take().expect("retired record").delete()?;
    }
    if let Some(prepared) = record.take_if(|record| record.journal.phase == Phase::Prepared) {
        // An earlier run stopped before its commit. Undo it, then start again.
        if let Err(problem) = finish_restore(data, executable, &folders, prepared) {
            let mut warnings = vec![unfinished_line(&problem)];
            warnings.extend(register_only(register));
            return Ok(warnings);
        }
    }
    let record = match record {
        Some(record) => record,
        None if !legacy_present(data)? => return Ok(register_only(register)),
        None => {
            let (links, mut record) =
                match prepare(data, executable, attached, &folders, others, measure_legacy) {
                    Ok(prepared) => prepared,
                    Err(cause) => {
                        // Nothing changed. Keep the old layout and update the rest.
                        let mut warnings = vec![skip_line(&cause)];
                        warnings.extend(register_only(register));
                        return Ok(warnings);
                    }
                };
            if let Err(error) = roll_forward(data, &links, &mut record) {
                return Err(roll_back(&links, record, error));
            }
            record
        }
    };
    Ok(after_commit(data, executable, record, &folders, register))
}

fn legacy_present(data: &Path) -> Result<bool, String> {
    fault("look for the old monitor")?;
    exists(&shortcuts::monitor_executable(data))
}

/// Return every link to its state before a run that stopped before its
/// commit, then delete that run's record.
fn finish_restore(
    data: &Path,
    executable: &Path,
    folders: &impl Fn() -> Result<ShellFolders, String>,
    record: Record,
) -> Result<(), String> {
    fault("locate the shortcut folders to undo")?;
    let links = Links::new(data, executable, &folders()?);
    restore(&links, &record.journal)?;
    record.delete()
}

/// Check that this setup is supported, validate the old executable, read
/// every link's state and write the record. Nothing changes before the
/// record exists, and every error says why the migration is skipped.
fn prepare(
    data: &Path,
    executable: &Path,
    attached: bool,
    folders: &impl Fn() -> Result<ShellFolders, String>,
    others: impl FnOnce() -> Vec<PathBuf>,
    measure_legacy: impl FnOnce(&Path) -> Result<LegacyImage, String>,
) -> Result<(Links, Record), String> {
    fault("locate the shortcut folders")?;
    let shell = folders()?;
    if let Some(cause) = unsupported_folders(&shell) {
        return Err(cause);
    }
    fault("look for other installations")?;
    if let Some(other) = others().first() {
        return Err(format!(
            "Another installation at {} still uses the old app, and both use the same shortcuts.",
            other.display()
        ));
    }
    let links = Links::new(data, executable, &shell);
    shortcuts::existing_monitor_executable(data)?;
    fault("validate the old monitor")?;
    let legacy = measure_legacy(&links.legacy)?;
    let attached_sign_in = if attached {
        let disk = links.attached.disk(&links.legacy, None)?;
        if disk.path == At::Old || disk.backup {
            Before::Old
        } else {
            Before::Absent
        }
    } else {
        Before::Absent
    };
    let before = |link: &Link| -> Result<Before, String> {
        let disk = link.disk(&links.legacy, Some(&links.app))?;
        Ok(match disk.path {
            At::Old => Before::Old,
            At::New => Before::New,
            At::Absent if disk.backup => Before::Old,
            At::Absent => Before::Absent,
            // Another installation's shortcut, or one changed by hand.
            At::Other => {
                return Err(format!(
                    "The shortcut at {} does not open this installation.",
                    link.path.display()
                ));
            }
        })
    };
    let journal = Journal {
        version: JOURNAL_VERSION,
        phase: Phase::Prepared,
        legacy,
        start: before(&links.start)?,
        desktop: before(&links.desktop)?,
        sign_in: before(&links.sign_in)?,
        attached_sign_in,
    };
    // A shortcut file that cannot be read as one could still start the old
    // app after the move, so the old app could never be removed.
    for (folder, depth) in shell.searched() {
        link_in(folder, depth, None)?;
    }
    Ok((links, Record::create(data, journal)?))
}

/// Stage every replacement, then switch with renames only, then commit.
fn roll_forward(data: &Path, links: &Links, record: &mut Record) -> Result<(), String> {
    let (old, new) = (links.legacy.as_path(), links.app.as_path());
    let attached = if record.journal.attached_sign_in == Before::Old {
        Some(links.attached.disk(old, None)?)
    } else {
        None
    };
    // The attached sign-in link converts while it is still there or parked.
    let converting = attached
        .as_ref()
        .is_some_and(|disk| disk.path == At::Old || disk.backup);
    let mut plan = Vec::new();
    for (link, _) in links.standard(&record.journal) {
        let disk = link.disk(old, Some(new))?;
        // A link the user removed since the record was written stays removed.
        let present = matches!(disk.path, At::Old | At::New) || disk.backup;
        let wanted =
            link.kind == Kind::Start || present || (link.kind == Kind::SignIn && converting);
        if !wanted || disk.path == At::New {
            continue;
        }
        if disk.path == At::Other {
            return Err(conflict(&link.path));
        }
        plan.push((link, disk));
    }
    for (link, disk) in &plan {
        if !disk.staged {
            link.stage(data, new)?;
        }
    }
    // The attached sign-in link moves aside first, so it never runs beside
    // the standard entry that replaces it.
    if let Some(disk) = &attached
        && disk.path == At::Old
    {
        let link = &links.attached;
        if disk.backup {
            link.remove("drop the extra backup of", &link.backup(), old)?;
        }
        link.rename("park", &link.path, old, &link.backup())?;
    }
    for (link, disk) in &plan {
        if disk.path == At::Old {
            if disk.backup {
                link.remove("drop the extra backup of", &link.backup(), old)?;
            }
            link.rename("set aside", &link.path, old, &link.backup())?;
        }
        link.rename("place", &link.staged(), new, &link.path)?;
    }
    record.advance(Phase::Committed)
}

fn append(error: &mut String, problem: &str) {
    error.push(' ');
    error.push_str(problem);
}

/// Undo a failed switch. A complete rollback deletes the record; an
/// incomplete one keeps it at prepared, and the next run finishes it.
fn roll_back(links: &Links, record: Record, error: String) -> String {
    let undone = match restore(links, &record.journal) {
        Ok(()) => record.delete(),
        Err(problems) => Err(format!(
            "Render Bridge could not undo every shortcut change yet. {problems}"
        )),
    };
    match undone {
        Ok(()) => error,
        Err(problem) => {
            format!("{error} {problem} It will finish the next time setup or an update runs.")
        }
    }
}

/// Return every link to its state in the record. An error names what was kept.
fn restore(links: &Links, journal: &Journal) -> Result<(), String> {
    let (old, new) = (links.legacy.as_path(), links.app.as_path());
    let mut problems = String::new();
    let mut sign_in_restored = true;
    // The standard sign-in entry goes back before the attached one returns.
    for (link, before) in links.standard(journal).into_iter().rev() {
        if let Err(problem) = link.restore(old, new, before) {
            sign_in_restored &= link.kind != Kind::SignIn;
            append(&mut problems, &problem);
        }
    }
    if journal.attached_sign_in == Before::Old {
        let link = &links.attached;
        let restored = if sign_in_restored {
            link.disk(old, None)
                .and_then(|disk| match (disk.backup, disk.path) {
                    (false, _) => Ok(()),
                    (true, At::Absent) => link.rename("restore", &link.backup(), old, &link.path),
                    (true, At::Old) => link.remove("drop the extra backup of", &link.backup(), old),
                    (true, _) => Err(format!(
                        "The previous shortcut was kept at {}.",
                        link.backup().display()
                    )),
                })
        } else {
            Err(format!(
                "The previous shortcut was kept at {}.",
                link.backup().display()
            ))
        };
        if let Err(problem) = restored {
            append(&mut problems, &problem);
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.trim_start().to_owned())
    }
}

/// Everything after the commit only warns. The record keeps the retry.
fn after_commit(
    data: &Path,
    executable: &Path,
    mut record: Record,
    folders: &impl Fn() -> Result<ShellFolders, String>,
    register: impl FnOnce() -> Result<(), String>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let registered = match fault("register Installed apps").and_then(|()| register()) {
        Ok(()) => true,
        Err(warning) => {
            warnings.push(warning);
            false
        }
    };
    if record.journal.phase == Phase::Retired {
        return warnings;
    }
    let legacy = shortcuts::monitor_executable(data);
    let kept = format!(
        "The old Render Bridge monitor was kept at {}. Setup tries to remove it again at the next update.",
        legacy.display()
    );
    let shell = match fault("locate the shortcut folders").and_then(|()| folders()) {
        Ok(shell) => shell,
        Err(warning) => {
            warnings.extend([warning, kept]);
            return warnings;
        }
    };
    let links = Links::new(data, executable, &shell);
    // Retire only when Installed apps and every leftover file no longer name it.
    let mut clean = registered;
    let mut leftovers = vec![
        (&links.start, Some(executable)),
        (&links.desktop, Some(executable)),
        (&links.sign_in, Some(executable)),
    ];
    if record.journal.attached_sign_in == Before::Old {
        leftovers.push((&links.attached, None));
    }
    for (link, new) in leftovers {
        if let Err(warning) = link.clean(&legacy, new) {
            warnings.push(warning);
            clean = false;
        }
    }
    if !clean {
        warnings.push(kept);
        return warnings;
    }
    match remaining_link(&shell, &legacy) {
        Ok(None) => {}
        Ok(Some(link)) => {
            warnings.push(format!(
                "The old Render Bridge monitor was kept at {} because {} still points to it.",
                legacy.display(),
                link.display()
            ));
            return warnings;
        }
        Err(warning) => {
            warnings.extend([warning, kept]);
            return warnings;
        }
    }
    if let Err(warning) = retire(data, &record.journal.legacy) {
        warnings.push(warning);
        return warnings;
    }
    if let Err(warning) = record.advance(Phase::Retired) {
        warnings.push(warning);
    }
    warnings
}

/// A shortcut that still starts the old executable. One that cannot be read,
/// or that is not a plain shell link file, is an error, so the caller keeps
/// the executable: it might still start it.
fn remaining_link(shell: &ShellFolders, legacy: &Path) -> Result<Option<PathBuf>, String> {
    for (folder, depth) in shell.searched() {
        if let Some(link) = link_in(folder, depth, Some(legacy))? {
            return Ok(Some(link));
        }
    }
    Ok(None)
}

/// The first shortcut in `folder` that starts `legacy`, if one is given. Any
/// shortcut file that cannot be read as one, and any linked subfolder, is an
/// error.
fn link_in(folder: &Path, depth: usize, legacy: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let unreadable = || format!("Could not check the shortcuts in {}.", folder.display());
    fault("list a shortcut folder")?;
    for entry in fs::read_dir(folder).map_err(|_| unreadable())? {
        let entry = entry.map_err(|_| unreadable())?;
        let path = entry.path();
        // The entry itself, without following a link or junction.
        let attributes = entry
            .metadata()
            .map_err(|_| unreadable())?
            .file_attributes();
        if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            if depth == 0 {
                continue;
            }
            // A linked folder's shortcuts cannot be checked without following it.
            if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err(format!(
                    "Could not check the shortcuts in {}.",
                    path.display()
                ));
            }
            if let Some(link) = link_in(&path, depth - 1, legacy)? {
                return Ok(Some(link));
            }
            continue;
        }
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        fault("read a remaining shortcut")?;
        match startup::read_entry(&path)? {
            Entry::Link(contents)
                if legacy.is_some_and(|legacy| startup::same_program(&contents.0, legacy)) =>
            {
                return Ok(Some(path));
            }
            Entry::Link(_) | Entry::Missing => {}
            // A linked, oversized or unparsable shortcut file, such as one a
            // cloud folder has not downloaded, might still start it.
            Entry::Other => {
                return Err(format!(
                    "Could not read the shortcut at {}.",
                    path.display()
                ));
            }
        }
    }
    Ok(None)
}

/// Delete the old executable, its marker and its folder (when empty). The
/// executable is checked on the handle that deletes it: file ID, single link,
/// size, SHA-256 and final path. Write and delete sharing stay denied, so the
/// checked bytes are the deleted bytes.
fn retire(data: &Path, expected: &LegacyImage) -> Result<(), String> {
    let executable = shortcuts::monitor_executable(data);
    let owner = shortcuts::legacy_monitor_marker(data);
    let folder = data.join(shortcuts::MONITOR_DIR);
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
    let open = |path: &Path, flags: u32| {
        OpenOptions::new()
            .access_mode(GENERIC_READ.0 | DELETE.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | flags)
            .open(path)
    };
    let open_folder = || {
        let directory = open(&folder, FILE_FLAG_BACKUP_SEMANTICS.0)?;
        if !directory
            .metadata()
            .is_ok_and(|entry| entry.is_dir() && !shortcuts::is_reparse(&entry))
        {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        Ok(directory)
    };
    let remove_folder = |directory: File| -> Result<(), String> {
        fault("delete the old monitor folder")?;
        // Windows deletes only an empty folder; another file keeps it.
        match startup::delete_by_handle(&directory) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ERROR_DIR_NOT_EMPTY.to_hresult() => Ok(()),
            Err(_) => Err(retained()),
        }
    };
    fault("check the old monitor")?;
    let _data = crate::uninstall::pin_install_directories(data)?;
    if missing(&owner) && missing(&executable) {
        // An earlier run removed both. Finish with the folder it left.
        return match open_folder() {
            Ok(directory) => remove_folder(directory),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(retained()),
        };
    }

    shortcuts::verify_monitor_directory(&folder)?;
    let directory = open_folder().map_err(|_| retained())?;
    let marker = open(&owner, 0).map_err(|_| retained())?;
    Identity::read(&marker).map_err(|_| retained())?;
    let mut stamp = Vec::new();
    (&marker)
        .take((shortcuts::MONITOR_OWNER_CONTENTS.len() + 1) as u64)
        .read_to_end(&mut stamp)
        .map_err(|_| retained())?;
    if stamp != shortcuts::MONITOR_OWNER_CONTENTS {
        return Err(retained());
    }
    match open(&executable, 0) {
        Ok(file) => {
            if !expected
                .is(&file, &directory, shortcuts::MONITOR_EXECUTABLE)
                .map_err(|_| retained())?
            {
                return Err(retained());
            }
            fault("delete the old monitor")?;
            crate::setup_cleanup::delete_staged_image(&file).map_err(|_| retained())?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(retained()),
    }
    fault("delete the old monitor marker")?;
    startup::delete_by_handle(&marker).map_err(|_| retained())?;
    drop(marker);
    remove_folder(directory)
}

pub(crate) fn unique_start_entry(data: &Path, programs: &Path, executable: &Path) -> bool {
    let canonical = programs.join(NAME);
    if !matches_entry(&canonical, executable, &open_args(data, false)) {
        return false;
    }
    let legacy = shortcuts::monitor_executable(data);
    fs::read_dir(programs).is_ok_and(|entries| {
        entries.into_iter().all(|entry| {
            entry.is_ok_and(|entry| {
                let path = entry.path();
                path == canonical
                    || !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
                    || (!startup::targets_program(&path, executable)
                        && !startup::targets_program(&path, &legacy))
            })
        })
    })
}

pub(crate) fn completion(data: &Path) -> (bool, bool) {
    let start_entry = app_image::installed(data).is_ok_and(|exe| {
        ShellFolders::current_user().is_ok_and(|folders| {
            on_fixed_drive(&folders.programs)
                && !folders.moved.contains(&folders.programs)
                && unique_start_entry(data, &folders.programs, &exe)
        })
    });
    let retired = Record::load(data)
        .is_ok_and(|record| record.is_some_and(|record| record.journal.phase == Phase::Retired));
    let monitor_removed = retired
        && matches!(exists(&shortcuts::monitor_executable(data)), Ok(false))
        && matches!(exists(&shortcuts::legacy_monitor_marker(data)), Ok(false));
    (start_entry, monitor_removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_absolute_paths_on_a_fixed_drive_count_as_local() {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(on_fixed_drive(&system));
        let mut verbatim = OsString::from(r"\\?\");
        verbatim.push(&system);
        assert!(on_fixed_drive(Path::new(&verbatim)));
        for path in [
            r"\\fixture-host\profile\Desktop",
            r"\\?\UNC\fixture-host\profile\Desktop",
            r"\\.\C:\Users",
            r"Desktop",
            r"\Users\Desktop",
            r"C:Desktop",
            r"C:\Users\..\Desktop",
        ] {
            assert!(!on_fixed_drive(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn folder_paths_compare_without_case_or_a_trailing_separator() {
        assert!(same_text(
            Path::new(r"C:\Users\Fixture\Desktop\"),
            Path::new(r"c:\users\fixture\desktop")
        ));
        assert!(!same_text(
            Path::new(r"C:\Users\Fixture\Desktop"),
            Path::new(r"C:\Users\Fixture\OneDrive\Desktop")
        ));
    }

    #[test]
    #[ignore = "reads this computer's shell folder paths"]
    fn this_computers_shell_folders_are_supported() {
        // Paths and folder handles only. No shortcut is read.
        let shell = ShellFolders::current_user().unwrap();
        assert!(shell.moved.is_empty(), "moved: {:?}", shell.moved);
        assert_eq!(unsupported_folders(&shell), None);
    }

    #[test]
    fn the_same_folder_is_found_under_another_spelling() {
        let scratch = tempfile::tempdir().unwrap();
        let folder = scratch.path().join("Install");
        let other = scratch.path().join("Other");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&other).unwrap();
        let dotted = scratch.path().join(".").join("INSTALL");
        assert!(same_folder(&folder, &dotted));
        assert!(!same_folder(&folder, &other));
        assert!(!same_folder(&folder, &scratch.path().join("Missing")));
    }
}
