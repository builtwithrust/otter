use anyhow::Result;
use otter_core::{is_critical_process, normalize_win_path, path_matches_target, LockEntry, LockKind};

#[cfg(windows)]
pub fn query_process_exe_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(h);
        if ok != 0 && size > 0 {
            Some(normalize_win_path(&String::from_utf16_lossy(
                &buf[..size as usize],
            )))
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
pub fn query_process_exe_path(_pid: u32) -> Option<String> {
    None
}

#[cfg(windows)]
pub fn scan_cwd_and_modules(target: &str) -> Result<Vec<LockEntry>> {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
        MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
        TH32CS_SNAPPROCESS,
    };

    let mut results = Vec::new();
    let current_pid = std::process::id();

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap.is_null() || snap == INVALID_HANDLE_VALUE {
        return Ok(results);
    }

    let mut pe: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
        loop {
            let pid = pe.th32ProcessID;
            if pid > 4 && pid != current_pid {
                let name_len = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let proc_name = String::from_utf16_lossy(&pe.szExeFile[..name_len]);
                let exe_path = query_process_exe_path(pid);

                // Check if the process executable itself is inside the target
                if let Some(ref exe) = exe_path {
                    if path_matches_target(exe, target) {
                        results.push(LockEntry {
                            pid,
                            is_critical: is_critical_process(&proc_name),
                            process_name: proc_name.clone(),
                            exe_path: exe_path.clone(),
                            lock_kind: LockKind::LoadedModule,
                            locked_path: exe.clone(),
                            handle_value: None,
                            can_close_handle: false,
                        });
                    }
                }

                // Check process Current Working Directory (PEB)
                if let Some(cwd) = query_process_cwd(pid) {
                    if path_matches_target(&cwd, target) {
                        results.push(LockEntry {
                            pid,
                            is_critical: is_critical_process(&proc_name),
                            process_name: proc_name.clone(),
                            exe_path: exe_path.clone(),
                            lock_kind: LockKind::WorkingDirectory,
                            locked_path: cwd,
                            handle_value: None,
                            can_close_handle: false,
                        });
                    }
                }

                // Check loaded DLLs/modules
                let mod_snap = unsafe {
                    CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid)
                };
                if !mod_snap.is_null() && mod_snap != INVALID_HANDLE_VALUE {
                    let mut me: MODULEENTRY32W = unsafe { std::mem::zeroed() };
                    me.dwSize = size_of::<MODULEENTRY32W>() as u32;
                    if unsafe { Module32FirstW(mod_snap, &mut me) } != 0 {
                        loop {
                            let mlen = me
                                .szExePath
                                .iter()
                                .position(|&c| c == 0)
                                .unwrap_or(me.szExePath.len());
                            let mpath = normalize_win_path(&String::from_utf16_lossy(
                                &me.szExePath[..mlen],
                            ));
                            if path_matches_target(&mpath, target) {
                                results.push(LockEntry {
                                    pid,
                                    is_critical: is_critical_process(&proc_name),
                                    process_name: proc_name.clone(),
                                    exe_path: exe_path.clone(),
                                    lock_kind: LockKind::LoadedModule,
                                    locked_path: mpath,
                                    handle_value: None,
                                    can_close_handle: false,
                                });
                            }
                            if unsafe { Module32NextW(mod_snap, &mut me) } == 0 {
                                break;
                            }
                        }
                    }
                    unsafe {
                        CloseHandle(mod_snap);
                    }
                }
            }

            if unsafe { Process32NextW(snap, &mut pe) } == 0 {
                break;
            }
        }
    }

    unsafe {
        CloseHandle(snap);
    }
    Ok(results)
}

#[cfg(windows)]
fn query_process_cwd(pid: u32) -> Option<String> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };

    #[repr(C)]
    struct ProcessBasicInformation {
        reserved1: *mut c_void,
        peb_base_address: *mut c_void,
        reserved2: [*mut c_void; 2],
        unique_process_id: usize,
        reserved3: *mut c_void,
    }

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(
            process_handle: HANDLE,
            process_information_class: u32,
            process_information: *mut c_void,
            process_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return None;
        }

        let mut pbi: ProcessBasicInformation = std::mem::zeroed();
        let mut ret_len: u32 = 0;
        let status = NtQueryInformationProcess(
            h,
            0, // ProcessBasicInformation
            &mut pbi as *mut _ as *mut c_void,
            size_of::<ProcessBasicInformation>() as u32,
            &mut ret_len,
        );
        if status < 0 || pbi.peb_base_address.is_null() {
            CloseHandle(h);
            return None;
        }

        // On x64 Windows: PEB + 0x20 = ProcessParameters (PRTL_USER_PROCESS_PARAMETERS)
        // RTL_USER_PROCESS_PARAMETERS + 0x38 = CurrentDirectory.DosPath (UNICODE_STRING)
        let mut proc_params: usize = 0;
        let mut bytes_read: usize = 0;
        let ok = ReadProcessMemory(
            h,
            (pbi.peb_base_address as usize + 0x20) as *const c_void,
            &mut proc_params as *mut _ as *mut c_void,
            size_of::<usize>(),
            &mut bytes_read,
        );
        if ok == 0 || proc_params == 0 {
            CloseHandle(h);
            return None;
        }

        let mut dos_path: UnicodeString = std::mem::zeroed();
        let ok = ReadProcessMemory(
            h,
            (proc_params + 0x38) as *const c_void,
            &mut dos_path as *mut _ as *mut c_void,
            size_of::<UnicodeString>(),
            &mut bytes_read,
        );
        if ok == 0 || dos_path.length == 0 || dos_path.buffer.is_null() || dos_path.length > 2048 {
            CloseHandle(h);
            return None;
        }

        // `Length` comes from the target's own memory and may be odd; never read more bytes than `buf` holds.
        let char_count = (dos_path.length / 2) as usize;
        if char_count == 0 {
            CloseHandle(h);
            return None;
        }
        let mut buf = vec![0u16; char_count];
        bytes_read = 0;
        let ok = ReadProcessMemory(
            h,
            dos_path.buffer as *const c_void,
            buf.as_mut_ptr() as *mut c_void,
            char_count * size_of::<u16>(),
            &mut bytes_read,
        );
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        buf.truncate(bytes_read.min(char_count * size_of::<u16>()) / size_of::<u16>());

        Some(normalize_win_path(&String::from_utf16_lossy(&buf)))
    }
}

#[cfg(not(windows))]
pub fn scan_cwd_and_modules(_target: &str) -> Result<Vec<LockEntry>> {
    Ok(Vec::new())
}
