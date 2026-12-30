//! Scans for locks held by another process of the same user (no admin needed): a folder, a file
//! in it, and the same folder through a subst drive.
#![cfg(windows)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};

struct Holder(Child);
impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// PowerShell opens both files read/write with no sharing (access 0x12019F, the mask the
/// handle scan used to skip), prints "ready", and waits.
fn hold(files: &[&std::path::Path]) -> Holder {
    let opens: String = files
        .iter()
        .map(|f| {
            format!(
                "$null = [IO.File]::Open('{}', 'OpenOrCreate', 'ReadWrite', 'None');",
                f.display()
            )
        })
        .collect();
    let mut child = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("$h = @(); {opens} 'ready'; [Console]::In.ReadLine()"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start powershell");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "ready", "powershell did not open the files");
    Holder(child)
}

fn free_drive_letter() -> Option<char> {
    ('L'..='W').rev().find(|c| !std::path::Path::new(&format!("{c}:\\")).exists())
}

#[test]
fn finds_same_user_locks_in_folder_file_and_subst_drive() {
    let dir = std::env::temp_dir().join(format!("otter-scan-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let a = dir.join("report.xlsx");
    let b = dir.join("sub").join("data.db");
    let holder = hold(&[&a, &b]);
    let pid = holder.0.id();

    let found = |target: &str| {
        let r = otter_engine::scan_target(target);
        r.locks.iter().filter(|l| l.pid == pid).count()
    };

    let dir_s = dir.to_string_lossy().to_string();
    assert!(found(&dir_s) >= 2, "folder scan must find both held files");
    assert!(found(&b.to_string_lossy()) >= 1, "file scan must find the held file");

    if let Some(letter) = free_drive_letter() {
        let drive = format!("{letter}:");
        let ok = Command::new("subst").args([&drive, &dir_s]).status().map(|s| s.success());
        if matches!(ok, Ok(true)) {
            let via_subst_dir = found(&format!("{drive}\\"));
            let via_subst_file = found(&format!("{drive}\\sub\\data.db"));
            let _ = Command::new("subst").args([&drive, "/D"]).status();
            assert!(via_subst_dir >= 2, "subst drive scan must find both held files");
            assert!(via_subst_file >= 1, "file scan through subst must find the held file");
        }
    }

    let mut h = holder;
    let _ = writeln!(h.0.stdin.as_mut().unwrap());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}
