#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod updates;

slint::include_modules!();

use otter_core::{LockEntry, LockKind, ScanResult, UsbDrive};
use otter_engine::{elevation, shell_menu, unlocker, usb};
use slint::{
    CloseRequestResponse, ComponentHandle, Model, ModelRc, PlatformError, SharedString, Timer, TimerMode,
    VecModel,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const TITLE: &str = "Otter";
/// Local-only channel so a second launch (e.g. Explorer "Unlock with Otter") hands its target to the running instance.
const IPC_ADDR: &str = "127.0.0.1:47231";

/// Debug builds only: OTTER_TEST_PORT keeps a test copy away from the Otter in use.
fn ipc_addr() -> String {
    #[cfg(debug_assertions)]
    if let Ok(port) = std::env::var("OTTER_TEST_PORT") {
        return format!("127.0.0.1:{port}");
    }
    IPC_ADDR.into()
}
const SHOW_MSG: &str = "__show__";

thread_local! {
    static CURRENT_SCAN: RefCell<Option<ScanResult>> = const { RefCell::new(None) };
    static USB_DRIVES: RefCell<Vec<UsbDrive>> = const { RefCell::new(Vec::new()) };
}

// ---------- argument & IPC helpers ----------

fn parse_target(args: &[String]) -> Option<String> {
    let clean = |s: &str| s.trim().trim_matches('"').trim().to_string();
    // `otter.exe <path>` works too; an explicit --target wins over a plain argument.
    let mut plain: Option<String> = None;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--target" || arg == "-t" {
            if let Some(v) = iter.next() {
                let c = clean(v);
                if !c.is_empty() {
                    return Some(c);
                }
            }
        } else if let Some(v) = arg.strip_prefix("--target=") {
            let c = clean(v);
            if !c.is_empty() {
                return Some(c);
            }
        } else if !arg.starts_with('-') && plain.is_none() {
            let c = clean(arg);
            if !c.is_empty() {
                plain = Some(c);
            }
        }
    }
    plain
}

/// Started by an update: the Otter that may still answer is the one this replaces, so never hand over to it.
fn is_update(args: &[String]) -> bool {
    args.iter().any(|a| a.starts_with("--after="))
}

/// Returns true if another instance accepted the message (so this process should exit).
fn forward_to_existing(msg: &str) -> bool {
    let Ok(addr) = ipc_addr().parse::<SocketAddr>() else {
        return false;
    };
    match TcpStream::connect_timeout(&addr, Duration::from_millis(300)) {
        Ok(mut s) => writeln!(s, "{msg}").is_ok(),
        Err(_) => false,
    }
}

fn start_ipc_listener(weak: slint::Weak<MainWindow>) {
    let Ok(listener) = TcpListener::bind(ipc_addr()) else {
        return;
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // Any local process can connect: bound the wait and the message size so a silent or
            // flooding client cannot wedge this thread or exhaust memory.
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let _ = BufReader::new(stream.take(IPC_MAX_MSG)).read_line(&mut line);
            let msg = line.trim().to_string();
            if !is_valid_ipc_message(&msg) {
                continue;
            }
            let _ = weak.upgrade_in_event_loop(move |ui| handle_ipc(ui, msg));
        }
    });
}

const IPC_MAX_MSG: u64 = 4096;

fn is_valid_ipc_message(msg: &str) -> bool {
    if msg == SHOW_MSG {
        return true;
    }
    !msg.is_empty()
        && !msg.chars().any(char::is_control)
        && std::path::Path::new(msg).is_absolute()
        && std::path::Path::new(msg).exists()
}

fn handle_ipc(ui: MainWindow, msg: String) {
    if msg.is_empty() {
        return;
    }
    let _ = ui.show();
    if msg != SHOW_MSG {
        ui.set_target_text(SharedString::from(msg.as_str()));
        start_scan(ui.as_weak(), msg, None);
    }
}

// ---------- UI helpers ----------

fn set_status(ui: &MainWindow, s: impl Into<SharedString>) {
    ui.set_status_text(s.into());
}

fn current_target(ui: &MainWindow) -> String {
    ui.get_target_text()
        .to_string()
        .trim()
        .trim_matches('"')
        .trim()
        .to_string()
}

