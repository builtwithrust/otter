pub mod cwd_modules;
pub mod elevation;
pub mod handles;
pub mod restart_mgr;
pub mod shell_menu;
pub mod unlocker;
pub mod usb;

use otter_core::{is_drive_root, normalize_win_path, LockEntry, LockKind, ScanResult};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

/// Scan a file, folder, or drive root for all processes holding locks on it.
pub fn scan_target(raw_target: &str) -> ScanResult {
    let start = Instant::now();
    let shown_target = normalize_win_path(raw_target);
    // Handles and modules report real paths: map a subst drive, junction or symlink to the
    // real path first, or nothing would ever match.
    let target = real_path(&shown_target).unwrap_or_else(|| shown_target.clone());
    let is_dir = Path::new(&target).is_dir();
    let is_elevated = elevation::is_elevated();
    let mut warnings = Vec::new();

    if is_elevated {
        let _ = unlocker::enable_debug_privilege();
    }

    let current_pid = std::process::id();
    let mut locks: Vec<LockEntry> = Vec::new();
    let mut seen: HashSet<(u32, LockKind, String, Option<usize>)> = HashSet::new();

    let mut push_lock = |entry: LockEntry| {
        if entry.pid == current_pid {
            return;
        }
        let key = (
            entry.pid,
            entry.lock_kind,
            entry.locked_path.to_ascii_lowercase(),
            entry.handle_value,
        );
        if seen.insert(key) {
            locks.push(entry);
        }
    };

    // 1. Process CWD & loaded modules (very fast, catches terminals & DLLs)
    match cwd_modules::scan_cwd_and_modules(&target) {
        Ok(entries) => {
            for e in entries {
                push_lock(e);
            }
        }
        Err(err) => warnings.push(format!("CWD/module scan warning: {err}")),
    }

    // 2. Restart Manager (catches file locks without admin). For a folder, ask about the files
    //    inside it (up to RM_FOLDER_FILES); a whole drive is left to the handle scan.
    let rm_files = if !is_dir {
        Some(vec![target.clone()])
    } else if !is_drive_root(&target) {
        let files = files_under(&target, RM_FOLDER_FILES);
        if files.len() >= RM_FOLDER_FILES {
            warnings.push(format!(
                "Large folder: Restart Manager checked its first {RM_FOLDER_FILES} files; open handles were checked for all of it."
            ));
        }
        Some(files)
    } else {
        None
    };
    if let Some(files) = rm_files {
        match restart_mgr::query_restart_manager(&files, &target) {
            Ok(entries) => {
                for e in entries {
                    push_lock(e);
                }
            }
            Err(err) => warnings.push(format!("Restart Manager warning: {err}")),
        }
    }

    // 3. NT Native Handle Enumeration (catches open file & directory handles across the system)
    match handles::scan_system_handles(&target) {
        Ok(entries) => {
            for e in entries {
                push_lock(e);
            }
        }
        Err(err) => warnings.push(format!("Handle scan warning: {err}")),
    }

    // Sort by process name, then PID, then lock kind
    locks.sort_by(|a, b| {
        a.process_name
            .to_ascii_lowercase()
            .cmp(&b.process_name.to_ascii_lowercase())
            .then_with(|| a.pid.cmp(&b.pid))
            .then_with(|| a.locked_path.cmp(&b.locked_path))
    });

    // Deduplicate RestartManager entries if we already found a more specific handle for same PID
    let pids_with_handles: HashSet<u32> = locks
        .iter()
        .filter(|l| l.lock_kind != LockKind::RestartManager)
        .map(|l| l.pid)
        .collect();
    locks.retain(|l| {
        !(l.lock_kind == LockKind::RestartManager && pids_with_handles.contains(&l.pid))
    });

    // Enrich missing exe paths if any
    let mut exe_cache: HashMap<u32, Option<String>> = HashMap::new();
    for entry in &mut locks {
        if entry.exe_path.is_none() {
            let exe = exe_cache
                .entry(entry.pid)
                .or_insert_with(|| cwd_modules::query_process_exe_path(entry.pid))
                .clone();
            entry.exe_path = exe;
        }
    }

    if !is_elevated && locks.is_empty() {
        warnings.push(
            "Running without Administrator privileges. Some elevated or SYSTEM process locks may be hidden."
                .to_string(),
        );
    }

    if !target.eq_ignore_ascii_case(&shown_target) {
        warnings.push(format!(
            "{shown_target} is {target}: scanned the real path."
        ));
    }

    ScanResult {
        target: shown_target,
        is_dir,
        is_elevated,
        locks,
        warnings,
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

/// Files Restart Manager is asked about when scanning a folder.
const RM_FOLDER_FILES: usize = 2000;

/// Up to `cap` files under `dir`, breadth first, not following junctions or symlinks.
fn files_under(dir: &str, cap: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::from([std::path::PathBuf::from(dir)]);
    while let Some(d) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                queue.push_back(e.path());
            } else {
                out.push(e.path().to_string_lossy().into_owned());
                if out.len() >= cap {
                    return out;
                }
            }
        }
    }
    out
}

/// The real path behind `path` (subst drive, junction, symlink), or None when it cannot be
/// opened. Opening for attributes only works even on files locked with no sharing.
#[cfg(windows)]
pub fn real_path(path: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetFinalPathNameByHandleW, FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        VOLUME_NAME_DOS,
    };
    let wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let len = unsafe {
        GetFinalPathNameByHandleW(
            h,
            buf.as_mut_ptr(),
            buf.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    };
    unsafe { CloseHandle(h) };
    (len > 0 && (len as usize) < buf.len())
        .then(|| normalize_win_path(&String::from_utf16_lossy(&buf[..len as usize])))
}

#[cfg(not(windows))]
pub fn real_path(_path: &str) -> Option<String> {
    None
}
