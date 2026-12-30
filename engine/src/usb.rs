use anyhow::{anyhow, Result};
use otter_core::{ActionReport, UsbDrive};

const DRIVE_REMOVABLE: u32 = 2;

#[cfg(windows)]
pub fn list_usb_drives() -> Vec<UsbDrive> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        QueryDosDeviceW,
    };

    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();

    for i in 0..26u32 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let ch = (b'A' + i as u8) as char;
        let letter = format!("{ch}:");
        let root = format!("{ch}:\\");
        let root_w: Vec<u16> = OsStr::new(&root).encode_wide().chain(Some(0)).collect();

        let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        if dtype != DRIVE_REMOVABLE {
            continue;
        }

        let mut vol_name = [0u16; 260];
        let mut fs_name = [0u16; 260];
        let ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                vol_name.as_mut_ptr(),
                vol_name.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            )
        };
        let label = if ok != 0 {
            let len = vol_name.iter().position(|&c| c == 0).unwrap_or(0);
            let s = String::from_utf16_lossy(&vol_name[..len]);
            if s.is_empty() {
                "Removable Disk".to_string()
            } else {
                s
            }
        } else {
            "Removable Disk".to_string()
        };

        let file_system = if ok != 0 {
            let len = fs_name.iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf16_lossy(&fs_name[..len])
        } else {
            String::new()
        };

        let mut free_bytes: u64 = 0;
        let mut total_bytes: u64 = 0;
        let mut total_free: u64 = 0;
        unsafe {
            GetDiskFreeSpaceExW(
                root_w.as_ptr(),
                &mut free_bytes,
                &mut total_bytes,
                &mut total_free,
            );
        }

        let letter_w: Vec<u16> = OsStr::new(&letter).encode_wide().chain(Some(0)).collect();
        let mut dev_buf = [0u16; 260];
        let dlen = unsafe {
            QueryDosDeviceW(letter_w.as_ptr(), dev_buf.as_mut_ptr(), dev_buf.len() as u32)
        };
        let device_name = if dlen > 0 {
            let end = dev_buf.iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf16_lossy(&dev_buf[..end])
        } else {
            String::new()
        };

        drives.push(UsbDrive {
            letter,
            root_path: root,
            label,
            file_system,
            total_bytes,
            free_bytes,
            device_name,
        });
    }

    drives
}

#[cfg(not(windows))]
pub fn list_usb_drives() -> Vec<UsbDrive> {
    Vec::new()
}

/// Safely lock, dismount, and eject a removable USB volume (e.g. "E:" or "E:\\").
#[cfg(windows)]
pub fn eject_usb_drive(drive_letter: &str) -> Result<ActionReport> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, IOCTL_STORAGE_EJECT_MEDIA,
        IOCTL_STORAGE_MEDIA_REMOVAL,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let clean = drive_letter.trim().trim_end_matches('\\');
    if clean.len() != 2 || !clean.ends_with(':') {
        return Err(anyhow!("Invalid drive letter: {drive_letter}"));
    }

    let vol_path = format!(r"\\.\{clean}");
    let vol_w: Vec<u16> = OsStr::new(&vol_path).encode_wide().chain(Some(0)).collect();

    let handle = unsafe {
        CreateFileW(
            vol_w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(anyhow!(
            "Could not open volume {clean} (it may already be ejected or require elevation)"
        ));
    }

    struct HandleGuard(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let _guard = HandleGuard(handle);

    let mut bytes_returned: u32 = 0;

    // 1. Lock volume
    let locked = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_LOCK_VOLUME,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
        )
    };
    if locked == 0 {
        return Err(anyhow!(
            "Volume {clean} is still in use — inspect locks and release them first"
        ));
    }

    // 2. Dismount volume
    let dismounted = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_DISMOUNT_VOLUME,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
        )
    };
    if dismounted == 0 {
        return Err(anyhow!("Failed to dismount volume {clean}"));
    }

    // 3. Allow media removal & eject
    let prevent: u8 = 0;
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_MEDIA_REMOVAL,
            &prevent as *const u8 as *const _,
            1,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
        );
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_EJECT_MEDIA,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
        );
    }

    Ok(ActionReport {
        success: true,
        message: format!("Safely ejected {clean} — you can now unplug the USB drive"),
        details: vec![],
    })
}

#[cfg(not(windows))]
pub fn eject_usb_drive(_drive_letter: &str) -> Result<ActionReport> {
    Err(anyhow!("Windows only"))
}
