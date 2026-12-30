use anyhow::{anyhow, Result};
use otter_core::{
    is_critical_process, normalize_win_path, path_matches_target, LockEntry, LockKind,
};
use std::collections::HashMap;
use std::path::Path;

#[cfg(windows)]
pub fn scan_system_handles(target: &str) -> Result<Vec<LockEntry>> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{
        CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const SYSTEM_EXTENDED_HANDLE_INFORMATION: u32 = 64;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC0000004u32 as i32;

    #[repr(C)]
    struct SystemHandleTableEntryInfoEx {
        object: *mut c_void,
        unique_process_id: usize,
        handle_value: usize,
        granted_access: u32,
        creator_back_trace_index: u16,
        object_type_index: u16,
        handle_attributes: u32,
        reserved: u32,
    }

    #[repr(C)]
    struct SystemHandleInformationEx {
        number_of_handles: usize,
        reserved: usize,
        handles: [SystemHandleTableEntryInfoEx; 1],
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(
            system_information_class: u32,
            system_information: *mut c_void,
            system_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    // Query all system handles with growing buffer
    // u64 backing store keeps the struct cast 8-byte aligned.
    let mut buf_size: usize = 4 * 1024 * 1024;
    let mut buffer: Vec<u64> = Vec::new();
    loop {
        buffer.resize(buf_size.div_ceil(8), 0);
        let mut ret_len: u32 = 0;
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_EXTENDED_HANDLE_INFORMATION,
                buffer.as_mut_ptr() as *mut c_void,
                (buffer.len() * 8) as u32,
                &mut ret_len,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buf_size = (ret_len as usize).max(buf_size * 2) + 1024 * 1024;
            if buf_size > 256 * 1024 * 1024 {
                return Err(anyhow!("Handle table exceeded 256 MB safety cap"));
            }
            continue;
        }
        if status < 0 {
            return Err(anyhow!(
                "NtQuerySystemInformation failed with NTSTATUS 0x{:08X}",
                status as u32
            ));
        }
        break;
    }

    let current_pid = std::process::id() as usize;
    let current_proc = unsafe { GetCurrentProcess() };

    // Group handles by PID so we only call OpenProcess once per process
    let mut by_pid: HashMap<u32, Vec<(usize, u32)>> = HashMap::new();
    unsafe {
        let info = &*(buffer.as_ptr() as *const SystemHandleInformationEx);
        let header = std::mem::offset_of!(SystemHandleInformationEx, handles);
        let capacity = (buffer.len() * 8).saturating_sub(header)
            / std::mem::size_of::<SystemHandleTableEntryInfoEx>();
        let count = info.number_of_handles.min(capacity);
        let entries = std::slice::from_raw_parts(info.handles.as_ptr(), count);
        for entry in entries {
            if entry.unique_process_id <= 4 || entry.unique_process_id == current_pid {
                continue;
            }
            // 0x00100000 (SYNCHRONIZE only) is never a file a user cares about.
            if entry.granted_access == 0x00100000 {
                continue;
            }
            by_pid
                .entry(entry.unique_process_id as u32)
                .or_default()
                .push((entry.handle_value, entry.granted_access));
        }
    }

    let mut results = Vec::new();
    let mut path_buf = vec![0u16; 1024];
    let mut prober = SlowProber::default();

    for (pid, handles) in by_pid {
        let proc_handle = unsafe {
            OpenProcess(
                PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        if proc_handle.is_null() || proc_handle == INVALID_HANDLE_VALUE {
            continue;
        }

        let mut proc_info_cache: Option<(String, Option<String>)> = None;

        for (handle_val, access) in handles {
            let mut dup: HANDLE = std::ptr::null_mut();
            let ok = unsafe {
                DuplicateHandle(
                    proc_handle,
                    handle_val as HANDLE,
                    current_proc,
                    &mut dup,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            if ok == 0 || dup.is_null() || dup == INVALID_HANDLE_VALUE {
                continue;
            }

            // These access masks are what a read/write file gets, but also what a synchronous
            // pipe gets, and querying a pipe with a pending read blocks. Ask those on a worker
            // thread with a timeout; ask the rest here.
            let path = if RISKY_ACCESS.contains(&access) {
                prober.disk_path(dup)
            } else {
                let p = unsafe { disk_path(dup, &mut path_buf) };
                unsafe { CloseHandle(dup) };
                p
            };
            if let Some(raw) = path {
                {
                    let normalized = normalize_win_path(&raw);
                    if path_matches_target(&normalized, target) {
                        let (proc_name, exe_path) = proc_info_cache.get_or_insert_with(|| {
                            let exe = crate::cwd_modules::query_process_exe_path(pid);
                            let name = exe
                                .as_deref()
                                .map(otter_core::file_name_from_path)
                                .unwrap_or_else(|| format!("PID {pid}"));
                            (name, exe)
                        });

                        let lock_kind = if Path::new(&normalized).is_dir() {
                            LockKind::FolderHandle
                        } else {
                            LockKind::FileHandle
                        };

                        results.push(LockEntry {
                            pid,
                            is_critical: is_critical_process(proc_name),
                            process_name: proc_name.clone(),
                            exe_path: exe_path.clone(),
                            lock_kind,
                            locked_path: normalized,
                            handle_value: Some(handle_val),
                            can_close_handle: true,
                        });
                    }
                }
            }
        }

        unsafe {
            CloseHandle(proc_handle);
        }
    }

    Ok(results)
}

/// Access masks shared by read/write files and synchronous pipes.
#[cfg(windows)]
const RISKY_ACCESS: [u32; 3] = [0x0012019F, 0x001A019F, 0x00120189];

/// The DOS path of a disk file or directory handle; None for pipes, sockets and the like.
#[cfg(windows)]
unsafe fn disk_path(h: windows_sys::Win32::Foundation::HANDLE, buf: &mut [u16]) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileType, GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED, FILE_TYPE_DISK,
        VOLUME_NAME_DOS,
    };
    if GetFileType(h) != FILE_TYPE_DISK {
        return None;
    }
    let len = GetFinalPathNameByHandleW(
        h,
        buf.as_mut_ptr(),
        buf.len() as u32,
        FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
    );
    if len > 0 && (len as usize) < buf.len() {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    } else {
        None
    }
}

/// Asks handles that might block (see RISKY_ACCESS) on a worker thread. A worker that does not
/// answer in time is left behind, still holding its handle, and a new one takes over. After a few
/// stuck workers the rest of the risky handles are skipped, so a scan always finishes.
#[cfg(windows)]
#[derive(Default)]
struct SlowProber {
    worker: Option<(
        std::sync::mpsc::Sender<usize>,
        std::sync::mpsc::Receiver<Option<String>>,
    )>,
    stuck: u32,
}

#[cfg(windows)]
impl SlowProber {
    const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(150);
    const MAX_STUCK: u32 = 4;

    /// Takes ownership of `dup` (closes it, or leaves it with a stuck worker).
    fn disk_path(&mut self, dup: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
        use windows_sys::Win32::Foundation::CloseHandle;
        if self.stuck >= Self::MAX_STUCK {
            unsafe { CloseHandle(dup) };
            return None;
        }
        let (tx, rx) = self.worker.get_or_insert_with(|| {
            let (req_tx, req_rx) = std::sync::mpsc::channel::<usize>();
            let (resp_tx, resp_rx) = std::sync::mpsc::channel::<Option<String>>();
            std::thread::spawn(move || {
                let mut buf = vec![0u16; 1024];
                while let Ok(h) = req_rx.recv() {
                    let h = h as windows_sys::Win32::Foundation::HANDLE;
                    let p = unsafe { disk_path(h, &mut buf) };
                    unsafe { CloseHandle(h) };
                    if resp_tx.send(p).is_err() {
                        break;
                    }
                }
            });
            (req_tx, resp_rx)
        });
        if tx.send(dup as usize).is_err() {
            unsafe { CloseHandle(dup) };
            self.worker = None;
            return None;
        }
        match rx.recv_timeout(Self::TIMEOUT) {
            Ok(p) => p,
            Err(_) => {
                self.worker = None; // abandon the blocked worker
                self.stuck += 1;
                None
            }
        }
    }
}

#[cfg(not(windows))]
pub fn scan_system_handles(_target: &str) -> Result<Vec<LockEntry>> {
    Ok(Vec::new())
}