fn show_window(weak: &slint::Weak<MainWindow>) {
    if let Some(ui) = weak.upgrade() {
        let _ = ui.show();
    }
}

fn lock_kind_label(kind: LockKind) -> &'static str {
    match kind {
        LockKind::FileHandle => "File Handle",
        LockKind::FolderHandle => "Folder Handle",
        LockKind::WorkingDirectory => "Working Dir",
        LockKind::LoadedModule => "Loaded Module",
        LockKind::RestartManager => "Restart Mgr",
    }
}

fn to_rows(scan: &ScanResult) -> Vec<LockRow> {
    scan.locks
        .iter()
        .enumerate()
        .map(|(i, l)| LockRow {
            index: i as i32,
            process: SharedString::from(if l.is_critical {
                format!("{} [CRITICAL]", l.process_name)
            } else {
                l.process_name.clone()
            }),
            pid: SharedString::from(l.pid.to_string()),
            kind: SharedString::from(lock_kind_label(l.lock_kind)),
            path: SharedString::from(l.locked_path.as_str()),
            critical: l.is_critical,
        })
        .collect()
}

fn apply_scan(ui: &MainWindow, scan: ScanResult, prefix: Option<String>) {
    ui.set_locks(ModelRc::new(VecModel::from(to_rows(&scan))));
    ui.set_selected_index(-1);

    let mut summary = if scan.locks.is_empty() {
        format!("No active locks found on {} ({} ms).", scan.target, scan.duration_ms)
    } else {
        format!(
            "Found {} lock(s) on {} ({} ms).",
            scan.locks.len(),
            scan.target,
            scan.duration_ms
        )
    };
    if !scan.warnings.is_empty() {
        summary.push_str(&format!(" [{}]", scan.warnings.join("; ")));
    }
    if let Some(p) = prefix {
        summary = format!("{p} {summary}");
    }
    set_status(ui, summary);
    ui.set_target_text(SharedString::from(scan.target.as_str()));
    CURRENT_SCAN.with(|c| *c.borrow_mut() = Some(scan));
}

fn start_scan(weak: slint::Weak<MainWindow>, target: String, prefix: Option<String>) {
    if let Some(ui) = weak.upgrade() {
        set_status(&ui, format!("Scanning {target}..."));
    }
    let job = updates::JOBS.begin();
    std::thread::spawn(move || {
        let _job = job;
        let scan = otter_engine::scan_target(&target);
        let _ = weak.upgrade_in_event_loop(move |ui| apply_scan(&ui, scan, prefix));
    });
}

/// Runs a potentially slow action off the UI thread, then reports the result and optionally rescans.
fn run_background(
    weak: slint::Weak<MainWindow>,
    rescan: Option<String>,
    work: impl FnOnce() -> String + Send + 'static,
) {
    if let Some(ui) = weak.upgrade() {
        set_status(&ui, "Working...");
    }
    let job = updates::JOBS.begin();
    std::thread::spawn(move || {
        let msg = work();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            match rescan {
                Some(t) => start_scan(ui.as_weak(), t, Some(msg)),
                None => set_status(&ui, msg),
            }
            // Kept until the rescan has its own.
            drop(job);
        });
    });
}

fn selected_lock(ui: &MainWindow) -> Option<(LockEntry, String)> {
    let idx = ui.get_selected_index();
    if idx < 0 {
        return None;
    }
    CURRENT_SCAN.with(|c| {
        let b = c.borrow();
        let s = b.as_ref()?;
        Some((s.locks.get(idx as usize)?.clone(), s.target.clone()))
    })
}

fn usb_at(idx: i32) -> Option<UsbDrive> {
    if idx < 0 {
        return None;
    }
    USB_DRIVES.with(|c| c.borrow().get(idx as usize).cloned())
}

fn store_usb(ui: &MainWindow, drives: Vec<UsbDrive>) {
    let names: Vec<SharedString> = if drives.is_empty() {
        vec![SharedString::from("No removable USB drives")]
    } else {
        drives
            .iter()
            .map(|d| SharedString::from(format!("{} ({}) - {}", d.label, d.letter, d.file_system)))
            .collect()
    };
    ui.set_usb_names(ModelRc::new(VecModel::from(names)));
    ui.set_usb_index(0);
    USB_DRIVES.with(|c| *c.borrow_mut() = drives);
}

