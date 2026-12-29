//! The commands as they are listed, the ones that work without being listed, and what a word
//! that is no command is told.

use std::path::Path;
use std::process::{Command, Output};

fn geniuz(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("tree-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(home)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn text(out: &Output) -> (String, String) {
    (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn fresh() -> (tempfile::TempDir, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    (t, home)
}

fn ok(home: &Path, args: &[&str]) -> String {
    let out = geniuz(home, args);
    assert!(out.status.success(), "{args:?}: {:?}", text(&out));
    text(&out).0
}

/// Keeps one memory and gives its address.
fn kept(home: &Path, folder: &str, gist: &str, more: &[&str]) -> String {
    let said = ok(home, &[&["keep", "-f", folder, "-c", "what it says", "-g", gist, "--json"][..], more].concat());
    serde_json::from_str::<serde_json::Value>(&said).unwrap()["address"].as_str().unwrap().to_string()
}

/// The commands `--help` lists, in its order.
fn listed(home: &Path, group: &[&str]) -> Vec<String> {
    let said = ok(home, &[group, &["--help"]].concat());
    said.lines().skip_while(|l| *l != "Commands:").skip(1).take_while(|l| !l.is_empty())
        .filter_map(|l| l.strip_prefix("  ").filter(|l| !l.starts_with(' ')))
        .map(|l| l.split_whitespace().next().unwrap().to_string()).filter(|c| c != "help").collect()
}

/// An agent reads the whole list before it chooses. A command that is added or shown again
/// changes this test, and so is noticed.
#[test]
fn the_list_is_short_and_in_the_order_of_use() {
    let (_t, home) = fresh();
    assert_eq!(listed(&home, &[]), ["guide", "keep", "recall", "folders"]);
    let said = ok(&home, &["--help"]);
    for also in ["story", "welcome", "capture", "image", "watch", "status", "dashboard", "settings", "mcp"] { assert!(said.contains(also), "{also}: {said}"); }
    let said = ok(&home, &["folders", "--help"]);
    assert!(!said.contains("Commands:") && said.contains("--create") && said.contains("geniuz folder move"), "{said}");
    assert_eq!(listed(&home, &["folder"]), ["list", "show", "create", "edit", "export", "import", "check", "move", "archive", "restore"]);
    assert_eq!(listed(&home, &["mcp"]), ["install", "status", "uninstall"]);
    assert_eq!(listed(&home, &["settings"]), ["set"]);
}

/// Everything that was a command in 5.5.0 is one still.
#[test]
fn every_command_there_was_still_works() {
    let (t, home) = fresh();
    ok(&home, &["folder", "create", "Work"]);
    let extra = t.path().join("extra");
    std::fs::create_dir(&extra).unwrap();
    let extra = extra.to_str().unwrap();
    for args in [
        &["folder", "rename", "Work", "Clients"][..], &["folder", "describe", "Clients", "Who owns what"], &["folder", "face", "Clients", "🧰"], &["folder", "edit", "Clients", "--face", "🧰"], &["folder", "show", "Clients"], &["folders", "check", "Clients"], &["folders", "show", "Clients"],
        &["folder", "pin", "Clients"], &["folder", "unpin", "Clients"], &["folder", "create", "Far", "--at", extra], &["folder", "remove", extra],
        &["folder", "add", extra], &["folder", "move-first"], &["folders", "list"], &["settings", "list"], &["settings", "list", "--json"], &["settings", "get", "autocorrect"],
        &["settings", "path"], &["skill"], &["backfill", "--help"], &["mcp", "serve", "--help"], &["gist", "--help"],
        &["remember", "--in", "Clients", "-c", "x", "-g", "x"], &["recent", "--folder", "Clients"], &["recall", "--in", "Clients"],
    ] {
        ok(&home, args);
    }
    assert_eq!(ok(&home, &["skill"]), ok(&home, &["guide"]));
    assert_eq!(ok(&home, &["settings"]), ok(&home, &["settings", "list"]));
    assert_eq!(ok(&home, &["settings", "--json"]), ok(&home, &["settings", "list", "--json"]));
    let also = ok(&home, &["folder", "--help"]);
    for name in ["rename", "describe", "face", "pin", "unpin", "add", "remove", "move-first"] { assert!(also.contains(name), "{name}: {also}"); }
}

#[test]
fn folder_edit_changes_what_it_is_given_and_nothing_else() {
    let (_t, home) = fresh();
    for name in ["Garden", "Taken"] { ok(&home, &["folder", "create", name, "-d", "before"]); }
    let row = |name: &str| -> serde_json::Value {
        let list: serde_json::Value = serde_json::from_str(&ok(&home, &["folder", "list", "--json"])).unwrap();
        list["folders"].as_array().unwrap().iter().find(|f| f["name"] == name).cloned().unwrap_or_default()
    };
    let id = row("Garden")["id"].clone();
    let said = ok(&home, &["folder", "edit", "Garden", "--name", "Kitchen garden", "-d", "What grows where", "--face", "🌱", "--pin"]);
    assert!(said.lines().count() == 5 && said.contains("It was:\nbefore\n"), "the wording it replaced is shown: {said}");
    let now = row("Kitchen garden");
    assert_eq!((&now["id"], &now["description"], &now["face"], &now["pinned"]), (&id, &"What grows where".into(), &"🌱".into(), &true.into()));
    ok(&home, &["folder", "edit", "Kitchen garden", "--unpin", "--face", ""]);
    let now = row("Kitchen garden");
    assert_eq!((&now["description"], &now["face"], &now["pinned"]), (&"What grows where".into(), &"".into(), &false.into()));

    // A name that is taken stops it before anything else is changed.
    let out = geniuz(&home, &["folder", "edit", "Kitchen garden", "--name", "Taken", "-d", "after"]);
    assert!(!out.status.success() && text(&out).1.contains("Nothing was changed."), "{:?}", text(&out));
    assert_eq!(row("Kitchen garden")["description"], "What grows where");
    let out = geniuz(&home, &["folder", "edit", "Taken"]);
    assert!(!out.status.success() && text(&out).1.contains("Say what to change"), "{:?}", text(&out));
}

/// An ID alone names one memory, in whichever folder it is. Two that share it are both named.
#[test]
fn a_memorys_id_opens_it_from_anywhere() {
    let (_t, home) = fresh();
    for name in ["Alder", "Birch"] { ok(&home, &["folder", "create", name]); }
    let address = kept(&home, "Alder", "the mill", &[]);
    let id = address.split(':').nth(1).unwrap();
    kept(&home, "Alder", "correction: the mill", &["-p", id]);
    kept(&home, "Birch", "elsewhere", &[]);
    for typed in [id.to_string(), id.to_lowercase()] {
        let said = ok(&home, &["recall", &typed]);
        assert!(said.contains("| the mill") && said.contains("newest reply: ") && said.contains("correction: the mill"), "{said}");
        let said = ok(&home, &["recall", "--thread", &typed]);
        assert!(said.contains("the mill") && said.contains("correction: the mill") && !said.contains("elsewhere"), "{said}");
    }
    // Where a folder is named, it is looked for there, as ever.
    assert!(!ok(&home, &["recall", "-f", "Birch", id]).contains("| the mill"));
    // No memory has it: words to look for, so a folder has to be chosen.
    assert_eq!(geniuz(&home, &["recall", "20260101"]).status.code(), Some(3));

    // The same memory in a second folder, as only another program would put it there.
    let birch = std::fs::read_dir(&home).unwrap().flatten().map(|e| e.path().join("memory.db")).filter(|p| p.is_file())
        .find(|p| rusqlite::Connection::open(p).unwrap().query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap() == 1).unwrap();
    rusqlite::Connection::open(birch).unwrap()
        .execute("INSERT INTO memories (memory_uuid, payload) VALUES (?1, '{\"content\":\"x\",\"gist\":\"twin\"}')", [format!("{id}-0000-4000-8000-000000000000")]).unwrap();
    let out = geniuz(&home, &["recall", id]);
    let (said, err) = text(&out);
    assert!(!out.status.success() && said.is_empty() && err.contains("2 folders hold a memory") && err.contains(&address), "{said}{err}");
}

/// A word somebody would try is told where that is found; one nobody would is told as ever.
#[test]
fn a_word_that_is_no_command_is_told_where_to_go() {
    let (_t, home) = fresh();
    ok(&home, &["folder", "create", "Work"]);
    kept(&home, "Work", "the mill", &[]);
    for word in ["search", "find"] { assert!(ok(&home, &[word, "mill", "-f", "Work"]).contains("the mill")); }
    for (args, told) in [
        (&["list"][..], "geniuz folders"), (&["reply"], "geniuz keep --folder NAME -p"), (&["delete", "x"], "can't be deleted"), (&["memory"], "geniuz recall --folder NAME"), (&["open", "x"], "geniuz recall ID"),
        (&["folder", "delete", "Work"], "--archive"), (&["folder", "search", "x"], "geniuz folders WORD"), (&["-f", "Work", "list"], "geniuz folders"),
    ] {
        let out = geniuz(&home, args);
        let (said, err) = text(&out);
        assert!(out.status.code() == Some(2) && said.is_empty() && err.starts_with("There is no `geniuz ") && err.contains(told), "{args:?}: {err}");
    }
    let out = geniuz(&home, &["zzyzx"]);
    assert!(out.status.code() == Some(2) && text(&out).1.contains("zzyzx"), "{:?}", text(&out));
}

/// `-f` where it does nothing is said, and the command does what it does.
#[test]
fn a_folder_named_where_none_is_used_is_said() {
    let (_t, home) = fresh();
    for name in ["Work", "Clients"] { ok(&home, &["folder", "create", name]); }
    for args in [&["folder", "create", "New", "-f", "Work"][..], &["settings", "-f", "Work"], &["folder", "show", "Clients", "-f", "Work"], &["guide", "-f", "Work"]] {
        let out = geniuz(&home, args);
        assert!(out.status.success() && text(&out).1.contains("Note: --folder Work does nothing here."), "{args:?}: {:?}", text(&out));
    }
    for args in [&["status", "-f", "Work"][..], &["folder", "show", "-f", "Work"], &["folder", "check", "-f", "Work"], &["recall", "-f", "Work"]] {
        let out = geniuz(&home, args);
        assert!(out.status.success() && !text(&out).1.contains("does nothing"), "{args:?}: {:?}", text(&out));
    }
}

/// `folders` is one verb with options, named as the MCP tool names them.
#[test]
fn folders_lists_finds_makes_and_changes() {
    let (t, home) = fresh();
    assert!(ok(&home, &["folders"]).contains("No folders yet"));
    assert!(ok(&home, &["folders", "--create", "Garden", "-d", "What grows where", "--icon", "🌱", "--pin"]).starts_with("Created Garden ("));
    ok(&home, &["folders", "--create", "Tools", "-d", "For the garden and the shed"]);
    ok(&home, &["folders", "--create", "Money"]);
    // A refusal leaves no folder behind.
    assert!(!geniuz(&home, &["folders", "--create", "Bad", "--icon", "a word"]).status.success());
    let rows = |args: &[&str]| ok(&home, args).lines().filter(|l| l.contains(" | ")).count();
    assert_eq!((rows(&["folders"]), rows(&["folders", "shed"]), rows(&["folders", "bad"])), (3, 1, 0));
    // A folder's name is that folder, in full, with a word on the others that mention it.
    let said = ok(&home, &["folders", "garden"]);
    assert!(said.starts_with("Garden\n") && said.contains("What grows where") && said.contains("\n\n1 more mentions \"garden\"") && !said.contains('\u{fffd}'), "{said}");
    let v: serde_json::Value = serde_json::from_str(&ok(&home, &["folders", "garden", "--json"])).unwrap();
    assert_eq!(v["folders"].as_array().unwrap().len(), 2, "as data it is always the list");

    let said = ok(&home, &["folders", "Garden", "--rename", "Kitchen garden", "--icon", "", "--unpin"]);
    assert!(said.contains("Renamed to Kitchen garden") && said.contains("Icon cleared.") && said.contains("Unpinned."), "{said}");
    ok(&home, &["folders", "Kitchen", "garden", "-d", "Beans"]);
    ok(&home, &["folders", "-f", "Money", "--icon", "🪙"]);
    // A word that a folder only mentions changes nothing, and says which one mentions it.
    for act in [&["--archive"][..], &["--rename", "X"], &["--icon", "🌱"], &["--pin"], &["-d", "x"], &["--check"], &["--export", "x.db"]] {
        let out = geniuz(&home, &[&["folders", "shed"][..], act].concat());
        let why = text(&out).1;
        assert!(!out.status.success() && why.contains("nothing was done") && why.lines().any(|l| l.starts_with("  ") && l.ends_with(" | Tools")) && !why.contains('\u{fffd}'), "{act:?}: {why}");
    }
    assert_eq!((rows(&["folders"]), rows(&["folders", "--archived"])), (3, 0));
    let to = t.path().join("g.db");
    ok(&home, &["folders", "Kitchen garden", "--export", to.to_str().unwrap()]);
    assert!(to.is_file() && !geniuz(&home, &["folders", "Money", "--export", to.to_str().unwrap()]).status.success(), "never over a file that is there");
    ok(&home, &["folders", "Money", "--archive"]);
    assert_eq!((rows(&["folders"]), rows(&["folders", "--archived"])), (3, 1), "put away, and still seen");
    // Every search across the folders says that one was left out, as text and as data.
    for args in [&["recall", "--all", "coins"][..], &["recall", "--all"], &["recall", "--all", "--grep", "coins"], &["recall", "--all", "--count"]] {
        let out = geniuz(&home, args);
        assert!([text(&out).0, text(&out).1].concat().contains(" · 1 archived folder not searched"), "{args:?}: {:?}", text(&out));
        let v: serde_json::Value = serde_json::from_str(&ok(&home, &[args, &["--json"]].concat())).unwrap();
        assert_eq!(v["folders_archived"], 1, "{args:?}: {v}");
    }
    // A new one of its name is made, and says so.
    let said = ok(&home, &["folders", "--create", "money"]);
    assert!(said.contains("An archived folder has this name too") && !said.contains('\u{fffd}'), "{said}");
    // What an owner writes can't pass for the mark.
    ok(&home, &["folders", "money", "-d", "archived notes of 2025"]);
    assert!(ok(&home, &["folders"]).lines().any(|l| l.contains(" | money | ") && !l.trim_start().starts_with("archived")));
    ok(&home, &["folders", "money", "--rename", "Coins"]);
    ok(&home, &["folders", "Money", "--restore"]);
    assert!(!ok(&home, &["recall", "--all", "coins"]).contains("archived"));
    assert!(ok(&home, &["folders", "--check"]).contains("4 folders sound") && ok(&home, &["folders", "Money", "--check"]).contains("): sound"));

    for (args, why) in [
        (&["folders", "--rename", "X"][..], "Say which folder"), (&["folders", "Shed", "--create"], "--create \"Shed\""), (&["folders", "--create"], "needs a name"),
        (&["folders", "--create", "Kitchen", "table"], "--create \"Kitchen table\""), (&["folders", "Money", "--archive", "--rename", "X"], "One thing at a time"),
        (&["folders", "Money", "-f", "Tools"], "named twice"), (&["folders", "Nosuch", "--rename", "X"], "No folder called"),
    ] {
        let out = geniuz(&home, args);
        assert!(!out.status.success() && text(&out).1.contains(why), "{args:?}: {:?}", text(&out));
    }
}

/// Several addresses are opened in one go, in the order given; other words are one question.
#[test]
fn recall_opens_several_and_takes_words_without_quotes() {
    let (_t, home) = fresh();
    for name in ["Alder", "Birch"] { ok(&home, &["folders", "--create", name]); }
    let (a, b) = (kept(&home, "Alder", "the mill", &[]), kept(&home, "Birch", "the ferry", &[]));
    let said = ok(&home, &["recall", &b, &a]);
    assert!(said.find("the ferry").unwrap() < said.find("the mill").unwrap() && said.matches("what it says").count() == 2, "{said}");
    let id = a.split(':').nth(1).unwrap();
    let v: serde_json::Value = serde_json::from_str(&ok(&home, &["recall", id, &b, "13625F6B:3487B9B0", "--json"])).unwrap();
    assert_eq!((&v["count"], v["not_opened"].as_array().unwrap().len()), (&2.into(), 1), "{v}");
    assert!(!geniuz(&home, &["recall", "13625F6B:3487B9B0", "13625F6B:3487B9B1"]).status.success(), "none could be opened");
    // One ID that is nowhere is said in its place, and the others open: there are two folders
    // here and none is chosen, so asked for alone it would have ended the program.
    let said = ok(&home, &["recall", id, "DEADBEEF", &b]);
    assert!(said.contains("the mill") && said.contains("the ferry") && said.contains("DEADBEEF: no folder holds a memory with this ID"), "{said}");
    assert!(said.contains(&format!("address: {a}")), "by its ID alone, it says where it was: {said}");
    let v: serde_json::Value = serde_json::from_str(&ok(&home, &["recall", id, "DEADBEEF", "--json"])).unwrap();
    assert_eq!((&v["count"], &v["not_opened"][0]["asked"], &v["ok"]), (&1.into(), &"DEADBEEF".into(), &false.into()), "{v}");
    let out = geniuz(&home, &["recall", id, &b, "--until", "2020-01-01"]);
    assert!(!out.status.success() && text(&out).1.contains("--until don't go with them"), "{:?}", text(&out));
    assert!(ok(&home, &["recall", id]).contains("read 1 folder of 2: Alder"));
    assert!(ok(&home, &["recall", "-f", "Alder", "the", "mill"]).contains("search \"the mill\"") || ok(&home, &["recall", "-f", "Alder", "the", "mill"]).contains("keyword \"the mill\""));
}

/// A reply by its name, by the one it had, and by the short one.
#[test]
fn a_reply_is_called_a_reply() {
    let (_t, home) = fresh();
    ok(&home, &["folders", "--create", "Alder"]);
    let root = kept(&home, "Alder", "the mill", &[]);
    for flag in ["--reply-to", "--parent", "-p"] { kept(&home, "Alder", "correction: the mill", &[flag, &root]); }
    assert_eq!(ok(&home, &["recall", "--thread", &root]).matches("correction: the mill").count(), 3);
    assert!(ok(&home, &["keep", "--help"]).contains("--reply-to <ID>"));
}

/// The guides an app gets as tools, with their steps named as commands.
#[test]
fn story_and_welcome_name_commands_and_not_tools() {
    let (_t, home) = fresh();
    let story = ok(&home, &["story", "the", "spring", "launch"]);
    assert!(story.starts_with("The topic: the spring launch\n") && story.contains("`geniuz recall --all`") && story.contains("`geniuz recall --thread`"), "{story}");
    let welcome = ok(&home, &["welcome"]);
    assert!(welcome.contains("`geniuz folders`") && welcome.contains("{{FIRST_GIST}}"), "{welcome}");
    for said in [story, welcome] {
        for tool in ["`recall` with", "folders tool", "recall with no query"] { assert!(!said.contains(tool), "{tool}"); }
    }
}

/// Two folders and one of them archived: the other is read without a question, so the answer
/// says that one was left out. An archived folder's memory asked for by its ID alone, too.
#[test]
fn with_one_of_two_archived_the_answer_says_so() {
    let (_t, home) = fresh();
    for name in ["Alder", "Birch"] { ok(&home, &["folders", "--create", name]); }
    kept(&home, "Alder", "the mill", &[]);
    let away = kept(&home, "Birch", "the ferry", &[]);
    ok(&home, &["folders", "Birch", "--archive"]);
    let id = away.split(':').nth(1).unwrap();
    assert!(ok(&home, &["recall", id]).contains("read an archived folder: Birch\n"), "by its ID alone it opens, and says where it is");
    for args in [&["recall"][..], &["recall", "ferry"]] {
        assert!(ok(&home, args).contains("read 1 folder of 1: Alder · 1 archived folder not searched\n"), "{args:?}: {}", ok(&home, args));
    }
    let said = ok(&home, &["folders"]);
    assert!(said.lines().any(|l| l.starts_with("  archived ") && l.contains(" | Birch | 1 memory")) && said.contains("The archived ones are read only by name"), "{said}");
    assert!(!ok(&home, &["folders", "alder"]).contains("archived"));
    // By its name it is shown in full, as any folder is, with how it comes back.
    let said = ok(&home, &["folders", "Birch"]);
    assert!(said.starts_with("Birch\nID: ") && said.contains("Memories: 1") && said.contains("Archived: it is read only by its name") && said.contains("--restore"), "{said}");
    let v: serde_json::Value = serde_json::from_str(&ok(&home, &["folders", "--json"])).unwrap();
    assert_eq!((v["folders"].as_array().unwrap().len(), &v["archived"][0]["name"]), (1, &"Birch".into()), "apart, as data: {v}");
    assert!(!ok(&home, &["recall", "-f", "Alder"]).contains("archived"), "a folder that was named is all that was asked for");
    let v: serde_json::Value = serde_json::from_str(&ok(&home, &["recall", "--json"])).unwrap();
    assert_eq!((&v["searched"]["of_folders"], &v["searched"]["folders_archived"]), (&1.into(), &1.into()), "{v}");
    ok(&home, &["folders", "Birch", "--restore"]);
    // With every folder put away, they are what there is to see.
    for name in ["Alder", "Birch"] { ok(&home, &["folders", name, "--archive"]); }
    let said = ok(&home, &["folders"]);
    assert!(said.matches("  archived ").count() == 2 && !said.contains("No folders yet"), "{said}");
    for name in ["Alder", "Birch"] { ok(&home, &["folders", name, "--restore"]); }
    assert!(ok(&home, &["recall", id]).contains("the ferry") && !ok(&home, &["folders"]).contains("archived"));
}

/// Work asked for in one memory and finished two replies further on: whoever opens the first
/// is told where the thread stands now, on the command line, as data and over MCP alike.
#[test]
fn an_opened_memory_says_where_its_thread_went_on() {
    let (_t, home) = fresh();
    ok(&home, &["folders", "--create", "Alder"]);
    let ask = kept(&home, "Alder", "request: mend the mill", &[]);
    let taken = kept(&home, "Alder", "taken: the mill", &["--reply-to", &ask]);
    assert!(!ok(&home, &["recall", &ask]).contains("further on"));
    let half = kept(&home, "Alder", "half done", &["--reply-to", &taken]);
    let done = kept(&home, "Alder", "done: the mill runs", &["--reply-to", &half]);
    let said = ok(&home, &["recall", &ask]);
    assert!(said.contains(&format!("newest reply: {taken} | ")) && said.contains(&format!("further on in this thread: 2 more, the last {done} | ")), "{said}");
    let v: serde_json::Value = serde_json::from_str(&ok(&home, &["recall", &ask, "--json"])).unwrap();
    assert_eq!((&v["memories"][0]["further_on"]["count"], &v["memories"][0]["further_on"]["last"]["gist"]), (&2.into(), &"done: the mill runs".into()), "{v}");
}
