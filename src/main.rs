mod adapter;
mod cli;
mod folder_cli;
mod mcp;

use clap::FromArgMatches;
use cli::{Cli, Command};
use geniuz::db;
use std::path::PathBuf;

/// The first eight characters of an ID. Characters, not bytes: an ID read from a
/// file someone else wrote can hold anything, and a cut inside a character panics.
fn short8(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(i, _)| &id[..i])
}

/// Text from a folder's file, as a terminal is given it: a memory's words, its ID or
/// its time. Whoever wrote the file chose them, and a control character among them
/// would act on the terminal: an escape sequence can rewrite lines already shown, set
/// the window's title or fill the clipboard. Each is shown as U+FFFD, as in a folder's
/// name, and so is a mark that reverses the text; a tab is left as it is, and so are the
/// marks that set the direction of a run of Hebrew or Arabic text (U+200E, U+200F,
/// U+061C), which people writing those languages type and which move nothing beyond
/// their own line. One line at a time, whether or not the output is a terminal. Never
/// for --json, which escapes them, or for what the MCP server returns.
fn on_screen(line: &str) -> String {
    geniuz::folders::as_shown(line, &['\t', '\u{200E}', '\u{200F}', '\u{061C}'])
}

/// The command `watch --exec` runs for one memory, and the variables it runs
/// with. A memory's words, and its ID, time and parent, are data: they reach the
/// shell as environment variables, never as part of the command it parses, so an
/// apostrophe cannot break the command and shell syntax in a memory cannot run.
/// The ID and time count too, because whoever can write the folder's file chooses
/// them. Every byte arrives intact, as long as the memory fits the system's limit on
/// a command's environment (see run_watch_exec).
///
/// A placeholder becomes `${GENIUZ_...}`, which the shell expands without parsing the
/// value. Text inside single quotes is often a command of its own for a second
/// program, as in `sh -c '...'`, `ssh host '...'`, `osascript -e '...'` or
/// `sqlite3 db '...'`, and that program parses whatever is in it. So a value is put
/// there only when it cannot be read as code:
/// - {gist}, {content} and {json} stay `${GENIUZ_...}` inside single quotes, just
///   as 5.2.0 left them. A shell run by the command expands it; any other program
///   gets that text.
/// - {uuid}, {parent} and {created_at}, which 5.2.0 pasted in as text, become
///   `'"${GENIUZ_...}"'` there: the quote is closed, the variable given in double
///   quotes and the quote opened again, so `'{"id":"{uuid}"}'` still gives the value.
///   This is done only for a value that holds nothing but what a Geniuz ID or time
///   holds. Any other value is an error, and the command is not run for that memory.
fn watch_exec_command(template: &str, e: &geniuz::db::MemoryEntry) -> Result<(String, Vec<(&'static str, String)>), String> {
    let uuid_short = short8(&e.memory_uuid);
    let parent_short = e.parent_uuid.as_deref().map(short8).unwrap_or("");
    let content = e.content.as_deref().unwrap_or("");
    let json = serde_json::json!({
        "uuid": uuid_short,
        "gist": &e.gist,
        "content": content,
        "created_at": &e.created_at,
        "parent": parent_short,
    });
    let vars = vec![
        ("GENIUZ_GIST", e.gist.clone()),
        ("GENIUZ_CONTENT", content.to_string()),
        ("GENIUZ_JSON", json.to_string()),
        ("GENIUZ_UUID", uuid_short.to_string()),
        ("GENIUZ_CREATED_AT", e.created_at.clone()),
        ("GENIUZ_PARENT", parent_short.to_string()),
    ];
    let cmd = expand_exec_template(template, |p, var, single| {
        if !single || !EXEC_IDS_AND_TIMES.contains(&var) {
            return Ok(format!("${{{var}}}"));
        }
        let value = vars.iter().find(|(k, _)| *k == var).map_or("", |(_, v)| v.as_str());
        if value.chars().all(|c| c.is_ascii_hexdigit() || "-:. TZ+".contains(c)) {
            Ok(format!("'\"${{{var}}}\"'"))
        } else {
            Err(format!(
                "the command was not run for memory {}: its {p} holds characters that no Geniuz ID or time has, and inside single quotes they would become part of what a program reads as its command",
                short8(&e.memory_uuid)
            ))
        }
    })?;
    Ok((cmd, vars))
}

/// The placeholders whose values 5.2.0 pasted into the command as text.
const EXEC_IDS_AND_TIMES: [&str; 3] = ["GENIUZ_UUID", "GENIUZ_CREATED_AT", "GENIUZ_PARENT"];

/// Reads an `--exec` template quote by quote and puts `each(placeholder, variable,
/// inside_single_quotes)` in place of each placeholder. Inside single quotes only the
/// closing quote counts. Outside them a backslash escapes the next character, and
/// inside double quotes a single quote is an ordinary character. A '#' that starts a
/// word outside quotes begins a comment, which runs to the end of the line.
///
/// This is not a whole shell parser. It does not know here-documents, `$'...'`, or
/// quotes nested inside `$(...)` or backquotes within double quotes, so a quote in
/// one of those can make it read the rest of the template the wrong way round. Only
/// {uuid}, {created_at} and {parent} depend on what it reads, and their values are
/// given in single quotes only when they hold what a Geniuz ID or time holds, so a
/// misreading can put stray quotes around such a value, or leave the variable's name
/// in its place, but never runs it.
fn expand_exec_template(
    template: &str,
    mut each: impl FnMut(&'static str, &'static str, bool) -> Result<String, String>,
) -> Result<String, String> {
    const PLACEHOLDERS: [(&str, &str); 6] = [
        ("{uuid}", "GENIUZ_UUID"),
        ("{created_at}", "GENIUZ_CREATED_AT"),
        ("{parent}", "GENIUZ_PARENT"),
        ("{gist}", "GENIUZ_GIST"),
        ("{content}", "GENIUZ_CONTENT"),
        ("{json}", "GENIUZ_JSON"),
    ];
    let mut cmd = String::with_capacity(template.len());
    let (mut single, mut double, mut escaped, mut comment) = (false, false, false, false);
    // Whether the last character ended a word, so that a '#' here starts a comment.
    let mut word_start = true;
    let mut rest = template;
    while let Some(c) = rest.chars().next() {
        if let Some((p, var)) = PLACEHOLDERS.iter().find(|(p, _)| rest.starts_with(p)) {
            cmd.push_str(&each(p, var, single)?);
            escaped = false;
            word_start = false;
            rest = &rest[p.len()..];
            continue;
        }
        let plain = !single && !double && !escaped;
        if comment {
            comment = c != '\n';
        } else if single {
            single = c != '\'';
        } else if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            double = !double;
        } else if c == '\'' && !double {
            single = true;
        } else if c == '#' && !double && word_start {
            comment = true;
        }
        word_start = plain && " \t\n;&|()<>".contains(c);
        cmd.push(c);
        rest = &rest[c.len_utf8()..];
    }
    Ok(cmd)
}

/// Run `watch --exec` for one memory. Every variable is set, as it always was. If
/// the command cannot start because a large memory passed the system's limit on a
/// command's environment (its content is in it twice, once in the JSON), it is tried
/// once more without GENIUZ_CONTENT and GENIUZ_JSON, the two that hold the words,
/// unless the command names them; every other variable is kept, whether the command
/// names it or not, and stderr says which were left out. A command that never started
/// has not run, so it is not run twice. One that could not start for any other reason
/// is not tried again: a script that reads GENIUZ_JSON without naming it would
/// otherwise run with no memory at all.
///
/// A command that names {content} or {json} cannot be given a memory past that limit
/// (about 128 KiB on Linux, about half a MiB on macOS): it is reported on stderr,
/// and watch goes on to the next memory.
fn run_watch_exec(template: &str, e: &geniuz::db::MemoryEntry) -> std::io::Result<std::process::ExitStatus> {
    let (cmd, vars) = watch_exec_command(template, e)
        .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))?;
    let run = |vars: &[(&str, String)]| {
        let mut sh = std::process::Command::new("sh");
        sh.arg("-c").arg(&cmd).envs(vars.iter().map(|(k, v)| (*k, v)));
        geniuz::private::as_the_person(&mut sh).status()
    };
    const WORDS: [&str; 2] = ["GENIUZ_CONTENT", "GENIUZ_JSON"];
    match run(&vars) {
        Err(err) if err.kind() == std::io::ErrorKind::ArgumentListTooLong && WORDS.iter().any(|k| !cmd.contains(k)) => {
            let (kept, left_out): (Vec<_>, Vec<_>) = vars.into_iter().partition(|(k, _)| !WORDS.contains(k) || cmd.contains(k));
            let left_out: Vec<_> = left_out.iter().map(|(k, _)| *k).collect();
            eprintln!("[watch] Memory {} is too large to pass whole: the command runs without its words ({})", short8(&e.memory_uuid), left_out.join(" and "));
            run(&kept)
        }
        r => r,
    }
}

/// Where `watch --since` starts: after the memory it names. recall and recent take a
/// time with --since, and "7d" is also the start of some memories' IDs, so a time is
/// refused here rather than matched against IDs. Eight or more hex digits are an ID
/// even when they could be read as a time.
fn watch_start(db: &db::DatabaseManager, id: &str) -> Result<(String, i64), String> {
    let could_be_an_id = id.len() >= 8 && id.chars().all(|c| c.is_ascii_hexdigit());
    if !could_be_an_id && geniuz::window::Window::parse(Some(id), None).is_ok() {
        return Err(format!(
            "watch --since takes a memory, the last one you saw (a UUID or an address such as 13625F6B:9D778206), not a time: \"{}\" reads as a time. recall and recent take a time with --since.",
            id
        ));
    }
    db.position_of(id)?.ok_or_else(|| format!("Memory not found: {}", id))
}

fn main() {
    // Before anything is written: files Geniuz makes belong to their owner alone.
    geniuz::private::by_default();
    // In the throwaway copy that checks the search engine, this runs the check and exits.
    geniuz::engine::answer_check_if_asked();

    let cli = Cli::from_arg_matches(&Cli::build().try_get_matches().unwrap_or_else(|e| no_such_command(e)))
        .expect("Failed to parse arguments");

    // Before the data directory is looked at: a GENIUZ_HOME that is not a full path
    // would put it under whatever directory this started in.
    if let Some(why) = geniuz::data_dir_refused() {
        eprintln!("{}", why);
        std::process::exit(1);
    }

    // A data directory left open by an earlier version is closed. This comes after the
    // arguments are read, so `--version` and `--help`, which answer and exit above, change
    // nothing on disk.
    match geniuz::private::data_dir() {
        geniuz::private::Found::Tightened(n) => eprintln!("[geniuz] Your memories were readable by other users of this computer. They are now private to you ({} files and directories changed).", n),
        geniuz::private::Found::StillOpen(note) => eprintln!("[geniuz] {}", note),
        _ => {}
    }

    match run(cli) {
        Ok(output) => {
            if !output.is_empty() { println!("{}", output); }
        }
        Err(e) => {
            // An error can carry what a folder's file holds, such as the IDs an
            // ambiguous prefix matches.
            eprintln!("{}", e.split('\n').map(on_screen).collect::<Vec<_>>().join("\n"));
            std::process::exit(1);
        }
    }
}




/// A command line that couldn't be read. A word that is no command is answered with where
/// what it asks for is found, if that is known; everything else as the parser says it.
fn no_such_command(e: clap::Error) -> ! {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    if e.kind() == ErrorKind::InvalidSubcommand {
        if let Some(ContextValue::String(word)) = e.get(ContextKind::InvalidSubcommand) {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let of_folder = args.iter().position(|a| a == word).and_then(|at| args[..at].last()).is_some_and(|a| a == "folder" || a == "folders");
            if let Some(said) = cli::Cli::instead_of(&word.to_lowercase(), of_folder) {
                eprintln!("{}", on_screen(&format!("There is no `geniuz {}{word}`.", if of_folder { "folder " } else { "" })));
                eprintln!("{said}");
                std::process::exit(2);
            }
        }
    }
    e.exit()
}

/// Locate and launch the Geniuz Dashboard binary.
///
/// On macOS, prefers the `geniuz://` URL scheme (registered by the dashboard
/// .app's Info.plist) which the OS routes via Launch Services. Falls back to
/// known install paths and a dev fallback for cargo builds.
///
/// On Linux and Windows, searches known install paths for the dashboard
/// binary and spawns it as a subprocess. Returns an error string if the
/// dashboard isn't installed.
fn launch_dashboard() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        // Try the URL scheme first — works regardless of install location.
        let status = std::process::Command::new("open")
            .arg("geniuz://open")
            .status();
        if let Ok(s) = status {
            if s.success() {
                return Ok(());
            }
        }
        // Fallback: open the .app directly from known locations.
        for path in [
            "/Applications/Geniuz.app/Contents/Resources/Geniuz.app",
            "/Applications/Geniuz.app", // if the menubar host bundle is the dashboard
        ] {
            if std::path::Path::new(path).exists() {
                let _ = std::process::Command::new("open").arg(path).spawn()
                    .map_err(|e| format!("Failed to launch dashboard: {e}"))?;
                return Ok(());
            }
        }
        return Err("Geniuz Dashboard not found. Install Geniuz.dmg from https://geniuz.life".into());
    }
    #[cfg(target_os = "linux")]
    {
        let candidates = [
            "/usr/bin/geniuz-dashboard",
            "/usr/local/bin/geniuz-dashboard",
        ];
        for path in candidates {
            if std::path::Path::new(path).exists() {
                std::process::Command::new(path).spawn()
                    .map_err(|e| format!("Failed to launch dashboard: {e}"))?;
                return Ok(());
            }
        }
        return Err("Geniuz Dashboard not found. Install the .deb or the AppImage from https://geniuz.life".into());
    }
    #[cfg(target_os = "windows")]
    {
        // Look in standard install dirs. The NSIS installer places the
        // dashboard under %ProgramFiles% (system install) or %LOCALAPPDATA%
        // (per-user install).
        let candidates = [
            std::env::var("ProgramFiles").ok().map(|p| format!("{p}\\Geniuz\\geniuz-dashboard.exe")),
            std::env::var("LOCALAPPDATA").ok().map(|p| format!("{p}\\Programs\\Geniuz\\geniuz-dashboard.exe")),
        ];
        for path in candidates.into_iter().flatten() {
            if std::path::Path::new(&path).exists() {
                std::process::Command::new(&path).spawn()
                    .map_err(|e| format!("Failed to launch dashboard: {e}"))?;
                return Ok(());
            }
        }
        return Err("Geniuz Dashboard not found. Install Geniuz-Setup.exe from https://geniuz.life".into());
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Err("Geniuz Dashboard is not available on this platform".into())
    }
}

/// The `--in` flag, set once when the command line is parsed.
static IN_FOLDER: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// The folder named with `--folder`, if one was.
pub fn folder_flag() -> Option<&'static str> {
    IN_FOLDER.get().and_then(|f| f.as_deref())
}

/// Which database this command uses. One resolver for everything in this binary.
/// One specific memory file. `GENIUZ_STATION` is its older name, still honored
/// because older scripts may set it.
fn explicit_db_env() -> Option<String> {
    std::env::var("GENIUZ_DB").or_else(|_| std::env::var("GENIUZ_STATION")).ok()
}

pub fn resolve_db_path() -> Result<PathBuf, String> {
    resolve_found().map(|found| found.path)
}

/// The same, with the ID of the folder found, for checking what is opened.
pub fn resolve_found() -> Result<geniuz::folders::Found, String> {
    let flag = IN_FOLDER.get().and_then(|f| f.as_deref());
    let env_db = explicit_db_env();
    let cwd = std::env::current_dir().ok();
    geniuz::folders::Registry::from_env().one(flag, env_db.as_deref(), cwd.as_deref())
}

/// An image's bytes, from a file or (for `-`) the pipe. The file is only read, and
/// through a cap: something far larger than an image is refused while it is being
/// read, not after all of it is in memory.
fn read_image(source: &str) -> Result<Vec<u8>, String> {
    if source == "-" {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() {
            return Err("No image on the pipe.\n  Use one of:\n    --image path/to/shot.png\n    cat shot.png | geniuz keep --folder NAME -c \"...\" -g \"...\" --image -".to_string());
        }
        return geniuz::pictures::read_capped(std::io::stdin().lock()).map_err(|e| format!("The image on the pipe: {}", e));
    }
    let file = std::fs::File::open(source).map_err(|e| {
        // macOS names screenshots with a narrow no-break space before AM/PM, which
        // looks like a space and isn't one: a hand-typed name misses the file.
        let hint = if e.kind() == std::io::ErrorKind::NotFound && (source.contains(" AM") || source.contains(" PM")) {
            "\n  Mac screenshot names hold an unusual space before AM or PM: drag the file in, or use tab completion."
        } else {
            ""
        };
        format!("Couldn't read {}: {}{}", source, e, hint)
    })?;
    geniuz::pictures::read_capped(file).map_err(|e| format!("{}: {}", source, e))
}

pub fn get_db() -> Result<db::DatabaseManager, String> {
    // A keep never goes where GENIUZ_DB says, so nothing here has a file to make: a path that
    // isn't there is a slip in it, and up to 5.5.0 left an empty memory file at that place.
    if explicit_db_env().is_some_and(|s| !s.is_empty()) && IN_FOLDER.get().and_then(|f| f.as_deref()).is_none() {
        let path = resolve_db_path()?;
        if !path.exists() {
            return Err(on_screen(&format!("GENIUZ_DB names {}, and there is no file there. Nothing was read.", path.display())));
        }
        return db::DatabaseManager::new(&path.to_string_lossy());
    }
    open_resolved(resolve_found)
}

/// What `keep` and `capture` say without `--folder`. A memory is written only where the
/// writer says (Jack, 8 Nov, as relay always did: "station was ALWAYS required for
/// signal. no default station existed"). Reading may fall back; writing never does.
pub const KEEP_NEEDS_FOLDER: &str = "Name the folder to keep this in, with --folder NAME: \
    `geniuz keep --folder NAME -c \"...\" -g \"...\"`. `geniuz folders` lists them.";

/// The database a memory is written to: exactly the folder named with --folder. No
/// fallback to My memory, a .geniuz-folder file or GENIUZ_DB.
pub fn get_db_to_keep() -> Result<db::DatabaseManager, String> {
    let named = IN_FOLDER.get().and_then(|f| f.as_deref()).ok_or_else(|| KEEP_NEEDS_FOLDER.to_string())?;
    let reg = geniuz::folders::Registry::from_env();
    open_resolved(|| reg.find(named).map(geniuz::folders::Found::from))
}

/// Open the folder `find` finds, and only that folder: if it moved in between, it is
/// looked for again (see `geniuz::folders::open_found`). Never create a store as a side
/// effect of choosing a folder.
pub fn open_resolved(find: impl Fn() -> Result<geniuz::folders::Found, String>) -> Result<db::DatabaseManager, String> {
    geniuz::folders::open_found(find)
}

/// Convert a UTC timestamp string from SQLite into a human-readable
/// local-time string. SQLite stores everything as UTC ("2026-04-18 22:34:01"),
/// but customers live in their own timezone — showing raw UTC to a Pacific
/// user makes a 6 PM memory look like it was saved at 2 AM next day.
///
/// Input: SQLite timestamp string like "2026-04-18 22:34:01" (UTC, space-separated).
/// Output: "YYYY-MM-DD HH:MM" in the host machine's local timezone.
/// If parsing fails (malformed timestamp), falls back to the original truncation.
/// `recall --grep TERM…` (search feature 2): the matching lines, newest
/// memory first, each tagged with the memory it came from.
fn recall_grep(
    db: &db::DatabaseManager, terms: &geniuz::dig::Terms, window: &geniuz::window::Window,
    thread: Option<&str>, limit: usize, json: bool,
) -> Result<String, String> {
    let dig = db.grep_in(terms, window, thread, limit)?;
    let replies = db.reply_counts(dig.hits.iter().map(|h| h.memory_uuid.as_str()));
    // The pool the dig drew from: the thread, or the whole store.
    let (pool, count) = match thread {
        Some(id) => {
            let t = db.thread_in(id, window, 1)?;
            let label = format!("thread {} · root {}", id.trim().to_uppercase(), short8(&t.root));
            (Some(label), Some(t.total))
        }
        None => (None, db.count_in(window).ok()),
    };
    let scope = match count {
        Some(n) => geniuz::window::scope_line(pool.as_deref(), n, window, &dig.mode(terms)),
        None => format!("searched: {}", dig.mode(terms)),
    };
    if json {
        // Since 5.3 a line also carries its memory's full ID, address and universal time.
        let folder = folder_id(db);
        let hits: Vec<serde_json::Value> = dig.hits.iter().map(|h| {
            let mut v = serde_json::json!({
            "uuid": short8(&h.memory_uuid), "created_at": h.created_at, "line": h.line,
            "memory_uuid": h.memory_uuid,
            "created_utc": geniuz::window::utc_rfc3339(&h.created_at),
            "address": folder.as_deref().map(|f| format!("{}:{}", f, short8(&h.memory_uuid).to_uppercase())),
            });
            if let Some(n) = replies.get(&h.memory_uuid) { v["replies"] = serde_json::json!(n); }
            v
        }).collect();
        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "ok": true, "action": "grep", "lines": dig.lines, "memories": dig.memories,
            "count": hits.len(), "hits": hits, "searched": scope,
        })).unwrap());
    }
    if dig.hits.is_empty() {
        return Ok(format!("No lines found.\n{}", on_screen(&scope)));
    }
    let mut lines: Vec<String> = dig.hits.iter().map(|h| on_screen(&format!(
        "{} · {} · {}", short8(&h.memory_uuid), shorten_ts(&h.created_at), h.line,
    ))).collect();
    let found: Vec<&str> = dig.hits.iter().map(|h| h.line.as_str()).collect();
    let own: Vec<String> = dig.hits.iter().map(|h| h.memory_uuid.clone()).collect();
    lines.extend(geniuz::dig::Harvest::of(&found, &terms.describe(), &own).resolving(db).lines());
    lines.extend(answered_among(&own, &replies).map(|l| on_screen(&l)));
    lines.push(on_screen(&scope));
    Ok(lines.join("\n"))
}

