//! The Windows "Installed apps" entry for an installed Render Bridge app.
//!
//! Setup records the installed app, never itself, under the current user's
//! uninstall key. The entry runs the installed app with `--uninstall`, which
//! hands the removal to a temporary copy outside the installation folder.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_CREATE_KEY_DISPOSITION,
    REG_CREATED_NEW_KEY, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::HSTRING;

use crate::shortcuts::windows_argument;

pub(crate) const UNINSTALL_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const PUBLISHER: &str = "BlackRune LLC";
const ABOUT_URL: &str = "https://github.com/BlackRune-LLC/render-mcp-bridge";
const RELEASES_URL: &str = "https://github.com/BlackRune-LLC/render-mcp-bridge/releases";
const KEY_PREFIX: &str = "BlackRune.RenderBridge.";
const RESERVATION: &str = "render-bridge-installed-apps.owner";
const REGISTER_ERROR: &str = "Windows could not list Render Bridge in Installed apps.";

/// One entry per installation folder, so two installations do not replace
/// each other's entry. The name is stable for a folder across versions.
fn key_path(data: &Path) -> String {
    key_path_in(UNINSTALL_ROOT, data)
}

pub(crate) fn key_path_in(root: &str, data: &Path) -> String {
    // FNV-1a over the case-folded path: Windows paths ignore case.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data.to_string_lossy().to_lowercase().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(r"{root}\{KEY_PREFIX}{hash:016x}")
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // The handle came from RegCreateKeyExW and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn value(&self, name: &str) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, String> {
        let mut kind = REG_VALUE_TYPE::default();
        let mut bytes = vec![0; 64 * 1024];
        let mut size = bytes.len() as u32;
        let result = unsafe {
            RegQueryValueExW(
                self.0,
                &HSTRING::from(name),
                None,
                Some(&mut kind),
                Some(bytes.as_mut_ptr()),
                Some(&mut size),
            )
        };
        match result {
            ERROR_SUCCESS => {
                bytes.truncate(size as usize);
                Ok(Some((kind, bytes)))
            }
            ERROR_FILE_NOT_FOUND => Ok(None),
            _ => Err(REGISTER_ERROR.into()),
        }
    }

    fn belongs_to(&self, data: &str) -> Result<bool, String> {
        let Some((kind, bytes)) = self.value("InstallLocation")? else {
            return Ok(false);
        };
        if kind != REG_SZ || !bytes.len().is_multiple_of(2) {
            return Ok(false);
        }
        let units: Vec<_> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let location = String::from_utf16_lossy(&units);
        let normalize = |path: &str| {
            path.trim_end_matches('\\')
                .replace('/', "\\")
                .to_lowercase()
        };
        Ok(normalize(location.trim_end_matches('\0')) == normalize(data))
    }

    fn is_empty(&self) -> Result<bool, String> {
        let mut subkeys = 0;
        let mut values = 0;
        let result = unsafe {
            RegQueryInfoKeyW(
                self.0,
                None,
                None,
                None,
                Some(&mut subkeys),
                None,
                None,
                Some(&mut values),
                None,
                None,
                None,
                None,
            )
        };
        if result != ERROR_SUCCESS {
            return Err(REGISTER_ERROR.into());
        }
        Ok(subkeys == 0 && values == 0)
    }

    fn set(&self, name: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> Result<(), String> {
        let result =
            unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, kind, Some(bytes)) };
        (result == ERROR_SUCCESS)
            .then_some(())
            .ok_or_else(|| REGISTER_ERROR.to_owned())
    }
}

fn text(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn reservation_bytes(key: &str) -> Vec<u8> {
    format!("Render Bridge Installed apps entry v1\n{key}").into_bytes()
}

fn has_reservation(data: &Path, key: &str) -> Result<bool, String> {
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let expected = reservation_bytes(key);
    let file = match crate::app_image::open_image(&data.join(RESERVATION), FILE_SHARE_READ.0) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(REGISTER_ERROR.into()),
    };
    let mut current = Vec::new();
    file.take((expected.len() + 1) as u64)
        .read_to_end(&mut current)
        .map_err(|_| REGISTER_ERROR)?;
    if current != expected {
        return Err("The Installed apps ownership record could not be verified.".into());
    }
    Ok(true)
}

