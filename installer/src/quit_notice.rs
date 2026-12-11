use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegSetValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

const APP_ID: &str = "BlackRune.RenderBridge";

pub(crate) fn show(message: &str) {
    if !register() || toast(message).is_err() {
        crate::diagnostics::server_lifecycle("quit_notice_unavailable");
        // Windows can disable desktop notifications. The files and owned
        // processes are already closed, so only the information box remains.
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(message),
                w!("Render Bridge"),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}

fn toast(message: &str) -> windows::core::Result<()> {
    // The root window's thread already has a COM apartment. The toast
    // belongs to Windows and remains visible after our tray icon is removed.
    let xml = XmlDocument::new()?;
    let message = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    xml.LoadXml(&HSTRING::from(format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>Render Bridge</text><text>{message}</text></binding></visual></toast>"
    )))?;
    let notification = ToastNotification::CreateToastNotification(&xml)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?;
    if notifier.Setting()? != windows::UI::Notifications::NotificationSetting::Enabled {
        return Err(windows::core::Error::from(
            windows::Win32::Foundation::E_ACCESSDENIED,
        ));
    }
    notifier.Show(&notification)
}

fn register() -> bool {
    let path = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
    let mut key = HKEY::default();
    if unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &path,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    } != ERROR_SUCCESS
    {
        return false;
    }
    let result = set_text(key, w!("DisplayName"), "Render Bridge")
        // Display-only toast: an unimplemented activator keeps the message
        // in Notification Center without opening a process on click.
        && set_text(key, w!("CustomActivator"), "{997976C7-69D8-4D64-9C70-733E1D33AE31}");
    let _ = unsafe { RegCloseKey(key) };
    result
}

fn set_text(key: HKEY, name: windows::core::PCWSTR, text: &str) -> bool {
    let bytes: Vec<_> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(&bytes)) == ERROR_SUCCESS }
}
