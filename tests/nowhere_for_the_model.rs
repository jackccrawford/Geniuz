//! Where the search model's directory can't be made: a drive that isn't plugged in, a
//! directory that can't be written to. A file of its own, for its own environment.

use std::time::{Duration, Instant};

/// The first try is made, and fails without a note of it, since there is nowhere to write
/// one. Whoever asks after that is told that no fetch is under way, not that one is.
#[test]
fn a_fetch_with_nowhere_to_put_the_model_is_not_said_to_be_under_way() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("GENIUZ_HOME", home.path());
    std::env::set_var("GENIUZ_EMBED_SOCKET", format!("nowhere-test-{}", std::process::id()));
    for name in ["GENIUZ_DB", "GENIUZ_STATION", "GENIUZ_EMBED_URL", "GENIUZ_EMBED_MODEL", "XDG_RUNTIME_DIR", "no_proxy", "NO_PROXY", "all_proxy", "https_proxy", "http_proxy"] {
        std::env::remove_var(name);
    }
    // Nothing here reaches a network, whatever this test finds.
    for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        std::env::set_var(name, "http://127.0.0.1:9");
    }
    let in_the_way = home.path().join("a-file");
    std::fs::write(&in_the_way, "").unwrap();
    std::env::set_var("GENIUZ_MODELS_PATH", in_the_way.join("models"));

    let folder = geniuz::folders::Registry::from_env().create("Work", "", None).unwrap();
    let path = folder.db_path.to_string_lossy().into_owned();
    assert!(!geniuz::later::resting());
    assert!(geniuz::later::when_the_model_is_here(Some(&path)), "the first try is under way");
    let started = Instant::now();
    while geniuz::later::is_running() {
        assert!(started.elapsed() < Duration::from_secs(60), "it never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(geniuz::later::resting() && geniuz::embedding::waiting_for_model());
    for _ in 0..3 {
        assert!(!geniuz::later::when_the_model_is_here(Some(&path)), "declined");
    }
    assert!(!geniuz::later::is_running() && geniuz::later::is_waiting(&path), "the folder still waits");
    assert!(!geniuz::embedding::fetch_failed_lately(), "there is no note to tell it by");
}
