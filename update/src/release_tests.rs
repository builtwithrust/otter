use super::*;

const ZIP: &[u8] = include_bytes!("../tests/fixtures/signed-0.2.0.zip");
const SIGNATURE: &str = include_str!("../tests/fixtures/signed-0.2.0.zip.sig");
const TEST_KEY: &str = include_str!("../tests/fixtures/test.pub");

fn json(tool: &str, version: &str) -> String {
    format!(
        r#"{{"schema":1,"tools":[
            {{"id":"phone","platform":"android"}}, {{"id":"future","version":7}}, "odd",
            {{"id":"{tool}","version":"{version}","url":"{}download/v{version}/{tool}-{version}-win-x64.zip","size":10,"signature":"{}","notes":[]}}]}}"#,
        releases(tool),
        SIGNATURE.trim()
    )
}

fn read(json: &str) -> Result<Release, String> {
    Release::read(json, &releases("hummingbird"), "hummingbird")
}

#[test]
fn compares_versions_as_numbers() {
    assert!(is_newer("0.10.0", "0.9.9") && is_newer("1.0.0", "0.99.0"));
    assert!(!is_newer("0.2.0", "0.2.0") && !is_newer("0.1.9", "0.2.0"));
    assert!(!is_newer("9.9", "0.1.0") && !is_newer("9.9.9-beta", "0.1.0"));
}

#[test]
fn finds_its_own_entry_among_unknown_ones() {
    assert_eq!(read(&json("hummingbird", "0.2.0")).unwrap().version, "0.2.0");
    assert!(Release::read(&json("hummingbird", "0.2.0"), &releases("other"), "other").is_err());
}

#[test]
fn reads_only_our_own_release_information() {
    let good = json("hummingbird", "0.2.0");
    assert!(read(&good.replace("github.com", "evil.example")).is_err());
    assert!(read(&good.replace("builtwithrust/hummingbird", "somebody/hummingbird")).is_err());
    assert!(read(&good.replace(r#""size":10"#, r#""size":999999999"#)).is_err());
    assert!(read(&good.replace(r#""schema":1"#, r#""schema":2"#)).is_err());
    assert!(read("<html>").is_err());
}

#[test]
fn opens_a_signed_release() {
    let release = read(&json("hummingbird", "0.2.0")).unwrap();
    assert_eq!(release.open(ZIP, TEST_KEY).unwrap(), b"MZ this is a pretend program");
}

#[test]
fn refuses_anything_not_signed_for_this_version_by_our_key() {
    let release = read(&json("hummingbird", "0.2.0")).unwrap();
    let mut changed = ZIP.to_vec();
    changed[40] ^= 1;
    assert!(release.open(&changed, TEST_KEY).is_err(), "changed file");
    assert!(release.open(ZIP, PUBLIC_KEY).unwrap_err().contains("not signed by the author"), "someone else's key");
    // An old release dressed up as a new one.
    assert!(read(&json("hummingbird", "0.3.0")).unwrap().open(ZIP, TEST_KEY).unwrap_err().contains("another version"));
    let unsigned = Release { signature: String::new(), ..release };
    assert!(unsigned.open(ZIP, TEST_KEY).is_err(), "no signature");
}

#[test]
fn refuses_another_tools_signed_zip() {
    let release = Release::read(&json("other", "0.2.0"), &releases("other"), "other").unwrap();
    assert!(release.open(ZIP, TEST_KEY).unwrap_err().contains("another program"));
}

#[test]
fn swaps_the_program_and_can_go_back() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("My Bird.exe");
    std::fs::write(&exe, "one").unwrap();
    replace(&exe, b"two").unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"two");
    put_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"one");
    replace(&exe, b"two").unwrap();
    replace(&exe, b"three").unwrap();
    clean_up(&exe);
    assert_eq!(std::fs::read(&exe).unwrap(), b"three");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_failed_swap_leaves_no_mess() {
    let dir = tempfile::tempdir().unwrap();
    assert!(replace(&dir.path().join("gone.exe"), b"two").is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn the_old_program_comes_back_even_when_the_new_one_was_taken_away() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("hummingbird.exe");
    std::fs::write(&exe, "one").unwrap();
    replace(&exe, b"two").unwrap();
    std::fs::remove_file(&exe).unwrap(); // antivirus
    put_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"one");
}
