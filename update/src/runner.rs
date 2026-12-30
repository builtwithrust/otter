//! Checks in the background; on request, or by itself, downloads the new version, swaps it in and restarts.
use crate::release::{self, is_newer, releases, Release, LARGEST, PUBLIC_KEY};
use crate::settings::{is_due, Check, Choices, Install};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Lets the tool start first.
const FIRST_LOOK: Duration = Duration::from_secs(if cfg!(debug_assertions) { 3 } else { 30 });
const LOOK_AGAIN: Duration = Duration::from_secs(60 * 60);
/// Installing by itself, but the tool is in the middle of something.
const WHEN_FREE: Duration = Duration::from_secs(10 * 60);
/// Installing by itself: how often to try before leaving it to the user (until the next start).
const MOST_TRIES: u32 = 5;
/// A new version that is still there after this has started. It waits for the old one, so it can't have finished.
const STARTED: Duration = Duration::from_secs(2);

/// `id` as in the repository and the download names: <id>.exe.
#[derive(Debug, Clone, Copy)]
pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
}

/// What the tool shows about updates.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub check: Check,
    pub install: Install,
    /// Seconds since 1970; 0 is never.
    pub checked_at: u64,
    /// The newer version, when there is one.
    pub found: Option<String>,
    /// Set while checking or downloading.
    pub busy: Option<String>,
    pub message: Option<String>,
    pub failed: bool,
    /// The version last put in place, so it is not installed again and again. Not for the window.
    #[serde(skip)]
    pub installed: Option<String>,
}

impl Status {
    fn choices(&self) -> Choices {
        Choices { check: self.check, install: self.install, checked_at: self.checked_at, found: self.found.clone(), installed: self.installed.clone() }
    }

    fn say(&mut self, message: Option<String>, failed: bool) {
        (self.busy, self.message, self.failed) = (None, message, failed);
    }
}

/// The tool being updated. Called from the update thread and from whoever changes a choice.
pub trait Host: Send + Sync + 'static {
    fn changed(&self, status: &Status);
    /// Something runs that must not be cut off, like a scan.
    fn working(&self) -> bool {
        false
    }
    /// Results on screen that a restart would lose. Holds back an update by itself, not one the user asks for.
    fn unsaved(&self) -> bool {
        false
    }
    /// So the new version comes back the way this one was.
    fn restart_args(&self) -> Vec<String> {
        vec![]
    }
    /// Save what is only in memory, then exit. The new version waits for that, 20 seconds at most.
    fn close(&self);
}

enum Ask {
    Check,
    Install,
}

#[derive(Clone)]
pub struct Updater {
    ask: Sender<Ask>,
    shared: Arc<Shared>,
}

impl Updater {
    pub fn status(&self) -> Status {
        self.shared.status()
    }

    pub fn choose(&self, check: Check, install: Install) {
        self.shared.change(|s| (s.check, s.install) = (check, install));
    }

    pub fn check_now(&self) {
        self.send(Ask::Check);
    }

    pub fn install(&self) {
        self.send(Ask::Install);
    }

    /// A second click while busy would otherwise start everything again afterwards.
    fn send(&self, ask: Ask) {
        if self.shared.status().busy.is_none() {
            let _ = self.ask.send(ask);
        }
    }
}

struct Shared {
    tool: Tool,
    file: PathBuf,
    status: Mutex<Status>,
    host: Box<dyn Host>,
}

impl Shared {
    fn new(tool: Tool, folder: &Path, host: Box<dyn Host>) -> Self {
        let file = folder.join(format!("{}-update.json", tool.id));
        let Choices { check, install, checked_at, found, installed } = Choices::load(&file);
        let found = found.filter(|v| is_newer(v, tool.version));
        let status = Status { check, install, checked_at, found, installed, ..Default::default() };
        Self { tool, file, status: Mutex::new(status), host }
    }

    /// Must not restart now.
    fn held(&self, asked: bool) -> bool {
        self.host.working() || (!asked && self.host.unsaved())
    }

    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn status(&self) -> Status {
        self.lock().clone()
    }

    fn change(&self, change: impl FnOnce(&mut Status)) {
        let after = {
            let mut status = self.lock();
            let before = status.choices();
            change(&mut status);
            // A folder that can't be written keeps the choice until the tool closes.
            if status.choices() != before {
                let _ = status.choices().save(&self.file);
            }
            status.clone()
        };
        self.host.changed(&after);
    }
}