fn drives_key(drives: &[UsbDrive]) -> String {
    drives
        .iter()
        .map(|d| format!("{}|{}|{}", d.letter, d.label, d.file_system))
        .collect::<Vec<_>>()
        .join(";")
}

fn confirm(text: &str) -> bool {
    let _job = updates::JOBS.begin();
    matches!(
        rfd::MessageDialog::new()
            .set_title("Otter")
            .set_description(text)
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show(),
        rfd::MessageDialogResult::Yes
    )
}

/// Close every handle that's safe to close, and optionally terminate non-handle lockers. Skips critical processes.
fn unlock_target(target: &str, kill_non_handle: bool) -> String {
    let scan = otter_engine::scan_target(target);
    let mut closed = 0;
    let mut killed = 0;
    let mut skipped = 0;
    let mut seen_pids = HashSet::new();

    for lock in &scan.locks {
        if lock.is_critical {
            skipped += 1;
            continue;
        }
        match lock.handle_value {
            Some(hv) => {
                if unlocker::close_remote_handle(lock.pid, hv).is_ok() {
                    closed += 1;
                }
            }
            None if kill_non_handle => {
                if seen_pids.insert(lock.pid) && unlocker::terminate_process(lock.pid).is_ok() {
                    killed += 1;
                }
            }
            None => {}
        }
    }
    format!("Closed {closed} handle(s), terminated {killed} process(es), skipped {skipped} critical.")
}

fn delete_flow(ui: &MainWindow, recycle: bool) {
    let target = current_target(ui);
    if target.is_empty() {
        set_status(ui, "Enter a path first.");
        return;
    }
    let verb = if recycle {
        "move to the Recycle Bin"
    } else {
        "PERMANENTLY DELETE"
    };
    if !confirm(&format!("Unlock and {verb}?\n\n{target}")) {
        return;
    }
    run_background(ui.as_weak(), Some(target.clone()), move || {
        let unlock = unlock_target(&target, true);
        match unlocker::delete_target(&target, recycle) {
            Ok(r) => format!("{unlock} {}", r.message),
            Err(e) => format!("{unlock} Delete failed: {e}"),
        }
    });
}

// ---------- tray ----------

fn make_icon() -> tray_icon::Icon {
    const RGBA: &[u8] = include_bytes!("../assets/icon-32.rgba");
    tray_icon::Icon::from_rgba(RGBA.to_vec(), 32, 32).expect("valid tray icon")
}

fn build_tray_menu(drives: &[UsbDrive], ctx: bool, startup: bool) -> Menu {
    let menu = Menu::new();
    let _ = menu.append(&MenuItem::with_id("open", "Open Otter", true, None));
    let _ = menu.append(&PredefinedMenuItem::separator());

    let usb_menu = Submenu::new("USB Drives", true);
    if drives.is_empty() {
        let _ = usb_menu.append(&MenuItem::new("No removable drives", false, None));
    }
    for (i, d) in drives.iter().enumerate() {
        let sub = Submenu::new(format!("{} ({})", d.label, d.letter), true);
        let _ = sub.append(&MenuItem::with_id(format!("usb-inspect-{i}"), "Inspect Locks", true, None));
        let _ = sub.append(&MenuItem::with_id(format!("usb-eject-{i}"), "Safe Eject", true, None));
        let _ = usb_menu.append(&sub);
    }
    let _ = menu.append(&usb_menu);
    let _ = menu.append(&PredefinedMenuItem::separator());

    let _ = menu.append(&CheckMenuItem::with_id(
        "ctx",
        "Explorer Context Menu (Unlock with Otter)",
        true,
        ctx,
        None,
    ));
    let _ = menu.append(&CheckMenuItem::with_id(
        "startup",
        "Start with Windows (Tray)",
        true,
        startup,
        None,
    ));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::with_id("update-check", "Check for updates", true, None));
    let _ = menu.append(&MenuItem::with_id("about", "About Otter", true, None));
    let _ = menu.append(&MenuItem::with_id("quit", "Quit", true, None));
    menu
}

