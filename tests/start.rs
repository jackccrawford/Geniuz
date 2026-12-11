//! What the program does before it reads or writes anything.

/// A GENIUZ_HOME that is not a full path is refused at start, with the value shown,
/// and nothing is made under the directory the program started in.
#[test]
fn a_geniuz_home_that_is_not_a_full_path_is_refused_at_start() {
    let cwd = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(["settings", "list"])
        .env("GENIUZ_HOME", "~/x")
        .current_dir(cwd.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "it ran: {}", String::from_utf8_lossy(&out.stdout));
    assert!(stderr.contains("\"~/x\"") && stderr.contains("not a full path"), "{stderr}");
    assert_eq!(std::fs::read_dir(cwd.path()).unwrap().count(), 0, "something was made in the starting directory");
}
