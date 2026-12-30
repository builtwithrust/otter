//! What the user chose about updates, in a small file of its own beside the program.
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Check {
    Never,
    #[default]
    Weekly,
    Monthly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Install {
    /// When the user clicks.
    #[default]
    Manual,
    Auto,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Choices {
    pub check: Check,
    pub install: Install,
    /// Seconds since 1970; 0 is never.
    pub checked_at: u64,
    pub found: Option<String>,
    /// The last version put in place, so a wrongly built one can't be installed over and over.
    pub installed: Option<String>,
}

impl Choices {
    pub fn load(file: &Path) -> Self {
        std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        std::fs::write(file, serde_json::to_string_pretty(self)?)
    }
}

/// A last check "in the future" means the clock was changed: check again.
pub fn is_due(check: Check, last: u64, now: u64) -> bool {
    let days = match check {
        Check::Never => return false,
        Check::Weekly => 7,
        Check::Monthly => 30,
    };
    last > now || now - last >= days * 24 * 60 * 60
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