/// `Err(None)`: not now, and nothing to tell the user.
fn may_install(asked: bool, install: Install, check: Check, working: bool, tries: u32) -> Result<(), Option<&'static str>> {
    if asked {
        return if working { Err(Some("Finish or stop what is running first, then update.")) } else { Ok(()) };
    }
    let by_itself = install == Install::Auto && check != Check::Never;
    if by_itself && !working && tries < MOST_TRIES {
        Ok(())
    } else {
        Err(None)
    }
}

/// Opened from inside a zip: Windows unpacks it to a new temporary folder every time.
fn is_temporary(folder: &Path, temp: &Path) -> bool {
    let plain = |p: &Path| std::fs::canonicalize(p).unwrap_or(p.into()).to_string_lossy().to_lowercase();
    Path::new(&plain(folder)).starts_with(plain(temp))
}

/// Debug builds only: UPDATE_TEST_SOURCE="<releases address>|<public key>".
fn source(tool: &str) -> (String, String) {
    #[cfg(debug_assertions)]
    if let Some((address, key)) = std::env::var("UPDATE_TEST_SOURCE").ok().as_deref().and_then(|v| v.split_once('|')) {
        return (address.into(), key.into());
    }
    (releases(tool), PUBLIC_KEY.into())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn get(address: &str, agent: &str, largest: u64) -> Result<Vec<u8>, String> {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(!cfg!(debug_assertions))
            .user_agent(agent)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(600)))
            .build(),
    );
    let mut response = agent.get(address).call().map_err(|e| format!("GitHub could not be reached ({e})."))?;
    response.body_mut().with_config().limit(largest).read_to_vec().map_err(|e| format!("The download stopped ({e})."))
}

