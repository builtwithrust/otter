use super::*;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

const ZIP: &[u8] = include_bytes!("../tests/fixtures/signed-0.2.0.zip");
const SIGNATURE: &str = include_str!("../tests/fixtures/signed-0.2.0.zip.sig");
const TEST_KEY: &str = include_str!("../tests/fixtures/test.pub");
const FINISH_FIRST: &str = "Finish or stop what is running first, then update.";

#[test]
fn installs_only_when_wanted_and_nothing_is_running() {
    use {Check::*, Install::*};
    assert!(may_install(true, Manual, Never, false, 9).is_ok());
    assert_eq!(may_install(true, Manual, Weekly, true, 0), Err(Some(FINISH_FIRST)));
    assert_eq!(may_install(false, Auto, Weekly, true, 0), Err(None));
    assert_eq!(may_install(false, Manual, Weekly, false, 0), Err(None));
    assert_eq!(may_install(false, Auto, Never, false, 0), Err(None));
    assert_eq!(may_install(false, Auto, Weekly, false, 5), Err(None));
    assert!(may_install(false, Auto, Weekly, false, 4).is_ok());
}

#[test]
fn knows_a_temporary_folder() {
    let temp = tempfile::tempdir().unwrap();
    let zip = temp.path().join("1b2_hummingbird.zip.d5a");
    std::fs::create_dir(&zip).unwrap();
    assert!(is_temporary(&zip, temp.path()));
    assert!(is_temporary(Path::new(&zip.to_string_lossy().to_uppercase()), temp.path()));
    assert!(!is_temporary(Path::new("C:/Tools/Hummingbird"), temp.path()));
    assert!(!is_temporary(Path::new("C:/Temporary things"), Path::new("C:/Temp")));
}

/// A tool that starts working after it was asked `free_for` times.
struct Pretend {
    free_for: usize,
    asked: AtomicUsize,
    closed: Arc<AtomicUsize>,
    unsaved: bool,
}

impl Host for Pretend {
    fn changed(&self, _: &Status) {}
    fn working(&self) -> bool {
        self.asked.fetch_add(1, Ordering::SeqCst) >= self.free_for
    }
    fn unsaved(&self) -> bool {
        self.unsaved
    }
    fn close(&self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
}

/// Serves latest.json and the signed zip on this PC.
fn releases_here() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/releases/", listener.local_addr().unwrap());
    let json = format!(
        r#"{{"schema":1,"tools":[{{"id":"hummingbird","version":"0.2.0","url":"{address}download/v0.2.0/hummingbird-0.2.0-win-x64.zip","size":{},"signature":"{}"}}]}}"#,
        ZIP.len(),
        SIGNATURE.trim()
    );
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 2048];
            let n = stream.read(&mut request).unwrap_or(0);
            let body = if String::from_utf8_lossy(&request[..n]).contains("latest.json") { json.as_bytes() } else { ZIP };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(body);
        }
    });
    address
}

struct Scene {
    runner: Runner,
    closed: Arc<AtomicUsize>,
    dir: tempfile::TempDir,
}

fn scene(free_for: usize) -> Scene {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("hummingbird.exe");
    std::fs::write(&exe, "the old program").unwrap();
    let closed = Arc::new(AtomicUsize::new(0));
    let host = Pretend { free_for, asked: AtomicUsize::new(0), closed: closed.clone(), unsaved: false };
    let tool = Tool { id: "hummingbird", name: "Hummingbird", version: "0.1.0" };
    // The scratch folder is a temporary one, so the test names another as "temporary".
    let runner = Runner {
        shared: Arc::new(Shared::new(tool, dir.path(), Box::new(host))),
        address: releases_here(),
        key: TEST_KEY.into(),
        exe,
        temp: "C:/no such folder".into(),
        launch: |exe, args| Command::new(exe).args(args).spawn(),
    };
    Scene { runner, closed, dir }
}

impl Scene {
    fn by_itself(&self) {
        self.runner.shared.change(|status| status.install = Install::Auto);
    }

    fn program(&self) -> String {
        String::from_utf8_lossy(&std::fs::read(&self.runner.exe).unwrap()).into()
    }
}

#[test]
fn a_check_finds_the_new_version_and_remembers_it() {
    let s = scene(99);
    assert!(s.runner.check(true));
    let status = s.runner.shared.status();
    assert_eq!(status.found.as_deref(), Some("0.2.0"));
    assert!(status.checked_at > 0 && status.busy.is_none() && !status.failed);
    assert_eq!(Choices::load(&s.dir.path().join("hummingbird-update.json")).found.as_deref(), Some("0.2.0"));
}

