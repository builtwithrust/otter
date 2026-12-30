//! About: who made Otter and where it lives, and the only links that may be opened from it.

/// From app/Cargo.toml, so they are written once.
pub const AUTHOR: &str = env!("CARGO_PKG_AUTHORS");
pub const AUTHOR_LINK: &str = concat!("mailto:", env!("CARGO_PKG_AUTHORS"));
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

pub fn version_line() -> String {
    format!("Version {}", env!("CARGO_PKG_VERSION"))
}

/// Hard allowlist: nothing else leaves the program from About, whatever the window asks for.
pub fn may_open(url: &str) -> bool {
    [AUTHOR_LINK, REPOSITORY].contains(&url)
}

/// Opens one of the two links of About with the default mail program or browser. False when refused or not started.
pub fn open(url: &str) -> bool {
    if !may_open(url) {
        return false;
    }
    // A fixed link from the list above: Explorer hands it to the default program.
    std::process::Command::new("explorer.exe").arg(url).spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_names_the_author_and_the_repository() {
        assert_eq!(AUTHOR, "builtwithrust@gmail.com");
        assert_eq!(AUTHOR_LINK, "mailto:builtwithrust@gmail.com");
        assert_eq!(REPOSITORY, "https://github.com/builtwithrust/otter");
    }

    #[test]
    fn about_shows_the_version_of_the_build() {
        assert_eq!(version_line(), format!("Version {}", env!("CARGO_PKG_VERSION")));
        assert_eq!(env!("CARGO_PKG_VERSION"), "0.0.1");
    }

    #[test]
    fn only_the_two_links_of_about_leave_the_program() {
        assert!(may_open(AUTHOR_LINK) && may_open(REPOSITORY));
        for url in ["", "https://example.com/", "file:///C:/Windows/", r"C:\Windows\System32\cmd.exe", "https://github.com/builtwithrust/otter/../x"] {
            assert!(!may_open(url), "{url}");
            assert!(!open(url), "{url}");
        }
    }
}