/// Which of the memories the lines came from have been answered, each once.
fn answered_among(ids: &[String], replies: &std::collections::HashMap<String, usize>) -> Option<String> {
    let mut said: Vec<(String, usize)> = Vec::new();
    for id in ids {
        let short = short8(id).to_uppercase();
        if let Some(n) = replies.get(id).filter(|_| !said.iter().any(|(s, _)| *s == short)) { said.push((short, *n)); }
    }
    geniuz::dig::answered_line(&said)
}

/// `recall --thread ID` (search feature 6): the whole thread, oldest first,
/// in the same line shape as every other answer, closed by its scope.
fn recall_thread(
    db: &db::DatabaseManager, id: &str, window: &geniuz::window::Window,
    limit: usize, full: bool, json: bool,
) -> Result<String, String> {
    let mut thread = db.thread_in(id, window, limit)?;
    if full {
        for e in &mut thread.entries {
            e.content = db.get_full_content(&e.memory_uuid).ok().flatten();
        }
    }
    db.mark_images(&mut thread.entries);
    // A thread shows its replies itself, unless some of it is left out.
    if thread.entries.len() < thread.total || !window.is_all() {
        db.mark_replies(&mut thread.entries);
    }
    let label = format!("thread {} · root {}", id.trim().to_uppercase(), short8(&thread.root));
    let shown = if thread.entries.len() < thread.total {
        format!("oldest {} shown", thread.entries.len())
    } else {
        "oldest first".to_string()
    };
    // The root's ID comes from the folder's file, so this line is shown as the others are.
    let scope = on_screen(&geniuz::window::scope_line(Some(&label), thread.total, window, &shown));

    if json {
        let folder = folder_id(db);
        let data: Vec<serde_json::Value> = thread.entries.iter().map(|e| memory_json(e, folder.as_deref())).collect();
        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "ok": true, "action": "thread", "root": short8(&thread.root),
            "total": thread.total, "count": data.len(), "memories": data,
            "searched": { "thread": id, "since": window.since_label, "until": window.until_label, "from_utc": window.applied_utc().0, "before_utc": window.applied_utc().1 },
        })).unwrap());
    }

    if thread.entries.is_empty() {
        return Ok(format!("No memories in that thread inside the window.\n{scope}"));
    }
    let mut lines = Vec::new();
    for e in &thread.entries {
        let parent = e.parent_uuid.as_deref()
            .map(|p| format!(" <- {}", short8(p))).unwrap_or_default();
        let mark = if e.content.is_some() { e.image_mark_opened() } else { e.image_mark() };
        lines.push(on_screen(&format!("{} | {} | {}{}{}", short8(&e.memory_uuid), shorten_ts(&e.created_at), geniuz::gist::one_line(&e.gist), parent, e.reply_mark() + &mark)));
        if let Some(ref content) = e.content {
            for line in content.lines() {
                lines.push(format!("           {}", on_screen(line)));
            }
            lines.push(String::new());
        }
    }
    lines.extend(db.harvest(&thread.entries, "").lines());
    lines.push(scope);
    Ok(lines.join("\n"))
}

/// The scope line for a CLI answer (search feature 5). A count that cannot
/// be read is left out rather than guessed.
fn scope_text(db: &db::DatabaseManager, window: &geniuz::window::Window, mode: &str) -> String {
    match db.count_in(window) {
        Ok(n) => geniuz::window::scope_line(None, n, window, mode),
        Err(_) => format!("searched: {} · {mode}",
            if window.is_all() { "all time".to_string() } else { window.describe() }),
    }
}

/// One memory as every `--json` output gives it. `folder` is its folder's 8-character
/// ID, when known. A field is there only when it has something to say: `parent` for a
/// reply, `replies` when others answer it, `images` when it shows some, `score` from a search by meaning, `content`
/// when its words were asked for, and `images_unavailable` beside its words when an
/// image it showed is gone. The fields added in 5.3 are always there, null when there
/// is nothing: the full IDs, the time in universal time, and the address.
fn memory_json(e: &db::MemoryEntry, folder: Option<&str>) -> serde_json::Value {
    let parent = e.parent_uuid.as_deref().filter(|p| !p.eq_ignore_ascii_case(&e.memory_uuid));
    let mut v = serde_json::json!({
        "uuid": short8(&e.memory_uuid), "gist": e.gist, "created_at": e.created_at,
        "memory_uuid": e.memory_uuid,
        "parent_uuid": parent,
        "created_utc": geniuz::window::utc_rfc3339(&e.created_at),
        "address": folder.map(|f| format!("{}:{}", f, short8(&e.memory_uuid).to_uppercase())),
    });
    if let Some(ref p) = e.parent_uuid { v["parent"] = serde_json::json!(short8(p)); }
    if !e.images.is_empty() { v["images"] = serde_json::json!(e.images); }
    if let Some(s) = e.score { v["score"] = serde_json::json!(format!("{:.3}", s)); }
    if let Some(ref c) = e.content { v["content"] = serde_json::json!(c); }
    if e.replies > 0 { v["replies"] = serde_json::json!(e.replies); }
    if e.images_unavailable > 0 && e.content.is_some() { v["images_unavailable"] = serde_json::json!(e.images_unavailable); }
    v
}

/// What stands under a memory that has been answered, where it is opened alone: the
/// newest answer, by its address. It may put the memory right, and the memory can't say so.
fn newest_reply_line(db: &db::DatabaseManager, r: &db::MemoryEntry) -> String {
    let id = short8(&r.memory_uuid).to_uppercase();
    let address = folder_id(db).map_or(id.clone(), |f| format!("{}:{}", f, id));
    format!("newest reply: {} | {} | {}{}", address, shorten_ts(&r.created_at), geniuz::gist::one_line(&r.gist), r.reply_mark())
}

/// What stands under that where the thread went on below it: the direct reply isn't the last
/// word then, and what was asked for may have been done two replies further on.
fn further_on_line(db: &db::DatabaseManager, memory_uuid: &str) -> Option<String> {
    let (n, last) = db.further_on(memory_uuid).ok().flatten()?;
    let id = short8(&last.memory_uuid).to_uppercase();
    let address = folder_id(db).map_or(id.clone(), |f| format!("{}:{}", f, id));
    Some(format!("further on in this thread: {} more, the last {} | {} | {}", n, address, shorten_ts(&last.created_at), geniuz::gist::one_line(&last.gist)))
}

/// The 8-character ID of the folder `db` is, which starts each of its addresses. None
/// for a file that has no folder ID.
fn folder_id(db: &db::DatabaseManager) -> Option<String> {
    db.address("").split_once(':').map(|(f, _)| f.to_string())
}

fn scope_json(db: &db::DatabaseManager, window: &geniuz::window::Window, mode: &str) -> serde_json::Value {
    serde_json::json!({
        "memories": db.count_in(window).ok(),
        "since": window.since_label, "until": window.until_label,
        "mode": mode,
        "from_utc": window.applied_utc().0, "before_utc": window.applied_utc().1,
    })
}

/// Said of an answer that went by words because the model isn't here: what would bring it.
/// A search on the command line doesn't fetch it, and a keep doesn't try again soon after a
/// try that failed.
fn no_model_yet() -> String {
    use geniuz::embedding;
    if embedding::nowhere_for_the_model() {
        return "(This went by words alone: the search model isn't on this computer, and the folder it belongs in can't be written to.)".to_string();
    }
    let what = if embedding::another_is_fetching() {
        "It is being fetched now."
    } else if embedding::fetch_failed_lately() {
        "It couldn't be fetched a short while ago; a later keep tries again, or 'geniuz backfill' does now."
    } else {
        "The next keep brings it, or 'geniuz backfill' does now."
    };
    format!("(This went by words alone: the search model isn't on this computer yet. {what})")
}

/// `recall --all`: every folder, merged, each result labelled with its address.
/// `action` names the command in --json: `recent` reads every folder too, where there
/// is no first folder, and its output keeps its own name.
fn recall_all(
    query: Option<&str>, full: bool,
    window: &geniuz::window::Window, limit: usize, json: bool, action: &str,
) -> Result<String, String> {
    use geniuz::folders::{search_across, Registry, Search};
    let reg = Registry::from_env();
    let backend = match query {
        Some(q) => geniuz::embedding::search_backend(q).ok(),
        _ => None,
    };
    let (search, mut mode) = match query {
        None => (Search::Recent, "recent".to_string()),
        Some(q) if backend.is_none() => (Search::Keyword(q), format!("keyword \"{q}\"")),
        Some(q) => (Search::Semantic(q, backend.as_deref()), geniuz::dig::semantic_mode(q)),
    };
    let found = search_across(&reg, &search, window, limit);
    if let (Some(q), true) = (query, found.by_words) {
        mode = format!("keyword \"{q}\"");
    }
    let no_model = mode.starts_with("keyword ") && geniuz::embedding::waiting_for_model();
    let content = |hit: &geniuz::folders::Hit| -> Option<String> {
        if !full { return None; }
        db::DatabaseManager::open_existing(&hit.folder.db_path.to_string_lossy()).ok()?
            .get_full_content(&hit.entry.memory_uuid).ok().flatten()
    };

    if json {
        let data: Vec<_> = found.hits.iter().map(|h| {
            let mut e = h.entry.clone();
            e.content = content(h);
            let mut v = memory_json(&e, Some(&h.folder.short_id()));
            // Across folders a memory has always been named by its address, with the
            // folder's name beside it, and not by a short ID and parent.
            if let Some(m) = v.as_object_mut() {
                m.remove("uuid");
                m.remove("parent");
            }
            v["folder"] = serde_json::json!(h.folder.name);
            v
        }).collect();
        let mut out = serde_json::json!({
            "ok": true, "action": action, "count": data.len(), "memories": data,
            "searched": {
                "folders": found.searched, "memories": found.memories, "mode": mode, "since": window.since_label, "until": window.until_label,
                "from_utc": window.applied_utc().0, "before_utc": window.applied_utc().1,
            },
            "skipped": found.skipped, "folders_archived": found.archived,
            "folders_not_searched": found.not_searched.iter().map(|(folder, reason)| serde_json::json!({ "folder": folder, "reason": reason })).collect::<Vec<_>>(),
        });
        if found.none_close && !found.hits.is_empty() { out["none_close"] = serde_json::json!(true); }
        return serde_json::to_string_pretty(&out).map_err(|e| e.to_string());
    }

    let mut lines = Vec::new();
    for h in &found.hits {
        let score = h.entry.score.map(|s| format!(" ({:.3})", s)).unwrap_or_default();
        let words = content(h);
        let mark = if words.is_some() { h.entry.image_mark_opened() } else { h.entry.image_mark() };
        lines.push(on_screen(&format!("{} | {} | {} | {}{}{}", h.address(), h.folder.name, shorten_ts(&h.entry.created_at), geniuz::gist::one_line(&h.entry.gist), score, h.entry.reply_mark() + &mark)));
        if let Some(c) = words {
            lines.extend(c.lines().map(|l| format!("           {}", on_screen(l))));
            lines.push(String::new());
        }
    }
    if found.hits.is_empty() {
        lines.push("No memories found.".to_string());
    } else if found.none_close {
        lines.push(db::Searched::none_close_line(&found.hits.iter().map(|h| &h.entry).collect::<Vec<_>>()));
    }
    if no_model {
        lines.push(no_model_yet());
    }
    if !found.skipped.is_empty() {
        lines.push(format!("Couldn't read: {}", found.skipped.join(", ")));
    }
    // A path comes from a directory's name, which whoever made it chose, as --grep's
    // lines are shown.
    lines.extend(mcp::not_searched_lines(&found.not_searched).iter().map(|l| on_screen(l)));
    let mut scope = format!("searched: {} · {} · {}", geniuz::dig::count(found.searched, "folder", "folders"), geniuz::dig::count(found.memories, "memory", "memories"), mode);
    // A window goes at the end, where a script that reads this line's parts by
    // position doesn't meet it, so a bounded listing doesn't read as one of all time.
    if !window.is_all() {
        scope.push_str(&format!(" · {}", window.describe()));
    }
    scope.push_str(&geniuz::folders::archived_left_out(found.archived));
    lines.push(scope);
    // Nothing to read at all: the way to make somewhere, as every other command says.
    if found.searched == 0 && reg.scan().is_empty() {
        lines.push(NO_FOLDERS_YET.to_string());
    }
    Ok(lines.join("\n"))
}

/// What `recall --count` found: the number, its closing line for standard error, and
/// what couldn't be counted, which fails the command (said on standard error).
struct Counted {
    out: String,
    scope: Option<String>,
    missing: Option<String>,
}

/// What `recall --count` says to a query: no number would be true.
const COUNT_NO_QUERY: &str = "A search by meaning ranks every memory, so it has no count: --grep counts the memories that hold the words.";

/// `recall --count` in one folder: the memories in the window, those of them holding
/// every --grep term, or those of the thread inside the window.
fn recall_count(
    db: &db::DatabaseManager, grep: &[String], thread: Option<&str>,
    window: &geniuz::window::Window, json: bool,
) -> Result<Counted, String> {
    let terms = if grep.is_empty() { None } else { Some(geniuz::dig::Terms::parse(grep)?) };
    // The pool counted from: the thread inside the window, or the whole window.
    let (label, pool) = match thread {
        Some(id) => {
            let t = db.thread_in(id, window, 0)?;
            (Some(format!("thread {} · root {}", id.trim().to_uppercase(), short8(&t.root))), t.total)
        }
        None => (None, db.count_in(window)?),
    };
    let (n, mode) = match &terms {
        Some(terms) => {
            let dig = db.grep_in(terms, window, thread, 0)?;
            let mode = format!("{} · {} in {}", terms.describe(),
                geniuz::dig::count(dig.lines, "line", "lines"), geniuz::dig::count(dig.memories, "memory", "memories"));
            (dig.memories, mode)
        }
        None => (pool, "count".to_string()),
    };
    if json {
        let (from_utc, before_utc) = window.applied_utc();
        let mut searched = serde_json::json!({
            "memories": pool, "since": window.since_label, "until": window.until_label,
            "mode": mode, "from_utc": from_utc, "before_utc": before_utc,
        });
        if let Some(id) = thread { searched["thread"] = serde_json::json!(id); }
        let out = serde_json::json!({ "ok": true, "action": "count", "count": n, "searched": searched });
        return Ok(Counted { out: serde_json::to_string_pretty(&out).unwrap(), scope: None, missing: None });
    }
    let scope = geniuz::window::scope_line(label.as_deref(), pool, window, &mode);
    Ok(Counted { out: n.to_string(), scope: Some(scope), missing: None })
}

/// `recall --all --count`: the sum across every folder, and each folder's own. A folder
/// that couldn't be counted is named, and fails the count.
fn recall_count_all(grep: &[String], window: &geniuz::window::Window, json: bool) -> Result<Counted, String> {
    let terms = if grep.is_empty() { None } else { Some(geniuz::dig::Terms::parse(grep)?) };
    let reg = geniuz::folders::Registry::from_env();
    let (scan, archived) = (reg.scan(), reg.archived().len());
    let not_searched = geniuz::folders::not_searched(&scan);
    let (mut total, mut pool, mut folders, mut skipped) = (0, 0, Vec::new(), Vec::new());
    for f in scan.folders {
        let found = db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()).and_then(|db| {
            let in_window = db.count_in(window)?;
            let n = match &terms {
                Some(terms) => db.grep_in(terms, window, None, 0)?.memories,
                None => in_window,
            };
            Ok((n, in_window))
        });
        match found {
            Ok((n, in_window)) => {
                total += n;
                pool += in_window;
                folders.push(serde_json::json!({ "id": f.short_id(), "name": f.name, "count": n }));
            }
            Err(_) => skipped.push(f.name),
        }
    }
    let mode = terms.as_ref().map_or("count".to_string(), |t| t.describe());
    let missing = if skipped.is_empty() && not_searched.is_empty() {
        None
    } else {
        let mut lines = Vec::new();
        if !skipped.is_empty() {
            lines.push(format!("Couldn't read: {}", skipped.join(", ")));
        }
        lines.extend(mcp::not_searched_lines(&not_searched));
        lines.push("The count leaves them out.".to_string());
        Some(lines.join("\n"))
    };
    if json {
        let (from_utc, before_utc) = window.applied_utc();
        let out = serde_json::json!({
            "ok": missing.is_none(), "action": "count", "count": total,
            "searched": {
                "folders": folders.len(), "memories": pool, "mode": mode, "since": window.since_label, "until": window.until_label,
                "from_utc": from_utc, "before_utc": before_utc,
            },
            "folders": folders,
            "skipped": skipped, "folders_archived": archived,
            "folders_not_searched": not_searched.iter().map(|(folder, reason)| serde_json::json!({ "folder": folder, "reason": reason })).collect::<Vec<_>>(),
        });
        return Ok(Counted { out: serde_json::to_string_pretty(&out).unwrap(), scope: None, missing });
    }
    let mut scope = format!("searched: {} · {} · {}", geniuz::dig::count(folders.len(), "folder", "folders"), geniuz::dig::count(pool, "memory", "memories"), mode);
    if !window.is_all() {
        scope.push_str(&format!(" · {}", window.describe()));
    }
    scope.push_str(&geniuz::folders::archived_left_out(archived));
    Ok(Counted { out: total.to_string(), scope: Some(scope), missing })
}

/// Give what `recall --count` found: the number (or the JSON) on standard output, then
/// the closing line on standard error, and fail if anything couldn't be counted.
fn print_count(c: Counted) -> Result<String, String> {
    let json = c.scope.is_none();
    println!("{}", if json { say_what_was_read(c.out, true) } else { c.out });
    if let Some(scope) = c.scope {
        // It repeats the terms and the thread as they were typed.
        eprintln!("{}", say_what_was_read(on_screen(&scope), false));
    }
    match c.missing {
        Some(why) => Err(why),
        None => Ok(String::new()),
    }
}

pub fn shorten_ts(ts: &str) -> String {
    use chrono::{DateTime, NaiveDateTime, Utc, Local};

    // The store stamps UTC as "2026-04-18 22:34:01" (db::NOW_UTC).
    // NaiveDateTime::parse_from_str treats it as unzoned, so we attach UTC
    // explicitly before converting to Local.
    if let Ok(naive) = NaiveDateTime::parse_from_str(ts, "%Y-%m-%d %H:%M:%S") {
        let utc: DateTime<Utc> = DateTime::from_naive_utc_and_offset(naive, Utc);
        return utc.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string();
    }
    // Fallback: no timezone conversion possible; keep the old truncation behavior,
    // by characters: a time read from a file written elsewhere can hold anything.
    ts.chars().take(16).collect()
}

/// The `--folder` a printed command needs to reach the same folder again. None when no
/// folder was named, since the same lookup finds it again; the name as typed when
/// every shell reads it as one plain word; otherwise the folder's 8-character ID.
fn folder_flag_for(named: Option<&str>, short_id: impl FnOnce() -> Option<String>) -> String {
    let Some(name) = named else { return String::new() };
    let plain = name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if plain {
        return format!("--folder {name} ");
    }
    format!("--folder {} ", short_id().unwrap_or_else(|| "NAME".to_string()))
}

/// A file's path as a printed command needs it: as typed when every shell reads it as
/// one plain word; in double quotes when it holds nothing that a POSIX shell, cmd.exe or
/// PowerShell reads differently there (a space or an apostrophe is fine); otherwise
/// `FILE`, to be put in by hand.
fn file_word_for(path: &str) -> String {
    let plain = path.starts_with(|c: char| c.is_ascii_alphanumeric() || "._/".contains(c))
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c));
    if plain {
        return path.to_string();
    }
    let quotable = path.starts_with(|c: char| c != '-')
        && !path.ends_with('\\')
        && !path.contains("\\\\")
        && !path.contains(['"', '$', '`', '%', '!'])
        && on_screen(path) == path;
    if quotable { format!("\"{path}\"") } else { "FILE".to_string() }
}

/// The skill, carrying the version of the binary that prints it, so an agent can tell
/// when its instructions are older than its tool. Stamped here, never typed by hand.
fn skill_text() -> String {
    include_str!("../skills/SKILL.md").replace("{{GENIUZ_VERSION}}", env!("CARGO_PKG_VERSION"))
}