#[test]
fn a_new_version_that_cannot_start_is_taken_out_again() {
    let s = scene(99);
    // The signed test program is no real program, so Windows refuses to start it.
    let error = s.runner.try_install(true).unwrap_err().unwrap();
    assert!(error.contains("could not be started"), "{error}");
    assert_eq!(s.program(), "the old program");
    assert_eq!(s.closed.load(Ordering::SeqCst), 0);
}

#[test]
fn work_that_starts_during_the_download_is_not_cut_off() {
    let s = scene(1);
    assert_eq!(s.runner.try_install(true).unwrap_err().as_deref(), Some(FINISH_FIRST));
    assert_eq!(s.program(), "the old program");
    let s = scene(1);
    s.by_itself();
    assert_eq!(s.runner.try_install(false).unwrap_err(), None);
    assert_eq!(s.program(), "the old program");
}

#[test]
fn a_program_opened_inside_the_zip_is_not_updated() {
    let mut s = scene(99);
    s.runner.temp = s.dir.path().into();
    assert!(s.runner.try_install(true).unwrap_err().unwrap().contains("Extract it to a folder first"));
    assert_eq!(s.program(), "the old program");
}

#[test]
fn an_old_find_is_forgotten_once_that_version_runs() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hummingbird-update.json");
    Choices { found: Some("0.1.0".into()), ..Default::default() }.save(&file).unwrap();
    let tool = Tool { id: "hummingbird", name: "Hummingbird", version: "0.1.0" };
    let host = Pretend { free_for: 0, asked: AtomicUsize::new(0), closed: Default::default(), unsaved: false };
    assert_eq!(Shared::new(tool, dir.path(), Box::new(host)).status().found, None);
}

/// Stands in for a new version that starts fine: it stays for a few seconds.
fn stays(_: &Path, _: &[String]) -> std::io::Result<Child> {
    Command::new("ping").args(["-n", "6", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn()
}

#[test]
fn a_new_version_that_starts_takes_over() {
    let mut s = scene(99);
    s.runner.launch = stays;
    s.runner.install(true).unwrap();
    assert_eq!(s.program(), "MZ this is a pretend program");
    assert_eq!(s.closed.load(Ordering::SeqCst), 1);
}

#[test]
fn a_new_version_that_stops_at_once_is_taken_out_again() {
    let mut s = scene(99);
    s.runner.launch = |_, _| Command::new("cmd").args(["/c", "exit 3"]).spawn();
    let error = s.runner.try_install(true).unwrap_err().unwrap();
    assert!(error.contains("stopped right after it started"), "{error}");
    assert_eq!(s.program(), "the old program");
}

#[test]
fn work_that_starts_while_the_new_version_starts_is_not_cut_off() {
    let mut s = scene(2);
    s.runner.launch = stays;
    assert_eq!(s.runner.try_install(true).unwrap_err().as_deref(), Some(FINISH_FIRST));
    assert_eq!(s.program(), "the old program");
}

/// A release whose program still calls itself the old version would otherwise restart the tool for ever.
#[test]
fn the_same_version_is_never_installed_twice_by_itself() {
    let mut s = scene(99);
    s.runner.launch = stays;
    s.by_itself();
    assert!(s.runner.look(&mut 0).0, "the first time it installs");
    // The restarted tool, still the old version, reads what was saved.
    let mut again = scene(99);
    again.runner.launch = stays;
    let saved = Choices::load(&s.dir.path().join("hummingbird-update.json"));
    assert_eq!(saved.installed.as_deref(), Some("0.2.0"));
    again.runner.shared.change(|status| (status.install, status.installed) = (Install::Auto, saved.installed));
    assert!(!again.runner.look(&mut 0).0);
    assert_eq!(again.program(), "the old program");
    again.runner.install(true).expect("a click still may");
}

#[test]
fn results_on_screen_hold_back_only_an_update_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let host = Pretend { free_for: 99, asked: AtomicUsize::new(0), closed: Default::default(), unsaved: true };
    let mut s = scene(99);
    s.runner.shared = Arc::new(Shared::new(s.runner.shared.tool, dir.path(), Box::new(host)));
    s.runner.launch = stays;
    s.by_itself();
    assert_eq!(s.runner.look(&mut 0), (false, WHEN_FREE));
    assert_eq!(s.program(), "the old program");
    s.runner.install(true).unwrap();
}
