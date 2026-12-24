//! What `recall --json` says when nothing it found is close. The search model isn't in
//! these tests, so a stand-in for the helper answers in its place. A file of its own: it
//! sets this program's environment, so as to listen where the command will ask.

use interprocess::local_socket::traits::ListenerExt;
use std::io::{Read, Write};
use std::process::Command;

/// Every text lies along one line, except one that says "elsewhere", at a right angle.
fn stand_in() {
    let listener = geniuz::embed_socket::listen().expect("the stand-in could not listen");
    std::thread::spawn(move || for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut len = [0u8; 4];
        // One that only looks whether a helper is here sends nothing.
        if stream.read_exact(&mut len).is_err() { continue }
        let mut text = vec![0u8; u32::from_le_bytes(len) as usize];
        if stream.read_exact(&mut text).is_err() { continue }
        let mut meaning = vec![0.0f32; 384];
        meaning[usize::from(String::from_utf8_lossy(&text).contains("elsewhere"))] = 1.0;
        let _ = stream.write_all(&geniuz::embedding::embedding_to_blob(&meaning));
    });
}

#[test]
fn json_says_when_none_is_close_and_nothing_otherwise() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("models"), "No search model here.\n").unwrap();
    std::env::set_var("GENIUZ_HOME", home.path());
    std::env::set_var("GENIUZ_EMBED_SOCKET", format!("none-close-test-{}", std::process::id()));
    for name in ["GENIUZ_DB", "GENIUZ_STATION", "GENIUZ_EMBED_SPAWN", "GENIUZ_EMBED_URL", "GENIUZ_EMBED_MODEL", "GENIUZ_MODELS_PATH", "XDG_RUNTIME_DIR"] {
        std::env::remove_var(name);
    }
    stand_in();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_geniuz")).args(args).current_dir(home.path()).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    run(&["folder", "create", "Work"]);
    for n in 0..5 {
        let kept: serde_json::Value = serde_json::from_str(&run(&["keep", "-f", "Work", "-c", &format!("lunch menu {n}"), "-g", "lunch", "--json"])).unwrap();
        assert_eq!(kept["embedded"], true, "{kept}");
    }
    for place in [&["-f", "Work"][..], &["--all"]] {
        let ask = |query: &str| -> serde_json::Value {
            serde_json::from_str(&run(&[&["recall", "--json"], place, &[query]].concat())).unwrap()
        };
        let far = ask("something elsewhere");
        assert_eq!(far["none_close"], true, "{place:?}: {far}");
        assert_eq!(far["count"], 5, "{place:?}: the results stay");
        // Left out, not false: its absence promises nothing.
        let near = ask("something to eat");
        assert!(near.get("none_close").is_none(), "{place:?}: {near}");
    }
    assert!(run(&["recall", "-f", "Work", "something elsewhere"]).contains("None of these is close to what was asked"));
}
