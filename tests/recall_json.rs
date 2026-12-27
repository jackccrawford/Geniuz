//! What a memory looks like in `--json`, wherever one is given: recall with a search,
//! recall and recent with none, a thread, one memory opened by its address, recall
//! across every folder, and watch. Scripts read these, so a field once given keeps its
//! name, its type and the cases it appears in. And `recall --count`, which gives a
//! script the number alone.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The program, with a data directory of its own and nothing of the person's, as in
/// tests/keep.rs: memories are kept without their meaning, and found by their words.
fn command(home: &Path, cwd: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_geniuz"));
    c.args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("json-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(cwd);
    c
}

fn geniuz(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    command(home, cwd, args).output().unwrap()
}

/// Run it, insist that it worked, and read what it printed as JSON.
fn json(home: &Path, cwd: &Path, args: &[&str]) -> Value {
    let out = geniuz(home, cwd, args);
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&out.stdout)))
}

/// A data directory holding My memory, and a directory to start in.
/// Where "My memory" is: in the directory named by its ID, the only folder here.
fn my_memory_db(home: &std::path::Path) -> std::path::PathBuf {
    let dbs: Vec<_> = std::fs::read_dir(home).unwrap().flatten()
        .map(|e| e.path().join("memory.db")).filter(|p| p.is_file()).collect();
    let [db] = dbs.as_slice() else { panic!("{dbs:?}") };
    db.clone()
}

