//! Transactional changes to the Windows shell entries for a previous install.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::{
    app_image, app_registration, setup::Installed, setup_cleanup::Identity, shortcuts, startup,
};

const NAME: &str = "Render Bridge.lnk";
const GAMING: &str = "Render Bridge Gaming Mode.lnk";
pub(crate) const LEGACY_STARTUP: &str = "ComfyUI MCP server.lnk";
const JOURNAL: &str = "render-bridge-legacy-migration.json";
const COMMITTED: &str = "render-bridge-legacy-entries.committed";
const RETIRED: &str = "render-bridge-legacy-monitor.retired";
const STAMP: &[u8] = b"Render Bridge legacy migration v1
";
const MAX_JOURNAL: u64 = 2048;

pub(crate) struct ShellFolders {
    pub(crate) programs: PathBuf,
    pub(crate) desktop: PathBuf,
    pub(crate) startup: PathBuf,
}

impl ShellFolders {
    fn current_user() -> Result<Self, String> {
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_Startup};

        let error = "Could not locate the Windows shortcut folders.";
        Ok(Self {
            programs: shortcuts::windows_known_folder(&FOLDERID_Programs, error)?,
            desktop: shortcuts::windows_known_folder(&FOLDERID_Desktop, error)?,
            startup: shortcuts::windows_known_folder(&FOLDERID_Startup, error)?,
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    legacy_identity: String,
    desktop: bool,
    startup: bool,
    dedicated: bool,
}

fn open_args(data: &Path, tray: bool) -> Vec<OsString> {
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
    let error = || {
        format!(
            "Could not verify the migration record at {}.",
            path.display()
        )
    };
    let file = match app_image::open_image(path, FILE_SHARE_READ.0) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(error()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_JOURNAL + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| error())?;
    if bytes.len() as u64 > MAX_JOURNAL {
        return Err(error());
    }
    Ok(Some(bytes))
}

fn publish_record(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let error = || format!("Could not record the migration at {}.", path.display());
    let mut staged =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(error)?).map_err(|_| error())?;
    staged.write_all(bytes).map_err(|_| error())?;
    staged.as_file().sync_all().map_err(|_| error())?;
    staged.persist_noclobber(path).map_err(|_| error())?;
    Ok(())
}

fn stamped(path: &Path) -> Result<bool, String> {
    match read_record(path)? {
        Some(bytes) if bytes == STAMP => Ok(true),
        Some(_) => Err(format!(
            "Could not verify the migration record at {}.",
            path.display()
        )),
        None => Ok(false),
    }
}

struct Link {
    path: PathBuf,
    args: Vec<OsString>,
    required: bool,
}

impl Link {
    fn backup(&self) -> PathBuf {
        let mut name = self
            .path
            .file_name()
            .expect("fixed shortcut name")
            .to_os_string();
        name.push(".render-bridge-previous");
        self.path.with_file_name(name)
    }

    fn verify_destination(&self, old: &Path, new: &Path) -> Result<(), String> {
        if exists(&self.path)?
            && !matches_entry(&self.path, old, &self.args)
            && !matches_entry(&self.path, new, &self.args)
        {
            return Err(format!(
                "A different shortcut was kept at {}.",
                self.path.display()
            ));
        }
        let backup = self.backup();
        if exists(&backup)? && !matches_entry(&backup, old, &self.args) {
            return Err(format!(
                "An unverified shortcut backup was kept at {}.",
                backup.display()
            ));
        }
        Ok(())
    }

    fn repoint(&self, data: &Path, old: &Path, new: &Path) -> Result<bool, String> {
        if !self.required || matches_entry(&self.path, new, &self.args) {
            return Ok(false);
        }
        let error = || format!("Could not update the shortcut at {}.", self.path.display());
        let _parents =
            crate::uninstall::pin_install_directories(self.path.parent().ok_or_else(error)?)?;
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
        let original = startup::open_owned_link_for_move(&self.path, old, &self.args)?;
        let backup = self.backup();
        if let Some(original) = &original {
            app_image::rename_without_replacing(original, &backup).map_err(|_| error())?;
        }
        if let Err(message) =
            shortcuts::write_windows_link(&self.path, new, data, &command, crate::APP_DESCRIPTION)
        {
            if let Some(original) = &original
                && app_image::rename_without_replacing(original, &self.path).is_err()
            {
                return Err(format!(
                    "{message} The old shortcut was kept at {}.",
                    backup.display()
                ));
            }
            return Err(message);
        }
        Ok(true)
    }

