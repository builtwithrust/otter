use anyhow::{anyhow, Result};

const MENU_KEY_NAME: &str = "Otter";
const MENU_DISPLAY_LABEL: &str = "Unlock with Otter";
const STARTUP_VALUE_NAME: &str = "Otter";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

const CONTEXT_PATHS: &[(&str, &str)] = &[
    (r"Software\Classes\*\shell\Otter", "\"%1\""),
    (r"Software\Classes\Directory\shell\Otter", "\"%1\""),
    (r"Software\Classes\Directory\Background\shell\Otter", "\"%V\""),
    (r"Software\Classes\Drive\shell\Otter", "\"%1\""),
];

/// What Explorer runs for a menu entry: this exe with the clicked path as the target.
fn context_command(exe: &str, arg: &str) -> String {
    format!("\"{exe}\" --target {arg}")
}

/// What Windows runs at sign-in: this exe, straight to the tray.
fn startup_command(exe: &str) -> String {
    format!("\"{exe}\" --tray")
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
fn set_reg_sz(subkey: &str, value_name: Option<&str>, data: &str) -> Result<()> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let subkey_w = to_wide(subkey);
    let mut hkey: HKEY = std::ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(anyhow!("RegCreateKeyExW({subkey}) failed: {status}"));
    }

    let val_w = value_name.map(to_wide);
    let data_w = to_wide(data);
    let status = unsafe {
        RegSetValueExW(
            hkey,
            val_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            0,
            REG_SZ,
            data_w.as_ptr() as *const u8,
            (data_w.len() * 2) as u32,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    if status != 0 {
        return Err(anyhow!("RegSetValueExW({subkey}) failed: {status}"));
    }
    Ok(())
}

#[cfg(windows)]
pub fn register_context_menu() -> Result<()> {
    let exe = std::env::current_exe()?;
    let exe_str = exe.to_string_lossy().to_string();

    for (base, arg) in CONTEXT_PATHS {
        set_reg_sz(base, None, MENU_DISPLAY_LABEL)?;
        set_reg_sz(base, Some("Icon"), &format!("\"{exe_str}\",0"))?;
        let cmd_key = format!(r"{base}\command");
        set_reg_sz(&cmd_key, None, &context_command(&exe_str, arg))?;
    }
    Ok(())
}

#[cfg(windows)]
fn delete_tree(subkey: &str) {
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    let subkey_w = to_wide(subkey);
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, subkey_w.as_ptr());
    }
}

#[cfg(windows)]
pub fn unregister_context_menu() -> Result<()> {
    for (base, _) in CONTEXT_PATHS {
        delete_tree(base);
    }
    Ok(())
}

#[cfg(windows)]
pub fn is_context_menu_registered() -> bool {
    key_exists(&format!(r"Software\Classes\Directory\shell\{MENU_KEY_NAME}"))
}

#[cfg(windows)]
fn key_exists(subkey: &str) -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    let subkey_w = to_wide(subkey);
    let mut hkey: HKEY = std::ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status == 0 {
        unsafe {
            RegCloseKey(hkey);
        }
        true
    } else {
        false
    }
}

#[cfg(windows)]
pub fn set_startup_registered(enabled: bool) -> Result<()> {
    if enabled {
        let exe = std::env::current_exe()?;
        let cmd = startup_command(&exe.to_string_lossy());
        set_reg_sz(RUN_KEY, Some(STARTUP_VALUE_NAME), &cmd)?;
    } else {
        delete_run_value(STARTUP_VALUE_NAME);
    }
    Ok(())
}

#[cfg(windows)]
fn delete_run_value(name: &str) {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    };
    {
        let subkey_w = to_wide(RUN_KEY);
        let val_w = to_wide(name);
        let mut hkey: HKEY = std::ptr::null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_WRITE,
                &mut hkey,
            )
        };
        if status == 0 {
            unsafe {
                RegDeleteValueW(hkey, val_w.as_ptr());
                RegCloseKey(hkey);
            }
        }
    }
}

#[cfg(windows)]
pub fn is_startup_registered() -> bool {
    run_value_exists(STARTUP_VALUE_NAME)
}

#[cfg(windows)]
fn run_value_exists(name: &str) -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    let subkey_w = to_wide(RUN_KEY);
    let val_w = to_wide(name);
    let mut hkey: HKEY = std::ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status != 0 {
        return false;
    }
    let mut size: u32 = 0;
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    res == 0
}

#[cfg(not(windows))]
pub fn register_context_menu() -> Result<()> {
    Err(anyhow!("Windows only"))
}
#[cfg(not(windows))]
pub fn unregister_context_menu() -> Result<()> {
    Err(anyhow!("Windows only"))
}
#[cfg(not(windows))]
pub fn is_context_menu_registered() -> bool {
    false
}
#[cfg(not(windows))]
pub fn set_startup_registered(_enabled: bool) -> Result<()> {
    Err(anyhow!("Windows only"))
}
#[cfg(not(windows))]
pub fn is_startup_registered() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    // Pure checks only: these never write to the registry, so an Otter in use on this PC is left alone.

    #[test]
    fn the_menu_is_registered_for_files_folders_folder_backgrounds_and_drives() {
        let keys: Vec<&str> = CONTEXT_PATHS.iter().map(|(key, _)| *key).collect();
        assert_eq!(
            keys,
            [
                r"Software\Classes\*\shell\Otter",
                r"Software\Classes\Directory\shell\Otter",
                r"Software\Classes\Directory\Background\shell\Otter",
                r"Software\Classes\Drive\shell\Otter",
            ]
        );
        // Every key is under the current user (no admin needed) and ends in the one name unregister removes.
        for (key, _) in CONTEXT_PATHS {
            assert!(key.starts_with(r"Software\Classes\") && key.ends_with(&format!(r"\shell\{MENU_KEY_NAME}")));
        }
        // The key `is_context_menu_registered` looks at is one of those that register writes.
        assert!(keys.contains(&format!(r"Software\Classes\Directory\shell\{MENU_KEY_NAME}").as_str()));
        assert_eq!(MENU_DISPLAY_LABEL, "Unlock with Otter");
    }

    #[test]
    fn a_folder_background_passes_the_folder_itself() {
        for (key, arg) in CONTEXT_PATHS {
            let expected = if key.contains("Background") { "\"%V\"" } else { "\"%1\"" };
            assert_eq!(*arg, expected, "{key}");
        }
    }

    #[test]
    fn commands_quote_the_exe_so_a_path_with_spaces_works() {
        assert_eq!(
            context_command(r"C:\My Tools\otter.exe", "\"%1\""),
            r#""C:\My Tools\otter.exe" --target "%1""#
        );
        assert_eq!(startup_command(r"C:\My Tools\otter.exe"), r#""C:\My Tools\otter.exe" --tray"#);
        assert_eq!(STARTUP_VALUE_NAME, "Otter");
    }
}