// Prose-format allowlist. Non-prose files (CSS, HTML, JS, binaries) produce
// noisy embeddings that pollute semantic recall across the whole store.
// The embedding model is trained on paraphrase similarity for natural language,
// not content-type classification — so our only honest gate is extension-based.
// --force bypasses the check for users who know what they're doing.
const PROSE_EXTENSIONS: &[&str] = &["md", "markdown", "txt", "rst", "org"];
fn is_prose_ext(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| PROSE_EXTENSIONS.iter().any(|p| p.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// What `capture` finds among the paths it was given.
#[derive(Default)]
struct CaptureFound {
    /// The files it reads.
    files: Vec<PathBuf>,
    /// Files it refuses, for their extension.
    rejected: Vec<PathBuf>,
    /// Subfolders it does not read.
    subdirs: Vec<PathBuf>,
    /// Links found in a directory, which it does not follow.
    links: Vec<PathBuf>,
    /// Paths given that it could not find or read, or that were named and refused for
    /// their extension, each with why.
    missing: Vec<(PathBuf, String)>,
}

/// The files `capture` reads from the paths it was given, and what it leaves out.
fn capture_find(paths: &[String], force: bool) -> CaptureFound {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut rejected: Vec<PathBuf> = Vec::new();
    // A directory is read one level deep: memories can't be removed, so a whole
    // tree is never taken in by accident. Subfolders are named, not passed over,
    // except hidden ones (.git, .obsidian), which are tool state, not documents.
    let mut subdirs: Vec<PathBuf> = Vec::new();
    let mut missing: Vec<(PathBuf, String)> = Vec::new();
    let mut links: Vec<PathBuf> = Vec::new();
    for p in paths {
        let path = PathBuf::from(p);
        if path.is_dir() {
            match std::fs::read_dir(&path) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let ep = entry.path();
                        // A link is not followed: it can lead out of the directory (a
                        // cloned repository can hold one to a file of secrets), and what
                        // is kept can't be removed. Named on its own, it is read.
                        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                            links.push(ep);
                        } else if ep.is_dir() {
                            if !entry.file_name().to_string_lossy().starts_with('.') {
                                subdirs.push(ep);
                            }
                        } else if ep.is_file() {
                            if force || is_prose_ext(&ep) {
                                files.push(ep);
                            } else {
                                rejected.push(ep);
                            }
                        }
                    }
                }
                Err(e) => {
                    eprintln!("[capture] Failed to read directory {}: {}", path.display(), e);
                    missing.push((path, format!("couldn't read the directory: {}", e)));
                }
            }
        } else if path.is_file() {
            if force || is_prose_ext(&path) {
                files.push(path);
            } else {
                // Named on its own, it was asked for: not capturing it fails the
                // capture, as a path not found does.
                missing.push((path.clone(), "refused for its extension (--force captures it)".to_string()));
                rejected.push(path);
            }
        } else {
            eprintln!("[capture] Not found: {}", path.display());
            missing.push((path, "not found".to_string()));
        }
    }
    // A file named and also found in its directory is kept once, whichever way each
    // was spelled (./a.md and a.md, or a full path and a relative one).
    files.sort();
    files.dedup();
    let mut seen = std::collections::HashSet::new();
    files.retain(|f| seen.insert(std::fs::canonicalize(f).unwrap_or_else(|_| f.clone())));
    subdirs.sort();
    links.sort();
    CaptureFound { files, rejected, subdirs, links, missing }
}

/// Stands in for a search model that couldn't load: each memory is kept without its
/// meaning, as keep keeps it, and found by its words.
struct WithoutMeaning(String);
impl geniuz::embedding::EmbeddingBackend for WithoutMeaning {
    fn embed(&self, _text: &str) -> Result<Vec<f32>, String> { Err(self.0.clone()) }
    fn name(&self) -> &str { "none" }
}

/// Keep each file in `db`, as `capture` does once the files are found, with the
/// search model `load` gives. `missing` are the paths given that weren't found.
/// Anything not kept fails the capture, so a script notices, and is named: what was
/// kept stays kept, so only those files are to be captured again.
fn capture_files(
    db: &db::DatabaseManager, files: &[PathBuf], missing: &[(PathBuf, String)], split: bool, prefix: &str,
    load: fn() -> Result<Box<dyn geniuz::embedding::EmbeddingBackend>, String>,
) -> Result<String, String> {
    // A write never fails just because the search model is unavailable: keep says so
    // and keeps, and so does capture, once rather than for every file.
    let (backend, loaded): (Box<dyn geniuz::embedding::EmbeddingBackend>, bool) = match load() {
        Ok(b) => (b, true),
        Err(e) => {
            eprintln!("[capture] {}. Each file is still kept, and found by its words.", e);
            (Box::new(WithoutMeaning(e)), false)
        }
    };
    let mut created = 0usize;
    // Kept without their meaning, for whatever reason: only then is a backfill of use,
    // and not when a model that loaded refused them, since it would refuse it too.
    let mut unembedded = 0usize;
    let mut refused: Option<String> = None;
    let mut note = |r: &db::KeepResult| if !r.embedded {
        unembedded += 1;
        if loaded && refused.is_none() { refused = r.why_not_embedded.clone(); }
    };
    let mut errors = 0usize;
    let mut not_captured: Vec<(PathBuf, String)> = missing.to_vec();
    // A file kept whole whose sections were not all kept: how many weren't, of how many, and why.
    let mut in_part: Vec<(PathBuf, usize, usize, String)> = Vec::new();

    for file_path in files {
        // The file of the folder being kept in, or the index beside it, by any name:
        // opening it and closing it again would give up SQLite's locks on that folder,
        // and the files after it would be kept without them.
        if geniuz::folders::is_a_folders_own_file(file_path, std::path::Path::new(&db.db_path)) {
            let why = "it is part of the folder being kept in, not a file to capture";
            eprintln!("[capture] Not read: {}: {}", file_path.display(), why);
            errors += 1;
            not_captured.push((file_path.clone(), why.to_string()));
            continue;
        }
        let content = match std::fs::read_to_string(file_path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[capture] Failed to read {}: {}", file_path.display(), e);
                errors += 1;
                not_captured.push((file_path.clone(), e.to_string()));
                continue;
            }
        };
        let content = content.trim();
        if content.is_empty() {
            eprintln!("[capture] Nothing to keep in {}: it is empty", file_path.display());
            continue;
        }

        let filename = file_path.file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown".to_string());

        if split {
            let mut sections = adapter::split_sections(content);
            // One section or none is the whole file again: it is kept once, not twice.
            if sections.len() < 2 {
                eprintln!("[capture] {} has no sections to split: kept whole", file_path.display());
                sections.clear();
            }
            let root_gist = format!("{}capture: {}", prefix, filename);
            let root_uuid = match db.keep_with_backend(content, &root_gist, None, Some(backend.as_ref())) {
                Ok(result) => {
                    created += 1;
                    note(&result);
                    result.uuid
                }
                Err(e) => {
                    eprintln!("[capture] Failed to keep {}: {}", file_path.display(), e);
                    errors += 1;
                    not_captured.push((file_path.clone(), e));
                    continue;
                }
            };
            let mut sections_failed: Vec<String> = Vec::new();
            for (i, section) in sections.iter().enumerate() {
                let gist = match &section.header {
                    Some(h) => format!("{}capture: {}: {}", prefix, filename, h),
                    None => format!("{}capture: {} (section {})", prefix, filename, i + 1),
                };
                match db.keep_with_backend(&section.content, &gist, Some(&root_uuid), Some(backend.as_ref())) {
                    Ok(r) => { created += 1; note(&r); }
                    Err(e) => {
                        eprintln!("[capture] Failed to keep {}, section {}: {}", file_path.display(), i + 1, e);
                        errors += 1;
                        sections_failed.push(e);
                    }
                }
            }
            if let Some(why) = sections_failed.first() {
                in_part.push((file_path.clone(), sections_failed.len(), sections.len(), why.clone()));
            }
        } else {
            let gist = format!("{}capture: {}", prefix, filename);
            match db.keep_with_backend(content, &gist, None, Some(backend.as_ref())) {
                Ok(r) => { created += 1; note(&r); }
                Err(e) => {
                    eprintln!("[capture] Failed to keep {}: {}", file_path.display(), e);
                    errors += 1;
                    not_captured.push((file_path.clone(), e));
                }
            }
        }
    }

    let complete = not_captured.is_empty() && in_part.is_empty();
    let mut lines = vec![
        format!("\n{} Captured: {} memories from {} file(s)", if complete { "✅" } else { "⚠️ " }, created, files.len()),
    ];
    if errors > 0 {
        lines.push(format!("⚠️  {} errors (see above)", errors));
    }
    // No backfill is advised where the engine can't run it, as keep says.
    if unembedded > 0 {
        lines.push(match (&refused, geniuz::embedding::meaning_cannot_run()) {
            (Some(why), _) => format!("Found by their words: the search model didn't embed them: {}.", why),
            (None, Some(_)) => "Found by their words: the built-in search model isn't running on this computer ('geniuz status' says why).".to_string(),
            (None, None) if geniuz::embedding::waiting_for_model() => "Found by their words for now, and by meaning once the search model is on this computer.".to_string(),
            (None, None) => "Found by their words for now: later searches in this folder embed them, or 'geniuz backfill' now.".to_string(),
        });
    }
    if complete {
        return Ok(lines.join("\n"));
    }
    if !not_captured.is_empty() {
        lines.push("Not captured:".to_string());
        lines.extend(not_captured.iter().map(|(p, why)| format!("  {}: {}", p.display(), why)));
    }
    if !in_part.is_empty() {
        lines.push("Captured in part:".to_string());
        lines.extend(in_part.iter().map(|(p, failed, of, why)| format!("  {}: {} of {} sections not kept ({})", p.display(), failed, of, why)));
    }
    Err(lines.join("\n"))
}

/// Put this on standard output now. What was said stands whatever comes after, and a
/// reader that has gone away ends nothing: the memory it told of is kept.
fn say(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// Fetch the search model once what was asked for is done and said, and give the
/// memories waiting in `db` their vectors. Everything here goes to standard error, and
/// none of it can fail the command. Not tried when another of Geniuz's programs is
/// fetching it, nor soon after a try that failed: those memories get their vectors from
/// a later search.
///
/// Where the model can't be had, a service may stand in: it is sent the memory `just`
/// kept, as every keep after this one is, and none kept before.
fn fetch_model_after(
    db: &db::DatabaseManager, just: Option<(&mut db::KeepResult, &str, &str)>,
    fetching: fn() -> Result<Box<dyn geniuz::embedding::EmbeddingBackend>, String>,
) {
    use geniuz::embedding;
    if embedding::another_is_fetching() || embedding::fetch_failed_lately() {
        return;
    }
    eprintln!("[geniuz] Fetching the search model now, once (about 127 MB). What was kept is safe: stopping this loses nothing.");
    match fetching() {
        Ok(backend) if backend.name() == embedding::SERVICE => {
            let embedded = just.is_some_and(|(kept, content, gist)| { db.embed_kept(kept, content, gist, Some(backend.as_ref())); kept.embedded });
            eprintln!("[geniuz] The search model couldn't be fetched. The embedding service is used in its place{}. A later keep tries again.",
                if embedded { ", and has embedded this" } else { "" });
        }
        Ok(backend) => db.fill_in(backend.as_ref(), std::time::Duration::from_secs(10)),
        Err(e) => eprintln!("[geniuz] The search model couldn't be fetched: {}. A later keep tries again.", e.trim_end_matches('.')),
    }
}

/// What `backfill --all` says of what it did.
fn backfill_all_text(report: geniuz::folders::BackfillReport) -> Result<String, String> {
    let mut lines: Vec<String> = report.done.iter().map(|d| format!(
        "[backfill] {}: {} memories, {} gists{}", d.name, d.bodies, d.gists,
        if d.failed > 0 { format!(", {} failed", d.failed) } else { String::new() }
    )).collect();
    // A folder whose memories failed is not done either, and is said with its reason.
    let failed: Vec<String> = report.done.iter().filter(|d| d.failed > 0).map(|d| format!(
        "  {}: {} failed: {}", d.name, d.failed, d.why.as_deref().unwrap_or("no reason was given")
    )).collect();
    if report.skipped.is_empty() && failed.is_empty() {
        if lines.is_empty() {
            return Ok("All memories cached.".to_string());
        }
        return Ok(lines.join("\n"));
    }
    // Some folders were not read or not finished: never "all cached", and an error,
    // so a script notices.
    lines.push("[backfill] Not done:".to_string());
    lines.extend(report.skipped.iter().map(|(name, why)| format!("  {}: {}", name, why)));
    lines.extend(failed);
    Err(lines.join("\n"))
}

/// `backfill` in one folder, with the search model `load` gives.
fn backfill_folder(
    db: &db::DatabaseManager, load: fn() -> Result<Box<dyn geniuz::embedding::EmbeddingBackend>, String>,
) -> Result<String, String> {
    let todo = db.unembedded_memories()?.len() + db.ungisted_memories()?.len();
    if todo == 0 {
        // Nothing lacks a vector, as in a folder brought from another computer, but a
        // search here still needs the model to read its question.
        if geniuz::embedding::waiting_for_model() {
            load()?;
        }
        return Ok("All memories cached.".to_string());
    }
    println!("[backfill] {} to embed...", todo);
    let mut loaded: Option<std::rc::Rc<dyn geniuz::embedding::EmbeddingBackend>> = None;
    let mut backend = || -> Result<std::rc::Rc<dyn geniuz::embedding::EmbeddingBackend>, String> {
        if let Some(b) = &loaded { return Ok(b.clone()); }
        let b: std::rc::Rc<dyn geniuz::embedding::EmbeddingBackend> = std::rc::Rc::from(load()?);
        loaded = Some(b.clone());
        Ok(b)
    };
    let (bodies, gists, failed, why) = db.backfill_with_reason(&mut backend)?;
    let done = format!("[backfill] Done. {} memories and {} gists cached, {} failed.", bodies, gists, failed);
    // Anything not made fails the backfill, so a script notices, with the reason.
    match why {
        Some(why) if failed > 0 => Err(format!("{}\n[backfill] Why the first one failed: {}", done, why)),
        _ => Ok(done),
    }
}

/// What search by meaning can do in a folder: `cannot_run` where the engine can't run
/// on this computer, `empty` with nothing to search, `partial` while some memories
/// have no vector yet, else `ready`.
fn meaning_state(memories: usize, not_yet: Option<usize>, cannot_run: bool) -> &'static str {
    if cannot_run {
        "cannot_run"
    } else if memories == 0 {
        "empty"
    } else if not_yet != Some(0) {
        "partial"
    } else {
        "ready"
    }
}

/// `status --json`: the fields it had (`memories`, `searchable_by_meaning`, `data_dir`),
/// the folder itself, and its facts. `folder` is its identity and path; an explicit
/// database file outside the folders has no identity, and gives nulls but the path.
/// Every number is the facts' own, read in one transaction: counted at another moment,
/// a keep landing in between would leave `memories` and `index` disagreeing. `vectors`
/// (every vector in the file) stands in only where the facts couldn't count them.
fn status_json(
    path: &std::path::Path, vectors: usize, home: &std::path::Path,
    facts: &db::Facts, cannot_run: Option<String>,
) -> serde_json::Value {
    let me = geniuz::folders::identity_at(path);
    let memories = facts.memories;
    let not_yet = facts.by_meaning.map(|n| memories.saturating_sub(n));
    let mut v = serde_json::json!({
        "folder": {
            "id": me.as_ref().map(|f| f.short_id()),
            "uuid": me.as_ref().map(|f| f.uuid.clone()),
            "name": me.as_ref().map(|f| f.name.clone()),
            "path": path,
            "created": me.as_ref().map(|f| f.created.clone()).filter(|c| !c.is_empty()),
        },
        "memories": memories,
        "searchable_by_meaning": facts.by_meaning.unwrap_or(vectors),
        "data_dir": home,
        "index": { "by_meaning": facts.by_meaning, "not_yet": not_yet, "gists": facts.gists },
        "images": { "count": facts.images, "bytes": facts.image_bytes, "withdrawn": facts.images_withdrawn },
        "threads": {
            "started": facts.started, "replies": facts.replies, "alone": facts.alone,
            "parent_missing": facts.parent_missing,
        },
        "search_by_meaning": meaning_state(memories, not_yet, cannot_run.is_some()),
    });
    if let Some(why) = cannot_run {
        v["reason"] = serde_json::json!(why);
    }
    v
}