/// Tray > About Otter: the same About as the button at the top of the window.
fn show_about(weak: &slint::Weak<MainWindow>) {
    if let Some(ui) = weak.upgrade() {
        let _ = ui.show();
        ui.set_about_open(true);
    }
}

fn handle_menu(id: &str, weak: &slint::Weak<MainWindow>) {
    match id {
        "open" => show_window(weak),
        "about" => show_about(weak),
        "quit" => {
            let _ = slint::quit_event_loop();
        }
        "ctx" => {
            let on = !shell_menu::is_context_menu_registered();
            let res = if on {
                shell_menu::register_context_menu()
            } else {
                shell_menu::unregister_context_menu()
            };
            if let Some(ui) = weak.upgrade() {
                match res {
                    Ok(()) => {
                        ui.set_context_menu_on(on);
                        set_status(&ui, if on { "Registered 'Unlock with Otter' in Explorer." } else { "Removed 'Unlock with Otter' from Explorer." });
                    }
                    Err(e) => set_status(&ui, format!("Registry error: {e}")),
                }
            }
        }
        "startup" => {
            let on = !shell_menu::is_startup_registered();
            if let Some(ui) = weak.upgrade() {
                match shell_menu::set_startup_registered(on) {
                    Ok(()) => set_status(&ui, if on { "Enabled Start with Windows." } else { "Disabled Start with Windows." }),
                    Err(e) => set_status(&ui, format!("Startup error: {e}")),
                }
            }
        }
        _ => {
            if let Some(i) = id.strip_prefix("usb-inspect-").and_then(|s| s.parse::<i32>().ok()) {
                if let (Some(d), Some(ui)) = (usb_at(i), weak.upgrade()) {
                    let _ = ui.show();
                    ui.set_target_text(SharedString::from(d.root_path.as_str()));
                    start_scan(weak.clone(), d.root_path, None);
                }
            } else if let Some(i) = id.strip_prefix("usb-eject-").and_then(|s| s.parse::<i32>().ok()) {
                if let (Some(d), Some(ui)) = (usb_at(i), weak.upgrade()) {
                    let letter = d.letter;
                    run_background(ui.as_weak(), None, move || match usb::eject_usb_drive(&letter) {
                        Ok(r) => r.message,
                        Err(e) => format!("Eject failed: {e}"),
                    });
                }
            }
        }
    }
}

// ---------- callbacks ----------

