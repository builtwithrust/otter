use anyhow::{anyhow, Result};
use otter_core::ActionReport;
use std::path::Path;

#[cfg(windows)]
pub fn enable_debug_privilege() -> Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LUID};
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return Err(anyhow!("OpenProcessToken failed"));
        }

        let name: Vec<u16> = OsStr::new("SeDebugPrivilege")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut luid = LUID {
            LowPart: 0,
            HighPart: 0,
        };
        let ok = LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut luid);
        if ok == 0 {
            CloseHandle(token);
            return Err(anyhow!("LookupPrivilegeValueW failed"));
        }

        let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
        tp.PrivilegeCount = 1;
        tp.Privileges[0].Luid = luid;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;

        AdjustTokenPrivileges(token, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
        CloseHandle(token);
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn enable_debug_privilege() -> Result<()> {
    Ok(())
}

/// Close a single handle in a remote process using DUPLICATE_CLOSE_SOURCE.
#[cfg(windows)]
pub fn close_remote_handle(pid: u32, handle_value: usize) -> Result<ActionReport> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, DuplicateHandle, DUPLICATE_CLOSE_SOURCE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE,
    };

    unsafe {
        let proc = OpenProcess(PROCESS_DUP_HANDLE, 0, pid);
        if proc.is_null() || proc == INVALID_HANDLE_VALUE {
            return Err(anyhow!(
                "Cannot open PID {pid} (try elevating to Administrator)"
            ));
        }

        let mut dup: HANDLE = std::ptr::null_mut();
        let ok = DuplicateHandle(
            proc,
            handle_value as HANDLE,
            GetCurrentProcess(),
            &mut dup,
            0,
            0,
            DUPLICATE_CLOSE_SOURCE,
        );
        if !dup.is_null() && dup != INVALID_HANDLE_VALUE {
            CloseHandle(dup);
        }
        CloseHandle(proc);

        if ok == 0 {
            return Err(anyhow!(
                "Failed to close handle 0x{handle_value:X} in PID {pid}"
            ));
        }
    }

    Ok(ActionReport {
        success: true,
        message: format!("Closed handle 0x{handle_value:X} in PID {pid}"),
        details: vec![],
    })
}

#[cfg(not(windows))]
pub fn close_remote_handle(_pid: u32, _handle_value: usize) -> Result<ActionReport> {
    Err(anyhow!("Windows only"))
}

/// Ask all top-level windows belonging to `pid` to close gracefully via WM_CLOSE.
#[cfg(windows)]
pub fn close_process_graceful(pid: u32) -> Result<ActionReport> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    struct Ctx {
        target_pid: u32,
        sent: usize,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut Ctx);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid == ctx.target_pid {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            ctx.sent += 1;
        }
        1
    }

    let mut ctx = Ctx {
        target_pid: pid,
        sent: 0,
    };
    unsafe {
        EnumWindows(Some(enum_cb), &mut ctx as *mut Ctx as LPARAM);
    }

    if ctx.sent == 0 {
        return Ok(ActionReport {
            success: false,
            message: format!("PID {pid} has no top-level windows to close gracefully (use Force Kill)"),
            details: vec![],
        });
    }

    Ok(ActionReport {
        success: true,
        message: format!("Sent close request to {} window(s) of PID {pid}", ctx.sent),
        details: vec![],
    })
}

#[cfg(not(windows))]
pub fn close_process_graceful(_pid: u32) -> Result<ActionReport> {
    Err(anyhow!("Windows only"))
}

/// Forcefully terminate a process by PID.
#[cfg(windows)]
pub fn terminate_process(pid: u32) -> Result<ActionReport> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return Err(anyhow!(
                "Cannot open PID {pid} for termination (try elevating to Administrator)"
            ));
        }
        let ok = TerminateProcess(h, 1);
        CloseHandle(h);
        if ok == 0 {
            return Err(anyhow!("TerminateProcess failed for PID {pid}"));
        }
    }

    Ok(ActionReport {
        success: true,
        message: format!("Terminated process PID {pid}"),
        details: vec![],
    })
}

#[cfg(not(windows))]
pub fn terminate_process(_pid: u32) -> Result<ActionReport> {
    Err(anyhow!("Windows only"))
}

/// Delete a file or folder (either to Recycle Bin or permanently).
#[cfg(windows)]
pub fn delete_target(raw_path: &str, recycle_bin: bool) -> Result<ActionReport> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FO_DELETE, SHFILEOPSTRUCTW,
    };

    let target = otter_core::normalize_win_path(raw_path);
    if otter_core::is_drive_root(&target) {
        return Err(anyhow!("Refusing to delete a drive root ({target})"));
    }
    if !Path::new(&target).exists() {
        return Ok(ActionReport {
            success: true,
            message: format!("Target already removed: {target}"),
            details: vec![],
        });
    }

    if recycle_bin {
        // SHFileOperationW requires double-null-terminated wide string
        let wide: Vec<u16> = OsStr::new(&target)
            .encode_wide()
            .chain([0, 0])
            .collect();
        let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
        op.wFunc = FO_DELETE;
        op.pFrom = wide.as_ptr();
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
        let res = unsafe { SHFileOperationW(&mut op) };
        if res != 0 {
            return Err(anyhow!("Recycle Bin delete failed (code {res}) — target may still be locked"));
        }
        Ok(ActionReport {
            success: true,
            message: format!("Moved to Recycle Bin: {target}"),
            details: vec![],
        })
    } else {
        let p = Path::new(&target);
        if p.is_dir() {
            std::fs::remove_dir_all(p)?;
        } else {
            std::fs::remove_file(p)?;
        }
        Ok(ActionReport {
            success: true,
            message: format!("Permanently deleted: {target}"),
            details: vec![],
        })
    }
}

#[cfg(not(windows))]
pub fn delete_target(_raw_path: &str, _recycle_bin: bool) -> Result<ActionReport> {
    Err(anyhow!("Windows only"))
}

/// Schedule a file or folder for deletion on next Windows reboot.
#[cfg(windows)]
pub fn schedule_delete_on_reboot(raw_path: &str) -> Result<ActionReport> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};

    let target = otter_core::normalize_win_path(raw_path);
    if otter_core::is_drive_root(&target) {
        return Err(anyhow!("Refusing to schedule a drive root ({target}) for deletion"));
    }
    let wide: Vec<u16> = OsStr::new(&target).encode_wide().chain(Some(0)).collect();
    let ok = unsafe { MoveFileExW(wide.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    if ok == 0 {
        return Err(anyhow!(
            "Failed to schedule reboot deletion (Administrator privileges required)"
        ));
    }

    Ok(ActionReport {
        success: true,
        message: format!("Scheduled for deletion on next reboot: {target}"),
        details: vec![],
    })
}

#[cfg(not(windows))]
pub fn schedule_delete_on_reboot(_raw_path: &str) -> Result<ActionReport> {
    Err(anyhow!("Windows only"))
}