pub fn start(tool: Tool, host: impl Host) -> Updater {
    let exe = std::env::current_exe().unwrap_or_else(|_| format!("{}.exe", tool.id).into());
    let shared = Arc::new(Shared::new(tool, exe.parent().unwrap_or(Path::new(".")), Box::new(host)));
    let (address, key) = source(tool.id);
    let runner = Runner { shared: shared.clone(), address, key, exe, temp: std::env::temp_dir(), launch: |exe, args| Command::new(exe).args(args).spawn() };
    let (ask, asked) = channel();
    std::thread::spawn(move || {
        let mut wait = FIRST_LOOK;
        let mut tries = 0;
        loop {
            let closing = match asked.recv_timeout(wait) {
                Ok(Ask::Check) => {
                    runner.check(true);
                    false
                }
                Ok(Ask::Install) => runner.install(true).is_ok(),
                Err(RecvTimeoutError::Timeout) => {
                    let (closing, next) = runner.look(&mut tries);
                    wait = next;
                    closing
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if closing {
                return;
            }
        }
    });
    Updater { ask, shared }
}

struct Runner {
    shared: Arc<Shared>,
    address: String,
    key: String,
    exe: PathBuf,
    /// Programs under this folder were opened from inside a zip.
    temp: PathBuf,
    launch: fn(&Path, &[String]) -> std::io::Result<Child>,
}

impl Runner {
    fn newest(&self) -> Result<Release, String> {
        let json = get(&format!("{}latest/download/latest.json", self.address), self.shared.tool.id, 1024 * 1024)?;
        Release::read(&String::from_utf8_lossy(&json), &self.address, self.shared.tool.id)
    }

    /// The regular look: true when the tool is closing for the new version, and when to look again.
    fn look(&self, tries: &mut u32) -> (bool, Duration) {
        let status = self.shared.status();
        // Only a check that worked counts; a failed one is repeated in an hour.
        let found = if is_due(status.check, status.checked_at, now()) { self.check(false) } else { status.found.is_some() };
        if !found {
            return (false, LOOK_AGAIN);
        }
        // Installed before and yet still "newer": its program carries the wrong version. Leave it to the user.
        let status = self.shared.status();
        if status.found == status.installed {
            return (false, LOOK_AGAIN);
        }
        let held = self.shared.held(false);
        if may_install(false, status.install, status.check, held, *tries).is_err() {
            return (false, if held { WHEN_FREE } else { LOOK_AGAIN });
        }
        match self.install(false) {
            Ok(()) => (true, LOOK_AGAIN),
            Err(None) => (false, WHEN_FREE),
            Err(Some(_)) => {
                *tries += 1;
                (false, LOOK_AGAIN)
            }
        }
    }

    /// True when there is a newer version. A background check stays quiet about failures.
    fn check(&self, asked: bool) -> bool {
        if asked {
            self.shared.change(|s| s.busy = Some("Checking…".into()));
        }
        match self.newest() {
            Ok(release) => {
                let newer = is_newer(&release.version, self.shared.tool.version);
                self.shared.change(|s| {
                    s.checked_at = now();
                    s.found = newer.then_some(release.version);
                    s.say((asked && !newer).then(|| "You have the newest version.".into()), false);
                });
                newer
            }
            Err(e) => {
                if asked {
                    self.shared.change(|s| s.say(Some(e), true));
                }
                false
            }
        }
    }

    /// `Ok`: the new version is waiting and the tool is closing.
    fn install(&self, asked: bool) -> Result<(), Option<String>> {
        let result = self.try_install(asked);
        match &result {
            Ok(()) => self.shared.host.close(),
            Err(message) => self.shared.change(|s| s.say(message.clone(), message.is_some())),
        }
        result
    }

    fn try_install(&self, asked: bool) -> Result<(), Option<String>> {
        let free = || {
            let status = self.shared.status();
            may_install(asked, status.install, status.check, self.shared.held(asked), 0).map_err(|e| e.map(String::from))
        };
        let name = self.shared.tool.name;
        let folder = self.exe.parent().unwrap_or(&self.exe);
        if is_temporary(folder, &self.temp) {
            return Err(Some(format!("{name} runs from inside the zip file. Extract it to a folder first, then update.")));
        }
        free()?;
        self.shared.change(|s| s.busy = Some("Downloading the update…".into()));
        let release = self.newest()?;
        if !is_newer(&release.version, self.shared.tool.version) {
            self.shared.change(|s| s.found = None);
            return Err(Some("You have the newest version.".into()));
        }
        let program = release.open(&get(&release.url, self.shared.tool.id, LARGEST)?, &self.key)?;

        // Something may have been started during the download.
        free()?;
        release::replace(&self.exe, &program).map_err(|e| {
            format!("{name} could not replace itself in {} ({e}). Download the new version from {} instead.", folder.display(), releases(self.shared.tool.id).trim_start_matches("https://"))
        })?;
        // From here on the old program is put back unless the new one is really running.
        self.shared.change(|s| s.busy = Some("Restarting…".into()));
        let started = self.start_new().and_then(|mut new| {
            free().inspect_err(|_| {
                let _ = new.kill();
                let _ = new.wait();
            })
        });
        if let Err(stop) = started {
            release::put_back(&self.exe).map_err(|e| {
                format!("The new version did not start, and the old one could not be put back ({e}). It is in {} as {}.old.exe.", folder.display(), self.shared.tool.id)
            })?;
            return Err(stop);
        }
        self.shared.change(|s| s.installed = Some(release.version));
        Ok(())
    }

    /// Starts the new version, which waits for this one to close. One that is gone by then is broken.
    fn start_new(&self) -> Result<Child, Option<String>> {
        let mut args = vec![format!("--after={}", std::process::id())];
        args.extend(self.shared.host.restart_args());
        let mut new = (self.launch)(&self.exe, &args).map_err(|e| format!("The new version could not be started ({e}), so this one stays."))?;
        let since = Instant::now();
        while since.elapsed() < STARTED {
            if let Ok(Some(_)) = new.try_wait() {
                return Err(Some("The new version stopped right after it started, so this one stays.".into()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(new)
    }
}

/// Before anything else: after an update, wait until the old version has closed.
pub fn finish_update() {
    let old = std::env::args().find_map(|a| a.strip_prefix("--after=")?.parse::<u32>().ok());
    #[cfg(windows)]
    if let Some(id) = old {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        // SAFETY: the handle is ours until CloseHandle. When the process is already gone, opening it fails.
        unsafe {
            let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
            if !process.is_null() {
                WaitForSingleObject(process, 20_000);
                CloseHandle(process);
            }
        }
    }
    let _ = old;
}

/// Once the tool has started: removes the version an update replaced.
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        release::clean_up(&exe);
    }
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