fn wire_callbacks(ui: &MainWindow) {
    let w = ui.as_weak();
    ui.on_scan_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        let t = current_target(&ui);
        if t.is_empty() {
            set_status(&ui, "Enter a file, folder, or drive path first.");
            return;
        }
        start_scan(ui.as_weak(), t, None);
    });

    let w = ui.as_weak();
    ui.on_inspect_usb_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        match usb_at(ui.get_usb_index()) {
            Some(d) => {
                ui.set_target_text(SharedString::from(d.root_path.as_str()));
                start_scan(ui.as_weak(), d.root_path, None);
            }
            None => set_status(&ui, "No removable USB drive selected."),
        }
    });

    let w = ui.as_weak();
    ui.on_eject_usb_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        match usb_at(ui.get_usb_index()) {
            Some(d) => {
                let letter = d.letter;
                run_background(ui.as_weak(), None, move || match usb::eject_usb_drive(&letter) {
                    Ok(r) => r.message,
                    Err(e) => format!("Eject failed: {e}"),
                });
            }
            None => set_status(&ui, "No removable USB drive selected."),
        }
    });

    let w = ui.as_weak();
    ui.on_elevate_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        let t = current_target(&ui);
        let target = if t.is_empty() { None } else { Some(t.as_str()) };
        match elevation::relaunch_elevated(target) {
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => set_status(&ui, format!("Elevation failed: {e}")),
        }
    });

    let w = ui.as_weak();
    ui.on_close_handle_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        let Some((lock, target)) = selected_lock(&ui) else {
            set_status(&ui, "Select a lock row first.");
            return;
        };
        let Some(hv) = lock.handle_value else {
            set_status(&ui, "Not a file handle. Use Close App or Kill Process instead.");
            return;
        };
        let pid = lock.pid;
        run_background(ui.as_weak(), Some(target), move || {
            match unlocker::close_remote_handle(pid, hv) {
                Ok(r) => r.message,
                Err(e) => format!("Error: {e}"),
            }
        });
    });

    let w = ui.as_weak();
    ui.on_close_app_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        let Some((lock, target)) = selected_lock(&ui) else {
            set_status(&ui, "Select a lock row first.");
            return;
        };
        if lock.is_critical
            && !confirm(&format!("{} is a critical Windows process. Ask it to close?", lock.process_name))
        {
            return;
        }
        let pid = lock.pid;
        run_background(ui.as_weak(), Some(target), move || {
            match unlocker::close_process_graceful(pid) {
                Ok(r) => r.message,
                Err(e) => format!("Error: {e}"),
            }
        });
    });

    let w = ui.as_weak();
    ui.on_kill_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        let Some((lock, target)) = selected_lock(&ui) else {
            set_status(&ui, "Select a lock row first.");
            return;
        };
        if lock.is_critical
            && !confirm(&format!("{} is a CRITICAL Windows process. Force kill it?", lock.process_name))
        {
            return;
        }
        let pid = lock.pid;
        run_background(ui.as_weak(), Some(target), move || {
            match unlocker::terminate_process(pid) {
                Ok(r) => r.message,
                Err(e) => format!("Error: {e}"),
            }
        });
    });

    let w = ui.as_weak();
    ui.on_unlock_all_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        let t = current_target(&ui);
        if t.is_empty() {
            return;
        }
        run_background(ui.as_weak(), Some(t.clone()), move || unlock_target(&t, true));
    });

    let w = ui.as_weak();
    ui.on_recycle_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        delete_flow(&ui, true);
    });

    let w = ui.as_weak();
    ui.on_delete_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        delete_flow(&ui, false);
    });

    let w = ui.as_weak();
    ui.on_reboot_delete_requested(move || {
        let Some(ui) = w.upgrade() else { return };
        let t = current_target(&ui);
        if t.is_empty() {
            return;
        }
        match unlocker::schedule_delete_on_reboot(&t) {
            Ok(r) => set_status(&ui, r.message),
            Err(e) => set_status(&ui, format!("Error: {e}")),
        }
    });

    ui.on_about_link_clicked(|url| {
        about::open(url.as_str());
    });

    let w = ui.as_weak();
    ui.on_context_menu_toggled(move || {
        let Some(ui) = w.upgrade() else { return };
        let on = ui.get_context_menu_on();
        let res = if on {
            shell_menu::register_context_menu()
        } else {
            shell_menu::unregister_context_menu()
        };
        match res {
            Ok(()) => set_status(
                &ui,
                if on { "Registered 'Unlock with Otter' in Explorer context menu." } else { "Removed 'Unlock with Otter' from Explorer context menu." },
            ),
            Err(e) => {
                ui.set_context_menu_on(!on);
                set_status(&ui, format!("Registry error: {e}"));
            }
        }
    });
}

// ---------- entry ----------

