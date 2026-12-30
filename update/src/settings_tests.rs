use super::*;

const DAY: u64 = 86400;

#[test]
fn checks_when_it_is_time() {
    let now = 1_800_000_000;
    assert!(!is_due(Check::Never, 0, now));
    assert!(is_due(Check::Weekly, 0, now));
    assert!(!is_due(Check::Weekly, now - 6 * DAY, now) && is_due(Check::Weekly, now - 7 * DAY, now));
    assert!(!is_due(Check::Monthly, now - 29 * DAY, now) && is_due(Check::Monthly, now - 30 * DAY, now));
    assert!(is_due(Check::Weekly, now + DAY, now), "the clock was changed");
}

#[test]
fn a_missing_or_damaged_file_means_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hummingbird-update.json");
    let defaults = Choices { check: Check::Weekly, install: Install::Manual, checked_at: 0, found: None, installed: None };
    assert_eq!(Choices::load(&file), defaults);
    std::fs::write(&file, "{oops").unwrap();
    assert_eq!(Choices::load(&file), defaults);
}

#[test]
fn choices_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hummingbird-update.json");
    let choices = Choices { check: Check::Monthly, install: Install::Auto, checked_at: 5, found: Some("0.2.0".into()), installed: Some("0.1.9".into()) };
    choices.save(&file).unwrap();
    assert_eq!(Choices::load(&file), choices);
}

#[test]
fn a_file_that_cannot_be_written_is_an_error_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Choices::default().save(&dir.path().join("missing").join("file.json")).is_err());
}
