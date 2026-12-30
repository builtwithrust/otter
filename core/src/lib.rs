mod jobs;
pub use jobs::{JobGuard, Jobs};

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockKind {
    FileHandle,
    FolderHandle,
    WorkingDirectory,
    LoadedModule,
    RestartManager,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockEntry {
    pub pid: u32,
    pub process_name: String,
    pub exe_path: Option<String>,
    pub lock_kind: LockKind,
    pub locked_path: String,
    pub handle_value: Option<usize>,
    pub is_critical: bool,
    pub can_close_handle: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub target: String,
    pub is_dir: bool,
    pub is_elevated: bool,
    pub locks: Vec<LockEntry>,
    pub warnings: Vec<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsbDrive {
    pub letter: String,        // e.g. "E:"
    pub root_path: String,     // e.g. "E:\\"
    pub label: String,         // e.g. "SANDISK"
    pub file_system: String,   // e.g. "exFAT"
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub device_name: String,   // e.g. "\Device\HarddiskVolume4"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionReport {
    pub success: bool,
    pub message: String,
    pub details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemStatus {
    pub is_elevated: bool,
    pub context_menu_registered: bool,
    pub startup_registered: bool,
    pub exe_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub theme: String,
    pub minimize_to_tray: bool,
    pub confirm_critical: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            minimize_to_tray: true,
            confirm_critical: true,
        }
    }
}

/// Normalize a user-supplied Windows path for prefix/equality comparisons.
pub fn normalize_win_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix(r"\??\"))
        .unwrap_or(trimmed);
    let mut s = stripped.replace('/', "\\");
    // Keep "C:\" as "C:\", strip trailing slash for non-root paths
    if s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    if s.len() == 2 && s.as_bytes()[1] == b':' {
        s.push('\\');
    }
    s
}

/// Case-insensitive path match: exact match or child of target directory.
pub fn path_matches_target(candidate: &str, target: &str) -> bool {
    let cand = normalize_win_path(candidate).to_ascii_lowercase();
    let tgt = normalize_win_path(target).to_ascii_lowercase();
    if cand == tgt {
        return true;
    }
    if tgt.ends_with('\\') {
        cand.starts_with(&tgt)
    } else {
        cand.starts_with(&tgt) && cand.as_bytes().get(tgt.len()) == Some(&b'\\')
    }
}

/// True for drive roots like "E:" or "E:\" (never safe to recursively delete).
pub fn is_drive_root(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() == 2 && b[1] == b':') || (b.len() == 3 && b[1] == b':' && b[2] == b'\\')
}

/// Returns true if the process name is a critical Windows system process.
pub fn is_critical_process(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "system"
            | "smss.exe"
            | "csrss.exe"
            | "wininit.exe"
            | "services.exe"
            | "lsass.exe"
            | "svchost.exe"
            | "winlogon.exe"
            | "dwm.exe"
            | "explorer.exe"
    )
}

pub fn file_name_from_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_and_match_paths() {
        assert_eq!(normalize_win_path(r"\\?\D:\Work\files\"), r"D:\Work\files");
        assert_eq!(normalize_win_path("E:"), r"E:\");
        assert!(path_matches_target(r"D:\Work\files\file.txt", r"D:\Work\files"));
        assert!(path_matches_target(r"D:\Work\files", r"D:\Work\files"));
        assert!(!path_matches_target(r"D:\Work\files2\file.txt", r"D:\Work\files"));
        assert!(path_matches_target(r"E:\docs\a.pdf", r"E:\"));
    }

    #[test]
    fn drive_root_detection() {
        assert!(is_drive_root("E:"));
        assert!(is_drive_root(r"E:\"));
        assert!(!is_drive_root(r"E:\docs"));
        assert!(!is_drive_root(r"D:\Work\files"));
    }

    #[test]
    fn critical_process_detection() {
        assert!(is_critical_process("csrss.exe"));
        assert!(is_critical_process("LSASS.EXE"));
        assert!(!is_critical_process("notepad.exe"));
    }
}