fn scratch() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let (home, cwd) = (t.path().join("home"), t.path().join("work"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    // A data directory made by 5.3.1 has no first folder: the one these tests use is made.
    let out = geniuz(&home, &cwd, &["folder", "create", "My memory"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // These tests read without naming a folder, from this directory: it names the folder.
    std::fs::write(cwd.join(".geniuz-folder"), "My memory\n").unwrap();
    (t, home, cwd)
}

fn png(path: &Path, blue: u8) {
    let im = image::RgbImage::from_fn(40, 30, |x, y| image::Rgb([(x * 6) as u8, (y * 8) as u8, blue]));
    image::DynamicImage::ImageRgb8(im).save_with_format(path, image::ImageFormat::Png).unwrap();
}

/// Three memories in My memory: a root that shows an image, a reply to it, and a
/// second root whose image has been withdrawn. Their full IDs, in that order.
fn three_memories(home: &Path, cwd: &Path) -> [String; 3] {
    png(&cwd.join("one.png"), 40);
    png(&cwd.join("two.png"), 200);
    let keep = |args: &[&str]| -> String {
        let mut all = vec!["keep", "-f", "My memory", "--json"];
        all.extend_from_slice(args);
        // keep answers with the short ID; the full one is read from the file.
        let short = json(home, cwd, &all)["uuid"].as_str().unwrap().to_string();
        rusqlite::Connection::open(my_memory_db(&home)).unwrap()
            .query_row("SELECT memory_uuid FROM memories WHERE memory_uuid LIKE ?1", [format!("{short}%")], |r| r.get(0))
            .unwrap()
    };
    let root = keep(&["-c", "The apple tree by the gate.\nIt flowers in May.", "-g", "apple root", "--image", "one.png"]);
    let reply = keep(&["-c", "The apple tree gave fruit.", "-g", "apple reply", "-p", &root]);
    let other = keep(&["-c", "An apple pressed for cider.", "-g", "apple other", "--image", "two.png"]);
    let image = json(home, cwd, &["image", "--json"])["images"].as_array().unwrap().iter()
        .map(|i| i["image_uuid"].as_str().unwrap().to_string())
        .find(|id| {
            let shown = json(home, cwd, &["image", id, "--json"]);
            shown["memories"].as_array().unwrap().iter().any(|m| m.as_str().unwrap().starts_with(&other[..8]))
        })
        .unwrap();
    let out = geniuz(home, cwd, &["image", "-f", "My memory", "admin", "withdraw", &image[..8], "--confirm", &image]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    [root, reply, other]
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Each field of a memory object, with its type.
fn shape(v: &Value) -> BTreeMap<String, &'static str> {
    v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), kind(v))).collect()
}

/// Fields every memory object has gained since 5.2, wherever it is given.
const ADDED: &[&str] = &["memory_uuid", "parent_uuid", "created_utc", "address", "replies"];

/// The memory objects of one output, by gist.
fn by_gist(memories: &[Value]) -> BTreeMap<String, Value> {
    memories.iter().map(|m| (m["gist"].as_str().unwrap().to_string(), m.clone())).collect()
}

/// `got` has exactly the fields `want` names, with those types, besides those in ADDED
/// that `want` does not name.
fn assert_shape(site: &str, got: &Value, want: &[(&str, &str)]) {
    let want: BTreeMap<String, &str> = want.iter().map(|(k, t)| (k.to_string(), *t)).collect();
    let mut got = shape(got);
    got.retain(|k, _| want.contains_key(k) || !ADDED.contains(&k.as_str()));
    assert_eq!(got, want, "{site}: a memory's fields changed");
}

/// A memory listed with its words, as each one-folder listing gives it. A search by
/// meaning also gives a `score`; there is no search model here, so a search is by words.
const ROOT: &[(&str, &str)] = &[("uuid", "string"), ("gist", "string"), ("created_at", "string"), ("content", "string"), ("images", "array")];
const REPLY: &[(&str, &str)] = &[("uuid", "string"), ("gist", "string"), ("created_at", "string"), ("content", "string"), ("parent", "string")];
const OTHER: &[(&str, &str)] = &[("uuid", "string"), ("gist", "string"), ("created_at", "string"), ("content", "string"), ("images_unavailable", "number")];

#[test]
fn a_memory_has_the_same_fields_it_had_in_every_json_output() {
    let (_t, home, cwd) = scratch();
    let [root, reply, other] = three_memories(&home, &cwd);
    let short = |id: &str| id[..8].to_string();

    // One folder: a search, recall with none, recent, and a thread.
    for args in [
        &["recall", "apple", "--full", "--json", "-f", "My memory"][..],
        &["recall", "--full", "--json", "-f", "My memory"][..],
        &["recent", "--full", "--json", "-f", "My memory"][..],
        &["recall", "--thread", &root[..8], "--full", "--json", "-f", "My memory"][..],
    ] {
        let out = json(&home, &cwd, args);
        let found = by_gist(out["memories"].as_array().unwrap());
        let site = format!("{args:?}");
        if args[1] == "--thread" {
            assert_eq!(found.len(), 2, "{site}");
        } else {
            assert_shape(&site, &found["apple other"], OTHER);
        }
        assert_shape(&site, &found["apple root"], ROOT);
        assert_shape(&site, &found["apple reply"], REPLY);
        assert_eq!(found["apple root"]["uuid"], short(&root), "{site}");
        // Since 5.4.1, how many answer it, where any do; a thread shows them itself.
        assert_eq!(found["apple root"].get("replies").and_then(Value::as_u64), (args[1] != "--thread").then_some(1), "{site}");
        assert!(found["apple reply"].get("replies").is_none(), "{site}");
        assert_eq!(found["apple reply"]["parent"], short(&root), "{site}");
    }

    // One memory opened by its address or its ID: its words come with it.
    let address = json(&home, &cwd, &["recall", "--all", "--json"])["memories"].as_array().unwrap().iter()
        .find(|m| m["gist"] == "apple reply").unwrap()["address"].as_str().unwrap().to_string();
    for args in [&["recall", &address, "--json"][..], &["recall", &reply[..8], "--json", "-f", "My memory"][..]] {
        let out = json(&home, &cwd, args);
        assert_eq!(out["memories"].as_array().unwrap().len(), 1, "{args:?}");
        // Opened alone, it has also given itself as stored since 5.3.
        let mut opened = out["memories"][0].clone();
        for added in ["stored", "embedded"] {
            opened.as_object_mut().unwrap().remove(added);
        }
        assert_shape(&format!("{args:?}"), &opened, REPLY);
        assert_eq!(opened["uuid"], short(&reply));
    }

    // Opened alone, one that has been answered names its newest answer.
    let root_opened = json(&home, &cwd, &["recall", &root[..8], "--json", "-f", "My memory"])["memories"][0].clone();
    assert_eq!(root_opened["replies"], 1);
    assert_eq!((&root_opened["newest_reply"]["address"], &root_opened["newest_reply"]["gist"]), (&Value::from(address.clone()), &Value::from("apple reply")));

    // A list of lines says so too, beside each line, and for a person once for them all;
    // and so does a thread that isn't shown whole.
    let folder = &address[..8];
    for (args, id) in [(&["recall", "--grep", "gate", "-f", "My memory"][..], root[..8].to_string()), (&["recall", "--grep", "gate", "--all"][..], format!("{folder}:{}", &root[..8]))] {
        let hits = json(&home, &cwd, &[args, &["--json"]].concat())["hits"].clone();
        assert_eq!((hits.as_array().unwrap().len(), &hits[0]["replies"]), (1, &Value::from(1)), "{args:?}");
        let out = String::from_utf8(geniuz(&home, &cwd, args).stdout).unwrap();
        assert!(out.lines().any(|l| l == format!("answered: {id} (1 reply)")), "{args:?}: {out}");
    }
    let unanswered = json(&home, &cwd, &["recall", "--grep", "cider", "-f", "My memory", "--json"]);
    assert!(unanswered["hits"][0].get("replies").is_none(), "{unanswered}");
    let cut = String::from_utf8(geniuz(&home, &cwd, &["recall", "--thread", &root[..8], "--limit", "1", "-f", "My memory"]).stdout).unwrap();
    assert!(cut.contains("apple root · 1 reply"), "{cut}");

    // Every folder: the address and the folder's name, and no short ID or parent.
    for args in [&["recall", "--all", "--full", "--json"][..], &["recall", "apple", "--all", "--full", "--json"][..]] {
        let out = json(&home, &cwd, args);
        let found = by_gist(out["memories"].as_array().unwrap());
        let site = format!("{args:?}");
        let all: &[(&str, &str)] = &[("address", "string"), ("folder", "string"), ("gist", "string"), ("created_at", "string"), ("content", "string")];
        let with = |extra: &[(&'static str, &'static str)]| [all, extra].concat();
        assert_shape(&site, &found["apple root"], &with(&[("images", "array")]));
        assert_shape(&site, &found["apple reply"], &with(&[]));
        assert_shape(&site, &found["apple other"], &with(&[("images_unavailable", "number")]));
        assert_eq!(found["apple reply"]["address"], address, "{site}");
        assert_eq!(found["apple root"]["replies"], 1, "{site}");
    }

    // watch, one memory to a line.
    let out = geniuz(&home, &cwd, &["watch", "--once", "--since", &root, "--json", "-f", "My memory"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let lines: Vec<Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let found = by_gist(&lines);
    assert_eq!(found.len(), 2);
    assert_shape("watch", &found["apple reply"], REPLY);
    assert_shape("watch", &found["apple other"], OTHER);
    assert_eq!(found["apple other"]["uuid"], short(&other));
}

/// Every memory object, in every output, as the command gives them: the full ID, the
/// parent's full ID, the time in universal time, and the address.
fn every_memory(home: &Path, cwd: &Path, root: &str) -> Vec<(String, Value)> {
    let mut all = Vec::new();
    for args in [
        &["recall", "apple", "--json", "-f", "My memory"][..],
        &["recall", "--json", "-f", "My memory"][..],
        &["recent", "--json", "-f", "My memory"][..],
        &["recall", "--thread", &root[..8], "--json", "-f", "My memory"][..],
        &["recall", &root[..8], "--json", "-f", "My memory"][..],
        &["recall", "--all", "--json"][..],
        &["recall", "apple", "--all", "--json"][..],
    ] {
        let out = json(home, cwd, args);
        all.extend(out["memories"].as_array().unwrap().iter().map(|m| (format!("{args:?}"), m.clone())));
    }
    let out = geniuz(home, cwd, &["watch", "--once", "--since", root, "--json", "-f", "My memory"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    all.extend(String::from_utf8_lossy(&out.stdout).lines().map(|l| ("watch".to_string(), serde_json::from_str(l).unwrap())));
    all
}

/// The folder's 8-character ID, from the address keep answers with.
fn folder_id(home: &Path, cwd: &Path) -> String {
    let out = json(home, cwd, &["keep", "-f", "My memory", "--json", "-c", "A pear.", "-g", "pear"]);
    out["address"].as_str().unwrap().split_once(':').unwrap().0.to_string()
}

#[test]
fn every_memory_in_json_has_its_full_ids_its_address_and_a_universal_time() {
    let (_t, home, cwd) = scratch();
    let [root, reply, other] = three_memories(&home, &cwd);
    let folder = folder_id(&home, &cwd);
    let ids: BTreeMap<&str, &str> = [("apple root", root.as_str()), ("apple reply", reply.as_str()), ("apple other", other.as_str())].into();
    let mut seen = 0;
    for (site, m) in every_memory(&home, &cwd, &root) {
        let Some(id) = ids.get(m["gist"].as_str().unwrap()) else { continue };
        seen += 1;
        assert_eq!(m["memory_uuid"], *id, "{site}: {m}");
        assert_eq!(m["memory_uuid"].as_str().map(str::len), Some(36), "{site}: {m}");
        let parent = if *id == reply { Value::from(root.as_str()) } else { Value::Null };
        assert_eq!(m.get("parent_uuid"), Some(&parent), "{site}: {m}");
        assert_eq!(m["address"], format!("{}:{}", folder, &id[..8]), "{site}: {m}");
        // Stored as "2026-12-09 03:14:07", in universal time.
        let stored = m["created_at"].as_str().unwrap();
        assert_eq!(m["created_utc"], format!("{}Z", stored.replacen(' ', "T", 1)), "{site}: {m}");
    }
    assert_eq!(seen, 3 + 3 + 3 + 2 + 1 + 3 + 3 + 2, "a memory was missing from an output");
}

/// A root stored as its own parent has no parent, as one stored with none; a stored time
/// that is not a time is not guessed at.
#[test]
fn a_root_stored_as_its_own_parent_has_no_parent_and_an_unreadable_time_is_null() {
    let (_t, home, cwd) = scratch();
    let id = "5EED0000-0000-4000-8000-000000000001";
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, ?3, ?1)",
        rusqlite::params![id, r#"{"gist":"own parent","content":"Written by another tool."}"#, "2026-12-09T03:14:07+02:00"],
    ).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, ?2, ?3)",
        rusqlite::params!["5EED0000-0000-4000-8000-000000000002", r#"{"gist":"no time"}"#, "yesterday-ish"],
    ).unwrap();
    drop(conn);
    for args in [&["recall", "--json", "-f", "My memory"][..], &["recall", "5EED0000-0000-4000-8000-000000000001", "--json", "-f", "My memory"][..]] {
        let out = json(&home, &cwd, args);
        let found = by_gist(out["memories"].as_array().unwrap());
        let own = &found["own parent"];
        assert_eq!(own.get("parent_uuid"), Some(&Value::Null), "{args:?}: {own}");
        assert!(own.get("parent").is_none(), "{args:?}: {own}");
        // Another tool's time with its zone, given in universal time.
        assert_eq!(own["created_utc"], "2026-12-09T01:14:07Z", "{args:?}: {own}");
        if args[1] == "--json" {
            let none = &found["no time"];
            assert_eq!(none.get("created_utc"), Some(&Value::Null), "{args:?}: {none}");
            assert_eq!(none["created_at"], "yesterday-ish");
        }
    }
}

/// One memory opened alone, by its address or its ID, also gives the row as it is stored,
/// its payload as the text it is, keys Geniuz doesn't know included, and which of its
/// two vectors for search by meaning it has. A listing gives neither.
#[test]
fn one_memory_opened_gives_itself_exactly_as_stored() {
    let (_t, home, cwd) = scratch();
    let [root, reply, _] = three_memories(&home, &cwd);
    let other_tool = "5EED0000-0000-4000-8000-000000000001";
    let payload = r#"{"gist":"from elsewhere","content":"Kept by another tool.","mood":"odd"}"#;
    let conn = rusqlite::Connection::open(my_memory_db(&home)).unwrap();
    conn.execute(
        "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, '2026-12-09 03:14:07', ?1)",
        rusqlite::params![other_tool, payload],
    ).unwrap();
    // Its words searchable by meaning, its gist not.
    conn.execute("INSERT INTO memory_embeddings (memory_uuid, embedding) VALUES (?1, zeroblob(1536))", [other_tool]).unwrap();
    drop(conn);
    let folder = folder_id(&home, &cwd);

    let out = json(&home, &cwd, &["recall", &format!("{folder}:{}", &reply[..8]), "--json"]);
    let m = &out["memories"][0];
    let stored = &m["stored"];
    assert_eq!(stored["memory_uuid"], reply.as_str(), "{m}");
    assert_eq!(stored["parent_uuid"], root.as_str(), "{m}");
    assert_eq!(stored["created_at"], m["created_at"], "{m}");
    let kept: Value = serde_json::from_str(stored["payload"].as_str().unwrap()).unwrap();
    assert_eq!(kept["content"], "The apple tree gave fruit.", "{m}");
    assert_eq!(kept["gist"], "apple reply", "{m}");
    assert_eq!(m["embedded"], serde_json::json!({ "words": false, "gist": false }), "{m}");
    let fields: Vec<&String> = stored.as_object().unwrap().keys().collect();
    assert_eq!(fields, ["created_at", "memory_uuid", "parent_uuid", "payload"], "{m}");

    for args in [&["recall", other_tool, "--json", "-f", "My memory"][..], &["recall", &other_tool[..8], "--json", "-f", "My memory"][..]] {
        let out = json(&home, &cwd, args);
        let m = &out["memories"][0];
        assert_eq!(m["stored"]["payload"], payload, "{args:?}: {m}");
        // A root stored as its own parent: so it is stored, and it has no parent.
        assert_eq!(m["stored"]["parent_uuid"], other_tool, "{args:?}: {m}");
        assert_eq!(m["parent_uuid"], Value::Null, "{args:?}: {m}");
        assert_eq!(m["embedded"], serde_json::json!({ "words": true, "gist": false }), "{args:?}: {m}");
    }
    // keep stores a root as its own parent.
    let root_opened = json(&home, &cwd, &["recall", &root[..8], "--json", "-f", "My memory"]);
    assert_eq!(root_opened["memories"][0]["stored"]["parent_uuid"], root.as_str());
    assert_eq!(root_opened["memories"][0]["parent_uuid"], Value::Null);

    for args in [&["recall", "--json", "-f", "My memory"][..], &["recall", "--thread", &root[..8], "--json", "-f", "My memory"][..], &["recall", "--all", "--json"][..]] {
        let out = json(&home, &cwd, args);
        for m in out["memories"].as_array().unwrap() {
            assert!(m.get("stored").is_none() && m.get("embedded").is_none(), "{args:?}: {m}");
        }
    }
}

/// A person opening one memory sees when it was kept in universal time, its full ID, and
/// what it replies to, just before the closing line; a listing does not.
#[test]
fn one_memory_opened_for_a_person_says_when_it_was_kept_its_id_and_its_parent() {
    let (_t, home, cwd) = scratch();
    let [root, reply, _] = three_memories(&home, &cwd);
    let text = |args: &[&str]| {
        let out = geniuz(&home, &cwd, args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    // Each memory's own time: the two are kept one after the other, and nothing says
    // they fall in the same second (on Windows they are seconds apart).
    let kept_at = |id: &str| json(&home, &cwd, &["recall", &id[..8], "--json", "-f", "My memory"])["memories"][0]["created_at"].as_str().unwrap().to_string();
    let at = kept_at(&reply);

    let folder = folder_id(&home, &cwd);
    for args in [&["recall", &format!("{folder}:{}", &reply[..8])][..], &["recall", &reply[..8], "-f", "My memory"][..]] {
        let out = text(args);
        let lines: Vec<&str> = out.lines().filter(|l| !l.starts_with("read 1 folder of ")).collect();
        let n = lines.len();
        assert!(lines[n - 1].starts_with("searched: "), "{args:?}: {out}");
        assert_eq!(lines[n - 4..n - 1], [format!("kept: {at} UTC"), format!("id: {reply}"), format!("reply to: {root}")], "{args:?}: {out}");
    }
    let out = text(&["recall", &root[..8], "-f", "My memory"]);
    let lines: Vec<&str> = out.lines().filter(|l| !l.starts_with("read 1 folder of ")).collect();
    let n = lines.len();
    assert_eq!(lines[n - 4..n - 2], [format!("kept: {} UTC", kept_at(&root)), format!("id: {root}")], "{out}");
    assert!(lines[n - 2].starts_with(&format!("newest reply: {folder}:{} | ", &reply[..8])) && lines[n - 2].ends_with(" | apple reply"), "{out}");
    assert!(!out.contains("reply to:"), "{out}");

    for args in [&["recall", "-f", "My memory"][..], &["recall", "--full", "-f", "My memory"][..], &["recall", "--thread", &root[..8], "-f", "My memory"][..]] {
        let out = text(args);
        assert!(!out.contains("kept: ") && !out.contains("id: "), "{args:?}: {out}");
    }
}

/// Every recall answer whose `searched` is an object says the bounds it applied, in
/// universal time: `from_utc` inclusive and `before_utc` exclusive, null where there is
/// none. A date is a local day, so in Tokyo (JST-9, a zone that needs no zone files) 1
/// December starts at 15:00 the day before.
/// Windows reads its zone from the system, not from TZ, so there the day is the
/// computer's own.
#[test]
fn the_window_that_was_applied_is_given_in_universal_time() {
    use chrono::TimeZone;
    let midnight = |day: u32| -> String {
        let t = chrono::NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(0, 0, 0).unwrap();
        if cfg!(unix) {
            (t - chrono::Duration::hours(9)).and_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string()
        } else {
            chrono::Local.from_local_datetime(&t).earliest().unwrap().with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string()
        }
    };
    let (_t, home, cwd) = scratch();
    let [root, _, _] = three_memories(&home, &cwd);
    let searched = |args: &[&str]| -> Value {
        let out = command(&home, &cwd, args).env("TZ", "JST-9").output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        let out: Value = serde_json::from_slice(&out.stdout).unwrap();
        out["searched"].clone()
    };
    for base in [
        &["recall", "--json", "-f", "My memory"][..],
        &["recall", "apple", "--json", "-f", "My memory"][..],
        &["recent", "--json", "-f", "My memory"][..],
        &["recall", "--thread", &root[..8], "--json", "-f", "My memory"][..],
        &["recall", "--all", "--json"][..],
    ] {
        let s = searched(base);
        assert_eq!((s.get("from_utc"), s.get("before_utc")), (Some(&Value::Null), Some(&Value::Null)), "{base:?}: {s}");
        let s = searched(&[base, &["--since", "2026-12-01", "--until", "2026-12-01"]].concat());
        assert_eq!(s["from_utc"], midnight(1), "{base:?}: {s}");
        assert_eq!(s["before_utc"], midnight(2), "{base:?}: {s}");
        assert_eq!((&s["since"], &s["until"]), (&Value::from("2026-12-01"), &Value::from("2026-12-01")), "{base:?}: {s}");
        let s = searched(&[base, &["--since", "2026-12-09T03:14:07Z"]].concat());
        assert_eq!((&s["from_utc"], &s["before_utc"]), (&Value::from("2026-12-09T03:14:07Z"), &Value::Null), "{base:?}: {s}");
    }
}

/// A line `--grep` finds carries, beside the fields it had, the full ID of the memory it
/// came from, that memory's address, and the time it was kept in universal time.
#[test]
fn a_grep_line_carries_its_memorys_full_id_address_and_universal_time() {
    let (_t, home, cwd) = scratch();
    let [root, _, _] = three_memories(&home, &cwd);
    let folder = folder_id(&home, &cwd);
    for args in [
        &["recall", "--grep", "gate", "--json", "-f", "My memory"][..],
        &["recall", "--all", "--grep", "gate", "--json"][..],
    ] {
        let out = json(&home, &cwd, args);
        let hit = &out["hits"][0];
        assert_eq!(out["hits"].as_array().unwrap().len(), 1, "{args:?}: {out}");
        assert_eq!(hit["memory_uuid"], root.as_str(), "{args:?}: {hit}");
        assert_eq!(hit["address"], format!("{}:{}", folder, &root[..8]), "{args:?}: {hit}");
        let stored = hit["created_at"].as_str().unwrap();
        assert_eq!(hit["created_utc"], format!("{}Z", stored.replacen(' ', "T", 1)), "{args:?}: {hit}");
        assert_eq!(hit["line"], "The apple tree by the gate.", "{args:?}: {hit}");
    }
    // The fields each had stay as they were.
    let one = json(&home, &cwd, &["recall", "--grep", "gate", "--json", "-f", "My memory"]);
    assert_eq!(one["hits"][0]["uuid"], &root[..8]);
    let all = json(&home, &cwd, &["recall", "--all", "--grep", "gate", "--json"]);
    assert_eq!(all["hits"][0]["folder"], "My memory");
}

/// `created_utc` goes back into --since and --until as it is, whatever the local zone.
#[test]
fn a_memorys_universal_time_given_to_since_or_until_finds_it() {
    let (_t, home, cwd) = scratch();
    let [root, _, _] = three_memories(&home, &cwd);
    let out = json(&home, &cwd, &["recall", &root[..8], "--json", "-f", "My memory"]);
    let at = out["memories"][0]["created_utc"].as_str().unwrap().to_string();
    for (zone, flag) in [("PST8PDT", "--since"), ("JST-9", "--since"), ("PST8PDT", "--until"), ("JST-9", "--until")] {
        let out = command(&home, &cwd, &["recall", flag, &at, "--json", "-l", "50", "-f", "My memory"]).env("TZ", zone).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let out: Value = serde_json::from_slice(&out.stdout).unwrap();
        let found: Vec<&str> = out["memories"].as_array().unwrap().iter().map(|m| m["memory_uuid"].as_str().unwrap()).collect();
        assert!(found.contains(&root.as_str()), "{flag} {at} in {zone} left it out: {out}");
    }
}

/// The number alone on standard output, the closing line on standard error, and the exit
/// code: (stdout, stderr, success).
fn count(home: &Path, cwd: &Path, args: &[&str]) -> (String, String, bool) {
    let mut all = vec!["recall", "--count"];
    all.extend_from_slice(args);
    let out = geniuz(home, cwd, &all);
    (String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap(), out.status.success())
}

#[test]
fn count_prints_the_number_alone_and_says_what_it_counted_on_standard_error() {
    let (_t, home, cwd) = scratch();
    let [root, _, _] = three_memories(&home, &cwd);
    let folder = folder_id(&home, &cwd); // keeps a fourth memory, "A pear."
    let my = ["-f", "My memory"];
    let cases: Vec<(Vec<&str>, &str, &str)> = vec![
        (vec![], "4\n", "searched: 4 memories · all time · count"),
        (vec!["--grep", "apple"], "3\n", "searched: 4 memories · all time · grep \"apple\" · 6 lines in 3 memories"),
        (vec!["--grep", "apple", "--grep", "fruit"], "1\n", "searched: 4 memories · all time · grep \"apple\" \"fruit\" · 2 lines in 1 memory"),
        (vec!["--grep", "plum"], "0\n", "searched: 4 memories · all time · grep \"plum\" · 0 lines in 0 memories"),
        (vec!["--thread", &root[..8]], "2\n", ""),
        (vec!["--since", "2000-01-01", "--until", "2000-01-02"], "0\n", "searched: 0 memories · since 2000-01-01 until 2000-01-02 · count"),
    ];
    for (args, number, said) in cases {
        let (out, err, ok) = count(&home, &cwd, &[&args[..], &my[..]].concat());
        assert!(ok, "{args:?}: {err}");
        assert_eq!(out, number, "{args:?}: {err}");
        assert!(err.trim_end().ends_with(said) && err.contains("searched: "), "{args:?}: {err}");
    }
    let (out, err, ok) = count(&home, &cwd, &["--thread", &format!("{folder}:{}", &root[..8])]);
    assert!(ok, "{err}");
    assert_eq!(out, "2\n");
    assert!(err.contains(&format!("root {}", &root[..8])) && err.contains("2 memories"), "{err}");

    // The closing line repeats the term as it was typed, and a script may be passing on
    // text from anywhere: what a terminal would act on is shown as a placeholder, as in
    // the closing line of every other recall.
    let (out, err, ok) = count(&home, &cwd, &["--grep", "ap\u{1b}[2Jple", "-f", "My memory"]);
    assert!(ok && out == "0\n", "{err}");
    assert!(err.contains("grep \"ap\u{FFFD}[2Jple\"") && !err.contains('\u{1b}'), "{err:?}");

    // With --json, one object, and the same window object recall gives.
    let out = json(&home, &cwd, &["recall", "--count", "--grep", "apple", "--since", "2000-01-01", "--json", "-f", "My memory"]);
    assert_eq!(out["ok"], true);
    assert_eq!(out["action"], "count");
    assert_eq!(out["count"], 3);
    assert_eq!(out["searched"]["memories"], 4, "{out}");
    assert_eq!(out["searched"]["since"], "2000-01-01", "{out}");
    assert!(out["searched"]["from_utc"].is_string() && out["searched"]["before_utc"].is_null(), "{out}");
    let out = json(&home, &cwd, &["recall", "--count", "--thread", &root[..8], "--json", "-f", "My memory"]);
    assert_eq!(out["count"], 2, "{out}");
    assert_eq!(out["searched"]["thread"], &root[..8], "{out}");

    // Across every folder, the sum, and each folder's own.
    let (out, err, ok) = count(&home, &cwd, &["--all"]);
    assert!(ok, "{err}");
    assert_eq!(out, "4\n", "{err}");
    let out = json(&home, &cwd, &["recall", "--all", "--count", "--grep", "apple", "--json"]);
    assert_eq!(out["count"], 3, "{out}");
    assert_eq!(out["folders"], serde_json::json!([{ "id": folder, "name": "My memory", "count": 3 }]), "{out}");
    assert_eq!(out["folders_not_searched"], serde_json::json!([]), "{out}");
}

#[test]
fn count_refuses_a_search_by_meaning_and_what_it_cannot_count() {
    let (_t, home, cwd) = scratch();
    let (out, err, ok) = count(&home, &cwd, &["apple", "-f", "My memory"]);
    assert!(!ok && out.is_empty(), "{out}");
    assert!(err.contains("ranks every memory") && err.contains("--grep"), "{err}");
    assert_eq!(err.trim_end().lines().count(), 1, "{err}");
    for flag in ["--random", "--full", "--limit=5"] {
        let (out, err, ok) = count(&home, &cwd, &[flag, "-f", "My memory"]);
        assert!(!ok && out.is_empty(), "{flag}: {out}");
        assert!(err.contains("cannot be used with"), "{flag}: {err}");
    }
    // A folder that can't be opened: the error, and nothing to read as a number.
    let (out, err, ok) = count(&home, &cwd, &["-f", "No such folder"]);
    assert!(!ok && out.is_empty(), "{out}");
    assert!(!err.is_empty());
}

/// Across every folder, a folder that could not be read is named, and the count of the
/// others is given, but it fails: a count that leaves a folder out is not the count.
#[test]
fn count_across_folders_fails_when_a_folder_could_not_be_counted() {
    let (_t, home, cwd) = scratch();
    let out = geniuz(&home, &cwd, &["keep", "-f", "My memory", "-c", "A pear.", "-g", "pear"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // A folder in a directory of its own, which then can't be reached, as an unplugged drive.
    let away = cwd.join("away");
    let out = geniuz(&home, &cwd, &["folder", "create", "Away", "--at", &away.to_string_lossy()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    std::fs::rename(&away, cwd.join("unplugged")).unwrap();
    let (out, err, ok) = count(&home, &cwd, &["--all"]);
    assert!(!ok, "{out} {err}");
    assert_eq!(out, "1\n", "{err}");
    assert!(err.contains("away") && err.contains("leaves"), "{err}");
    let o = geniuz(&home, &cwd, &["recall", "--all", "--count", "--json"]);
    assert!(!o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["count"], 1, "{v}");
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["folders_not_searched"][0]["folder"].as_str().unwrap().contains("away"), "{v}");
}
