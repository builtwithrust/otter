//! Updates from inside the app: the row at the bottom of the window, and how Otter restarts.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use otter_core::Jobs;
use app_update::{Check, Host, Install, Status, Tool, Updater};
use slint::ComponentHandle;

use crate::MainWindow;

/// Scans, unlocks, deletes and ejects that are running, and questions about them: an update waits for these.
pub static JOBS: LazyLock<Jobs> = LazyLock::new(Jobs::default);
/// Whether the window is on screen, not in the tray. The update thread can't ask Slint.
pub static WINDOW_SHOWN: AtomicBool = AtomicBool::new(false);
/// Whether scan results are on screen, which a restart would clear.
pub static RESULTS_SHOWN: AtomicBool = AtomicBool::new(false);

struct Otter(slint::Weak<MainWindow>);

impl Host for Otter {
    fn changed(&self, status: &Status) {
        let status = status.clone();
        let _ = self.0.upgrade_in_event_loop(move |ui| show(&ui, &status));
    }

    fn working(&self) -> bool {
        JOBS.active()
    }

    fn unsaved(&self) -> bool {
        RESULTS_SHOWN.load(Ordering::SeqCst)
    }

    fn restart_args(&self) -> Vec<String> {
        restart_args(WINDOW_SHOWN.load(Ordering::SeqCst))
    }

    fn close(&self) {
        let _ = slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        });
    }
}

fn restart_args(window_shown: bool) -> Vec<String> {
    if window_shown { vec![] } else { vec!["--tray".into()] }
}

pub fn start(ui: &MainWindow) -> Updater {
    let tool = Tool { id: "otter", name: "Otter", version: env!("CARGO_PKG_VERSION") };
    let updater = app_update::start(tool, Otter(ui.as_weak()));
    show(ui, &updater.status());

    let (weak, u) = (ui.as_weak(), updater.clone());
    ui.on_update_chosen(move || {
        let Some(ui) = weak.upgrade() else { return };
        let install = if ui.get_update_install() == 1 { Install::Auto } else { Install::Manual };
        u.choose(check_at(ui.get_update_check()), install);
    });
    let u = updater.clone();
    ui.on_update_check_requested(move || u.check_now());
    let u = updater.clone();
    ui.on_update_install_requested(move || u.install());
    app_update::clean_up();
    updater
}

fn show(ui: &MainWindow, status: &Status) {
    ui.set_update_check(index_of(status.check));
    ui.set_update_install((status.install == Install::Auto) as i32);
    ui.set_update_found(status.found.is_some());
    ui.set_update_idle(status.busy.is_none());
    ui.set_update_failed(status.failed);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    ui.set_update_text(line(status, now).into());
}

/// The one line there is room for.
fn line(status: &Status, now: u64) -> String {
    if let Some(text) = status.busy.as_ref().or(status.message.as_ref()) {
        return text.clone();
    }
    if let Some(version) = &status.found {
        return format!("Otter {version} is available.");
    }
    match (status.checked_at, now.saturating_sub(status.checked_at) / 86400) {
        (0, _) => "Not checked yet".into(),
        (_, 0) => "Last checked today".into(),
        (_, 1) => "Last checked yesterday".into(),
        (_, days) => format!("Last checked {days} days ago"),
    }
}

/// The order in the window's list.
fn check_at(index: i32) -> Check {
    match index {
        0 => Check::Never,
        2 => Check::Monthly,
        _ => Check::Weekly,
    }
}

fn index_of(check: Check) -> i32 {
    match check {
        Check::Never => 0,
        Check::Weekly => 1,
        Check::Monthly => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn status() -> Status {
        Status { checked_at: NOW - 60, ..Default::default() }
    }

    #[test]
    fn says_what_matters_most() {
        assert_eq!(line(&Status::default(), NOW), "Not checked yet");
        assert_eq!(line(&status(), NOW), "Last checked today");
        assert_eq!(line(&Status { checked_at: NOW - 86400, ..status() }, NOW), "Last checked yesterday");
        assert_eq!(line(&Status { checked_at: NOW - 3 * 86400, ..status() }, NOW), "Last checked 3 days ago");
        let found = Status { found: Some("0.0.2".into()), ..status() };
        assert_eq!(line(&found, NOW), "Otter 0.0.2 is available.");
        let failed = Status { message: Some("No.".into()), failed: true, ..found };
        assert_eq!(line(&failed, NOW), "No.");
        assert_eq!(line(&Status { busy: Some("Checking…".into()), ..failed }, NOW), "Checking…");
    }

    #[test]
    fn choices_match_the_lists_in_the_window() {
        for (index, check) in [Check::Never, Check::Weekly, Check::Monthly].into_iter().enumerate() {
            assert_eq!((check_at(index as i32), index_of(check)), (check, index as i32));
        }
    }

    #[test]
    fn comes_back_in_the_tray_only_from_the_tray() {
        assert_eq!(restart_args(false), ["--tray"]);
        assert!(restart_args(true).is_empty());
    }
}
