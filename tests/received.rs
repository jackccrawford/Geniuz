//! Reading a folder whose file was written elsewhere: an ID, a time or a memory's
//! words that Geniuz would never write itself is shown, never a crash.

use std::path::Path;
use std::process::{Command, Output};

/// The program, with a data directory of its own and nothing of the person's (as in
/// keep.rs): no GENIUZ_DB, no search helper, no embedding service.
fn geniuz(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("received-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(home)
        .output()
        .unwrap()
}

/// A data directory holding My memory, made by the program itself.
/// Where "My memory" is: in the directory named by its ID, the only folder here.
fn my_memory_db(home: &std::path::Path) -> std::path::PathBuf {
    let dbs: Vec<_> = std::fs::read_dir(home).unwrap().flatten()
        .map(|e| e.path().join("memory.db")).filter(|p| p.is_file()).collect();
    let [db] = dbs.as_slice() else { panic!("{dbs:?}") };
    db.clone()
}

fn scratch() -> (tempfile::TempDir, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    // A data directory made by 5.3.1 has no first folder: the one these tests use is made.
    let out = geniuz(&home, &["folder", "create", "My memory"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    (t, home)
}

fn said(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// An ID with a character of more than one byte in its first eight passes the table's
/// own length check, which counts characters; a file whose table has no check can hold
/// one shorter than eight. Every listing shows them, cut by characters.
#[test]
fn ids_geniuz_never_makes_are_listed_cut_by_characters() {
    let (_t, home) = scratch();
    let wide = format!("ABCDEFG\u{20AC}{}", "X".repeat(28));
    let image = format!("IMAGEEE\u{20AC}{}", "0".repeat(28));
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES (?1, ?2, ?1)",
        rusqlite::params![wide, r#"{"gist":"wide","content":"Harbor wide"}"#],
    ).unwrap();
    conn.execute(
        "INSERT INTO images (image_uuid, sha256, media_type, width, height, data) VALUES (?1, ?2, 'image/webp', 1, 1, x'00')",
        rusqlite::params![image, "0".repeat(64)],
    ).unwrap();
    conn.execute("INSERT INTO memory_images (memory_uuid, image_uuid) VALUES (?1, ?2)", rusqlite::params![wide, image]).unwrap();
    conn.execute_batch("PRAGMA ignore_check_constraints = ON").unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES ('X', ?1, ?2)",
        rusqlite::params![r#"{"gist":"short","content":"Harbor short"}"#, wide],
    ).unwrap();
    drop(conn);

    for args in [
        &["recall", "-f", "My memory"][..],
        &["recent", "-f", "My memory", "--full"][..],
        &["recall", "-f", "My memory", "--grep", "harbor"][..],
        &["recall", "-f", "My memory", "--thread", "ABCDEFG\u{20AC}"][..],
    ] {
        let out = geniuz(&home, args);
        let text = said(&out);
        assert!(out.status.success(), "{args:?}: {text}");
        assert!(text.contains("ABCDEFG\u{20AC}"), "{args:?}: {text}");
        assert!(text.lines().any(|l| l.starts_with("X ")), "{args:?}: {text}");
    }
    for args in [
        &["recall", "-f", "My memory", "--json"][..],
        &["recent", "-f", "My memory", "--full", "--json"][..],
        &["recall", "-f", "My memory", "--grep", "harbor", "--json"][..],
        &["recall", "-f", "My memory", "--thread", "ABCDEFG\u{20AC}", "--json"][..],
    ] {
        let out = geniuz(&home, args);
        let text = said(&out);
        assert!(out.status.success(), "{args:?}: {text}");
        assert!(text.contains("\"ABCDEFG\u{20AC}\""), "{args:?}: {text}");
        assert!(text.contains("\"X\""), "{args:?}: {text}");
    }
    let out = geniuz(&home, &["image", "-f", "My memory"]);
    assert!(out.status.success() && said(&out).starts_with("IMAGEEE\u{20AC} "), "{}", said(&out));
}

/// One memory kept as Geniuz keeps them, then one whose words carry what a terminal
/// acts on: an escape sequence that writes the clipboard, one that moves up a line
/// and clears it, a mark that reverses the text, a bell, a lone carriage return, and
/// in the gist a line break followed by a line shaped like a result. Returns the
/// first one's ID, for watch to start after.
fn keep_hostile(home: &Path) -> String {
    let out = geniuz(home, &["keep", "-f", "My memory", "-c", "seed", "-g", "seed"]);
    assert!(out.status.success(), "{}", said(&out));
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    let seed: String = conn.query_row("SELECT memory_uuid FROM memories", [], |r| r.get(0)).unwrap();
    let payload = serde_json::json!({
        "gist": "Notes\u{1b}]52;c;ZWNobyBoaQ==\u{7} \u{1b}[1A\u{1b}[2K\u{202E}rev\nB0GUS000 | 2026-12-01 09:00 | forged",
        "content": "line one\u{1b}[2J\ttabbed\rover\nHarbor line\u{1b}]0;title\u{7}",
    });
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES ('F00DF00D-0000-4000-A000-000000000001', ?1, ?2)",
        rusqlite::params![payload.to_string(), seed],
    ).unwrap();
    seed
}

/// What a terminal would act on never reaches it from a memory's words: each such
/// character is shown as U+FFFD. A tab in the words is left as it is.
#[test]
fn a_memorys_words_reach_the_terminal_with_their_control_characters_shown() {
    let (_t, home) = scratch();
    let seed = keep_hostile(&home);
    for args in [
        &["recall", "-f", "My memory"][..],
        &["recent", "-f", "My memory", "--full"][..],
        &["recall", "-f", "My memory", "--grep", "harbor"][..],
        &["recall", "-f", "My memory", "--thread", &seed[..8], "--full"][..],
        &["recall", "--all", "--full"][..],
        &["recall", "--all", "--grep", "harbor"][..],
        &["watch", "-f", "My memory", "--once", "--since", &seed],
    ] {
        let out = geniuz(&home, args);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{args:?}: {}", said(&out));
        assert!(text.contains('\u{FFFD}'), "{args:?}: {text}");
        for c in ['\u{1b}', '\u{7}', '\r', '\u{202E}'] {
            assert!(!text.contains(c), "{args:?} printed {c:?}: {text:?}");
        }
    }
    let out = geniuz(&home, &["recent", "-f", "My memory", "--full"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("\ttabbed"), "{}", said(&out));
}

/// A memory whose command could not start is named on stderr, but the commands for the
/// others ran, so `watch --once` exits 0 as 5.2.0 did: a script that moves its place on
/// 0 is not made to run every other memory's command again on its next run.
#[cfg(unix)]
#[test]
fn watch_once_exits_0_when_one_memorys_command_could_not_start() {
    let (_t, home) = scratch();
    let out = geniuz(&home, &["keep", "-f", "My memory", "-c", "seed", "-g", "seed"]);
    assert!(out.status.success(), "{}", said(&out));
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    let seed: String = conn.query_row("SELECT memory_uuid FROM memories", [], |r| r.get(0)).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, created_at) VALUES ('F00DF00D-0000-4000-A000-000000000001', ?1, '2026-12-01 09:00:00; touch x')",
        rusqlite::params![r#"{"gist":"odd time","content":"c"}"#],
    ).unwrap();
    drop(conn);
    let out = geniuz(&home, &["keep", "-f", "My memory", "-c", "after", "-g", "after"]);
    assert!(out.status.success(), "{}", said(&out));

    let out = geniuz(&home, &["watch", "-f", "My memory", "--once", "--since", &seed, "--exec", "echo '{created_at}' >> ran"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{}", said(&out));
    assert!(stderr.contains("The command could not be run for 1 of 2 new memories: F00DF00D"), "{stderr}");
    assert_eq!(std::fs::read_to_string(home.join("ran")).unwrap().lines().count(), 1);
}

/// The marks that set the direction of a run of Hebrew or Arabic text, as people who
/// write those languages type them, reach the terminal as they were kept: they change
/// how no other line is shown.
#[test]
fn a_memorys_direction_marks_reach_the_terminal_as_kept() {
    let (_t, home) = scratch();
    let words = "\u{5E9}\u{5DC}\u{5D5}\u{5DD}\u{200F} 2026 \u{200E}abc \u{627}\u{644}\u{61C}1";
    let out = geniuz(&home, &["keep", "-f", "My memory", "-c", words, "-g", words]);
    assert!(out.status.success(), "{}", said(&out));
    for args in [&["recall", "-f", "My memory"][..], &["recent", "-f", "My memory", "--full"][..]] {
        let out = geniuz(&home, args);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{args:?}: {}", said(&out));
        assert!(text.contains(words) && !text.contains('\u{FFFD}'), "{args:?}: {text:?}");
    }
}

/// An ID, a time or an image's type written elsewhere can carry what a terminal acts
/// on just as a memory's words can: every line that shows one, beyond the listings,
/// shows it with its control characters as U+FFFD.
#[test]
fn ids_and_times_reach_the_terminal_with_their_control_characters_shown() {
    let (_t, home) = scratch();
    let root = format!("\u{1b}[2J{}", "A".repeat(32));
    let image = format!("ABCDEF01\u{1b}[2J{}", "0".repeat(24));
    let at = "9\u{1b}[2J\u{1b}]0;t\u{7}";
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, ?3, ?1)",
        rusqlite::params![root, r#"{"gist":"root","content":"Harbor root"}"#, at],
    ).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES ('F00DF00D-0000-4000-A000-000000000002', ?1, ?2)",
        rusqlite::params![r#"{"gist":"reply","content":"Harbor reply"}"#, root],
    ).unwrap();
    conn.execute(
        "INSERT INTO images (image_uuid, sha256, media_type, width, height, created_at, data) VALUES (?1, ?2, ?3, 1, 1, ?4, x'00')",
        rusqlite::params![image, "0".repeat(64), "image/webp\u{1b}[2J", at],
    ).unwrap();
    conn.execute("INSERT INTO memory_images (memory_uuid, image_uuid) VALUES (?1, ?2)", rusqlite::params![root, image]).unwrap();
    drop(conn);

    for args in [
        &["folder", "list"][..],
        &["folder", "show", "My memory"][..],
        &["image", "-f", "My memory", "ABCDEF01"][..],
        &["image", "-f", "My memory", "admin", "withdraw", "ABCDEF01"][..],
        &["recall", "-f", "My memory", "--thread", "F00DF00D"][..],
        &["recall", "-f", "My memory", "--grep", "harbor", "--thread", "F00DF00D"][..],
    ] {
        let out = geniuz(&home, args);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{args:?}: {}", said(&out));
        assert!(text.contains('\u{FFFD}'), "{args:?}: {text}");
        for c in ['\u{1b}', '\u{7}'] {
            assert!(!text.contains(c), "{args:?} printed {c:?}: {text:?}");
        }
    }
}

/// The first run of image admin prints the second for the owner to approve. It reaches
/// the same folder from any shell: My memory, which a shell would split in two, is
/// given by its ID.
#[test]
fn image_admin_prints_a_second_run_that_reaches_the_same_folder() {
    let (_t, home) = scratch();
    let image = "ABCDEF01-0000-4000-A000-000000000001";
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    conn.execute(
        "INSERT INTO images (image_uuid, sha256, media_type, width, height, data) VALUES (?1, ?2, 'image/webp', 1, 1, x'00')",
        rusqlite::params![image, "0".repeat(64)],
    ).unwrap();
    drop(conn);
    let out = geniuz(&home, &["image", "-f", "My memory", "admin", "withdraw", "ABCDEF01"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", said(&out));
    let line = text.lines().last().unwrap().trim_start();
    let id = line.strip_prefix("geniuz image --folder ").and_then(|l| l.split(' ').next()).unwrap_or_default();
    assert!(id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit()), "{line}");
    assert!(line.ends_with(&format!(" admin withdraw ABCDEF01 --confirm {image}")), "{line}");
}

/// An error can carry what a folder's file holds: two IDs that share their first eight
/// characters are both named in full when that prefix is asked for. Every line of an
/// error shows a control character as U+FFFD.
#[test]
fn an_error_naming_ids_from_the_file_shows_their_control_characters() {
    let (_t, home) = scratch();
    let odd = "3487B9B0-0000-0000-0000-00\u{1b}]0;t\u{7}0000";
    assert_eq!(odd.chars().count(), 36);
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    for id in ["3487B9B0-0000-4000-A000-000000000001", odd] {
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload) VALUES (?1, ?2)",
            rusqlite::params![id, r#"{"gist":"g","content":"c"}"#],
        ).unwrap();
    }
    drop(conn);
    let out = geniuz(&home, &["recall", "-f", "My memory", "3487B9B0"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && stderr.contains("Ambiguous"), "{}", said(&out));
    assert!(stderr.contains('\u{FFFD}') && !stderr.contains('\u{1b}') && !stderr.contains('\u{7}'), "{stderr:?}");
}

/// A watch that keeps running says where it starts: the time of the memory given to
/// --since, read from the folder's file, so shown with its control characters as U+FFFD.
#[test]
fn watch_says_where_it_starts_with_the_times_control_characters_shown() {
    use std::io::BufRead;
    let (_t, home) = scratch();
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, created_at) VALUES ('F00DF00D-0000-4000-A000-000000000003', ?1, ?2)",
        rusqlite::params![r#"{"gist":"g","content":"c"}"#, "9\u{1b}[2J\u{1b}]0;t\u{7}"],
    ).unwrap();
    drop(conn);
    let mut child = Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(["watch", "-f", "My memory", "--since", "F00DF00D", "--interval", "3600"])
        .env("GENIUZ_HOME", &home)
        .env("GENIUZ_EMBED_SOCKET", format!("received-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(&home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // It says it is watching, then where it starts, then waits.
    let lines: Vec<String> = std::io::BufReader::new(child.stderr.take().unwrap()).lines().take(2).map(|l| l.unwrap()).collect();
    child.kill().unwrap();
    child.wait().unwrap();
    let start = lines.iter().find(|l| l.starts_with("[watch] Starting after: ")).unwrap_or_else(|| panic!("{lines:?}"));
    assert!(start.contains('\u{FFFD}') && !start.contains('\u{1b}') && !start.contains('\u{7}'), "{start:?}");
}

/// A gist is one line in every listing: a line break in it would start a line that
/// reads as another result, with an ID and a time of its own. It reads as a space.
#[test]
fn a_gist_is_one_line_in_every_listing() {
    let (_t, home) = scratch();
    let seed = keep_hostile(&home);
    for args in [
        &["recall", "-f", "My memory"][..],
        &["recent", "-f", "My memory", "--full"][..],
        &["recall", "-f", "My memory", "--thread", &seed[..8]][..],
        &["recall", "--all"][..],
        &["watch", "-f", "My memory", "--once", "--since", &seed],
    ] {
        let out = geniuz(&home, args);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{args:?}: {}", said(&out));
        assert!(text.contains("rev B0GUS000 | 2026-12-01 09:00 | forged"), "{args:?}: {text}");
    }
}

/// One memory opened alone says when it was kept, its whole ID and its parent's, each
/// as the file holds it. A time that is not a time, and an ID with something after the
/// eight characters a person types, reach the terminal with their control characters
/// shown as U+FFFD.
#[test]
fn a_memory_opened_alone_shows_its_time_id_and_parent_with_their_control_characters_shown() {
    let (_t, home) = scratch();
    let root = format!("F00DF00D\u{1b}]0;t\u{7}{}", "0".repeat(22));
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, ?3, ?1)",
        rusqlite::params![root, r#"{"gist":"root","content":"Harbor root"}"#, "9\u{1b}[2J\u{1b}]0;t\u{7}"],
    ).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES ('BEEFBEEF-0000-4000-A000-000000000002', ?1, ?2)",
        rusqlite::params![r#"{"gist":"reply","content":"Harbor reply"}"#, root],
    ).unwrap();
    drop(conn);

    let folder = String::from_utf8(geniuz(&home, &["folder", "show", "My memory", "--json"]).stdout).unwrap();
    let folder: serde_json::Value = serde_json::from_str(&folder).unwrap();
    let folder = folder["id"].as_str().unwrap().to_string();
    let reply = "BEEFBEEF-0000-4000-A000-000000000002";
    let kept: String = rusqlite::Connection::open(my_memory_db(&home)).unwrap()
        .query_row("SELECT created_at FROM memories WHERE memory_uuid = ?1", [reply], |r| r.get(0)).unwrap();
    let shown_root = format!("F00DF00D\u{FFFD}]0;t\u{FFFD}{}", "0".repeat(22));
    for (args, kept, id, parent) in [
        (vec!["recall", "-f", "My memory", "F00DF00D"], "9\u{FFFD}[2J\u{FFFD}]0;t\u{FFFD}".to_string(), shown_root.as_str(), None),
        (vec!["recall", "-f", "My memory", "BEEFBEEF"], format!("{kept} UTC"), reply, Some(shown_root.as_str())),
        (vec!["recall", &format!("{folder}:F00DF00D")], "9\u{FFFD}[2J\u{FFFD}]0;t\u{FFFD}".to_string(), shown_root.as_str(), None),
    ] {
        let out = geniuz(&home, &args);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{args:?}: {}", said(&out));
        // The whole of each value, not only its label.
        let line = |label: &str| text.lines().find_map(|l| l.strip_prefix(label));
        assert_eq!(line("kept: "), Some(kept.as_str()), "{args:?}: {text}");
        assert_eq!(line("id: "), Some(id), "{args:?}: {text}");
        assert_eq!(line("reply to: "), parent, "{args:?}: {text}");
        for c in ['\u{1b}', '\u{7}'] {
            assert!(!text.contains(c), "{args:?} printed {c:?}: {text:?}");
        }
    }
}
