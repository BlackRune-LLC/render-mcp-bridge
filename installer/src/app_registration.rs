//! The Windows "Installed apps" entry for an installed Render Bridge app.
//!
//! Setup records the installed app, never itself, under the current user's
//! uninstall key. The entry runs the installed app with `--uninstall`, which
//! hands the removal to a temporary copy outside the installation folder.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegEnumKeyExW,
    RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::core::HSTRING;

use crate::shortcuts::windows_argument;

const UNINSTALL_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const PUBLISHER: &str = "BlackRune LLC";
const ABOUT_URL: &str = "https://github.com/BlackRune-LLC/render-mcp-bridge";
const RELEASES_URL: &str = "https://github.com/BlackRune-LLC/render-mcp-bridge/releases";
const KEY_PREFIX: &str = "BlackRune.RenderBridge.";
const REGISTER_ERROR: &str = "Windows could not list Render Bridge in Installed apps.";

/// One entry per installation folder, so two installations do not replace
/// each other's entry. The name is stable for a folder across versions.
fn key_path(data: &Path) -> String {
    // FNV-1a over the case-folded path: Windows paths ignore case.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data.to_string_lossy().to_lowercase().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(r"{UNINSTALL_ROOT}\{KEY_PREFIX}{hash:016x}")
}

fn display_name(data: &Path) -> String {
    let default = crate::setup::default_data_dir().ok();
    let is_default = default.is_some_and(|default| {
        default.to_string_lossy().to_lowercase() == data.to_string_lossy().to_lowercase()
    });
    match data.file_name().and_then(|name| name.to_str()) {
        Some(folder) if !is_default => format!("Render Bridge ({folder})"),
        _ => "Render Bridge".into(),
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // The handle came from RegCreateKeyExW and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn text(&self, name: &str, value: &str) -> Result<(), String> {
        let bytes: Vec<u8> = value
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        self.set(name, REG_SZ, &bytes)
    }

    fn number(&self, name: &str, value: u32) -> Result<(), String> {
        self.set(name, REG_DWORD, &value.to_le_bytes())
    }

    fn set(&self, name: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> Result<(), String> {
        let result =
            unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, kind, Some(bytes)) };
        (result == ERROR_SUCCESS)
            .then_some(())
            .ok_or_else(|| REGISTER_ERROR.to_owned())
    }
}

/// Record the installed app at `executable` for the installation in `data`.
pub(crate) fn register(data: &Path, executable: &Path) -> Result<(), String> {
    let (Some(data_text), Some(executable_text)) = (data.to_str(), executable.to_str()) else {
        return Err(REGISTER_ERROR.into());
    };
    let mut handle = HKEY::default();
    let result = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key_path(data)),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut handle,
            None,
        )
    };
    if result != ERROR_SUCCESS {
        return Err(REGISTER_ERROR.into());
    }
    let key = Key(handle);
    let uninstall = format!(
        "{} --uninstall --data-dir {}",
        windows_argument(executable_text),
        windows_argument(data_text)
    );
    key.text("DisplayName", &display_name(data))?;
    key.text("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
    key.text("Publisher", PUBLISHER)?;
    key.text("DisplayIcon", &format!("{executable_text},0"))?;
    key.text("InstallLocation", data_text)?;
    key.text("UninstallString", &uninstall)?;
    key.text("URLInfoAbout", ABOUT_URL)?;
    key.text("HelpLink", RELEASES_URL)?;
    key.number("NoModify", 1)?;
    key.number("NoRepair", 1)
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
    let result = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key_path(data))) };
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