fn reserve(data: &Path, key: &str) -> Result<(), String> {
    if !has_reservation(data, key)? {
        let mut file = tempfile::NamedTempFile::new_in(data).map_err(|_| REGISTER_ERROR)?;
        file.write_all(&reservation_bytes(key))
            .map_err(|_| REGISTER_ERROR)?;
        file.as_file().sync_all().map_err(|_| REGISTER_ERROR)?;
        file.persist_noclobber(data.join(RESERVATION))
            .map_err(|_| REGISTER_ERROR)?;
    }
    Ok(())
}

fn can_resume_empty_key(data: &Path, key: &str, empty: bool) -> Result<bool, String> {
    if !empty {
        return Ok(false);
    }
    has_reservation(data, key)
}

/// Record the installed app at `executable` for the installation in `data`.
pub(crate) fn register(data: &Path, executable: &Path) -> Result<(), String> {
    register_in(UNINSTALL_ROOT, data, executable)
}

pub(crate) fn register_in(root: &str, data: &Path, executable: &Path) -> Result<(), String> {
    let (Some(data_text), Some(executable_text)) = (data.to_str(), executable.to_str()) else {
        return Err(REGISTER_ERROR.into());
    };
    let name = key_path_in(root, data);
    let path = HSTRING::from(name.as_str());
    let mut preflight = HKEY::default();
    match unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_READ, &mut preflight) } {
        ERROR_FILE_NOT_FOUND => reserve(data, &name)?,
        ERROR_SUCCESS => drop(Key(preflight)),
        _ => return Err(REGISTER_ERROR.into()),
    }
    let mut handle = HKEY::default();
    let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
    let result = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &path,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_SET_VALUE,
            None,
            &mut handle,
            Some(&mut disposition),
        )
    };
    if result != ERROR_SUCCESS {
        return Err(REGISTER_ERROR.into());
    }
    let key = Key(handle);
    let created = disposition == REG_CREATED_NEW_KEY;
    if !created
        && !key.belongs_to(data_text)?
        && !can_resume_empty_key(data, &name, key.is_empty()?)?
    {
        return Err("A different Installed apps entry was kept.".into());
    }
    let uninstall = format!(
        "{} --uninstall --data-dir {}",
        windows_argument(executable_text),
        windows_argument(data_text)
    );
    let values = [
        ("InstallLocation", REG_SZ, text(data_text)),
        ("DisplayName", REG_SZ, text("Render Bridge")),
        ("DisplayVersion", REG_SZ, text(env!("CARGO_PKG_VERSION"))),
        ("Publisher", REG_SZ, text(PUBLISHER)),
        (
            "DisplayIcon",
            REG_SZ,
            text(&format!("{},0", windows_argument(executable_text))),
        ),
        ("UninstallString", REG_SZ, text(&uninstall)),
        ("URLInfoAbout", REG_SZ, text(ABOUT_URL)),
        ("HelpLink", REG_SZ, text(RELEASES_URL)),
        ("NoModify", REG_DWORD, 1_u32.to_le_bytes().to_vec()),
        ("NoRepair", REG_DWORD, 1_u32.to_le_bytes().to_vec()),
    ];
    let prior = if created {
        Vec::new()
    } else {
        values
            .iter()
            .map(|(name, _, _)| key.value(name))
            .collect::<Result<Vec<_>, _>>()?
    };
    for (index, (name, kind, bytes)) in values.iter().enumerate() {
        if let Err(error) = key.set(name, *kind, bytes) {
            let restored = if created {
                drop(key);
                unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &path) == ERROR_SUCCESS }
            } else {
                let mut restored = true;
                for ((name, _, _), original) in values.iter().zip(&prior).take(index) {
                    let ok = match original {
                        Some((kind, bytes)) => key.set(name, *kind, bytes).is_ok(),
                        None => {
                            let status = unsafe { RegDeleteValueW(key.0, &HSTRING::from(*name)) };
                            status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND
                        }
                    };
                    restored &= ok;
                }
                restored
            };
            return Err(if restored {
                error
            } else {
                format!("{error} Windows could not restore the previous Installed apps entry.")
            });
        }
    }
    Ok(())
}