/// `status` with several folders and none chosen: what they hold together. In the JSON
/// `folder` is null, so a script that wants one folder's numbers can't take these for them.
fn status_of_all(json: bool, passed_over: &[(PathBuf, &'static str)]) -> Result<String, String> {
    let scan = geniuz::folders::Registry::from_env().scan();
    let mut left = geniuz::folders::not_searched(&scan);
    let (mut memories, mut by_meaning, mut read) = (0usize, 0usize, 0usize);
    for f in &scan.folders {
        match f.searchable() {
            Ok((n, found)) => { memories += n; by_meaning += found; read += 1; }
            Err(why) => left.push((f.name.clone(), why)),
        }
    }
    let home = geniuz::data_dir();
    let home = std::path::absolute(&home).unwrap_or(home);
    let cannot_run = geniuz::embedding::meaning_cannot_run();
    if json {
        let mut v = serde_json::json!({
            "folder": null,
            "folders": read,
            "folders_not_counted": left.iter().map(|(folder, reason)| serde_json::json!({ "folder": folder, "reason": reason })).collect::<Vec<_>>(),
            // Under a name of their own: `memories` and `index` are one folder's, and a script
            // that reads them must not be given the sum of all of them (up to 5.5.0 this
            // answered for the first folder, or not at all).
            "all_folders": {
                "memories": memories, "searchable_by_meaning": by_meaning,
                "index": { "by_meaning": by_meaning, "not_yet": memories - by_meaning },
            },
            "data_dir": home,
            "search_by_meaning": meaning_state(memories, Some(memories - by_meaning), cannot_run.is_some()),
        });
        if let Some(why) = cannot_run {
            v["reason"] = serde_json::json!(why);
        }
        if !passed_over.is_empty() {
            v["passed_over"] = passed_over.iter()
                .map(|(file, why)| serde_json::json!({ "path": file.display().to_string(), "reason": why })).collect();
        }
        return Ok(serde_json::to_string_pretty(&v).unwrap());
    }
    let mut lines = vec![
        format!("Folders: {read}"),
        format!("Memories: {memories}, in all the folders together"),
        format!("Searchable by meaning: {by_meaning} of {memories}"),
    ];
    lines.extend(geniuz::folders::left_out(&left).iter().map(|l| on_screen(l)));
    lines.extend(passed_over.iter().map(passed_over_line));
    if let geniuz::private::Found::OpenByChoice(note) | geniuz::private::Found::StillOpen(note) = geniuz::private::data_dir() {
        lines.push(format!("Note: {}", note));
    }
    if let Some(why) = cannot_run {
        lines.push(why);
        lines.push("Keeping, recent memories and word search work as before.".to_string());
    } else if by_meaning < memories {
        lines.push("Run 'geniuz backfill --all' to make the rest searchable by meaning.".to_string());
    } else if memories > 0 {
        lines.push("Search by meaning: ready".to_string());
    }
    lines.push(format!("Data directory: {}", home.display()));
    lines.push("One folder: geniuz status --folder NAME".to_string());
    Ok(lines.join("\n"))
}

/// The line `status` ends with: how the folder's memories fall into threads.
fn threads_line(f: &db::Facts) -> String {
    let mut line = format!(
        "Threads: {} with replies, holding {}; {}",
        f.started,
        if f.replies == 1 { "1 reply".to_string() } else { format!("{} replies", f.replies) },
        if f.alone == 1 { "1 memory stands alone".to_string() } else { format!("{} memories stand alone", f.alone) },
    );
    match f.parent_missing {
        0 => {}
        1 => line.push_str(" · 1 names a parent that is not here"),
        n => line.push_str(&format!(" · {} name a parent that is not here", n)),
    }
    line
}

/// What a command that names no folder is told where there is no first folder, in its
/// own terms: `--all` only where the command takes it, and the way to make a folder
/// where there is none. A `.geniuz-folder` here that was passed over is said after it.
fn no_folder_named(takes_all: bool) -> String {
    if geniuz::folders::Registry::from_env().scan().is_empty() {
        return NO_FOLDERS_YET.to_string();
    }
    let said = if takes_all {
        "No folder was named. Name one with --folder NAME (`geniuz folders` lists them), or use every folder with --all."
    } else {
        geniuz::folders::NO_FOLDER_NAMED
    };
    let mut lines = vec![said.to_string()];
    lines.extend(dotfiles_passed_over().iter().map(passed_over_line));
    lines.join("\n")
}

/// The `.geniuz-folder` files here that a read naming no folder passes over, each with
/// the reason. None where the folder is chosen some other way, and none is looked for.
/// Asked while no folder is open (see `geniuz::folders::dotfiles_passed_over`).
fn dotfiles_passed_over() -> Vec<(PathBuf, &'static str)> {
    if IN_FOLDER.get().and_then(|f| f.as_deref()).is_some() || explicit_db_env().is_some_and(|s| !s.is_empty()) {
        return Vec::new();
    }
    std::env::current_dir().map(|cwd| geniuz::folders::dotfiles_passed_over(&cwd)).unwrap_or_default()
}

fn passed_over_line((file, why): &(PathBuf, &'static str)) -> String {
    on_screen(&format!(
        "Note: {} was passed over because {}. {}",
        file.display(), why, geniuz::folders::ONLY_A_PLAIN_FILE
    ))
}

/// The folder that `recall`, `recent`, `image` and `watch` read, which show what is in it: the one named or set for this place, or the only one there
/// is. `None` where there is no folder yet. With several and none chosen, nothing is read:
/// they are listed, and the program ends with [`CHOOSE`].
fn folder_to_read(json: bool, action: &str) -> Result<Option<db::DatabaseManager>, String> {
    use geniuz::folders::{Reading, Registry, NO_FOLDER_NAMED};
    let named = IN_FOLDER.get().and_then(|f| f.as_deref());
    let note = |db: db::DatabaseManager| {
        let _ = READ.set(PathBuf::from(&db.db_path));
        Some(db)
    };
    if explicit_db_env().is_some_and(|s| !s.is_empty()) && named.is_none() {
        return get_db().map(note);
    }
    let reg = Registry::from_env();
    // One that is archived can be read by its name; there is nothing new in it to watch for.
    let read = || reg.reading(named, None, std::env::current_dir().ok().as_deref()).or_else(|why| match named {
        Some(q) if action != "watch" => reg.find_to_read(q).map(|f| Reading::One(f.into())).map_err(|_| why),
        _ => Err(why),
    });
    let list = |from: &geniuz::folders::Choices, why: Option<&str>| {
        if json {
            let said = choices_json(from, action, why);
            // watch gives one line for each memory, and this is read by the same script.
            println!("{}", if action == "watch" { said.to_string() } else { serde_json::to_string_pretty(&said).unwrap() });
        } else {
            // Not on standard output, where a script would take it for memories.
            if let Some(why) = why { eprintln!("{}", why.split('\n').map(on_screen).collect::<Vec<_>>().join("\n")); }
            eprintln!("{}", choices_text(from, &std::env::args().skip(1).collect::<Vec<_>>()));
        }
    };
    match read() {
        // One that was set for this place and can't be used, or a first folder that can't
        // be opened: why, and the folders there are. One named with --folder says it all itself.
        Err(why) if named.is_none() && !reg.scan().is_empty() => {
            list(&reg.choices(), Some(&why));
            std::process::exit(1);
        }
        Err(why) => Err(why),
        Ok(Reading::NoFolders) => Ok(None),
        Ok(Reading::Choose(from)) => {
            list(&from, None);
            std::process::exit(CHOOSE);
        }
        Ok(Reading::One(_)) => open_resolved(|| match read()? {
            Reading::One(found) => Ok(found),
            _ => Err(NO_FOLDER_NAMED.to_string()),
        }).map(note),
    }
}

/// The program's exit when a recall named no folder and there are several: nothing was
/// read. (1 is an error, 2 a command that couldn't be understood.)
const CHOOSE: i32 = 3;

/// The folder a recall read, for the line that says so.
static READ: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The folder in `path`, how many there are in use, and whether it is an archived one.
fn read_of(path: &std::path::Path) -> Option<(geniuz::folders::Folder, usize, bool)> {
    let here = std::fs::canonicalize(path).ok()?;
    let reg = geniuz::folders::Registry::from_env();
    let folders = reg.scan().folders;
    let of = folders.len();
    let is_here = |f: &geniuz::folders::Folder| std::fs::canonicalize(&f.db_path).ok().as_ref() == Some(&here);
    folders.into_iter().find(is_here).map(|f| (f, of, false)).or_else(|| reg.archived().into_iter().find(is_here).map(|f| (f, of, true)))
}

/// "read 1 folder of 3: Garden", with how many archived ones weren't: with two folders and one
/// of them archived, the other is read without a question. Not where the folder was `named`:
/// then nothing was left out that was asked for. None for a file GENIUZ_DB names that is no folder here.
pub fn read_line(path: &std::path::Path, named: bool) -> Option<String> {
    read_of(path).map(|(f, of, away)| if away { geniuz::folders::read_archived(&f.name) } else { format!("read 1 folder of {of}: {}{}", f.name,
        geniuz::folders::archived_left_out(if named { 0 } else { geniuz::folders::Registry::from_env().archived().len() })) })
}

/// Said after a search's results where some memories can't be found by meaning yet. A
/// backfill refuses an archived folder, so none is advised there.
fn not_embedded_yet(n: usize, archived: bool) -> String {
    format!("\n({} {} not embedded yet, so these results may be incomplete. Each search here embeds more of them{})",
        n, if n == 1 { "memory" } else { "memories" }, if archived { "." } else { "; 'geniuz backfill' does all of them now." })
}

/// `line` before the closing line, which scripts read as the last.
pub fn before_the_scope(text: &str, line: &str) -> String {
    match text.rfind("\nsearched: ") {
        Some(at) => format!("{}\n{line}{}", &text[..at], &text[at..]),
        None if text.starts_with("searched: ") => format!("{line}\n{text}"),
        None => format!("{text}\n{line}"),
    }
}

/// A recall's answer, with the folder it read.
fn say_what_was_read(text: String, json: bool) -> String {
    let Some(path) = READ.get().filter(|_| !text.is_empty()) else { return text };
    if json {
        let (Ok(mut v), Some((f, of, away))) = (serde_json::from_str::<serde_json::Value>(&text), read_of(path)) else { return text };
        let Some(searched) = v.get_mut("searched").and_then(|s| s.as_object_mut()) else { return text };
        searched.insert("folder".into(), serde_json::json!({ "id": f.short_id(), "name": f.name }));
        if away { searched["folder"]["archived"] = serde_json::json!(true); }
        searched.insert("of_folders".into(), serde_json::json!(of));
        searched.insert("folders_archived".into(), serde_json::json!(geniuz::folders::Registry::from_env().archived().len()));
        return serde_json::to_string_pretty(&v).unwrap_or(text);
    }
    match read_line(path, IN_FOLDER.get().is_some_and(|f| f.is_some())) {
        Some(line) => before_the_scope(&text, &on_screen(&line)),
        None => text,
    }
}

/// A word as it is typed in a shell, or None where no way of writing it is right in every
/// shell of this system.
fn typed(word: &str) -> Option<String> {
    if !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || "_-./:@+,".contains(c)) {
        return Some(word.to_string());
    }
    if word.chars().any(char::is_control) { return None; }
    if !word.contains(['"', '$', '`', '\\', '!', '%']) { return Some(format!("\"{word}\"")); }
    // In cmd a single quote is a character like any other.
    (cfg!(unix) && !word.contains('\'')).then(|| format!("'{word}'"))
}

/// Stands for a word that can't.
const NOT_WRITTEN: &str = "\"<the words you typed>\"";

/// Whether what was typed is a recall that looks for something, and not one for the newest.
fn looked_for_words(args: &[String]) -> bool {
    use clap::Parser;
    matches!(Cli::try_parse_from(std::iter::once("geniuz").chain(args.iter().map(String::as_str))),
        Ok(Cli { command: Command::Recall { query, grep, .. }, .. }) if !query.is_empty() || !grep.is_empty())
}

/// The folders to choose from, for a person: each with what it holds and what it is for,
/// and the command they typed as it would read one. `args` are that command's words.
fn choices_text(from: &geniuz::folders::Choices, args: &[String]) -> String {
    // The first line is the one that gets passed on, so it says that this is no result.
    let (done, how) = if looked_for_words(args) { ("searched", "search") } else { ("read", "read") };
    let mut lines = vec![match from.total {
        0 => format!("Nothing was {done}: none of your folders can be read now."),
        1 => format!("Nothing was {done} yet. You have one folder that can be read now: would you like to {how} it?"),
        n => format!("Nothing was {done} yet. You have {n} folders: which one would you like to {how}?"),
    }, String::new()];
    let named = |c: &geniuz::folders::Choice| if c.name_is_shared { format!("{} ({})", c.name, c.id) } else { c.name.clone() };
    let wide = |f: &dyn Fn(&geniuz::folders::Choice) -> String| from.folders.iter().map(|c| f(c).chars().count()).max().unwrap_or(0).min(32);
    let (w, h) = (wide(&named), wide(&|c| c.holds()));
    for c in &from.folders {
        lines.push(on_screen(format!("  {:w$}    {:h$}    {}", named(c), c.holds(), c.description).trim_end()));
    }
    if from.total > from.folders.len() {
        lines.push(format!("  and {} more", from.total - from.folders.len()));
        lines.push("To see them all: geniuz folders".to_string());
        lines.push("To find one: geniuz folders WORD".to_string());
    }
    lines.extend(geniuz::folders::left_out(&from.not_usable).iter().map(|l| on_screen(&format!("  {l}"))));
    // The command as it was typed, with the folder in it. A word that can't be written
    // for certain is not dropped in silence: without it, another question is asked.
    let command = args.first().map_or("recall", String::as_str);
    let rest: String = args.iter().skip(1).map(|a| format!(" {}", typed(a).unwrap_or_else(|| match a.split_once('=') {
        Some((flag, _)) if flag.starts_with("--") => format!("{flag}={NOT_WRITTEN}"),
        _ => NOT_WRITTEN.to_string(),
    }))).collect();
    if let Some(c) = from.folders.first() {
        lines.push(String::new());
        if rest.contains(NOT_WRITTEN) {
            lines.push("  Some of your words can't be written here for certain; they go where the < > are:".to_string());
        }
        let handle = typed(c.handle()).unwrap_or_else(|| c.id.clone());
        // A `folder` command takes the folder as its word, and one of them takes them all.
        if command.starts_with("folder ") {
            lines.push(on_screen(&format!("  geniuz {command} {handle}")));
            if command == "folder check" {
                lines.push("  or, to check every folder:".to_string());
                lines.push("  geniuz folder check --all".to_string());
            }
        } else {
            lines.push(on_screen(&format!("  geniuz {command} --folder {handle}{rest}")));
        }
        // One thread or one memory at random is in one folder, and `recent` reads one.
        if from.total > 1 && command == "recall" && !args.iter().any(|a| a == "--random" || a == "--thread" || a.starts_with("--thread=")) {
            lines.push("  or, to read every folder:".to_string());
            lines.push(on_screen(&format!("  geniuz recall --all{rest}")));
        }
    }
    lines.extend(dotfiles_passed_over().iter().map(passed_over_line));
    lines.join("\n")
}

/// What `folder show` and `folder check` come to when no folder is named and there are
/// several: the list a recall gives, with their own command. The program ends with [`CHOOSE`].
pub fn list_to_choose(command: &str, json: bool) -> ! {
    let from = geniuz::folders::Registry::from_env().choices();
    if json {
        println!("{}", serde_json::to_string_pretty(&choices_json(&from, command, None)).unwrap());
    } else {
        eprintln!("{}", choices_text(&from, &[command.to_string()]));
    }
    std::process::exit(CHOOSE);
}

/// The same for a script: a state of its own, and no folder where a memory would be.
fn choices_json(from: &geniuz::folders::Choices, action: &str, why: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "ok": false, "action": action, "state": if why.is_some() { "folder_not_usable" } else { "no_folder_named" },
        "error": why.unwrap_or("No folder was named, so nothing was read."),
        "folder_count": from.total,
        "choose_from": from.folders.iter().map(|c| serde_json::json!({
            "id": c.id, "name": c.name, "memories": c.memories, "last_kept": c.last_kept,
            "last_kept_utc": c.last_kept.as_deref().and_then(geniuz::folders::stored_as_utc), "description": c.description,
        })).collect::<Vec<_>>(),
        "folders_not_searched": from.not_usable.iter().map(|(folder, reason)| serde_json::json!({ "folder": folder, "reason": reason })).collect::<Vec<_>>(),
    })
}

/// Said where a command needs a folder and there are none.
const NO_FOLDERS_YET: &str = "There are no folders yet. Make one with `geniuz folders --create NAME`, then name it with --folder NAME.";

/// Said before the folder's file is written anew: with another program in it, that waits.
fn says_it_may_wait() {
    eprintln!("[geniuz] Writing the folder's file anew. While another program is using the folder this can take a minute.");
}

/// The address of the memory an ID alone names, in whichever folder it is. None where
/// it is in none; an error where more than one folder holds one that begins so.
fn address_of(id: &str) -> Result<Option<String>, String> {
    let found = geniuz::folders::Registry::from_env().addresses_of(id);
    match found.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        several => Err(format!("{} folders hold a memory {}. Each opens by its address:\n  geniuz recall {}", several.len(), id.trim().to_uppercase(), several.join("\n  geniuz recall "))),
    }
}

/// `recall` with several addresses: each opened as it would be alone, in the order given. One
/// that can't be is said in its place, and it is an error only when none could be.
fn open_several(asked: Vec<String>, json: bool) -> Result<String, String> {
    let (mut texts, mut rows, mut missed) = (Vec::new(), Vec::new(), Vec::new());
    let count = asked.len();
    // Each is looked up first. One that is nowhere would be asked for in "the" folder, and
    // where there are several of those the program ends with a list of them.
    let look_up = folder_flag().is_none() && explicit_db_env().is_none_or(|s| s.is_empty());
    let mut miss = |texts: &mut Vec<String>, one: &str, why: String| {
        texts.push(why.lines().map(|l| on_screen(l)).collect::<Vec<_>>().join("\n"));
        missed.push(serde_json::json!({ "asked": one, "reason": why }));
    };
    for one in asked {
        let (address, by_id) = match geniuz::folders::parse_address(&one) {
            Some(_) => (one.clone(), false),
            None if !look_up => (one.clone(), false),
            None => match address_of(&one) {
                Ok(Some(address)) => (address, true),
                Ok(None) => { miss(&mut texts, &one, format!("{one}: no folder holds a memory with this ID")); continue; }
                Err(why) => { miss(&mut texts, &one, why); continue; }
            },
        };
        let alone = Command::Recall {
            query: vec![address.clone()], all: false, thread: None, grep: Vec::new(), random: false, keyword: false,
            full: true, since: None, until: None, limit: None, count: false, json,
        };
        match run_command(Cli { in_folder: None, command: alone }) {
            Ok(said) if json => {
                let v: serde_json::Value = serde_json::from_str(&said).unwrap_or_default();
                match v["memories"].as_array() {
                    Some(found) if !found.is_empty() => rows.extend(found.iter().cloned()),
                    _ => miss(&mut texts, &one, format!("{one}: no memory has this ID there")),
                }
            }
            Ok(said) if said.starts_with("No memories found") => miss(&mut texts, &one, format!("{one}: no memory has this ID there")),
            // Asked for by its ID alone, it says which folder it came from.
            Ok(said) if by_id => texts.push(format!("{said}\naddress: {address}")),
            Ok(said) => texts.push(said),
            Err(why) => miss(&mut texts, &one, format!("{one}: {why}")),
        }
    }
    if missed.len() == count {
        return Err(texts.join("\n"));
    }
    if json {
        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "ok": missed.is_empty(), "action": "recall", "count": rows.len(), "memories": rows, "not_opened": missed,
        })).unwrap());
    }
    Ok(texts.join("\n\n"))
}

/// Whether a command does nothing with `--folder`: it uses no folder, or takes it as its own word.
fn passes_over_the_flag(command: &Command) -> bool {
    use cli::FolderCommand::*;
    match command {
        Command::Guide | Command::Gist { .. } | Command::Dashboard | Command::Tui | Command::Mcp(_) | Command::Settings { .. } => true,
        Command::Story { .. } | Command::Welcome => true,
        Command::Folder(c) | Command::Folders(cli::FoldersArgs { old: Some(c), .. }) => match c {
            Show { name, .. } | Check { name, .. } => name.is_some(),
            Export { .. } => false,
            _ => true,
        },
        Command::Folders(args) => args.create.is_some(),
        _ => false,
    }
}

fn run(cli: Cli) -> Result<String, String> {
    let _ = IN_FOLDER.set(cli.in_folder.clone());
    // A note and not a refusal: up to 5.5.0 nothing was said, and scripts may pass it.
    if let Some(named) = folder_flag().filter(|_| passes_over_the_flag(&cli.command)) {
        eprintln!("{}", on_screen(&format!("Note: --folder {named} does nothing here.")));
    }
    let takes_all = matches!(&cli.command, Command::Backfill { .. } | Command::Folder(cli::FolderCommand::Check { .. }) | Command::Folders(cli::FoldersArgs { old: Some(cli::FolderCommand::Check { .. }), .. }));
    let json = matches!(&cli.command, Command::Recall { json: true, .. } | Command::Recent { json: true, .. });
    let says_which = matches!(&cli.command, Command::Recall { .. } | Command::Recent { .. });
    run_command(cli).map(|text| if says_which { say_what_was_read(text, json) } else { text }).map_err(|e| {
        if e == geniuz::folders::NO_FOLDER_NAMED {
            no_folder_named(takes_all)
        } else if geniuz::folders::refused_over_a_place_file(&e) {
            format!("{e} Name one with --folder NAME; `geniuz folders` lists them.")
        } else if e == KEEP_NEEDS_FOLDER && geniuz::folders::Registry::from_env().scan().is_empty() {
            NO_FOLDERS_YET.to_string()
        } else {
            e
        }
    })
}