fn main() -> Result<(), PlatformError> {
    // Before looking for a running Otter: after an update that would be the old version, still closing.
    app_update::finish_update();
    let args: Vec<String> = std::env::args().collect();
    let target = parse_target(&args);
    let start_in_tray = args.iter().any(|a| a == "--tray") && target.is_none();

    // If another instance is already running, hand it our request and exit.
    let forward = match &target {
        Some(t) => std::path::absolute(t)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| t.clone()),
        None if start_in_tray => String::new(),
        None => SHOW_MSG.to_string(),
    };
    if !is_update(&args) && forward_to_existing(&forward) {
        return Ok(());
    }

    let ui = MainWindow::new()?;
    let weak = ui.as_weak();

    let elevated = elevation::is_elevated();
    ui.set_is_elevated(elevated);
    ui.set_window_title(SharedString::from(if elevated {
        format!("{TITLE} [Administrator]")
    } else {
        TITLE.to_string()
    }));
    ui.set_context_menu_on(shell_menu::is_context_menu_registered());
    ui.set_about_version(SharedString::from(about::version_line()));
    ui.set_about_author(SharedString::from(about::AUTHOR));
    ui.set_about_author_link(SharedString::from(about::AUTHOR_LINK));
    ui.set_about_repository(SharedString::from(about::REPOSITORY));
    // Closing the window hides it to the tray instead of quitting.
    ui.window().on_close_requested(|| CloseRequestResponse::HideWindow);
    wire_callbacks(&ui);

    let drives = usb::list_usb_drives();
    store_usb(&ui, drives.clone());
    let mut last_key = drives_key(&drives);
    let mut last_ctx = shell_menu::is_context_menu_registered();
    let mut last_startup = shell_menu::is_startup_registered();

    let tray: TrayIcon = TrayIconBuilder::new()
        .with_menu(Box::new(build_tray_menu(&drives, last_ctx, last_startup)))
        .with_menu_on_left_click(false)
        .with_tooltip("Otter")
        .with_icon(make_icon())
        .build()
        .map_err(|e| PlatformError::Other(e.to_string()))?;

    start_ipc_listener(weak.clone());
    let updater = updates::start(&ui);

    // Event pump for tray + menus, and periodic USB hot-plug refresh.
    let weak_t = weak.clone();
    let mut tick: u32 = 0;
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(150), move || {
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id.as_ref() == "update-check" {
                show_window(&weak_t);
                updater.check_now();
            } else {
                handle_menu(ev.id.as_ref(), &weak_t);
            }
        }
        if let Some(ui) = weak_t.upgrade() {
            let shown = ui.window().is_visible();
            updates::WINDOW_SHOWN.store(shown, Ordering::SeqCst);
            updates::RESULTS_SHOWN.store(shown && ui.get_locks().row_count() > 0, Ordering::SeqCst);
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                show_window(&weak_t);
            }
        }

        tick = tick.wrapping_add(1);
        if tick % 13 == 0 {
            let drives = usb::list_usb_drives();
            let key = drives_key(&drives);
            let ctx = shell_menu::is_context_menu_registered();
            let startup = shell_menu::is_startup_registered();
            let key_changed = key != last_key;
            if key_changed || ctx != last_ctx || startup != last_startup {
                if key_changed {
                    if let Some(ui) = weak_t.upgrade() {
                        store_usb(&ui, drives.clone());
                    }
                }
                tray.set_menu(Some(Box::new(build_tray_menu(&drives, ctx, startup))));
                last_key = key;
                last_ctx = ctx;
                last_startup = startup;
            }
        }
    });

    if let Some(t) = target {
        ui.set_target_text(SharedString::from(t.as_str()));
        ui.show()?;
        start_scan(weak.clone(), t, None);
    } else if !start_in_tray {
        ui.show()?;
    }

    slint::run_event_loop_until_quit()?;
    drop(timer);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_update, parse_target};

    fn args(a: &[&str]) -> Vec<String> {
        std::iter::once("otter.exe").chain(a.iter().copied()).map(String::from).collect()
    }

    #[test]
    fn an_updated_otter_never_hands_over_to_the_old_one() {
        assert!(is_update(&args(&["--after=123", "--tray"])));
        assert!(!is_update(&args(&["--tray"])));
    }

    #[test]
    fn target_from_flag_or_plain_argument() {
        assert_eq!(parse_target(&args(&["--target", r"E:\"])), Some(r"E:\".into()));
        assert_eq!(parse_target(&args(&[r"--target=C:\Data"])), Some(r"C:\Data".into()));
        assert_eq!(parse_target(&args(&[r"C:\Data\report.xlsx"])), Some(r"C:\Data\report.xlsx".into()));
        assert_eq!(parse_target(&args(&[r#""C:\My Files""#])), Some(r"C:\My Files".into()));
        assert_eq!(parse_target(&args(&[r"C:\a", "--target", r"C:\b"])), Some(r"C:\b".into()));
        assert_eq!(parse_target(&args(&["--tray"])), None);
        assert_eq!(parse_target(&args(&["--after=123", "--tray"])), None);
        assert_eq!(parse_target(&args(&[])), None);
    }
}