/// Whether the installation in `data` has an Installed apps entry. Only
/// 0.3.0 and newer register one, so its app understands `--uninstall`.
pub(crate) fn is_registered(data: &Path) -> bool {
    let mut key = HKEY::default();
    let result = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key_path(data)),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if result != ERROR_SUCCESS {
        return false;
    }
    let _ = unsafe { RegCloseKey(key) };
    true
}

/// The installation folders of every Render Bridge entry in Installed apps.
pub(crate) fn registered_folders() -> Vec<PathBuf> {
    let mut root = HKEY::default();
    // The root key is read-only here and closed by Key's Drop.
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_ROOT),
            None,
            KEY_READ,
            &mut root,
        )
    } != ERROR_SUCCESS
    {
        return Vec::new();
    }
    let root = Key(root);
    let mut folders = Vec::new();
    for index in 0..4096 {
        let mut name = [0_u16; 256];
        let mut length = name.len() as u32;
        let result = unsafe {
            RegEnumKeyExW(
                root.0,
                index,
                Some(windows::core::PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if result != ERROR_SUCCESS {
            break;
        }
        let name = String::from_utf16_lossy(&name[..length as usize]);
        if !name.starts_with(KEY_PREFIX) {
            continue;
        }
        let mut value = [0_u16; 1024];
        let mut size = (value.len() * 2) as u32;
        let read = unsafe {
            RegGetValueW(
                root.0,
                &HSTRING::from(name.as_str()),
                &HSTRING::from("InstallLocation"),
                RRF_RT_REG_SZ,
                None,
                Some(value.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if read != ERROR_SUCCESS {
            continue;
        }
        let units = (size as usize / 2).min(value.len());
        let text = String::from_utf16_lossy(&value[..units]);
        let text = text.trim_end_matches(char::from(0));
        if !text.is_empty() {
            folders.push(PathBuf::from(text));
        }
    }
    folders
}

/// Remove the entry for the installation in `data`, if there is one.
pub(crate) fn unregister(data: &Path) -> Result<(), String> {
    unregister_in(UNINSTALL_ROOT, data)
}

pub(crate) fn check_unregister_in(root: &str, data: &Path) -> Result<bool, String> {
    use windows::Win32::Storage::FileSystem::DELETE;
    use windows::Win32::System::Registry::REG_SAM_FLAGS;

    let path = HSTRING::from(key_path_in(root, data));
    let mut handle = HKEY::default();
    match unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &path,
            None,
            KEY_READ | REG_SAM_FLAGS(DELETE.0),
            &mut handle,
        )
    } {
        ERROR_FILE_NOT_FOUND => return Ok(false),
        ERROR_SUCCESS => {}
        _ => return Err("Windows could not verify the Installed apps entry.".into()),
    }
    let key = Key(handle);
    if !key.belongs_to(data.to_str().ok_or(REGISTER_ERROR)?)? {
        return Err("A different Installed apps entry was kept.".into());
    }
    let mut subkeys = 0;
    let status = unsafe {
        RegQueryInfoKeyW(
            key.0,
            None,
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
    };
    if status != ERROR_SUCCESS || subkeys != 0 {
        return Err("Windows could not remove Render Bridge from Installed apps.".into());
    }
    Ok(true)
}

pub(crate) fn unregister_in(root: &str, data: &Path) -> Result<(), String> {
    if !check_unregister_in(root, data)? {
        return Ok(());
    }
    let result =
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key_path_in(root, data))) };
    if result == ERROR_SUCCESS || result == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err("Windows could not remove Render Bridge from Installed apps.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interrupted_empty_entry_requires_the_exact_prior_reservation() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path();
        let key = key_path(data);
        assert!(!can_resume_empty_key(data, &key, true).unwrap());

        reserve(data, &key).unwrap();
        assert!(can_resume_empty_key(data, &key, true).unwrap());
        assert!(!can_resume_empty_key(data, &key, false).unwrap());
        assert!(can_resume_empty_key(data, "different key", true).is_err());
    }

    #[test]
    fn each_installation_folder_has_its_own_stable_entry() {
        let first = key_path(Path::new(r"C:\Users\A\AppData\Local\Render Bridge"));
        assert_eq!(
            first,
            key_path(Path::new(r"c:\users\a\appdata\local\render bridge"))
        );
        assert_ne!(first, key_path(Path::new(r"D:\Render Bridge")));
        assert!(first.starts_with(UNINSTALL_ROOT));
    }
}