fn run_command(cli: Cli) -> Result<String, String> {
    match cli.command {
        Command::Guide => {
            Ok(skill_text())
        }

        Command::Gist { text } => {
            let text = if text.is_empty() || text == ["-"] {
                // A terminal would be waited on forever; say what to do instead.
                if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                    return Err("No note to read.\n  Use one of:\n    geniuz gist \"the note\"\n    echo \"the note\" | geniuz gist".to_string());
                }
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| format!("Couldn't read the note: {}", e))?;
                s
            } else {
                text.join(" ")
            };
            // The model loads only if the note has sentences to choose between.
            let backend = std::cell::OnceCell::new();
            let picking = std::cell::Cell::new(std::time::Duration::ZERO);
            let gist = geniuz::gist::pick(&text, |t| {
                if backend.get().is_none() {
                    let _ = backend.set(geniuz::embedding::create_backend_fetching()?);
                }
                // Timed without the one-off load of the model, which a window keeps loaded.
                let started = std::time::Instant::now();
                let meaning = backend.get().expect("just set").embed(t);
                picking.set(picking.get() + started.elapsed());
                meaning
            })?;
            if backend.get().is_some() {
                eprintln!("[geniuz] picked in {} ms", picking.get().as_millis());
            }
            Ok(gist)
        }

        Command::Folder(cmd) | Command::Folders(cli::FoldersArgs { old: Some(cmd), .. }) => folder_cli::run(cmd),
        Command::Folders(args) => folder_cli::folders(args),
        Command::Story { topic } => Ok(mcp::in_a_shell(&mcp::story_text(Some(&topic.join(" "))))),
        Command::Welcome => Ok(mcp::in_a_shell(&mcp::welcome_text())),

        // The terminal app is gone (5.4.0). The word still answers, so that a habit or a
        // script is told what took its place instead of that there is no such command.
        Command::Tui => Err("geniuz tui was removed in 5.4.0. The dashboard (geniuz dashboard) shows your folders and memories, and geniuz recall reads them in a terminal.".to_string()),

        Command::Dashboard => {
            launch_dashboard()?;
            Ok(String::new())
        }

        Command::Capture { paths, split, gist_prefix, dry_run, force } => {
            // General mode: capture files and directories
            if paths.is_empty() {
                return Err("No files specified. Use 'geniuz capture <files...>'.".to_string());
            }

            let CaptureFound { files, rejected, subdirs, links, missing } = capture_find(&paths, force);

            if !subdirs.is_empty() {
                eprintln!("[capture] {} subfolder(s) not read (capture reads one level; name a subfolder to include it):", subdirs.len());
                for d in &subdirs {
                    eprintln!("  not read: {}/", d.display());
                }
            }

            if !links.is_empty() {
                eprintln!("[capture] {} link(s) not followed (a link in a directory can lead outside it; name the file itself to include it):", links.len());
                for l in &links {
                    eprintln!("  not followed: {}", l.display());
                }
            }

            if !rejected.is_empty() {
                eprintln!("[capture] {} file(s) refused (non-prose extensions; embeddings would be noisy):", rejected.len());
                for r in &rejected {
                    eprintln!("  skipped: {}", r.display());
                }
                eprintln!("  Accepted: {}", PROSE_EXTENSIONS.iter().map(|e| format!(".{}", e)).collect::<Vec<_>>().join(", "));
                eprintln!("  Use --force to capture them anyway.");
            }

            if files.is_empty() {
                return Err("No files found to capture.".to_string());
            }

            println!("[capture] {} file(s) to process", files.len());
            for f in &files {
                println!("  {}", f.display());
            }

            // The folder is checked first, so a dry run fails the way the real one would.
            let db = get_db_to_keep()?;
            if dry_run {
                println!("\n--dry-run: no changes made.");
                // A path the real run would not find fails the dry run too.
                if !missing.is_empty() {
                    let mut lines = vec!["Not captured:".to_string()];
                    lines.extend(missing.iter().map(|(p, why)| format!("  {}: {}", p.display(), why)));
                    return Err(lines.join("\n"));
                }
                return Ok(String::new());
            }

            let captured = capture_files(&db, &files, &missing, split, gist_prefix.as_deref().unwrap_or(""), geniuz::embedding::create_backend)?;
            say(&format!("{}\n", captured));
            if geniuz::embedding::waiting_for_model() && db.unembedded_count().unwrap_or(0) > 0 {
                fetch_model_after(&db, None, geniuz::embedding::create_backend_fetching);
            }
            Ok(String::new())
        }

        Command::Keep { content, gist, parent, image, image_id, json } => {
            // One pipe can carry the words or one image, not both.
            let piped = image.iter().filter(|i| i.as_str() == "-").count();
            if piped > 1 || (piped == 1 && content == "-") {
                return Err("Only one thing can come from the pipe: the content (-c -) or one image (--image -). Give the others as files.".to_string());
            }
            // Resolve content: @file or stdin
            let mut from_file = None;
            let resolved = if content == "-" {
                use std::io::{IsTerminal, Read};
                // Fail fast if stdin is an interactive terminal — otherwise read_to_string
                // blocks indefinitely waiting for input, which is the silent-hang case when
                // someone types `geniuz remember -c -` without piping or redirecting stdin.
                if std::io::stdin().is_terminal() {
                    // The pipe is not offered on Windows, for the reasons given where
                    // words that begin with @ are refused, below.
                    let through_the_pipe = if cfg!(windows) {
                        ""
                    } else {
                        "\n    echo \"content\" | geniuz remember -c - -g \"...\""
                    };
                    // In double quotes on Windows: PowerShell refuses the file form unquoted.
                    let from_a_file = if cfg!(windows) { "-c \"@path/to/file\"" } else { "-c @path/to/file" };
                    return Err(format!(
                        "No content on stdin.\n  \
                         Use one of:\n    \
                           -c \"inline content\"\n    \
                           {}{}",
                        from_a_file, through_the_pipe
                    ));
                }
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf)
                    .map_err(|e| format!("Failed to read stdin: {}", e))?;
                buf
            } else if let Some(path) = content.strip_prefix('@') {
                // Words that begin with @ name a file. Said in the refusal, with the way
                // to keep such words, and on stderr when a file was read. The first way
                // given works in every shell: a space before the @, which keep trims.
                // The pipe is for a POSIX shell, and is not offered on Windows: cmd.exe's
                // echo keeps the quote marks, and Windows PowerShell 5.1 turns letters
                // outside ASCII into question marks on the way through (both measured on
                // Windows by a reviewer, 10 Dec 2026).
                let through_the_pipe = if cfg!(windows) {
                    ""
                } else {
                    "\n  or, in a shell such as bash or zsh, send them through the pipe:\n    \
                     echo \"@...\" | geniuz keep --folder NAME -c - -g \"...\""
                };
                let words = std::fs::read_to_string(path).map_err(|e| format!(
                    "Failed to read '{}': {}\n  \
                     A leading @ in -c names a file to read. To keep words that begin with @, start them with a space, which is not kept:\n    \
                     geniuz keep --folder NAME -c \" @...\" -g \"...\"{}",
                    path, e, through_the_pipe
                ))?;
                from_file = Some(path.to_string());
                words
            } else {
                content
            };

            let db = get_db_to_keep()?;
            // Every image is read and prepared before anything is kept, so a file
            // that can't be read keeps nothing.
            let mut attach: Vec<db::Attach> = Vec::new();
            for source in &image {
                attach.push(db::Attach::New(geniuz::pictures::prepare(&read_image(source)?)
                    .map_err(|e| if source == "-" { e } else { format!("{}: {}", source, e) })?));
            }
            attach.extend(image_id.iter().map(|id| db::Attach::Existing(id.clone())));
            // Written first, and said. Its vectors can wait on the model loading, on an
            // embedding service or on a download, and ending the command meanwhile loses
            // nothing.
            let mut result = db.keep_words(&resolved, &gist, parent.as_deref(), &attach)?;
            let address = db.address(&result.uuid);
            if json {
                // One JSON object says how it went, so it is said after a model that is
                // here has been tried. It never waits for a download.
                db.embed_kept(&mut result, &resolved, &gist, None);
                let mut out = serde_json::json!({
                    "ok": true, "action": "remember", "uuid": result.uuid, "address": address,
                    "embedded": result.embedded,
                });
                if !result.images.is_empty() {
                    out["images"] = serde_json::json!(result.images);
                }
                if let Some(path) = &from_file {
                    out["content_file"] = serde_json::json!(path);
                }
                // Said in the JSON too, so a script knows the fix; absent when there's none.
                if !result.embedded {
                    out["note"] = match (&result.why_not_embedded, geniuz::embedding::meaning_cannot_run()) {
                        (Some(why), _) => format!("Found by its words: the search model didn't embed it: {}.", why).into(),
                        (None, Some(_)) => "Found by its words: the built-in search model isn't running on this computer ('geniuz status' says why).".into(),
                        (None, None) if result.waiting_for_model => "Found by keywords only for now: it becomes searchable by meaning once the search model is on this computer.".into(),
                        (None, None) => "Found by keywords only for now: a later search in its folder makes it searchable by meaning, or 'geniuz backfill' now.".into(),
                    };
                }
                say(&format!("{}\n", serde_json::to_string_pretty(&out).unwrap()));
            } else {
                // An image already in the folder keeps the ID its file gave it.
                let with = on_screen(&match result.images.len() {
                    0 => String::new(),
                    1 => format!(", with image {}", result.images[0]),
                    n => format!(", with {} images: {}", n, result.images.join(" ")),
                });
                // On stderr, so stdout stays the one Kept line 5.2.0 printed, which
                // scripts take the address from.
                if let Some(path) = &from_file {
                    eprintln!("The words came from the file: {}", path);
                }
                // The one Kept line, begun before anything is waited for.
                say(&format!("✅ Kept {}{}", address, with));
                db.embed_kept(&mut result, &resolved, &gist, None);
                say(&match (&result.why_not_embedded, geniuz::embedding::meaning_cannot_run()) {
                    _ if result.embedded => "\n".to_string(),
                    (Some(why), _) => format!(" (found by its words: the search model didn't embed it: {})\n", why),
                    (None, Some(_)) => " (found by its words: the built-in search model isn't running on this computer)\n".to_string(),
                    (None, None) if result.waiting_for_model => " (found by keywords for now, and by meaning once the search model is here)\n".to_string(),
                    (None, None) => " (found by keywords only for now; a later search embeds it, or 'geniuz backfill' now)\n".to_string(),
                });
            }
            // A service that stood in this time doesn't stop the model from being fetched.
            if geniuz::embedding::waiting_for_model() {
                let given = (!result.embedded).then_some((&mut result, resolved.as_str(), gist.as_str()));
                fetch_model_after(&db, given, geniuz::embedding::create_backend_fetching);
            }
            Ok(String::new())
        }

        Command::Image { admin: Some(cli::ImageCommand::Admin { action }), .. } => {
            // Named with --folder only, as keeping is: this changes a folder for good. With
            // no --folder, say that; with one, whatever went wrong finding it is the answer.
            let db = if IN_FOLDER.get().and_then(|f| f.as_deref()).is_none() {
                return Err("Name the folder with --folder NAME: `geniuz image --folder NAME admin ...`.".to_string());
            } else {
                get_db_to_keep()?
            };
            let (id, file, confirm) = match &action {
                cli::ImageAdmin::Clear => return Ok(if { says_it_may_wait(); db.clear_erased()? } {
                    "Cleared: nothing of an image withdrawn or replaced earlier is left in this folder's file."
                } else {
                    "Another program has the folder open, so a copy may remain in its log. Close it, then run this again."
                }.to_string()),
                cli::ImageAdmin::Withdraw { id, confirm } => (id, None, confirm),
                cli::ImageAdmin::Replace { id, file, confirm } => (id, Some(file), confirm),
            };
            let Some((info, _)) = db.image(id)? else {
                return Err(format!("No image {} in this folder. `geniuz image --folder NAME` lists them.", id.to_uppercase()));
            };
            let short = short8(&info.image_uuid).to_string();
            if info.unavailable {
                return Err(format!("Image {short} is already unavailable, and stays that way: keep a new image in a reply instead."));
            }
            // Read and prepare the new image first, so a file that can't be read changes nothing.
            let with = match file {
                Some(f) => Some(geniuz::pictures::prepare(&read_image(f)?).map_err(|e| format!("{}: {}", f, e))?),
                None => None,
            };
            let shown_in = db.memories_showing(&info.image_uuid)?;
            let doing = if with.is_some() { "replace" } else { "withdraw" };
            // Two runs. The first only says what would change, so whoever asked can be
            // shown it; the second must carry the image's whole ID, which no list line
            // prints, so it can't be done in one step from a short ID alone.
            let Some(confirm) = confirm else {
                // The line is run as printed, so it must reach the same folder and file
                // from any shell, as the image show hint does.
                let named = IN_FOLDER.get().and_then(|f| f.as_deref());
                let folder = folder_flag_for(named, || {
                    named.and_then(|f| geniuz::folders::Registry::from_env().find(f).ok()).map(|f| f.short_id())
                });
                let tail = match file { Some(f) => format!(" {}", file_word_for(f)), None => String::new() };
                return Ok(format!(
                    "Nothing was changed. This would {doing} image {short} ({} x {}, kept {}), shown in {} {}: {}\n  \
                     Every one of them changes. An agent that looked at it before may still hold the old image.\n  \
                     It can't be undone, and it doesn't reach backups, exports, or what was already written about the image.\n\
                     To go ahead, once the folder's owner has seen this:\n  \
                     geniuz image {folder}admin {doing} {short}{tail} --confirm {}",
                    info.width, info.height, on_screen(&shorten_ts(&info.created_at)), shown_in.len(),
                    if shown_in.len() == 1 { "memory" } else { "memories" }, on_screen(&shown_in.join(" ")), on_screen(&info.image_uuid)
                ));
            };
            if !confirm.trim().eq_ignore_ascii_case(&info.image_uuid) {
                return Err("--confirm takes the image's full ID, and that isn't it. Nothing was changed. Run it without --confirm to see the full ID.".to_string());
            }
            says_it_may_wait();
            let change = match &with {
                Some(p) => db.replace_image(&info.image_uuid, p)?,
                None => db.withdraw_image(&info.image_uuid)?,
            };
            let log = if change.erased {
                ""
            } else {
                "\n  A copy of the old bytes may still be in the folder's file: another program had it open, or the disk was full. `geniuz image --folder NAME admin clear` clears it."
            };
            let n = change.memories.len();
            let memories = if n == 1 { "memory" } else { "memories" };
            Ok(match with {
                Some(_) => format!("Replaced image {short}: {} x {}, in {n} {memories}.{log}", change.image.width, change.image.height),
                None => format!("Withdrew image {short}{}. It is no longer listed, and {n} {memories} now {} an image is unavailable.{log}", if change.erased { ": it is erased from this folder" } else { "" }, if n == 1 { "says" } else { "say" }),
            })
        }

        Command::Image { id, out, base64, json, .. } => {
            // An address names its own folder, as with recall.
            let addressed = id.as_deref().and_then(geniuz::folders::parse_address)
                .filter(|_| IN_FOLDER.get().and_then(|f| f.as_deref()).is_none());
            let db = match &addressed {
                Some((folder, _)) => open_resolved(|| geniuz::folders::Registry::from_env().find_to_read(folder).map(geniuz::folders::Found::from))?,
                None => folder_to_read(json, "image")?.ok_or(NO_FOLDERS_YET)?,
            };
            let kb = |b: u64| if b < 1024 { format!("{} bytes", b) } else { format!("{} KB", (b + 512) / 1024) };
            let Some(id) = id else {
                let all = db.images()?;
                if json {
                    return Ok(serde_json::to_string_pretty(&serde_json::json!({ "images": all })).unwrap());
                }
                if all.is_empty() {
                    return Ok("No images in this folder yet.\n  To keep one: geniuz keep --folder NAME -c \"what it shows\" -g \"...\" --image FILE".to_string());
                }
                let mut lines = Vec::new();
                for i in &all {
                    let state = match &i.replaced_at {
                        Some(at) => format!("  replaced {}", shorten_ts(at)),
                        None => String::new(),
                    };
                    lines.push(on_screen(&format!(
                        "{}  {} x {}  {}  {}  in {} {}{}",
                        short8(&i.image_uuid), i.width, i.height, kb(i.bytes), shorten_ts(&i.created_at),
                        i.used_by, if i.used_by == 1 { "memory" } else { "memories" }, state
                    )));
                }
                return Ok(lines.join("\n"));
            };
            let Some((info, data)) = db.image(&id)? else {
                return Err(format!("No image {} in this folder. `geniuz image --folder NAME` lists them.", id.to_uppercase()));
            };
            if info.unavailable {
                // There are no bytes to give, and no more to say than that.
                if json {
                    return Ok(serde_json::to_string_pretty(&serde_json::json!({ "image_uuid": info.image_uuid, "unavailable": true })).unwrap());
                }
                let said = format!("Image {} is unavailable.", short8(&info.image_uuid));
                return if base64 || out.is_some() { Err(said) } else { Ok(said) };
            }
            let shown_in = db.memories_showing(&info.image_uuid)?;
            if base64 {
                use base64::Engine;
                return Ok(serde_json::json!({
                    "type": "image",
                    "source": { "type": "base64", "media_type": info.media_type, "data": base64::engine::general_purpose::STANDARD.encode(&data) }
                }).to_string());
            }
            if let Some(out) = out {
                if out == "-" {
                    use std::io::{IsTerminal, Write};
                    if std::io::stdout().is_terminal() {
                        return Err("An image's bytes would fill the terminal. Send them somewhere: `-o shot.webp`, or `-o - > shot.webp`.".to_string());
                    }
                    std::io::stdout().write_all(&data).map_err(|e| format!("Couldn't write the image: {}", e))?;
                    return Ok(String::new());
                }
                // Created only if nothing is there, in one step: checking first and
                // writing after could follow a link or lose a race with another program.
                use std::io::Write;
                let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&out).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        format!("{} already exists, and Geniuz won't write over it. Choose another name.", out)
                    } else {
                        format!("Couldn't write {}: {}", out, e)
                    }
                })?;
                if let Err(e) = file.write_all(&data) {
                    // Not left half-written: a second try would be refused as "already exists".
                    drop(file);
                    let _ = std::fs::remove_file(&out);
                    return Err(format!("Couldn't write {}: {}", out, e));
                }
                return Ok(format!("Wrote {} ({} x {}, {})", out, info.width, info.height, kb(info.bytes)));
            }
            if json {
                let mut v = serde_json::to_value(&info).unwrap();
                v["memories"] = serde_json::json!(shown_in);
                return Ok(serde_json::to_string_pretty(&v).unwrap());
            }
            let replaced = info.replaced_at.as_deref()
                .map(|at| format!("\n  Replaced {} by the folder's owner: it may differ from what an earlier reader saw.", on_screen(&shorten_ts(at))))
                .unwrap_or_default();
            let named = IN_FOLDER.get().and_then(|f| f.as_deref());
            let folder = folder_flag_for(named, || {
                named.and_then(|f| geniuz::folders::Registry::from_env().find(f).ok()).map(|f| f.short_id())
            });
            Ok(format!(
                "Image {}\n  {} x {}, {}, {}\n  A model spends about {} tokens to look at it.\n  Kept {}{}\n  Shown in: {}\n  To take it out: geniuz image {}{} -o FILE.webp",
                short8(&info.image_uuid), info.width, info.height, kb(info.bytes), on_screen(&info.media_type), info.tokens,
                on_screen(&shorten_ts(&info.created_at)), replaced, on_screen(&shown_in.join(" ")), folder, short8(&info.image_uuid)
            ))
        }

        Command::Recall { query, all, thread, grep, random, keyword: _, full, limit, since, until, count, json } => {
            // Several addresses or IDs are opened one after another. Any other words are one
            // question, quoted or not.
            if query.len() > 1 && !all && !random && !count && grep.is_empty() && thread.is_none()
                && query.iter().all(|q| geniuz::folders::parse_address(q).is_some() || geniuz::folders::is_memory_id(q)) {
                if limit.is_some() || since.is_some() || until.is_some() {
                    return Err("These are opened one by one, so --limit, --since and --until don't go with them. Nothing was read.".to_string());
                }
                return open_several(query, json);
            }
            let query = (!query.is_empty()).then(|| query.join(" "));
            // --keyword is still accepted so older scripts run, and does nothing: one
            // search reads a query by meaning and by its words together (5.1.6).
            // `recall help` on its own shows recall's help. With anything else given it
            // is a search for the word, so a script's --json still gets JSON.
            let alone = !(all || random || full || json || since.is_some() || until.is_some() || limit.is_some());
            if query.as_deref() == Some("help") && alone {
                let mut cmd = Cli::build();
                let sub = cmd.find_subcommand_mut("recall").unwrap();
                sub.print_help().ok();
                println!();
                return Ok(String::new());
            }
            // An empty query, as a script's empty variable gives, is no query: the
            // newest memories, as over MCP, not a search for nothing.
            let query = query.filter(|q| !q.trim().is_empty());
            // One memory at random would drop the search, or show some other memory
            // than the one an address names.
            if random && query.is_some() {
                return Err("--random shows one memory chosen at random, so it can't be combined with a search or an address.".to_string());
            }

            let window = geniuz::window::Window::parse(since.as_deref(), until.as_deref())?;
            if count && query.is_some() {
                return Err(COUNT_NO_QUERY.to_string());
            }

            // Every folder: asked for with --all. Where there is no folder at all, it says so.
            let every_folder = || -> Result<String, String> {
                if count {
                    return print_count(recall_count_all(&grep, &window, json)?);
                }
                // Exact words in every folder: the same listing the MCP tool gives
                // (5.1.6; before it, the command line refused --all with --grep).
                if !grep.is_empty() {
                    let reg = geniuz::folders::Registry::from_env();
                    let terms = geniuz::dig::Terms::parse(&grep)?;
                    let found = mcp::grep_all(&reg, &terms, &window, limit.unwrap_or(50).min(500));
                    if json {
                        return Ok(serde_json::to_string_pretty(&mcp::grep_all_json(&found, &grep)).unwrap());
                    }
                    return Ok(mcp::grep_all_text(&found, &grep).lines().map(on_screen).collect::<Vec<_>>().join("\n"));
                }
                recall_all(query.as_deref(), full, &window, limit.unwrap_or(20), json, "recall")
            };
            if all {
                if IN_FOLDER.get().and_then(|f| f.as_deref()).is_some() {
                    return Err("--all searches every folder, so it can't be combined with --folder.".to_string());
                }
                return every_folder();
            }

            // An ID alone names one memory as an address does, so it is opened from wherever
            // it is. Not where a folder was named: then it is looked for there.
            let anywhere = |id: Option<String>| -> Result<Option<String>, String> {
                let Some(id) = id else { return Ok(None) };
                Ok(Some(address_of(&id)?.unwrap_or(id)))
            };
            let by_id = query.as_deref().is_some_and(|q| geniuz::folders::parse_address(q).is_none());
            let (query, thread) = if folder_flag().is_some() || explicit_db_env().is_some_and(|s| !s.is_empty()) { (query.clone(), thread) } else { (anywhere(query.clone())?, anywhere(thread)?) };
            // An address names its own folder, wherever this command would
            // otherwise have looked.
            let opened = query.as_deref().and_then(geniuz::folders::parse_address);
            let thread_address = thread.as_deref().and_then(geniuz::folders::parse_address);
            let db = match opened.as_ref().or(thread_address.as_ref()) {
                Some((folder, _)) => {
                    let reg = geniuz::folders::Registry::from_env();
                    let db = open_resolved(|| reg.find_to_read(folder).map(geniuz::folders::Found::from))?;
                    // Asked for by its ID alone, the answer says which folder it came from;
                    // and always where that one is archived, since a reply there is refused.
                    if by_id || reg.is_archived(std::path::Path::new(&db.db_path)) { let _ = READ.set(PathBuf::from(&db.db_path)); }
                    db
                }
                None => match folder_to_read(json, "recall")? {
                    Some(db) => db,
                    None if random || thread.is_some() => return Err(NO_FOLDERS_YET.to_string()),
                    None => return every_folder(),
                },
            };
            let thread = thread_address.map(|(_, memory)| memory).or(thread);
            if count {
                return print_count(recall_count(&db, &grep, thread.as_deref(), &window, json)?);
            }
            if let Some((folder, memory)) = &opened {
                if db.get_by_uuid_prefix(memory)?.is_none() {
                    return Err(format!("No memory {} in folder {}.", memory, folder));
                }
            }
            let full = full || opened.is_some();
            let query = opened.map(|(_, memory)| memory).or(query);

            if !grep.is_empty() {
                let terms = geniuz::dig::Terms::parse(&grep)?;
                return recall_grep(&db, &terms, &window, thread.as_deref(), limit.unwrap_or(50), json);
            }
            if let Some(id) = thread {
                return recall_thread(&db, &id, &window, limit.unwrap_or(100), full, json);
            }
            let limit = limit.unwrap_or(20);

            // UUID-shaped queries are a lookup key, not a semantic search target.
            // A bare 8-char or 36-char hex-ish string embeds to noise; treating it as
            // direct retrieval surfaces the matching memory instead of burying it
            // under unrelated results.
            use geniuz::folders::is_memory_id as looks_like_uuid;

            // What kind of search this is, for the scope line.
            let mut mode = match query.as_deref() {
                _ if random => "random".to_string(),
                None => "recent".to_string(),
                Some(q) if looks_like_uuid(q) => format!("id {}", q.trim()),
                Some(q) => geniuz::dig::semantic_mode(q),
            };
            // One memory opened by its address or its ID, rather than found by a search.
            let mut opened_one = false;
            let (mut none_close, mut by_words) = (false, false);
            let mut entries = if random {
                match db.random_in(&window)? {
                    Some(e) => vec![e],
                    None => vec![],
                }
            } else if query.is_none() {
                // No query on recall → show recent as fallback
                db.recent_in(&window, limit)?
            } else {
                let q = query.as_deref().unwrap();
                if looks_like_uuid(q) {
                    match db.get_by_uuid_prefix(q)? {
                        Some(entry) => {
                            opened_one = true;
                            vec![entry]
                        }
                        None => {
                            eprintln!("[geniuz] No memory found matching UUID {}, so searching for it as words instead.", q);
                            mode = format!("search \"{q}\" (no memory has that id)");
                            db.semantic_search_in(q, &window, limit)?
                        }
                    }
                } else {
                    let found = db.search(q, &window, limit, None)?;
                    if found.by_words { mode = format!("keyword \"{q}\""); }
                    (none_close, by_words) = (found.none_close, found.by_words);
                    found.entries
                }
            };
            db.mark_images(&mut entries);
            db.mark_replies(&mut entries);

            if full {
                for entry in &mut entries {
                    if let Ok(Some(content)) = db.get_full_content(&entry.memory_uuid) {
                        entry.content = Some(content);
                    }
                }
            }

            if json {
                let folder = folder_id(&db);
                let mut data: Vec<serde_json::Value> = entries.iter().map(|e| memory_json(e, folder.as_deref())).collect();
                // One memory opened alone also gives its row exactly as stored.
                if let (true, [e], [v]) = (opened_one, entries.as_slice(), data.as_mut_slice()) {
                    if let Some(st) = db.stored(&e.memory_uuid)? {
                        v["stored"] = serde_json::json!({
                            "memory_uuid": st.memory_uuid, "parent_uuid": st.parent_uuid,
                            "created_at": st.created_at, "payload": st.payload,
                        });
                        v["embedded"] = serde_json::json!({ "words": st.words_embedded, "gist": st.gist_embedded });
                    }
                    if let Some(r) = db.newest_reply(&e.memory_uuid).ok().flatten() {
                        v["newest_reply"] = memory_json(&r, folder.as_deref());
                    }
                    if let Some((n, last)) = db.further_on(&e.memory_uuid).ok().flatten() {
                        v["further_on"] = serde_json::json!({ "count": n, "last": memory_json(&last, folder.as_deref()) });
                    }
                }
                let mut out = serde_json::json!({
                    "ok": true, "action": "recall", "count": data.len(), "memories": data,
                    "searched": scope_json(&db, &window, &mode),
                });
                // Report a partial index rather than presenting these results
                // as the whole corpus.
                if let Ok(n) = db.unembedded_count() {
                    if n > 0 { out["unembedded"] = serde_json::json!(n); }
                }
                // There only when true: its absence doesn't say that something is close.
                if none_close { out["none_close"] = serde_json::json!(true); }
                return Ok(serde_json::to_string_pretty(&out).unwrap());
            }

            let scope = scope_text(&db, &window, &mode);
            // With a limit of 0 nothing was asked to be shown, which is not nothing found.
            if entries.is_empty() && limit == 0 {
                return Ok(scope);
            }
            if entries.is_empty() {
                let why = if by_words && geniuz::embedding::waiting_for_model() { format!("{}\n", no_model_yet()) } else { String::new() };
                return Ok(format!("No memories found.\n{why}{scope}"));
            }
            let harvest = db.harvest(&entries, query.as_deref().unwrap_or(""));

            let mut lines: Vec<String> = Vec::new();
            for e in &entries {
                let uuid_short = short8(&e.memory_uuid);
                let ts = shorten_ts(&e.created_at);
                let mut suffix = String::new();
                if let Some(ref p) = e.parent_uuid {
                    suffix.push_str(&format!(" <- {}", short8(p)));
                }
                if let Some(s) = e.score {
                    suffix.push_str(&format!(" ({:.3})", s));
                }
                // Read with its words, a memory also says when an image it showed is unavailable.
                let mark = if e.content.is_some() { e.image_mark_opened() } else { e.image_mark() };
                lines.push(on_screen(&format!("{} | {} | {}{}{}", uuid_short, ts, geniuz::gist::one_line(&e.gist), suffix, e.reply_mark() + &mark)));
                if let Some(ref content) = e.content {
                    for line in content.lines() {
                        lines.push(format!("           {}", on_screen(line)));
                    }
                    lines.push(String::new());
                }
            }
            if none_close {
                lines.push(db::Searched::none_close_line(&entries.iter().collect::<Vec<_>>()));
            }
            // Unembedded memories are keyword-findable but invisible to
            // ranking. Say so, so the gap reads as absent rather than as
            // nothing-was-there. Of a search only: the newest ones, or one opened by its ID,
            // are all there whatever is embedded.
            let searched = query.is_some() && !opened_one;
            if let Some(n) = searched.then(|| db.unembedded_count().ok()).flatten() {
                if by_words && geniuz::embedding::waiting_for_model() {
                    // Whether or not these have embeddings: the question has none.
                    lines.push(format!("\n{}", no_model_yet()));
                } else if n > 0 && geniuz::embedding::meaning_cannot_run().is_some() {
                    // No backfill is advised where the engine can't run it.
                    lines.push("\n(Found by their words: the built-in search model isn't running on this computer.)".to_string());
                } else if n > 0 {
                    let archived = geniuz::folders::Registry::from_env().is_archived(std::path::Path::new(&db.db_path));
                    lines.push(not_embedded_yet(n, archived));
                }
            }
            lines.extend(harvest.lines());
            // One memory opened alone: when it was kept, exactly, its whole ID and its parent's.
            if let (true, [e]) = (opened_one, entries.as_slice()) {
                // Each from the folder's file, so shown as the memory's own line is.
                lines.push(match geniuz::window::stored_utc(&e.created_at) {
                    Some(t) => format!("kept: {}", t.format("%Y-%m-%d %H:%M:%S%.f UTC")),
                    None => on_screen(&format!("kept: {}", e.created_at)),
                });
                lines.push(on_screen(&format!("id: {}", e.memory_uuid)));
                if let Some(p) = e.parent_uuid.as_deref().filter(|p| !p.eq_ignore_ascii_case(&e.memory_uuid)) {
                    lines.push(on_screen(&format!("reply to: {}", p)));
                }
                if let Some(r) = db.newest_reply(&e.memory_uuid).ok().flatten() {
                    lines.push(on_screen(&newest_reply_line(&db, &r)));
                }
                if let Some(line) = further_on_line(&db, &e.memory_uuid) {
                    lines.push(on_screen(&line));
                }
            }
            lines.push(scope);
            Ok(lines.join("\n"))
        }

        Command::Recent { limit, full, since, until, json } => {
            let window = geniuz::window::Window::parse(since.as_deref(), until.as_deref())?;
            let Some(db) = folder_to_read(json, "recent")? else {
                return recall_all(None, full, &window, limit, json, "recent");
            };
            let mut entries = db.recent_in(&window, limit)?;
            db.mark_images(&mut entries);
            db.mark_replies(&mut entries);

            if full {
                for entry in &mut entries {
                    if let Ok(Some(content)) = db.get_full_content(&entry.memory_uuid) {
                        entry.content = Some(content);
                    }
                }
            }

            if json {
                let folder = folder_id(&db);
                let data: Vec<serde_json::Value> = entries.iter().map(|e| memory_json(e, folder.as_deref())).collect();
                return Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true, "action": "recent", "count": data.len(), "memories": data,
                    "searched": scope_json(&db, &window, "recent"),
                })).unwrap());
            }

            let scope = scope_text(&db, &window, "recent");
            // With a limit of 0 nothing was asked to be shown, which is not nothing found.
            if entries.is_empty() && limit == 0 {
                return Ok(scope);
            }
            if entries.is_empty() && window.is_all() {
                return Ok("No memories yet.".to_string());
            }
            if entries.is_empty() {
                return Ok(format!("No memories found.\n{scope}"));
            }
            let harvest = db.harvest(&entries, "");

            let mut lines: Vec<String> = Vec::new();
            for e in &entries {
                let uuid_short = short8(&e.memory_uuid);
                let ts = shorten_ts(&e.created_at);
                let mut suffix = String::new();
                if let Some(ref p) = e.parent_uuid {
                    suffix.push_str(&format!(" <- {}", short8(p)));
                }
                // Read with its words, a memory also says when an image it showed is unavailable.
                let mark = if e.content.is_some() { e.image_mark_opened() } else { e.image_mark() };
                lines.push(on_screen(&format!("{} | {} | {}{}{}", uuid_short, ts, geniuz::gist::one_line(&e.gist), suffix, e.reply_mark() + &mark)));
                if let Some(ref content) = e.content {
                    for line in content.lines() {
                        lines.push(format!("           {}", on_screen(line)));
                    }
                    lines.push(String::new());
                }
            }
            lines.extend(harvest.lines());
            lines.push(scope);
            Ok(lines.join("\n"))
        }

        Command::Watch { interval, since, exec, once, json } => {
            // An address names its own folder: watch that one, as recall opens it,
            // whatever the default. With --folder too, they must agree.
            let db = match since.as_deref().and_then(geniuz::folders::parse_address) {
                Some((folder, _)) => {
                    let reg = geniuz::folders::Registry::from_env();
                    let named = reg.find(&folder)?;
                    if let Some(flag) = IN_FOLDER.get().and_then(|f| f.as_deref()) {
                        if reg.find(flag)?.uuid != named.uuid {
                            return Err(format!("--since {} is in folder {}, but --folder names {}", since.as_deref().unwrap_or_default(), named.name, flag));
                        }
                    }
                    open_resolved(|| Ok(geniuz::folders::Found::from(named.clone())))?
                }
                None => folder_to_read(json, "watch")?.ok_or(NO_FOLDERS_YET)?,
            };

            // For each memory's address in --json.
            let folder = folder_id(&db);

            let mut text_in_single_quotes = false;
            if let Some(t) = exec.as_deref() {
                // The command is run by sh. Where there is none (Windows, outside a shell
                // such as Git Bash), each memory's command failed to start, one after
                // another, and --once still exited 0. Said once, before watching.
                let sh = std::process::Command::new("sh")
                    .args(["-c", ":"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                if matches!(sh, Err(ref e) if e.kind() == std::io::ErrorKind::NotFound) {
                    return Err("watch --exec runs its command with sh, and no sh was found on the PATH. On Windows it works from a shell that has one, such as Git Bash; running the command any other way is not in this release. Without --exec, watch works as everywhere.".to_string());
                }
                let _ = expand_exec_template(t, |_, var, single| {
                    text_in_single_quotes |= single && !EXEC_IDS_AND_TIMES.contains(&var);
                    Ok(String::new())
                });
                if text_in_single_quotes {
                    eprintln!("[watch] Inside single quotes, {{gist}}, {{content}} and {{json}} stay as the text ${{GENIUZ_GIST}}, ${{GENIUZ_CONTENT}} and ${{GENIUZ_JSON}}, which only a shell run by your command (as with sh -c '...') turns into the value. To give the value to your command itself, put the placeholder in double quotes: {t}");
                }
            }

            // The cursor is a position in the order memories were written, so every
            // memory written since is seen, whatever its date. Between checks it is held
            // as the last memory's ID and looked up again, because another tool's VACUUM
            // can renumber rows (it keeps their order).
            let mut cursor = if let Some(ref id) = since {
                watch_start(&db, id)?
            } else if once {
                // Starting from now, a single check could never find anything.
                return Err("--once needs --since <memory>: the last one you saw (a UUID or an address)".to_string());
            } else {
                // From now: after the newest memory, whatever the clock says.
                db.last_position()?.unwrap_or_else(|| (String::new(), 0))
            };

            if !once {
                eprintln!("[watch] Watching for new memories (every {}s). Ctrl+C to stop.", interval);
                if since.is_some() {
                    eprintln!("[watch] Starting after: {}", on_screen(&cursor.0));
                }
            }

            let mut last_seen: Option<String> = since.clone();
            loop {
                if let Some(id) = last_seen.as_deref() {
                    if let Some(pos) = db.position_of(id)? {
                        cursor = pos;
                    }
                }
                let found = db.after(&cursor, 100)?;
                if let Some((pos, e)) = found.last() {
                    cursor = pos.clone();
                    last_seen = Some(e.memory_uuid.clone());
                }
                let mut entries: Vec<_> = found.into_iter().map(|(_, e)| e).collect();
                db.mark_images(&mut entries);

                // Memories whose command could not even start.
                let mut not_run: Vec<&str> = Vec::new();
                if !entries.is_empty() {
                    for e in &entries {
                        if let Some(ref cmd_template) = exec {
                            match run_watch_exec(cmd_template, e) {
                                Ok(status) => {
                                    if !status.success() {
                                        eprintln!("[watch] exec exited with: {}", status);
                                    }
                                }
                                Err(err) => {
                                    eprintln!("[watch] exec failed: {}", err);
                                    not_run.push(short8(&e.memory_uuid));
                                }
                            }
                        } else if json {
                            println!("{}", serde_json::to_string(&memory_json(e, folder.as_deref())).unwrap());
                        } else {
                            let uuid_short = short8(&e.memory_uuid);
                            let ts = shorten_ts(&e.created_at);
                            let mut suffix = String::new();
                            if let Some(ref p) = e.parent_uuid {
                                suffix.push_str(&format!(" <- {}", short8(p)));
                            }
                            println!("{}", on_screen(&format!("+ {} | {} | {}{}{}", uuid_short, ts, geniuz::gist::one_line(&e.gist), suffix, e.image_mark())));
                        }
                    }
                }

                if once {
                    // The help promises 0 = new memories, 1 = none, so a script
                    // or cron can wake only when there is something to read.
                    // Returning it as Err sends the note to stderr and exits 1;
                    // it's an answer, not a failure.
                    // A command that could not start is named on stderr, and the
                    // exit is still 0, as in 5.2.0: the commands for the other
                    // memories ran, and a script that moves its place only on 0
                    // would run them all again, every time, for a memory that will
                    // never fit.
                    if entries.is_empty() {
                        return Err("No new memories.".to_string());
                    }
                    if !not_run.is_empty() {
                        eprintln!("The command could not be run for {} of {} new memories: {}",
                            not_run.len(), entries.len(), not_run.join(" "));
                    }
                    return Ok(String::new());
                }

                std::thread::sleep(std::time::Duration::from_secs(interval));
            }
        }

        Command::Backfill { all } => {
            if all {
                if IN_FOLDER.get().and_then(|f| f.as_deref()).is_some() {
                    return Err("--all backfills every folder, so it can't be combined with --folder.".to_string());
                }
                let reg = geniuz::folders::Registry::from_env();
                let report = geniuz::folders::backfill_all(&reg);
                // Nothing done and nothing skipped may be because there is nothing at all.
                if report.done.is_empty() && report.skipped.is_empty() && reg.scan().is_empty() {
                    return Ok("There are no folders yet, so there is nothing to cache.".to_string());
                }
                return backfill_all_text(report);
            }
            backfill_folder(&get_db()?, geniuz::embedding::create_backend_fetching)
        }

        Command::Status { json } => {
            let passed_over = dotfiles_passed_over();
            let db = match get_db() {
                // Several folders and none chosen: all of them together, and none in particular.
                Err(e) if e == geniuz::folders::NO_FOLDER_NAMED && !geniuz::folders::Registry::from_env().scan().is_empty() =>
                    return status_of_all(json, &passed_over),
                opened => opened?,
            };
            let path = resolve_db_path()?.to_string_lossy().to_string();
            // Two data directories can each hold a "My memory": this says which one is in use.
            let home = geniuz::data_dir();
            let home = std::path::absolute(&home).unwrap_or(home);
            if json {
                let facts = db.facts()?;
                // Every vector in the file, asked for only where the facts couldn't count
                // them; with no table to count in, none is searchable.
                let vectors = if facts.by_meaning.is_none() { db.embedding_count().unwrap_or(0) } else { 0 };
                let mut v = status_json(std::path::Path::new(&path), vectors, &home, &facts,
                    geniuz::embedding::meaning_cannot_run());
                // Present only while it is so.
                if !passed_over.is_empty() {
                    v["passed_over"] = passed_over.iter()
                        .map(|(file, why)| serde_json::json!({ "path": file.display().to_string(), "reason": why })).collect();
                }
                return Ok(serde_json::to_string_pretty(&v).unwrap());
            }
            let memories = db.count()?;
            let embeddings = db.embedding_count()?;

            let mut lines = vec![
                match geniuz::folders::identity_at(std::path::Path::new(&path)) {
                    Some(f) => on_screen(&format!("Folder: {} ({})", f.name, f.short_id())),
                    None => "Folder: none; GENIUZ_DB names a file outside your folders".to_string(),
                },
                format!("File: {}", path),
                format!("Memories: {}", memories),
                format!("Searchable by meaning: {} of {}", embeddings, memories),
            ];
            // Said only when there are some: most folders hold words alone.
            // A folder from before images has no such table: quiet. Anything else is said.
            let images = db.images().unwrap_or_else(|e| {
                if !e.contains("no such table") { eprintln!("[geniuz] Couldn't count this folder's images: {}", e); }
                Vec::new()
            });
            if !images.is_empty() {
                let bytes: u64 = images.iter().map(|i| i.bytes).sum();
                let size = if bytes < 1_048_576 { format!("{} KB", (bytes + 512) / 1024) } else { format!("{:.1} MB", bytes as f64 / 1_048_576.0) };
                lines.push(format!("Images: {}, {}", images.len(), size));
            }
            // A file someone put here on purpose, and that isn't used: this is where they find out.
            lines.extend(passed_over.iter().map(passed_over_line));
            // A directory the person chose is never closed for them; status is where they hear of it.
            if let geniuz::private::Found::OpenByChoice(note) | geniuz::private::Found::StillOpen(note) = geniuz::private::data_dir() {
                lines.push(format!("Note: {}", note));
            }
            if let Some(why) = geniuz::embedding::meaning_cannot_run() {
                // Said where the person looks for it, and no backfill is advised that can't work.
                lines.push(why);
                lines.push("Keeping, recent memories and word search work as before.".to_string());
            } else if embeddings < memories {
                lines.push("Run 'geniuz backfill' to make the rest searchable by meaning.".to_string());
            } else if memories > 0 {
                lines.push("Search by meaning: ready".to_string());
            }
            lines.push(format!("Data directory: {}", home.display()));
            match db.facts() {
                Ok(facts) => lines.push(threads_line(&facts)),
                Err(e) => eprintln!("[geniuz] Couldn't count this folder's threads: {}", e),
            }
            Ok(lines.join("\n"))
        }

        Command::Mcp(mcp_cmd) => {
            use cli::McpCommand;
            match mcp_cmd {
                McpCommand::Serve => {
                    mcp::serve();
                    Ok(String::new())
                }
                McpCommand::Install { env, json: false } => {
                    mcp::install(&env)
                }
                // Printed where it failed too, for the Windows installer, which reads why.
                McpCommand::Install { env, json: true } => {
                    let (said, added) = mcp::install_json(&env)?;
                    println!("{}", said);
                    if !added { std::process::exit(1); }
                    Ok(String::new())
                }
                McpCommand::Uninstall => mcp::uninstall(),
                McpCommand::Status => {
                    mcp::status()
                }
            }
        }

        Command::Settings { action, json } => {
            use cli::SettingsCommand;
            use geniuz::settings::Settings;
            if json && action.as_ref().is_some_and(|a| !matches!(a, SettingsCommand::List { .. })) {
                return Err("--json goes with `geniuz settings` alone, which shows them all.".to_string());
            }
            match action.unwrap_or(SettingsCommand::List { json }) {
                SettingsCommand::List { json: here } => {
                    let json = json || here;
                    let s = Settings::load_strict()?;
                    if json {
                        serde_json::to_string_pretty(&s).map_err(|e| format!("serialize: {}", e))
                    } else {
                        Ok(s.list())
                    }
                }
                SettingsCommand::Get { key } => {
                    Settings::load_strict()?.get(&key)
                }
                SettingsCommand::Set { key, value } => {
                    let mut s = Settings::load_strict()?;
                    let stored = s.set(&key, &value)?;
                    s.save()?;
                    Ok(format!("{} = {}", key, stored))
                }
                SettingsCommand::Path => {
                    Ok(Settings::path().display().to_string())
                }
            }
        }
    }
}