    fn rollback(&self, old: &Path, new: &Path) -> Result<(), String> {
        let error = || format!("Could not restore the shortcut at {}.", self.path.display());
        let _parents =
            crate::uninstall::pin_install_directories(self.path.parent().ok_or_else(error)?)?;
        let backup = self.backup();
        let former = startup::open_owned_link_for_move(&backup, old, &self.args)?;
        remove_exact_link(&self.path, new, &self.args)?;
        if let Some(former) = former {
            app_image::rename_without_replacing(&former, &self.path).map_err(|_| {
                format!(
                    "{} The previous shortcut was kept at {}.",
                    error(),
                    backup.display()
                )
            })?;
        }
        Ok(())
    }

    fn park(&self, target: &Path) -> Result<bool, String> {
        let error = || {
            format!(
                "Could not move the verified shortcut at {}.",
                self.path.display()
            )
        };
        let _parents =
            crate::uninstall::pin_install_directories(self.path.parent().ok_or_else(error)?)?;
        let Some(file) = startup::open_owned_link_for_move(&self.path, target, &self.args)? else {
            return Ok(false);
        };
        app_image::rename_without_replacing(&file, &self.backup()).map_err(|_| error())?;
        Ok(true)
    }

    fn restore_parked(&self, target: &Path) -> Result<(), String> {
        let error = || {
            format!(
                "The previous shortcut was kept at {}.",
                self.backup().display()
            )
        };
        let _parents =
            crate::uninstall::pin_install_directories(self.path.parent().ok_or_else(error)?)?;
        let file = startup::open_owned_link_for_move(&self.backup(), target, &self.args)?
            .ok_or_else(error)?;
        app_image::rename_without_replacing(&file, &self.path).map_err(|_| error())
    }

