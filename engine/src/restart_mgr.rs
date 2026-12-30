use anyhow::{anyhow, Result};
use otter_core::{is_critical_process, LockEntry, LockKind};

#[cfg(windows)]
/// Processes using any of `files` (Restart Manager needs no admin). Entries are reported
/// against `label`: the file itself, or the folder the files were collected from.
pub fn query_restart_manager(files: &[String], label: &str) -> Result<Vec<LockEntry>> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::System::RestartManager::{
        RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
        RM_PROCESS_INFO,
    };

    let mut session: u32 = 0;
    let mut session_key = [0u16; (CCH_RM_SESSION_KEY as usize) + 1];
    let err = unsafe { RmStartSession(&mut session, 0, session_key.as_mut_ptr()) };
    if err != 0 {
        return Err(anyhow!("RmStartSession failed with code {err}"));
    }

    struct SessionGuard(u32);
    impl Drop for SessionGuard {
        fn drop(&mut self) {
            unsafe {
                RmEndSession(self.0);
            }
        }
    }
    let _guard = SessionGuard(session);

    if files.is_empty() {
        return Ok(Vec::new());
    }
    let wide: Vec<Vec<u16>> = files
        .iter()
        .map(|f| OsStr::new(f).encode_wide().chain(Some(0)).collect())
        .collect();
    let ptrs: Vec<*const u16> = wide.iter().map(|w| w.as_ptr()).collect();
    let err = unsafe {
        RmRegisterResources(
            session,
            ptrs.len() as u32,
            ptrs.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        )
    };
    if err != 0 {
        return Err(anyhow!("RmRegisterResources failed with code {err}"));
    }

    let mut needed: u32 = 0;
    let mut count: u32 = 0;
    let mut reboot_reasons: u32 = 0;
    let err = unsafe {
        RmGetList(
            session,
            &mut needed,
            &mut count,
            std::ptr::null_mut(),
            &mut reboot_reasons,
        )
    };

    if err == 0 || needed == 0 {
        return Ok(Vec::new());
    }
    if err != ERROR_MORE_DATA {
        return Err(anyhow!("RmGetList probe failed with code {err}"));
    }

    let mut infos: Vec<RM_PROCESS_INFO> = vec![unsafe { std::mem::zeroed() }; needed as usize];
    count = needed;
    let err = unsafe {
        RmGetList(
            session,
            &mut needed,
            &mut count,
            infos.as_mut_ptr(),
            &mut reboot_reasons,
        )
    };
    if err != 0 {
        return Err(anyhow!("RmGetList failed with code {err}"));
    }

    let mut results = Vec::new();
    for info in infos.into_iter().take(count as usize) {
        let pid = info.Process.dwProcessId;
        let name_len = info
            .strAppName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.strAppName.len());
        let app_name = String::from_utf16_lossy(&info.strAppName[..name_len]);
        let exe_path = crate::cwd_modules::query_process_exe_path(pid);
        let proc_name = exe_path
            .as_deref()
            .map(otter_core::file_name_from_path)
            .filter(|s| !s.is_empty())
            .unwrap_or(app_name);

        results.push(LockEntry {
            pid,
            is_critical: is_critical_process(&proc_name),
            process_name: proc_name,
            exe_path,
            lock_kind: LockKind::RestartManager,
            locked_path: label.to_string(),
            handle_value: None,
            can_close_handle: false,
        });
    }

    Ok(results)
}

#[cfg(not(windows))]
pub fn query_restart_manager(_files: &[String], _label: &str) -> Result<Vec<LockEntry>> {
    Ok(Vec::new())
}