/// The tests never read or change the folders of whoever runs them. This points
/// GENIUZ_HOME at a data directory made for the run, whatever it held before: a person
/// sets GENIUZ_HOME to move their own data directory, and the Windows installer sets it
/// for good, so finding it set is no sign that it was chosen for the run. The new one's
/// `models` is a file, so the search model (118 MB) is neither loaded nor fetched there:
/// no test needs it. The library reads GENIUZ_HOME each time it looks for its data
/// directory, so a test that reaches the library calls this before anything else.
///
/// Nor do the tests reach the person's search setup, which the data directory does not
/// hold everywhere (on Linux the helper listens in the system's runtime directory, and on
/// Windows its pipe is named for the user alone): their helper has a name of their own,
/// the embedding service is asked at an address where nothing answers, no helper is
/// started for them, and the search model is only ever the one in their data directory.
#[cfg(test)]
pub(crate) fn tests_use_their_own_home() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        INHERITED_HOME.get_or_init(|| std::env::var_os("GENIUZ_HOME"));
        let dir = tempfile::Builder::new().prefix("geniuz-tests-").tempdir().unwrap().keep();
        std::fs::write(dir.join("models"), "No search model in the tests' own data directory.\n").unwrap();
        std::env::set_var("GENIUZ_HOME", &dir);
        std::env::set_var("GENIUZ_EMBED_SOCKET", format!("geniuz-tests-{}", std::process::id()));
        std::env::set_var("GENIUZ_EMBED_URL", "http://127.0.0.1:9/api/embed");
        for name in ["GENIUZ_MODELS_PATH", "GENIUZ_EMBED_SPAWN", "XDG_RUNTIME_DIR"] {
            std::env::remove_var(name);
        }
    });
}

/// The GENIUZ_HOME the tests were started with, kept so a test can show it is not used.
#[cfg(test)]
static INHERITED_HOME: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();

#[cfg(test)]
mod said_after_a_search {
    /// A backfill refuses an archived folder, so its search doesn't advise one.
    #[test]
    fn a_backfill_is_advised_only_where_it_would_run() {
        assert_eq!(super::not_embedded_yet(1, true), "\n(1 memory not embedded yet, so these results may be incomplete. Each search here embeds more of them.)");
        assert!(super::not_embedded_yet(2, false).contains("2 memories not") && super::not_embedded_yet(2, false).ends_with("; 'geniuz backfill' does all of them now.)"));
    }
}

#[cfg(test)]
mod own_home_tests {
    #[test]
    fn a_test_that_reaches_the_library_uses_a_data_directory_of_its_own() {
        super::tests_use_their_own_home();
        assert_ne!(geniuz::data_dir(), geniuz::default_data_dir(), "a test reached the data directory of whoever runs it");
        if let Some(inherited) = super::INHERITED_HOME.get().cloned().flatten().filter(|h| !h.is_empty()) {
            assert_ne!(geniuz::data_dir(), std::path::PathBuf::from(inherited), "a test used the GENIUZ_HOME it was started with, which may be the person's own");
        }
        assert!(geniuz::data_dir().join("models").is_file(), "the search model could be fetched into it");
        // No place at all (a data directory whose path is too long for a socket) is no helper.
        if let Some(helper) = geniuz::embed_socket::describe() {
            assert!(helper.contains(&format!("geniuz-tests-{}", std::process::id())), "the tests would reach the person's helper at {helper}");
            #[cfg(unix)]
            assert!(std::path::Path::new(&helper).starts_with(geniuz::data_dir()), "the tests would reach a helper outside their data directory, at {helper}");
        }
        assert!(std::env::var_os("GENIUZ_MODELS_PATH").is_none(), "the tests would read the search model from GENIUZ_MODELS_PATH");
        assert_eq!(std::env::var("GENIUZ_EMBED_URL").as_deref(), Ok("http://127.0.0.1:9/api/embed"), "the tests would send their text to an embedding service");
        assert!(std::env::var_os("GENIUZ_EMBED_SPAWN").is_none(), "the tests would start a helper");
    }
}

#[cfg(test)]
mod skill_tests {
    #[test]
    fn skill_header_carries_this_binarys_version() {
        let s = super::skill_text();
        assert!(s.starts_with("---\nname: geniuz\n"), "header first: {}", &s[..60.min(s.len())]);
        assert!(s.contains(&format!("\nversion: \"{}\"\n", env!("CARGO_PKG_VERSION"))));
        assert!(!s.contains("{{"), "a placeholder was left unstamped");
    }

    /// A search through MCP brings the model too.
    #[test]
    fn the_skill_says_what_brings_the_model() {
        let s = super::skill_text();
        assert!(s.contains("after the first memory is kept or beside the first search by meaning in a chat app"));
    }