    fn clean_backup(&self, old: &Path) -> Result<(), String> {
        let backup = self.backup();
        remove_exact_link(&backup, old, &self.args)
    }
}

fn remove_exact_link(path: &Path, target: &Path, args: &[OsString]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or("The shortcut folder could not be verified.")?;
    let _parents = crate::uninstall::pin_local_directories(parent)?;
    if let Some(file) = startup::open_owned_link_for_move(path, target, args)? {
        startup::delete_by_handle(&file)
            .map_err(|_| format!("The verified shortcut was kept at {}.", path.display()))?;
    }
    Ok(())
}

pub(crate) fn apply(installed: &Installed, executable: &Path) -> Result<Vec<String>, String> {
    let data = &installed.data_dir;
    let earlier = data.join(JOURNAL);
    if !exists(&earlier)? && !exists(&shortcuts::monitor_executable(data))? {
        app_registration::register(data, executable)?;
        return Ok(Vec::new());
    }
    let folders = ShellFolders::current_user()?;
    apply_to(
        data,
        executable,
        &folders,
        crate::attached_mcp::configured(installed),
        shortcuts::legacy_monitor_identity,
        || app_registration::register(data, executable),
    )
}

pub(crate) fn apply_to(
    data: &Path,
    executable: &Path,
    folders: &ShellFolders,
    attached: bool,
    identify_legacy: impl FnOnce(&Path) -> Result<Identity, String>,
    register: impl FnOnce() -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let start = folders.programs.join(NAME);
    let desktop = folders.desktop.join(GAMING);
    let startup = folders.startup.join(NAME);
    let dedicated = folders.startup.join(LEGACY_STARTUP);
    let legacy = shortcuts::monitor_executable(data);
    let ordinary_args = open_args(data, false);
    let sign_in_args = open_args(data, true);
    let dedicated_args = legacy_startup_args(data);
    let journal = data.join(JOURNAL);
    let committed = data.join(COMMITTED);
    let retired = data.join(RETIRED);
    let already_committed = stamped(&committed)?;
    let saved = read_record(&journal)?;
    let new_record = saved.is_none();
    let intent = match saved {
        Some(bytes) => serde_json::from_slice::<Intent>(&bytes)
            .map_err(|_| "Could not read the pending Render Bridge migration.")?,
        None if already_committed => return Err("Could not find the migration intent.".into()),
        None => {
            shortcuts::existing_monitor_executable(data)?;
            let legacy_identity = identify_legacy(&legacy)?.encode();
            let dedicated = attached && matches_entry(&dedicated, &legacy, &dedicated_args);
            Intent {
                legacy_identity,
                desktop: matches_entry(&desktop, &legacy, &ordinary_args)
                    || matches_entry(&desktop, executable, &ordinary_args),
                startup: dedicated
                    || matches_entry(&startup, &legacy, &sign_in_args)
                    || matches_entry(&startup, executable, &sign_in_args),
                dedicated,
            }
        }
    };
    let legacy_identity = Identity::parse(OsString::from(&intent.legacy_identity).as_os_str())
        .ok_or("Could not read the saved old executable identity.")?;
    let links = [
        Link {
            path: start,
            args: ordinary_args,
            required: true,
        },
        Link {
            path: desktop,
            args: open_args(data, false),
            required: intent.desktop,
        },
        Link {
            path: startup,
            args: sign_in_args,
            required: intent.startup,
        },
    ];
    let dedicated = Link {
        path: dedicated,
        args: dedicated_args,
        required: intent.dedicated,
    };
    if !already_committed {
        for link in links
            .iter()
            .chain(std::iter::once(&dedicated))
            .filter(|link| link.required)
        {
            link.verify_destination(&legacy, executable)?;
        }
        if new_record {
            let bytes = serde_json::to_vec(&intent)
                .map_err(|_| "Could not save the Render Bridge migration.")?;
            publish_record(&journal, &bytes)?;
        }
        // Park the former dedicated link before creating its replacement.
        // This avoids ever adding a second active sign-in entry.
        let parked = dedicated.required && dedicated.park(&legacy)?;
        let mut changed = Vec::new();
        let commit = (|| {
            for link in &links {
                if link.repoint(data, &legacy, executable)? {
                    changed.push(link);
                }
            }
            register()
        })();
        if let Err(mut error) = commit {
            for link in changed.into_iter().rev() {
                if let Err(rollback) = link.rollback(&legacy, executable) {
                    error.push(' ');
                    error.push_str(&rollback);
                }
            }
            if parked && let Err(rollback) = dedicated.restore_parked(&legacy) {
                error.push(' ');
                error.push_str(&rollback);
            }
            return Err(error);
        }
        // Shell and registry already use the new app. Preserve that commit
        // if recording it or retiring backups is interrupted.
        if let Err(warning) = publish_record(&committed, STAMP) {
            return Ok(vec![warning]);
        }
    } else {
        register()?;
    }

    let mut backup_warnings = Vec::new();
    for link in links
        .iter()
        .chain(std::iter::once(&dedicated))
        .filter(|link| link.required)
    {
        if let Err(warning) = link.clean_backup(&legacy) {
            backup_warnings.push(warning);
        }
    }
    if !backup_warnings.is_empty() {
        return Ok(backup_warnings);
    }
    if !stamped(&retired)? {
        if let Some(conflict) = other_legacy_link(folders, &legacy)? {
            return Ok(vec![format!(
                "The old Render Bridge monitor was kept at {} because {} still points to it.",
                legacy.display(),
                conflict.display()
            )]);
        }
        if let Err(warning) = shortcuts::retire_legacy_monitor(data, &legacy_identity) {
            return Ok(vec![warning]);
        }
        if let Err(warning) = publish_record(&retired, STAMP) {
            return Ok(vec![warning]);
        }
    }
    Ok(Vec::new())
}

fn other_legacy_link(folders: &ShellFolders, legacy: &Path) -> Result<Option<PathBuf>, String> {
    for folder in [&folders.programs, &folders.desktop, &folders.startup] {
        let entries = fs::read_dir(folder)
            .map_err(|_| format!("Could not verify shortcuts at {}.", folder.display()))?;
        for entry in entries {
            let path = entry
                .map_err(|_| "Could not verify a Windows shortcut.")?
                .path();
            if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
                && startup::targets_program(&path, legacy)
            {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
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
        ShellFolders::current_user()
            .is_ok_and(|folders| unique_start_entry(data, &folders.programs, &exe))
    });
    let monitor_removed = stamped(&data.join(RETIRED)).unwrap_or(false)
        && matches!(exists(&shortcuts::monitor_executable(data)), Ok(false))
        && matches!(exists(&shortcuts::legacy_monitor_marker(data)), Ok(false));
    (start_entry, monitor_removed)
}
