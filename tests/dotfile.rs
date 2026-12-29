//! A `.geniuz-folder` says which folder is read when none is named. What is used of one,
//! what is passed over, and what Geniuz says of it: on the command line, and over MCP,
//! where what it says is read by an AI model.

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The program, with a data directory of its own and nothing of the person's, as in
/// tests/keep.rs: memories are kept unembedded and found by their words.
fn command(home: &Path, cwd: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_geniuz"));
    c.args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("dotfile-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_MODELS_PATH")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(cwd);
    c
}

fn text(out: &Output) -> (String, String) {
    (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn geniuz(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    command(home, cwd, args).output().unwrap()
}

/// Run it, and insist that it worked: what it printed.
fn worked(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = geniuz(home, cwd, args);
    assert!(out.status.success(), "{args:?}: {}", text(&out).1);
    text(&out).0
}

/// Run it, and insist that it was refused: what it said.
fn refused(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = geniuz(home, cwd, args);
    assert!(!out.status.success(), "{args:?} was not refused: {:?}", text(&out));
    text(&out).1
}

/// Tool calls to one run of the MCP server, started in `cwd`: each answer's words, and
/// whether it is an error. Everything else the server wrote is given after them.
fn mcp(home: &Path, cwd: &Path, calls: &[(&str, Value)]) -> (Vec<(String, bool)>, String) {
    let mut server = command(home, cwd, &["mcp", "serve"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    for (n, (name, arguments)) in calls.iter().enumerate() {
        let call = json!({ "jsonrpc": "2.0", "id": n, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
        writeln!(stdin, "{call}").unwrap();
    }
    drop(stdin);
    let out = server.wait_with_output().unwrap();
    let answers = text(&out).0.lines().map(|line| {
        let v: Value = serde_json::from_str(line).unwrap();
        (v["result"]["content"][0]["text"].as_str().unwrap().to_string(), v["result"]["isError"].as_bool().unwrap())
    }).collect();
    (answers, text(&out).1)
}

/// A data directory with two folders, Work and Home, each holding one memory, and a
/// directory to start in, which has a directory in it.
fn scratch() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    // As a program is told where it was started, for the paths it says: on a Mac the
    // temporary directory is reached through a link.
    let root = if cfg!(windows) { t.path().to_path_buf() } else { std::fs::canonicalize(t.path()).unwrap() };
    let (home, project) = (root.join("home"), root.join("person").join("project"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(project.join("docs").join("deep")).unwrap();
    std::fs::write(home.join("models"), "No search model here.\n").unwrap();
    for (folder, words) in [("Work", "The vendor sends the invoice in March."), ("Home", "The garden is watered on Sunday.")] {
        worked(&home, &project, &["folder", "create", folder]);
        worked(&home, &project, &["keep", "-f", folder, "-c", words, "-g", words]);
    }
    (t, home, project)
}

/// Every command that goes to some folder, or marks one, when none is named.
const READS: &[&[&str]] = &[
    &["recall"], &["recall", "invoice"], &["recall", "--json"], &["recall", "--full"], &["recall", "--count"],
    &["recall", "--grep", "invoice"], &["recall", "--thread", "ABCDEF12"], &["recall", "--random"],
    &["recent"], &["recent", "--json"], &["status"], &["status", "--json"], &["image"], &["image", "--json"],
    &["image", "ABCDEF12"], &["watch", "--once", "--since", "ABCDEF12"], &["backfill"], &["folder", "list"],
    &["folder", "list", "--json"], &["folder", "show"], &["folder", "show", "--json"], &["folder", "check"],
    &["folder", "check", "--json"],
];

/// `mcp status`, which says which folder is read where Claude Desktop has a config. Only
/// where the config's place follows HOME: elsewhere it would be the person's own (see
/// tests/mcp_install.rs).
#[cfg(unix)]
fn mcp_status(home: &Path, cwd: &Path) -> Option<String> {
    let person = home.parent().unwrap().join("person");
    for config in ["Library/Application Support/Claude", ".config/Claude"] {
        std::fs::create_dir_all(person.join(config)).unwrap();
        std::fs::write(person.join(config).join("claude_desktop_config.json"), "{}").unwrap();
    }
    let out = command(home, cwd, &["mcp", "status"]).env("HOME", &person).env_remove("XDG_CONFIG_HOME").output().unwrap();
    let said = format!("{}{}", text(&out).0, text(&out).1);
    assert!(said.contains(&*person.to_string_lossy()) && (said.contains("\nFolder: ") || said.contains("\nAll folders: ")), "{said}");
    Some(said)
}
#[cfg(not(unix))]
fn mcp_status(_: &Path, _: &Path) -> Option<String> {
    None
}

/// Everything Geniuz says when it is started in `cwd` and no folder is named, on the
/// command line and over MCP, each with what was asked.
fn everything_said(home: &Path, cwd: &Path) -> Vec<(String, String)> {
    let mut said: Vec<_> = mcp_status(home, cwd).into_iter().map(|said| ("mcp status".to_string(), said)).collect();
    for args in READS {
        let (stdout, stderr) = text(&geniuz(home, cwd, args));
        said.push((args.join(" "), format!("{stdout}{stderr}")));
    }
    let calls = [
        ("recall", json!({})), ("recall", json!({ "query": "invoice" })), ("recall", json!({ "grep": "invoice" })),
        ("recall", json!({ "thread": "ABCDEF12" })), ("recall", json!({ "image": "ABCDEF12" })),
        ("recall_recent", json!({})), ("folders", json!({})),
    ];
    let (answers, stderr) = mcp(home, cwd, &calls);
    assert_eq!(answers.len(), calls.len());
    said.extend(calls.iter().zip(answers).map(|((name, args), (words, _))| (format!("MCP {name} {args}"), words)));
    said.push(("MCP, on standard error".to_string(), stderr));
    said
}

/// A link where the file would be, or `false` where this user may make none (Windows
/// lets only an administrator, or anyone in developer mode).
fn link(to: &Path, at: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(to, at);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(to, at);
    if cfg!(windows) && made.is_err() {
        eprintln!("not checked: this user can't make a link here");
        return false;
    }
    made.unwrap();
    true
}

/// Run it where no folder is chosen and there are several: nothing is read, and they are
/// listed, with an exit code of its own. What it printed, for a script and for a person.
fn asked_which(home: &Path, cwd: &Path, args: &[&str]) -> (String, String) {
    let out = geniuz(home, cwd, args);
    assert_eq!(out.status.code(), Some(3), "{args:?}: {:?}", text(&out));
    let (said, err) = text(&out);
    for gist in ["garden", "vendor"] { assert!(!said.contains(gist) && !err.contains(gist), "{args:?}: {said}{err}"); }
    (said, err)
}

/// The same for a script where the folder set for the directory can't be used: an error,
/// and the folders there are.
fn unusable_json(home: &Path, cwd: &Path, args: &[&str]) -> Value {
    let out = geniuz(home, cwd, args);
    assert_eq!(out.status.code(), Some(1), "{args:?}: {:?}", text(&out));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&v["ok"], &v["state"], &v["folder_count"]), (&json!(false), &json!("folder_not_usable"), &json!(2)), "{v}");
    v
}

/// What a read that names no folder is told where the file there can't be used.
fn not_used(file: &Path, why: &str) -> String {
    format!("No folder was named, and {} wasn't used because {why}. Only a plain file that holds a folder's name or ID, alone on one line, is used.", file.display())
}

/// A link isn't followed, and nothing of the file it leads to is said, whatever is asked.
/// Nor is every folder read in its stead: whoever put it there meant one.
#[test]
fn a_link_is_refused_and_nothing_of_the_file_it_leads_to_is_said() {
    let (_t, home, project) = scratch();
    let letter = project.parent().unwrap().join("letter.txt");
    std::fs::write(&letter, "Dear Marigold,\nthe key is under the pot.\n").unwrap();
    if !link(&letter, &project.join(".geniuz-folder")) {
        return;
    }
    for cwd in [project.clone(), project.join("docs").join("deep")] {
        for (asked, said) in everything_said(&home, &cwd) {
            for words in ["Marigold", "under the pot"] {
                assert!(!said.contains(words), "{asked}: {said}");
            }
        }
        let why = not_used(&project.join(".geniuz-folder"), "it is a link");
        let said = refused(&home, &cwd, &["recall"]);
        assert!(said.starts_with(&format!("{why}\nNothing was read yet. You have 2 folders: ")) && !said.contains("garden"), "{said}");
        let (answers, _) = mcp(&home, &cwd, &[("recall", json!({}))]);
        assert!(answers[0].1 && answers[0].0.starts_with(&format!("Error: {why}\nNothing was read. The same recall with folder set to one")), "{}", answers[0].0);
        assert!(worked(&home, &cwd, &["recall", "--all"]).contains("garden"), "asked for, every folder is read");
    }
}

/// Nor is a link followed to a file that does name a folder: the file itself says.
#[test]
fn a_link_to_a_file_that_names_a_folder_is_refused_too() {
    let (_t, home, project) = scratch();
    std::fs::write(project.join("which"), "Work\n").unwrap();
    if !link(&project.join("which"), &project.join(".geniuz-folder")) {
        return;
    }
    assert!(refused(&home, &project, &["recall"]).starts_with(&not_used(&project.join(".geniuz-folder"), "it is a link")));
}

/// What can't be a folder's name or ID is refused in the same way, and not repeated. An
/// empty file asks for nothing, and is passed over.
#[test]
fn what_could_be_no_folders_name_is_refused_and_not_repeated() {
    let (_t, home, project) = scratch();
    let plain = asked_which(&home, &project, &["recall", "--json"]).0;
    let long = "Marigold ".repeat(500);
    for (what, body) in [
        ("several lines", "Marigold\nHyacinth\n".to_string()),
        ("a name, then more", "Work\nMarigold\n".to_string()),
        ("4,096 bytes", long[..4096].to_string()),
        ("more than 4,096 bytes", long),
        ("one character more than a name may have", format!("Marigold {}", "x".repeat(52))),
        ("a control character", "\u{1b}]0;Marigold\u{7}".to_string()),
        ("a tab", "Marigold\tHyacinth".to_string()),
        ("a line separator", "Marigold\u{2028}Hyacinth".to_string()),
        ("nothing", "\n".to_string()),
    ] {
        std::fs::write(project.join(".geniuz-folder"), &body).unwrap();
        for (asked, said) in everything_said(&home, &project) {
            for words in ["Marigold", "Hyacinth", "\u{1b}"] {
                assert!(!said.contains(words), "{what}: {asked}: {said}");
            }
        }
        if what == "nothing" {
            assert_eq!(asked_which(&home, &project, &["recall", "--json"]).0, plain);
        } else {
            let why = not_used(&project.join(".geniuz-folder"), "it holds something other than a folder's name or ID");
            assert!(refused(&home, &project, &["recall"]).starts_with(&why), "{what}");
            let v = unusable_json(&home, &project, &["recall", "--json"]);
            assert_eq!(v["error"], why, "{what}");
        }
    }
}

/// A name no folder here has is an error, never another folder. It says where the file
/// is and that it names no folder on this computer, and not what it says: over MCP in
/// the server's terms, never in command-line flags.
#[test]
fn a_name_no_folder_has_is_refused_by_where_it_stands_and_not_by_what_it_says() {
    let (_t, home, project) = scratch();
    let file = project.join(".geniuz-folder");
    std::fs::write(&file, "Marigold Lane\n").unwrap();
    for (asked, said) in everything_said(&home, &project.join("docs")) {
        assert!(!said.contains("Marigold"), "{asked}: {said}");
    }
    let why = format!("No folder was named, and {} names no folder on this computer.", file.display());
    assert_eq!(unusable_json(&home, &project, &["recall", "--json"])["error"], why);
    for args in [&["recall"][..], &["recent"], &["status"], &["status", "--json"], &["folder", "show"]] {
        let said = refused(&home, &project, args);
        // A recall also lists the folders there are.
        let then = if args[0].starts_with("rec") { "\nNothing was read yet. You have 2 folders: " } else { " Name one with --folder NAME; `geniuz folders` lists them." };
        assert!(said.starts_with(&format!("{why}{then}")), "{args:?}: {said}");
    }
    let (answers, _) = mcp(&home, &project, &[("recall", json!({})), ("recall", json!({ "query": "invoice" }))]);
    for (said, is_error) in answers {
        assert!(is_error, "{said}");
        assert!(said.starts_with(&format!("Error: {why}\nNothing was read. ")) && said.contains("\n- Home | ") && !said.contains("garden"), "{said}");
    }
    // Written by an older Windows PowerShell, in UTF-16: one folder was meant there too.
    std::fs::write(&file, b"\xff\xfeW\0o\0r\0k\0\r\0\n\0").unwrap();
    assert!(refused(&home, &project, &["recall"]).starts_with(&not_used(&file, "it isn't UTF-8 text")));
    // A name whoever asks gives is still said back to them.
    assert!(refused(&home, &project, &["recall", "-f", "Marigold Lane"]).contains("No folder called \"Marigold Lane\""));
}

/// The folder's name, its short ID or its whole one, with whatever line end an editor
/// gives it: read from where the file is and from below it.
#[test]
fn a_name_or_an_id_chooses_the_folder_from_there_and_from_below() {
    let (_t, home, project) = scratch();
    let list: Value = serde_json::from_str(&worked(&home, &project, &["folder", "list", "--json"])).unwrap();
    let home_folder = list["folders"].as_array().unwrap().iter().find(|f| f["name"] == "Home").unwrap().clone();
    let (id, uuid) = (home_folder["id"].as_str().unwrap(), home_folder["uuid"].as_str().unwrap());
    for body in ["Home", "Home\n", "home\r\n", "\n  Home  \n\n", id, &format!("{}\n", id.to_lowercase()), uuid, &format!("{uuid}\n")] {
        std::fs::write(project.join(".geniuz-folder"), body).unwrap();
        for cwd in [project.clone(), project.join("docs").join("deep")] {
            let said = worked(&home, &cwd, &["recall"]);
            assert!(said.contains("garden") && !said.contains("vendor"), "{body:?}: {said}");
            assert!(worked(&home, &cwd, &["status"]).contains(uuid), "{body:?}");
            let (answers, _) = mcp(&home, &cwd, &[("recall", json!({}))]);
            assert!(answers[0].0.contains("garden") && !answers[0].0.contains("vendor"), "{body:?}: {answers:?}");
        }
    }
}

/// The nearest file decides. One that can't be used is said, and the folder a directory above
/// names is not read in its place; an empty one asks for nothing, and that one is.
#[test]
fn the_nearest_file_decides() {
    let (_t, home, project) = scratch();
    let above = project.join(".geniuz-folder");
    std::fs::write(&above, "Home\n").unwrap();
    let nearer = project.join("docs").join(".geniuz-folder");
    for cwd in [project.join("docs"), project.join("docs").join("deep")] {
        std::fs::write(&nearer, "Marigold\nHyacinth\n").unwrap();
        assert!(refused(&home, &cwd, &["recall"]).starts_with(&not_used(&nearer, "it holds something other than a folder's name or ID")));
        std::fs::write(&nearer, "Marigold").unwrap();
        assert!(refused(&home, &cwd, &["recall"]).contains(&*nearer.to_string_lossy()));
        std::fs::write(&nearer, "\n").unwrap();
        let said = worked(&home, &cwd, &["recall"]);
        assert!(said.contains("garden") && !said.contains("vendor"), "{said}");
    }
    std::fs::remove_file(&nearer).unwrap();
    std::fs::write(project.join("which"), "Work\n").unwrap();
    if link(&project.join("which"), &nearer) {
        assert!(refused(&home, &project.join("docs"), &["recall"]).starts_with(&not_used(&nearer, "it is a link")));
    }
}

/// `status` is where a person finds out that a file they put there counts for nothing: with
/// the folder that is read instead. One they meant is refused, by every command alike.
#[test]
fn status_says_which_file_was_passed_over_and_why() {
    let (_t, home, project) = scratch();
    let file = project.join(".geniuz-folder");
    std::fs::write(&file, "Marigold\nHyacinth\n").unwrap();
    for args in [&["status"][..], &["status", "--json"], &["folder", "show"]] {
        let said = refused(&home, &project, args);
        assert_eq!(said.trim_end(), format!("{} Name one with --folder NAME; `geniuz folders` lists them.",
            not_used(&file, "it holds something other than a folder's name or ID")), "{args:?}");
    }

    std::fs::write(&file, "").unwrap();
    std::fs::write(project.parent().unwrap().join(".geniuz-folder"), "Work\n").unwrap();
    let odd = format!("Note: {} was passed over because it is empty. Only a plain file that holds a folder's name or ID, alone on one line, is used.", file.display());
    let said = worked(&home, &project, &["status"]);
    assert!(said.lines().any(|l| l == odd), "{said}");
    let v: Value = serde_json::from_str(&worked(&home, &project, &["status", "--json"])).unwrap();
    assert_eq!(v["folder"]["name"], "Work");
    assert_eq!(v["passed_over"], json!([{ "path": file.display().to_string(), "reason": "it is empty" }]));

    // Not asked for where the folder is named another way, and not there when all is well.
    let work = v["folder"]["path"].as_str().unwrap().to_string();
    for out in [
        geniuz(&home, &project, &["status", "-f", "Home"]),
        command(&home, &project, &["status"]).env("GENIUZ_DB", &work).output().unwrap(),
        geniuz(&home, project.parent().unwrap(), &["status"]),
    ] {
        assert!(out.status.success() && !text(&out).0.contains("passed over"), "{:?}", text(&out));
    }
    let v: Value = serde_json::from_str(&worked(&home, project.parent().unwrap(), &["status", "--json"])).unwrap();
    assert!(v.get("passed_over").is_none(), "{v}");
}

/// A file whose first name is elsewhere, in a directory others can write to, may be one
/// another account named there. One in a directory of the person's own is read.
#[cfg(unix)]
#[test]
fn a_second_name_in_a_shared_directory_is_passed_over() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, home, project) = scratch();
    let plain = asked_which(&home, &project, &["recall", "--json"]).0;
    let elsewhere = project.parent().unwrap().join("two-lines");
    std::fs::write(&elsewhere, "one\ntwo\n").unwrap();
    std::fs::hard_link(&elsewhere, project.join(".geniuz-folder")).unwrap();
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(asked_which(&home, &project, &["recall", "--json"]).0, plain);
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o755)).unwrap();
    refused(&home, &project, &["recall"]);
    std::fs::write(&elsewhere, "Work\n").unwrap();
    assert!(!worked(&home, &project, &["recall"]).contains("garden"));
}

/// One of the person's own that can't be opened meant a folder too.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, home, project) = scratch();
    let file = project.join(".geniuz-folder");
    std::fs::write(&file, "Work\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&file).is_ok() { return; } // As root, everything can be read.
    assert!(refused(&home, &project, &["recall"]).starts_with(&not_used(&file, "it couldn't be read")));
}