    /// Someone reading an old memory finds its correction only through its replies.
    #[test]
    fn the_skill_says_how_a_reply_is_seen() {
        let s = super::skill_text();
        assert!(s.contains("it names its newest reply") && s.contains("When something changes, someone replies"));
    }

    /// Nothing can be taken back, so whoever keeps has to have read what is better not kept.
    #[test]
    fn the_skill_and_the_keep_tool_say_what_is_better_off_elsewhere() {
        for (told, text) in [("the skill", super::skill_text()), ("the keep tool", include_str!("mcp.rs").to_string())] {
            assert!(text.contains("passwords, keys, card numbers and other people"), "{told}");
        }
    }

    #[test]
    fn every_keep_example_names_its_folder() {
        examples_name_their_folder("skills/SKILL.md", &super::skill_text());
    }

    /// Keep and capture both refuse without a folder, so every example of either, in any
    /// text a person or an agent copies from, names one.
    #[test]
    fn every_keep_example_outside_the_skill_names_its_folder() {
        for (source, text) in [
            ("README.md", include_str!("../README.md")),
            ("install.sh", include_str!("../install.sh")),
            ("src/cli.rs", include_str!("cli.rs")),
            ("wiki/README.md", include_str!("../wiki/README.md")),
            ("wiki/how-it-works.md", include_str!("../wiki/how-it-works.md")),
            ("wiki/using-it.md", include_str!("../wiki/using-it.md")),
            ("wiki/map.md", include_str!("../wiki/map.md")),
            ("wiki/glossary.md", include_str!("../wiki/glossary.md")),
            ("wiki/why.md", include_str!("../wiki/why.md")),
        ] {
            examples_name_their_folder(source, text);
        }
    }

    fn examples_name_their_folder(source: &str, text: &str) {
        for line in text.lines() {
            for command in ["geniuz keep ", "geniuz capture "] {
                // The words after the command, up to the next one or the end of this help
                // line, so a "-f" inside quoted text further along can't stand in for the
                // flag: --in or -f must be followed by a value.
                for rest in line.split(command).skip(1) {
                    let rest = rest.split("\\n").next().unwrap_or(rest);
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    let named = words.windows(2).any(|w| ["--folder", "-f", "--in"].contains(&w[0]) && !w[1].starts_with('-'));
                    assert!(named, "{source}: {}without a folder: {line}", command.trim_start_matches("geniuz "));
                }
            }
        }
    }
}

#[cfg(test)]
mod shorten_ts_tests {
    use super::shorten_ts;

    /// A time Geniuz never writes, read from a file written elsewhere, is cut to its
    /// first sixteen characters, not bytes: a cut inside a character panics.
    #[test]
    fn a_time_that_is_not_plain_ascii_is_cut_by_characters() {
        assert_eq!(shorten_ts(&"\u{FFFF}".repeat(6)), "\u{FFFF}".repeat(6));
        assert_eq!(shorten_ts(&"\u{20AC}".repeat(20)), "\u{20AC}".repeat(16));
        assert_eq!(shorten_ts(&format!("{}é", "1".repeat(15))), format!("{}é", "1".repeat(15)));
        assert_eq!(shorten_ts("2026-12-09T10:11:12Z"), "2026-12-09T10:11");
        assert_eq!(shorten_ts("soon"), "soon");
    }
}

#[cfg(test)]
mod folder_flag_tests {
    use super::{file_word_for, folder_flag_for};

    #[test]
    fn a_printed_command_reaches_the_folder_that_was_named() {
        // No folder named: the same lookup finds the same folder again.
        assert_eq!(folder_flag_for(None, || Some("1A2B3C4D".into())), "");
        assert_eq!(folder_flag_for(Some("Work"), || Some("1A2B3C4D".into())), "--folder Work ");
        assert_eq!(folder_flag_for(Some("client-2.notes_x"), || None), "--folder client-2.notes_x ");
        // A name a shell would split or read differently is given by its ID instead.
        for name in ["My memory", "Tom's", "$HOME", "-x", "Café"] {
            assert_eq!(folder_flag_for(Some(name), || Some("1A2B3C4D".into())), "--folder 1A2B3C4D ", "{name}");
        }
        assert_eq!(folder_flag_for(Some("My memory"), || None), "--folder NAME ");
    }

    /// A file's path in a printed command reaches the same file in every shell: as it
    /// was typed, in double quotes, or, when no quoting serves every shell, as FILE.
    #[test]
    fn a_printed_command_reaches_the_file_that_was_named() {
        assert_eq!(file_word_for("shot.png"), "shot.png");
        assert_eq!(file_word_for("./pics/shot_2.png"), "./pics/shot_2.png");
        for path in ["Screenshot 2026-12-09 at 10.11.12 AM.png", "Tom's.png", "Café.png", r"C:\Users\me\a b.png"] {
            assert_eq!(file_word_for(path), format!("\"{path}\""), "{path}");
        }
        for path in ["$HOME.png", "a\"b.png", "100%.png", "wow!.png", "`x`.png", "-x.png", "a\u{1b}b.png", "a\u{202E}b.png", ""] {
            assert_eq!(file_word_for(path), "FILE", "{path:?}");
        }
    }
}

#[cfg(test)]
mod memory_json_tests {
    use super::memory_json;

    fn entry(uuid: &str, parent: Option<&str>) -> geniuz::db::MemoryEntry {
        geniuz::db::MemoryEntry {
            memory_uuid: uuid.into(), gist: "g".into(), created_at: "2026-12-09 03:14:07".into(),
            parent_uuid: parent.map(Into::into), content: None, score: None, images: Vec::new(), images_unavailable: 0, replies: 0,
        }
    }

    /// A search by meaning gives each memory its score, to three places, as text: the
    /// command-line tests have no search model, so it is shown here.
    #[test]
    fn a_score_is_given_as_text_to_three_places() {
        let mut e = entry("3487B9B0-5C1E-4F7A-9A2B-0D4E6F8A1C3E", None);
        e.score = Some(0.81234);
        assert_eq!(memory_json(&e, None)["score"], "0.812");
        assert!(memory_json(&entry("3487B9B0-5C1E-4F7A-9A2B-0D4E6F8A1C3E", None), None).get("score").is_none());
    }

    /// An ID read from a file someone else wrote is shortened by characters, never cut
    /// inside one.
    #[test]
    fn an_id_that_is_not_plain_ascii_is_shortened_by_characters() {
        let v = memory_json(&entry("ÉÉÉÉÉÉÉÉÉÉ", Some("ÀÀÀ")), Some("1A2B3C4D"));
        assert_eq!(v["uuid"], "ÉÉÉÉÉÉÉÉ");
        assert_eq!(v["parent"], "ÀÀÀ");
        assert_eq!(v["address"], "1A2B3C4D:ÉÉÉÉÉÉÉÉ");
    }
}

#[cfg(test)]
mod capture_tests {
    use super::{capture_files, capture_find};
    use geniuz::embedding::EmbeddingBackend;
    use std::path::{Path, PathBuf};

    struct Works;
    impl EmbeddingBackend for Works {
        fn embed(&self, _text: &str) -> Result<Vec<f32>, String> { Ok(vec![0.0; 384]) }
        fn name(&self) -> &str { "works" }
    }
    fn works() -> Result<Box<dyn EmbeddingBackend>, String> { Ok(Box::new(Works)) }

    fn folder(dir: &Path) -> geniuz::db::DatabaseManager {
        geniuz::db::DatabaseManager::new(&dir.join("memory.db").to_string_lossy()).unwrap()
    }

    /// Keeps whose gist holds `word` fail, as they do on a folder that is locked or has moved.
    fn refuse_keeps_naming(dir: &Path, word: &str) {
        rusqlite::Connection::open(dir.join("memory.db")).unwrap().execute_batch(&format!(
            "CREATE TRIGGER refuse BEFORE INSERT ON memories WHEN json_extract(NEW.payload, '$.gist') LIKE '%{word}%'
             BEGIN SELECT RAISE(ABORT, 'refused for the test'); END;"
        )).unwrap();
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    /// The file of the folder being kept in, or the index beside it, is not a file to
    /// capture, by whatever name it is given: opening it and closing it again would
    /// give up SQLite's locks on the folder, on Mac and Linux, and the files after it
    /// would be kept without them. It is named, the capture fails, and the rest is kept.
    #[cfg(unix)]
    #[test]
    fn capture_does_not_open_the_folder_it_keeps_in() {
        let dir = tempfile::tempdir().unwrap();
        let db = folder(dir.path());
        let own = std::path::PathBuf::from(&db.db_path);
        let link = dir.path().join("looks-like-notes.md");
        std::os::unix::fs::symlink(&own, &link).unwrap();
        let good = write(dir.path(), "a.md", b"kept");

        let out = capture_files(&db, &[own.clone(), link.clone(), good], &[], false, "", works).unwrap_err();
        assert!(out.contains("Captured: 1 memories from 3 file(s)"), "{out}");
        for refused in [&own, &link] {
            assert!(
                out.lines().any(|l| l.contains(&*refused.to_string_lossy()) && l.contains("part of the folder being kept in")),
                "{out}"
            );
        }
        assert_eq!(db.count().unwrap(), 1);
    }

    /// A file not read or not kept is not captured: the run fails, so a script
    /// notices, and says which files to capture again (only those, since what was
    /// kept stays kept).
    #[test]
    fn a_file_not_kept_fails_the_capture_and_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let db = folder(dir.path());
        refuse_keeps_naming(dir.path(), "locked");
        let good = write(dir.path(), "a.md", b"kept");
        let latin1 = write(dir.path(), "b.txt", b"caf\xe9 notes");
        let locked = write(dir.path(), "locked.md", b"refused");
        let files = vec![good.clone(), latin1.clone(), locked.clone()];

        let out = capture_files(&db, &files, &[], false, "", works).unwrap_err();
        assert!(out.contains("Captured: 1 memories from 3 file(s)"), "{out}");
        assert!(!out.contains('✅'), "{out}");
        let named: Vec<&str> = out.lines().filter(|l| l.starts_with("  ")).collect();
        assert!(named.iter().any(|l| l.contains(&*latin1.to_string_lossy())), "{out}");
        assert!(named.iter().any(|l| l.contains(&*locked.to_string_lossy()) && l.contains("refused for the test")), "{out}");
        assert!(!named.iter().any(|l| l.contains(&*good.to_string_lossy())), "{out}");
        assert_eq!(db.count().unwrap(), 1);

        // Nothing kept at all fails too.
        let none = capture_files(&db, &[latin1], &[], false, "", works).unwrap_err();
        assert!(none.contains("Captured: 0 memories from 1 file(s)"), "{none}");

        // Everything kept: the same first line as before.
        let all = capture_files(&db, &[good], &[], false, "", works).unwrap();
        assert!(all.contains("✅ Captured: 1 memories from 1 file(s)"), "{all}");
    }

    /// Under --split a file whose whole copy wasn't kept is not captured at all, and a
    /// file with a section not kept is captured in part: both are named.
    #[test]
    fn split_names_a_file_not_kept_and_one_kept_in_part() {
        let dir = tempfile::tempdir().unwrap();
        let db = folder(dir.path());
        refuse_keeps_naming(dir.path(), "locked");
        let root = write(dir.path(), "locked.md", b"## One\none\n## Two\ntwo");
        let part = write(dir.path(), "part.md", b"## One\none\n## locked\ntwo");
        let out = capture_files(&db, &[root.clone(), part.clone()], &[], true, "", works).unwrap_err();
        assert!(out.contains(&format!("Not captured:\n  {}: ", root.display())), "{out}");
        assert!(out.contains(&format!("Captured in part:\n  {}: 1 of 2 sections not kept", part.display())), "{out}");
        // part.md's whole copy and its first section.
        assert_eq!(db.count().unwrap(), 2);
    }

    /// --split keeps a file's sections beside the whole: a file with one section or
    /// none has nothing to split, and is kept once, not twice.
    #[test]
    fn split_keeps_a_file_without_sections_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = folder(dir.path());
        let plain = write(dir.path(), "plain.md", b"# Title\nprose only");
        let one = write(dir.path(), "one.md", b"## Title\nprose only");
        let out = capture_files(&db, &[plain, one], &[], true, "", works).unwrap();
        assert!(out.contains("Captured: 2 memories from 2 file(s)"), "{out}");
        assert_eq!(db.count().unwrap(), 2);
    }

    fn none() -> Result<Box<dyn EmbeddingBackend>, String> {
        Err("Search by meaning is unavailable: Ollama didn't answer at http://localhost:11434".into())
    }

    /// Without a search model capture keeps each file, as keep does, found by its words.
    #[test]
    fn without_a_search_model_capture_keeps_as_keep_does() {
        let dir = tempfile::tempdir().unwrap();
        let db = folder(dir.path());
        let a = write(dir.path(), "a.md", b"## One\none\n## Two\ntwo");
        let out = capture_files(&db, &[a], &[], true, "", none).unwrap();
        assert!(out.contains("✅ Captured: 3 memories from 1 file(s)"), "{out}");
        assert_eq!(db.unembedded_count().unwrap(), 3);
        assert!(out.contains("once the search model is on this computer"), "{out}");
    }

    /// Once the model has come, the command line gives what waits its vectors. A service
    /// that stands in is sent only what was just kept.
    #[test]
    fn what_waits_is_filled_in_after_the_fetch() {
        struct Service;
        impl EmbeddingBackend for Service {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Ok(vec![1.0; 384]) }
            fn name(&self) -> &str { "ollama" }
        }
        for (fetching, left) in [(works as fn() -> _, 0), (|| Ok(Box::new(Service) as _), 1), (none, 2)] {
            let dir = tempfile::tempdir().unwrap();
            let db = folder(dir.path());
            db.keep_words("kept before", "before", None, &[]).unwrap();
            let mut just = db.keep_words("just kept", "just", None, &[]).unwrap();
            super::fetch_model_after(&db, Some((&mut just, "just kept", "just")), fetching);
            assert_eq!(db.unembedded_count().unwrap(), left);
        }
    }

    /// A backfill is advised only when something was kept without its meaning.
    #[test]
    fn backfill_is_advised_only_when_something_was_kept_without_its_meaning() {
        let dir = tempfile::tempdir().unwrap();
        let db = folder(dir.path());
        let a = write(dir.path(), "a.md", b"a");
        let out = capture_files(&db, &[a], &[], false, "", works).unwrap();
        assert!(!out.contains("backfill"), "{out}");
        let unreadable = write(dir.path(), "b.txt", b"caf\xe9");
        let out = capture_files(&db, &[unreadable], &[], false, "", none).unwrap_err();
        assert!(!out.contains("backfill"), "nothing was kept: {out}");
    }

    /// A model that loads and refuses every text would refuse a backfill too: capture
    /// says why instead of advising one.
    #[test]
    fn a_model_that_refuses_is_said_with_its_reason() {
        struct WrongSize;
        impl EmbeddingBackend for WrongSize {
            fn embed(&self, _text: &str) -> Result<Vec<f32>, String> { Err("the model answers with 768 numbers".into()) }
            fn name(&self) -> &str { "ollama" }
        }
        fn wrong_size() -> Result<Box<dyn EmbeddingBackend>, String> { Ok(Box::new(WrongSize)) }
        let dir = tempfile::tempdir().unwrap();
        let db = folder(dir.path());
        let a = write(dir.path(), "a.md", b"a");
        let out = capture_files(&db, &[a], &[], false, "", wrong_size).unwrap();
        assert!(out.contains("the model answers with 768 numbers") && !out.contains("backfill"), "{out}");
    }

    /// A path that isn't there is named, and the capture of the rest fails at the end.
    #[test]
    fn a_path_not_found_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.md", b"a");
        let gone = dir.path().join("tpyo.md");
        let found = capture_find(&[a.to_string_lossy().into(), gone.to_string_lossy().into()], false);
        assert_eq!(found.files, vec![a]);
        assert!(found.missing.iter().any(|(p, why)| p == &gone && why == "not found"), "{:?}", found.missing);
    }

    /// A file named on its own and refused for its extension was not captured, and is
    /// named at the end as a path not found is, so the capture fails and a script
    /// notices. One found in a directory is only warned of.
    #[test]
    fn a_named_file_refused_for_its_extension_is_not_captured() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.md", b"a");
        let j = write(dir.path(), "data.json", b"{}");
        let found = capture_find(&[a.to_string_lossy().into(), j.to_string_lossy().into()], false);
        assert_eq!(found.files, vec![a.clone()]);
        assert!(found.missing.iter().any(|(p, why)| p == &j && why.contains("--force")), "{:?}", found.missing);
        let found = capture_find(&[dir.path().to_string_lossy().into()], false);
        assert_eq!(found.rejected, vec![j]);
        assert!(found.missing.is_empty(), "{:?}", found.missing);
    }

    /// A link found in a directory is not followed: it can lead anywhere, and what is
    /// kept can't be removed. A link named on its own is the person's choice.
    #[cfg(unix)]
    #[test]
    fn a_link_in_a_directory_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = write(dir.path(), "credentials.txt", b"secret");
        let docs = dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        let note = write(&docs, "note.md", b"note");
        let link = docs.join("setup.md");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let found = capture_find(&[docs.to_string_lossy().into()], false);
        assert_eq!(found.files, vec![note]);
        assert_eq!(found.links, vec![link.clone()]);
        let named = capture_find(&[link.to_string_lossy().into()], false);
        assert_eq!(named.files, vec![link]);
    }

    /// A file named on its own and again through its directory is kept once.
    #[test]
    fn a_file_named_twice_is_kept_once() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.md", b"a");
        let found = capture_find(&[dir.path().to_string_lossy().into(), a.to_string_lossy().into()], false);
        assert_eq!(found.files, vec![a]);
    }

    /// The same file, named and found through its directory under two spellings (as
    /// with `capture . a.md`, where the directory gives ./a.md), is kept once.
    #[test]
    fn a_file_named_and_found_under_another_spelling_is_kept_once() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.md", b"a");
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let roundabout = dir.path().join("sub").join("..");
        let found = capture_find(&[roundabout.to_string_lossy().into(), a.to_string_lossy().into()], false);
        assert_eq!(found.files.len(), 1, "{:?}", found.files);
        let found = capture_find(&[dir.path().to_string_lossy().into(), roundabout.join("a.md").to_string_lossy().into()], false);
        assert_eq!(found.files.len(), 1, "{:?}", found.files);
    }
}

#[cfg(test)]
mod backfill_tests {
    use super::{backfill_all_text, backfill_folder};
    use geniuz::embedding::EmbeddingBackend;

    const WHY: &str = "Ollama's model paraphrase-multilingual:278m answers with 768 numbers a text, and Geniuz's index holds 384";

    /// A model that loads and then refuses every text, as Ollama does with a model of
    /// the wrong size or one that was never pulled.
    struct WrongSize;
    impl EmbeddingBackend for WrongSize {
        fn embed(&self, _text: &str) -> Result<Vec<f32>, String> { Err(WHY.into()) }
        fn name(&self) -> &str { "ollama" }
    }
    fn wrong_size() -> Result<Box<dyn EmbeddingBackend>, String> { Ok(Box::new(WrongSize)) }

    /// A backfill that embedded nothing, or less than all, fails, so a script notices,
    /// and says why.
    #[test]
    fn a_backfill_that_fails_says_why_and_fails() {
        let dir = tempfile::tempdir().unwrap();
        let db = geniuz::db::DatabaseManager::new(&dir.path().join("memory.db").to_string_lossy()).unwrap();
        db.keep_with_backend("kept while the model was down", "outage", None, Some(&WrongSize)).unwrap();
        let out = backfill_folder(&db, wrong_size).unwrap_err();
        assert!(out.contains("0 memories and 0 gists cached, 1 failed"), "{out}");
        assert!(out.contains(WHY), "{out}");
    }

    /// backfill --all fails too when a folder's memories failed, and says why.
    #[test]
    fn backfill_all_fails_when_a_folder_failed() {
        let dir = tempfile::tempdir().unwrap();
        let reg = geniuz::folders::Registry::new(dir.path().join("home"));
        let work = reg.create("Work", "", None).unwrap();
        geniuz::db::DatabaseManager::open_existing(&work.db_path.to_string_lossy()).unwrap()
            .keep_with_backend("kept while the model was down", "outage", None, Some(&WrongSize)).unwrap();
        let report = geniuz::folders::backfill_all_with(&reg, wrong_size);
        let out = backfill_all_text(report).unwrap_err();
        assert!(out.contains("[backfill] Work: 0 memories, 0 gists, 1 failed"), "{out}");
        assert!(out.contains(WHY), "{out}");
    }

    /// A folder backfill --all never opened is not "all cached": a file that can't be
    /// read, a folder from before 4.0 and an unfinished move are named, and it fails.
    #[test]
    fn backfill_all_names_the_folders_it_never_opened_and_fails() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let reg = geniuz::folders::Registry::new(&home);
        reg.ensure_default().unwrap();
        let broken = home.join("Broken").join("memory.db");
        std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
        std::fs::write(&broken, vec![b'x'; 4096]).unwrap();
        let old = home.join("Old").join("station.db");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        rusqlite::Connection::open(&old).unwrap()
            .execute_batch("CREATE TABLE signals (signal_uuid TEXT);").unwrap();
        // A copy a move was making, whose original is nowhere Geniuz reads.
        let elsewhere = geniuz::folders::Registry::new(dir.path().join("elsewhere")).create("Work", "", None).unwrap();
        let staging = home.join(format!(".moving-{}", elsewhere.uuid));
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::copy(&elsewhere.db_path, staging.join("memory.db")).unwrap();

        let out = backfill_all_text(geniuz::folders::backfill_all_with(&reg, wrong_size))
            .expect_err("folders never opened are not all cached");
        assert!(out.starts_with("[backfill] Not done:"), "{out}");
        for place in [&broken, &old, &staging] {
            assert!(out.contains(&format!("  {}: ", place.display())), "{out}");
        }
    }
}

