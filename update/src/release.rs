//! Is there a newer version, is it really ours, and putting it in place.
use base64::Engine as _;
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};

/// The public half of the key releases are signed with. The private half is never in the repository.
pub const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDEyNzQ1NEZBQTFBNEY2ODYKUldTRzlxU2grbFIwRWtqQ1M2YTViVEo2SzRzcjh5RDgxZGdCMHo1U0Z4MFhNam53MGFmd2dxd3YK";
/// Far above any real release: stops a wrong file from filling the memory.
pub const LARGEST: u64 = 100 * 1024 * 1024;

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// Where a tool's releases are: `latest/download/latest.json` says which is the newest, `download/v<version>/` holds its zip.
pub fn releases(tool: &str) -> String {
    format!("https://github.com/builtwithrust/{tool}/releases/")
}

pub fn is_newer(version: &str, than: &str) -> bool {
    matches!((numbers(version), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// `latest.json`, a file of the newest release. Entries are read one by one, so one we don't know can't spoil ours.
#[derive(Deserialize)]
struct Manifest {
    schema: u32,
    tools: Vec<serde_json::Value>,
}

/// What `latest.json` says about the newest version of this tool.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Release {
    id: String,
    pub version: String,
    pub url: String,
    pub size: u64,
    #[serde(default)]
    pub signature: String,
}

impl Release {
    pub fn read(json: &str, releases: &str, tool: &str) -> Result<Self, String> {
        let manifest: Manifest = serde_json::from_str(json).map_err(|_| "The update information could not be read.")?;
        let unexpected = "The update information is not what this version expects.";
        let ours = manifest.tools.into_iter().find(|t| t.get("id").and_then(|id| id.as_str()) == Some(tool));
        let release: Self = ours.and_then(|t| serde_json::from_value(t).ok()).ok_or(unexpected)?;
        let expected = format!("{releases}download/v{0}/{tool}-{0}-win-x64.zip", release.version);
        if manifest.schema != 1 || numbers(&release.version).is_none() || release.url != expected || release.size > LARGEST {
            return Err(unexpected.into());
        }
        Ok(release)
    }

    /// Checks the signature, and that it was made for this very version: an old signed release can't
    /// be passed off as a new one. Then takes the program out of the zip, by this tool's own name:
    /// the key may sign other programs too, and their releases must not pass either.
    pub fn open(&self, zip: &[u8], public_key: &str) -> Result<Vec<u8>, String> {
        let bad = |_| "The download is not signed by the author, so it was not installed.".to_string();
        let key = PublicKey::decode(&unwrap(public_key)?).map_err(bad)?;
        let signature = Signature::decode(&unwrap(&self.signature)?).map_err(bad)?;
        key.verify(zip, &signature, false).map_err(bad)?;
        let signed_for = format!("version:{}", self.version);
        if !signature.trusted_comment().split('\t').any(|part| part == signed_for) {
            return Err("The download was signed for another version, so it was not installed.".into());
        }

        let broken = "The download is damaged.";
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).map_err(|_| broken)?;
        let file = archive
            .by_name(&format!("{}.exe", self.id))
            .map_err(|_| "The download is for another program, so it was not installed.")?;
        let mut program = vec![];
        file.take(LARGEST).read_to_end(&mut program).map_err(|_| broken)?;
        if !program.starts_with(b"MZ") {
            return Err(broken.into());
        }
        Ok(program)
    }
}

/// Tauri's signer wraps keys and signatures in base64.
fn unwrap(text: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim()).unwrap_or_default();
    String::from_utf8(bytes).map_err(|_| "The download's signature could not be read.".into())
}

fn beside(exe: &Path, kind: &str) -> PathBuf {
    exe.with_extension(format!("{kind}.exe"))
}

/// Puts the new program where the old one is. Windows lets a running program be renamed, not
/// overwritten, so the old one steps aside until the next start. On any failure it is put back.
pub fn replace(exe: &Path, program: &[u8]) -> io::Result<()> {
    let (new, old) = (beside(exe, "new"), beside(exe, "old"));
    let swapped = std::fs::write(&new, program).and_then(|()| {
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old)?;
        std::fs::rename(&new, exe).inspect_err(|_| {
            let _ = std::fs::rename(&old, exe);
        })
    });
    if swapped.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    swapped
}

/// The new version could not be started: back to the old one. The new one may be gone already (antivirus).
pub fn put_back(exe: &Path) -> io::Result<()> {
    std::fs::rename(beside(exe, "old"), exe)
}

pub fn clean_up(exe: &Path) {
    let _ = std::fs::remove_file(beside(exe, "old"));
    let _ = std::fs::remove_file(beside(exe, "new"));
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;
