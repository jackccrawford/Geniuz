//! The search helper's own command line. Geniuz's programs start it with no arguments;
//! a person may type its name to see what it is.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Run the helper with `args` in a scratch home that can hold no search model (its
/// `models` is a plain file), so that a helper which goes on to serve fails and ends
/// here instead of loading or fetching anything. None if it was still running after
/// twenty seconds; it is ended then.
fn helper(args: &[&str]) -> Option<(Option<i32>, String, String)> {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("models"), "No search model here.\n").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_geniuz-embed"))
        .args(args)
        .env("GENIUZ_HOME", home.path())
        .env("GENIUZ_EMBED_SOCKET", format!("helper-test-{}.sock", std::process::id()))
        .env_remove("XDG_RUNTIME_DIR")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            let out = child.wait_with_output().unwrap();
            return Some((
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ));
        }
        if started.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `geniuz-embed --help` started serving and held the terminal until it was stopped
/// (found in a reviewer's hands-on pass on Linux, 10 Dec 2026).
#[test]
fn asked_for_help_the_helper_says_what_it_is_and_ends() {
    for flag in ["--help", "-h"] {
        let (code, stdout, stderr) = helper(&[flag]).expect("it was still running after twenty seconds");
        assert_eq!(code, Some(0), "{flag}: {stderr}");
        assert!(stdout.contains("search model") && stdout.contains("no arguments"), "{flag}: {stdout}");
    }
}

#[test]
fn asked_for_its_version_the_helper_gives_the_programs() {
    for flag in ["--version", "-V"] {
        let (code, stdout, stderr) = helper(&[flag]).expect("it was still running after twenty seconds");
        assert_eq!(code, Some(0), "{flag}: {stderr}");
        assert_eq!(stdout.trim(), format!("geniuz-embed {}", env!("CARGO_PKG_VERSION")), "{flag}");
    }
}

#[test]
fn given_anything_else_the_helper_refuses_and_serves_nothing() {
    let (code, stdout, stderr) = helper(&["serve"]).expect("it was still running after twenty seconds");
    assert_eq!(code, Some(2), "{stdout}{stderr}");
    assert!(stderr.contains("takes no arguments") && stderr.contains("serve"), "{stderr}");
}
