//! Every part of Geniuz that carries a version carries the same one.
//!
//! The command-line program and the search helper take theirs from Cargo.toml. The window
//! (its own Cargo.toml and tauri.conf.json), the Mac app (the Xcode project) and the
//! Windows installer each have a field of their own, set by hand, and a release with one
//! left behind shows the same person two versions: the candidate for 5.3.0 was found with
//! the program at 5.3.0-dev.1 and the window, the Mac app and the installer still at 5.2.0.
//!
//! Between releases the program may carry a preview label, such as 5.3.0-dev.1, so that a
//! preview of it is never taken for the release. The other fields can't all hold one
//! (Apple's and the installer's are numbers and dots), so they all carry the version
//! without it. A preview build of the window, the Mac app or the installer therefore
//! shows the release's number: such builds are for trying, and are not handed out.
//!
//! At a release Cargo.toml has no label, and then every field is exactly the same. That
//! a label is not left in is checked where a release is made: the release workflow stops
//! unless the tag is the program's version.
//!
//! This file is left out of the published crate (Cargo.toml's `exclude`), which has no
//! desktop/ or installer/ to compare.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The program's version without a preview label: 5.3.0 for 5.3.0-dev.1.
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION").split('-').next().unwrap()
}

/// What follows `key` on each line where it starts the line, up to `end`.
fn values<'a>(text: &'a str, key: &str, end: char) -> Vec<&'a str> {
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix(key))
        .filter_map(|rest| rest.split(end).next())
        .map(str::trim)
        .collect()
}

#[test]
fn the_window_carries_the_programs_version() {
    let cargo = read("desktop/dashboard/Cargo.toml");
    // The first `version = "` in the file is the package's own: [package] comes first.
    assert_eq!(values(&cargo, "version = \"", '"').first().copied(), Some(version()), "desktop/dashboard/Cargo.toml");

    let conf: serde_json::Value = serde_json::from_str(&read("desktop/dashboard/tauri.conf.json")).unwrap();
    assert_eq!(conf["version"].as_str(), Some(version()), "desktop/dashboard/tauri.conf.json");

    // The window's lock file names the window, and the program it is built on with its
    // label: a lock that has fallen behind stops a `--locked` build of the window.
    let lock = read("desktop/dashboard/Cargo.lock");
    assert_eq!(locked(&lock, "geniuz-dashboard"), Some(version()), "geniuz-dashboard in desktop/dashboard/Cargo.lock");
    assert_eq!(locked(&lock, "geniuz"), Some(env!("CARGO_PKG_VERSION")), "geniuz in desktop/dashboard/Cargo.lock");
}

/// The version a lock file gives for the package called `name`.
fn locked<'a>(lock: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = lock.lines();
    let wanted = format!("name = \"{name}\"");
    lines.find(|line| *line == wanted)?;
    lines.next()?.strip_prefix("version = \"")?.strip_suffix('"')
}

#[test]
fn the_mac_app_carries_the_programs_version() {
    let project = read("desktop/Geniuz.xcodeproj/project.pbxproj");
    for key in ["MARKETING_VERSION = ", "CURRENT_PROJECT_VERSION = "] {
        let found = values(&project, key, ';');
        assert!(!found.is_empty(), "no {key}in the Xcode project");
        for v in found {
            assert_eq!(v, version(), "{key}in desktop/Geniuz.xcodeproj/project.pbxproj");
        }
    }
}

#[test]
fn the_windows_installer_carries_the_programs_version() {
    let script = read("installer/windows/Geniuz.iss");
    assert_eq!(values(&script, "#define MyAppVersion \"", '"'), vec![version()], "installer/windows/Geniuz.iss");
}