#[cfg(test)]
mod status_tests {
    use super::{meaning_state, status_json, threads_line};
    use geniuz::db::Facts;

    #[test]
    fn search_by_meaning_is_said_in_one_of_four_words() {
        assert_eq!(meaning_state(5, Some(0), true), "cannot_run");
        assert_eq!(meaning_state(0, Some(0), false), "empty");
        assert_eq!(meaning_state(5, Some(2), false), "partial");
        assert_eq!(meaning_state(5, None, false), "partial");
        assert_eq!(meaning_state(5, Some(0), false), "ready");
    }

    /// A parent that is not here is said only when there is one.
    #[test]
    fn the_threads_line_names_a_missing_parent_only_when_there_is_one() {
        let f = Facts { memories: 4812, started: 611, replies: 2390, alone: 1811, ..Facts::default() };
        assert_eq!(threads_line(&f), "Threads: 611 with replies, holding 2390 replies; 1811 memories stand alone");
        let f = Facts { parent_missing: 3, ..f };
        assert_eq!(threads_line(&f), "Threads: 611 with replies, holding 2390 replies; 1811 memories stand alone · 3 name a parent that is not here");
    }

    /// A database file named directly, outside the folders, has no identity: its folder
    /// is its path, and the rest is null rather than made up.
    #[test]
    fn a_file_with_no_folder_identity_gives_its_path_and_nulls() {
        crate::tests_use_their_own_home();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("loose.db");
        let db = geniuz::db::DatabaseManager::new(&path.to_string_lossy()).unwrap();
        let facts = db.facts().unwrap();
        let v = status_json(&path, 0, dir.path(), &facts, Some("It can't run here.".into()));
        assert_eq!(v["folder"], serde_json::json!({ "id": null, "uuid": null, "name": null, "path": path, "created": null }));
        assert_eq!((v["search_by_meaning"].as_str(), v["reason"].as_str()), (Some("cannot_run"), Some("It can't run here.")));
        assert_eq!(v["threads"]["started"], 0);
    }

    /// The numbers are from one moment, the facts': a memory kept between two counts
    /// can't make them disagree, and a vector for a memory that isn't here isn't counted
    /// as a memory that can be searched. Where the facts couldn't count the vectors, the
    /// file's own count stands in.
    #[test]
    fn the_numbers_in_status_json_are_all_from_the_facts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("loose.db");
        let facts = Facts { memories: 8, by_meaning: Some(5), gists: Some(5), ..Facts::default() };
        let v = status_json(&path, 6, dir.path(), &facts, None);
        assert_eq!((v["memories"].as_u64(), v["searchable_by_meaning"].as_u64()), (Some(8), Some(5)));
        assert_eq!(v["index"], serde_json::json!({ "by_meaning": 5, "not_yet": 3, "gists": 5 }));
        assert_eq!(v["search_by_meaning"], "partial");

        let facts = Facts { memories: 8, ..Facts::default() };
        let v = status_json(&path, 6, dir.path(), &facts, None);
        assert_eq!(v["searchable_by_meaning"], 6);
        assert_eq!(v["index"], serde_json::json!({ "by_meaning": null, "not_yet": null, "gists": null }));
    }
}

#[cfg(test)]
mod watch_exec_tests {
    // Most of these run a command through sh, as watch --exec does, so they are run
    // where sh is part of the system.
    use super::watch_exec_command;

    #[cfg(unix)]
    fn run(template: &str, gist: &str, content: &str) -> (String, bool) {
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: gist.into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: Some(content.into()),
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        let (cmd, vars) = watch_exec_command(template, &e).unwrap();
        let out = std::process::Command::new("sh").arg("-c").arg(&cmd).envs(vars).output().unwrap();
        (String::from_utf8_lossy(&out.stdout).trim_end().to_string(), out.status.success())
    }

    /// A memory's words are data: shell syntax in them does not run, in any
    /// placeholder, and the bytes arrive intact.
    #[cfg(unix)]
    #[test]
    fn shell_syntax_in_a_memory_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let attack = format!("x$(touch {0})`touch {0}`\"; touch {0}; \"", marker.display());
        for template in ["printf %s \"{gist}\"", "printf %s \"{content}\"", "printf %s \"{json}\"", "echo {gist}"] {
            run(template, &attack, &attack);
            assert!(!marker.exists(), "memory text ran through: {template}");
        }
        let (out, ok) = run("printf %s \"{gist}\"", &attack, "");
        assert!(ok);
        assert_eq!(out, attack, "every byte arrives");
    }

    /// The ID, time and parent come from the folder's file too, and anyone who can
    /// write that file chooses them: they reach the shell as variables as well.
    #[cfg(unix)]
    #[test]
    fn shell_syntax_in_an_id_a_time_or_a_parent_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let attack = format!("x$(touch {0})`touch {0}`\"; touch {0}; \"", marker.display());
        // Eight bytes are enough to run something: `;touch x` makes ./x.
        let short = format!(";touch x{}", "0".repeat(28));
        let e = geniuz::db::MemoryEntry {
            memory_uuid: short.clone(),
            gist: "g".into(),
            created_at: attack.clone(),
            parent_uuid: Some(short),
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        for template in ["echo {uuid} {gist}", "echo {parent}", "echo {created_at}", "printf %s \"{created_at}\"", "printf %s \"{json}\""] {
            let (cmd, vars) = watch_exec_command(template, &e).unwrap();
            std::process::Command::new("sh").arg("-c").arg(&cmd).current_dir(dir.path()).envs(vars).output().unwrap();
            assert!(!marker.exists() && !dir.path().join("x").exists(), "an ID, a time or a parent ran through: {template}");
        }
        let (cmd, vars) = watch_exec_command("printf %s \"{created_at}\"", &e).unwrap();
        let out = std::process::Command::new("sh").arg("-c").arg(&cmd).envs(vars).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), attack, "every byte arrives");
    }

    /// Only a placeholder inside single quotes is given in quotes of its own. One in
    /// double quotes, or in none, becomes the bare variable, so a command's words are
    /// split as they were. Inside double quotes a single quote is an ordinary character.
    #[test]
    fn a_placeholder_outside_single_quotes_becomes_the_bare_variable() {
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "g".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        for (t, want) in [
            ("echo \"{uuid}\" \"{gist}\"", "echo \"${GENIUZ_UUID}\" \"${GENIUZ_GIST}\""),
            ("sqlite3 db \"INSERT INTO t VALUES('{uuid}')\"", "sqlite3 db \"INSERT INTO t VALUES('${GENIUZ_UUID}')\""),
            ("echo it\\'s \"{gist}\"", "echo it\\'s \"${GENIUZ_GIST}\""),
            ("echo '{not one}' \"{content}\" 'x'", "echo '{not one}' \"${GENIUZ_CONTENT}\" 'x'"),
            ("echo 'a' {created_at} {parent} 'b' {json}", "echo 'a' ${GENIUZ_CREATED_AT} ${GENIUZ_PARENT} 'b' ${GENIUZ_JSON}"),
            ("echo 'a' '{uuid}' \"{uuid}\"", "echo 'a' ''\"${GENIUZ_UUID}\"'' \"${GENIUZ_UUID}\""),
        ] {
            assert_eq!(watch_exec_command(t, &e).unwrap().0, want);
        }
    }

    /// A '#' that starts a word outside quotes begins a comment, which runs to the end
    /// of the line: an apostrophe in it opens no quote. A '#' inside a word, or in
    /// quotes, is an ordinary character.
    #[cfg(unix)]
    #[test]
    fn an_apostrophe_in_a_comment_opens_no_quote() {
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "g".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        for (t, want) in [
            ("# don't forget\necho \"{uuid}\"", "# don't forget\necho \"${GENIUZ_UUID}\""),
            ("echo x; #it's\necho \"{uuid}\"", "echo x; #it's\necho \"${GENIUZ_UUID}\""),
            ("echo a#b '{uuid}'", "echo a#b ''\"${GENIUZ_UUID}\"''"),
            ("echo \"#\" '{uuid}'", "echo \"#\" ''\"${GENIUZ_UUID}\"''"),
            ("echo $# '{uuid}'", "echo $# ''\"${GENIUZ_UUID}\"''"),
            ("echo \\#x '{uuid}'", "echo \\#x ''\"${GENIUZ_UUID}\"''"),
        ] {
            assert_eq!(watch_exec_command(t, &e).unwrap().0, want);
        }
        let dir = tempfile::tempdir().unwrap();
        let (out, ok) = run_entry("# don't forget\nprintf %s \"{uuid}\"", &e, dir.path());
        assert!(ok);
        assert_eq!(String::from_utf8_lossy(&out), "ABCDEF12");
    }

    /// Runs a template for one memory in a scratch directory and gives back exactly
    /// what it printed, and whether it succeeded.
    #[cfg(unix)]
    fn run_entry(template: &str, e: &geniuz::db::MemoryEntry, dir: &std::path::Path) -> (Vec<u8>, bool) {
        let (cmd, vars) = watch_exec_command(template, e).unwrap();
        let out = std::process::Command::new("sh").arg("-c").arg(&cmd).current_dir(dir).envs(vars).output().unwrap();
        (out.stdout, out.status.success())
    }

    /// Up to 5.2.0, {uuid}, {parent} and {created_at} were pasted into the command as
    /// text, so a command written then may hold them inside single quotes. There they
    /// still give their value. {gist}, {content} and {json} stay the variable there, as
    /// in 5.2.0, which a shell run by the command expands.
    #[cfg(unix)]
    #[test]
    fn a_placeholder_inside_single_quotes_gives_its_value() {
        let dir = tempfile::tempdir().unwrap();
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "the gist".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: Some("12345678-0000-0000-0000-000000000000".into()),
            content: Some("the content".into()),
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        let json = r#"{"content":"the content","created_at":"2026-11-02 00:00:00","gist":"the gist","parent":"12345678","uuid":"ABCDEF12"}"#;
        for (template, want) in [
            ("printf %s '{uuid}'", "ABCDEF12".to_string()),
            ("printf %s '{parent}'", "12345678".to_string()),
            ("printf %s '{created_at}'", "2026-11-02 00:00:00".to_string()),
            ("printf %s '{gist}'", "${GENIUZ_GIST}".to_string()),
            ("printf %s '{content}'", "${GENIUZ_CONTENT}".to_string()),
            ("printf %s '{json}'", "${GENIUZ_JSON}".to_string()),
            ("sh -c 'printf %s \"{gist}\"'", "the gist".to_string()),
            ("sh -c 'printf %s \"{content}\"'", "the content".to_string()),
            ("sh -c 'printf %s \"{json}\"'", json.to_string()),
            ("printf %s '{\"id\":\"{uuid}\",\"at\":\"{created_at}\"}'", "{\"id\":\"ABCDEF12\",\"at\":\"2026-11-02 00:00:00\"}".to_string()),
            ("sh -c 'printf %s {parent}'", "12345678".to_string()),
            ("printf %s \"a\" 'b \\ \" {uuid}'", "ab \\ \" ABCDEF12".to_string()),
        ] {
            let (out, ok) = run_entry(template, &e, dir.path());
            assert!(ok, "failed: {template}");
            assert_eq!(String::from_utf8_lossy(&out), want, "in: {template}");
        }
        // Every form a Geniuz ID or time takes is given.
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "abcdef12-0000-0000-0000-000000000000".into(),
            created_at: "2026-11-02T00:00:00.123+00:00".into(),
            ..e
        };
        let (out, _) = run_entry("printf %s '{uuid} {created_at}'", &e, dir.path());
        assert_eq!(String::from_utf8_lossy(&out), "abcdef12 2026-11-02T00:00:00.123+00:00");
        let e = geniuz::db::MemoryEntry { created_at: "2026-11-02T00:00:00Z".into(), parent_uuid: None, ..e };
        let (out, _) = run_entry("printf %s '[{created_at}] [{parent}]'", &e, dir.path());
        assert_eq!(String::from_utf8_lossy(&out), "[2026-11-02T00:00:00Z] []");
    }

    /// A value inside single quotes is never parsed by the shell: {gist}, {content}
    /// and {json} stay the variable, and an ID, time or parent that holds a quote, a
    /// dollar sign, a backquote, a semicolon or a newline is refused, so nothing in it
    /// runs. In double quotes the same values arrive exactly.
    #[cfg(unix)]
    #[test]
    fn a_value_inside_single_quotes_arrives_exactly_and_runs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let hostile = "it's \"q\" $HOME `touch ran` $(touch ran)\n'; touch ran; '";
        // Eight characters each: a quote that closes, a command, a quote that reopens.
        let short = format!("';touch'{}", "0".repeat(28));
        let e = geniuz::db::MemoryEntry {
            memory_uuid: short.clone(),
            gist: hostile.into(),
            created_at: hostile.into(),
            parent_uuid: Some(format!("1{short}")[..36].to_string()),
            content: Some(hostile.into()),
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        for (template, want) in [
            ("printf %s '[{gist}]'", "[${GENIUZ_GIST}]".to_string()),
            ("printf %s '[{content}]'", "[${GENIUZ_CONTENT}]".to_string()),
            ("sh -c 'printf %s \"[{gist}]\"'", format!("[{hostile}]")),
            ("printf %s \"[{created_at}]\"", format!("[{hostile}]")),
            ("printf %s \"[{uuid}]\"", "[';touch']".to_string()),
            ("printf %s \"[{parent}]\"", "[1';touch]".to_string()),
        ] {
            let (out, ok) = run_entry(template, &e, dir.path());
            assert!(ok, "failed: {template}");
            assert_eq!(String::from_utf8_lossy(&out), want, "in: {template}");
        }
        for template in ["printf %s '[{created_at}]'", "printf %s '[{uuid}]'", "printf %s '[{parent}]'"] {
            let err = watch_exec_command(template, &e).unwrap_err();
            assert!(err.contains("not run"), "{err}");
        }
        let (out, _) = run_entry("sh -c 'printf %s \"{json}\"'", &e, dir.path());
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["gist"], hostile);
        assert_eq!(v["uuid"], "';touch'");
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none(), "something in a value ran");
        // Through run_watch_exec, as watch runs it, a refused command is an error.
        let r = super::run_watch_exec(&format!("touch \"{}\" '{{created_at}}'", dir.path().join("ran").display()), &e);
        assert!(r.is_err() && !dir.path().join("ran").exists(), "{r:?}");
    }

    /// Single-quoted text in a command is often run again, by sh -c, ssh or another
    /// interpreter. A value from the folder's file never becomes part of that text:
    /// {gist}, {content} and {json} stay the variable, which a nested shell expands
    /// without parsing, and an ID or time that holds anything but what a real one
    /// holds is refused, so nothing runs for that memory.
    #[cfg(unix)]
    #[test]
    fn a_value_never_becomes_code_for_a_shell_run_inside_the_command() {
        let dir = tempfile::tempdir().unwrap();
        let hostile = "x; touch ran";
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: hostile.into(),
            created_at: hostile.into(),
            parent_uuid: Some(format!(";touch r{}", "0".repeat(28))),
            content: Some(hostile.into()),
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        for template in [
            "sh -c 'printf %s {gist}'",
            "sh -c 'printf %s {content}'",
            "sh -c 'printf %s {json}'",
            "sh -c 'printf %s {created_at}'",
            "sh -c 'printf %s {parent}'",
        ] {
            if let Ok((cmd, vars)) = watch_exec_command(template, &e) {
                std::process::Command::new("sh").arg("-c").arg(&cmd).current_dir(dir.path()).envs(vars).output().unwrap();
            }
            assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none(), "a value ran: {template}");
        }
        let (out, ok) = run_entry("sh -c 'printf %s \"{gist}\"'", &e, dir.path());
        assert!(ok);
        assert_eq!(String::from_utf8_lossy(&out), hostile, "a nested shell still gets the value");
        assert!(watch_exec_command("sh -c 'printf %s {created_at}'", &e).is_err());
        assert!(watch_exec_command("printf %s \"{created_at}\"", &e).is_ok(), "a value in double quotes never reaches code");
    }

    /// A quote left open is still left open: the shell refuses the command as it did
    /// before, and nothing runs.
    #[cfg(unix)]
    #[test]
    fn a_template_with_a_quote_left_open_is_refused_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "g".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        for template in ["touch ran; echo '{uuid}", "touch ran; echo it's {gist}", "touch ran; echo \"{uuid}"] {
            let (out, ok) = run_entry(template, &e, dir.path());
            assert!(!ok && out.is_empty(), "not refused: {template}");
            assert!(!dir.path().join("ran").exists(), "ran: {template}");
        }
    }

    /// A short ID is its first eight characters, not bytes: an ID from a file with a
    /// character of two bytes across the eighth byte does not stop the watcher.
    #[cfg(unix)]
    #[test]
    fn an_id_that_is_not_plain_ascii_is_shortened_by_characters() {
        let e = geniuz::db::MemoryEntry {
            memory_uuid: format!("ABCDEFGé{}", "0".repeat(27)),
            gist: "g".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: Some(format!("1234567é{}", "0".repeat(27))),
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        let (cmd, vars) = watch_exec_command("printf '%s %s' \"{uuid}\" \"{parent}\"", &e).unwrap();
        let out = std::process::Command::new("sh").arg("-c").arg(&cmd).envs(vars).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ABCDEFGé 1234567é");
    }

    /// A memory too large for the system's limit on a command's environment still
    /// reaches a command that does not name its content. One that does gets an error,
    /// never a quiet skip.
    #[cfg(unix)]
    #[test]
    fn a_large_memory_reaches_a_command_that_does_not_name_its_content() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "big".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: Some("x".repeat(2 * 1024 * 1024)),
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        let r = super::run_watch_exec(&format!("printf %s \"{{uuid}} {{gist}}\" > \"{}\"", got.display()), &e);
        assert!(r.as_ref().is_ok_and(|s| s.success()), "the command did not run: {r:?}");
        assert_eq!(std::fs::read_to_string(&got).unwrap(), "ABCDEF12 big");
        assert!(super::run_watch_exec("printf %s \"{content}\" > /dev/null", &e).is_err());
    }

    /// A command that names no placeholder, such as ./handler.sh, may read any of the
    /// variables. For a memory too large to pass whole it runs without the two that
    /// hold the words, and keeps every other one.
    #[cfg(unix)]
    #[test]
    fn a_large_memory_reaches_a_command_that_names_nothing_with_every_variable_but_its_words() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "big".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: Some("12345678-0000-0000-0000-000000000000".into()),
            content: Some("x".repeat(2 * 1024 * 1024)),
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        let r = super::run_watch_exec(&format!("env > \"{}\"", got.display()), &e);
        assert!(r.as_ref().is_ok_and(|s| s.success()), "the command did not run: {r:?}");
        let env = std::fs::read_to_string(&got).unwrap();
        for line in ["GENIUZ_UUID=ABCDEF12", "GENIUZ_GIST=big", "GENIUZ_CREATED_AT=2026-11-02 00:00:00", "GENIUZ_PARENT=12345678"] {
            assert!(env.lines().any(|l| l == line), "{line} missing");
        }
        assert!(!env.contains("GENIUZ_CONTENT=") && !env.contains("GENIUZ_JSON="));
    }

    /// Only a memory too large for the environment is retried with fewer variables. A
    /// command that could not start for another reason is not run again without the
    /// variables a script such as ./handler.sh may read: a byte no variable can hold
    /// (NUL) stops it with an error, not with an empty memory.
    #[cfg(unix)]
    #[test]
    fn a_command_that_cannot_start_for_another_reason_is_not_run_without_its_variables() {
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "a\0b".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        let r = super::run_watch_exec(&format!("touch \"{}\"", ran.display()), &e);
        assert!(r.is_err() && !ran.exists(), "ran without its variables: {r:?}");
    }

    /// Geniuz keeps its own files private with a umask of 077. The person's command
    /// makes its files as it would from their own shell, with the umask Geniuz
    /// started with.
    #[cfg(unix)]
    #[test]
    fn a_command_makes_its_files_with_the_persons_own_umask() {
        unsafe { libc::umask(0o022); }
        geniuz::private::by_default();
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("umask");
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: "g".into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        };
        assert!(super::run_watch_exec(&format!("umask > \"{}\"", got.display()), &e).unwrap().success());
        assert_eq!(std::fs::read_to_string(&got).unwrap().trim(), "0022");
    }

    /// `recall --since 7d` takes a time; `watch --since` takes a memory. A time given
    /// to watch is refused, rather than read as the start of some memory's ID.
    #[test]
    fn a_time_given_to_since_is_refused_not_taken_as_a_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let db = geniuz::db::DatabaseManager::new(path.to_str().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        for u in ["7D000001-0000-4000-A000-000000000001", "1234567D-0000-4000-A000-000000000002", "AAAAAAAA-0000-4000-A000-000000000003"] {
            conn.execute(
                "INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, '{\"content\":\"c\",\"gist\":\"g\"}', '2026-12-01 00:00:00')",
                rusqlite::params![u],
            ).unwrap();
        }
        for t in ["7d", "24h", "2026-12-01"] {
            let err = super::watch_start(&db, t).expect_err(t);
            assert!(err.contains("not a time"), "{t}: {err}");
        }
        // An ID is still an ID, even one that could also be read as a time.
        assert!(super::watch_start(&db, "7D000001").is_ok());
        assert!(super::watch_start(&db, "1234567d").is_ok());
    }

    /// The everyday failure the old pasting caused: an apostrophe or a dollar
    /// sign in a memory broke or mangled the command.
    #[cfg(unix)]
    #[test]
    fn ordinary_punctuation_survives() {
        assert_eq!(run("printf %s \"{gist}\"", "don't pay $5", "").0, "don't pay $5");
        let (out, ok) = run("printf %s \"{json}\"", "don't", "it's");
        assert!(ok);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["content"], "it's");
        assert_eq!(run("echo {uuid}", "g", "c").0, "ABCDEF12");
    }
}
