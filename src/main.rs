mod adapter;
mod cli;
mod folder_cli;
mod mcp;
mod tui;

use clap::FromArgMatches;
use cli::{Cli, Command};
use geniuz::db;
use std::path::PathBuf;

/// The command `watch --exec` runs for one memory, and the variables it runs
/// with. A memory's words are data: they reach the shell as environment
/// variables, never as part of the command it parses, so an apostrophe cannot
/// break the command and shell syntax in a memory cannot run. Every byte
/// arrives intact.
fn watch_exec_command(template: &str, e: &geniuz::db::MemoryEntry) -> (String, Vec<(&'static str, String)>) {
    let uuid_short = &e.memory_uuid[..8.min(e.memory_uuid.len())];
    let parent_short = e.parent_uuid.as_deref().map(|p| &p[..8.min(p.len())]).unwrap_or("");
    let content = e.content.as_deref().unwrap_or("");
    let json = serde_json::json!({
        "uuid": uuid_short,
        "gist": &e.gist,
        "content": content,
        "created_at": &e.created_at,
        "parent": parent_short,
    });
    let cmd = template
        .replace("{uuid}", uuid_short)
        .replace("{created_at}", &e.created_at)
        .replace("{parent}", parent_short)
        .replace("{gist}", "${GENIUZ_GIST}")
        .replace("{content}", "${GENIUZ_CONTENT}")
        .replace("{json}", "${GENIUZ_JSON}");
    let vars = vec![
        ("GENIUZ_GIST", e.gist.clone()),
        ("GENIUZ_CONTENT", content.to_string()),
        ("GENIUZ_JSON", json.to_string()),
    ];
    (cmd, vars)
}

fn main() {
    // Before anything is written: files Geniuz makes belong to their owner alone.
    geniuz::private::by_default();
    // In the throwaway copy that checks the search engine, this runs the check and exits.
    geniuz::engine::answer_check_if_asked();

    let cli = Cli::from_arg_matches(&Cli::build().get_matches())
        .expect("Failed to parse arguments");

    // A data directory left open by an earlier version is closed. This comes after the
    // arguments are read, so `--version` and `--help`, which answer and exit above, change
    // nothing on disk.
    match geniuz::private::data_dir() {
        geniuz::private::Found::Tightened(n) => eprintln!("[geniuz] Your notes were readable by other users of this computer. They are now private to you ({} files and directories changed).", n),
        geniuz::private::Found::StillOpen(note) => eprintln!("[geniuz] {}", note),
        _ => {}
    }

    match run(cli) {
        Ok(output) => {
            if !output.is_empty() { println!("{}", output); }
        }
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    }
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
        return Err("Geniuz Dashboard not found. Install the .deb/.rpm/.AppImage from https://geniuz.life".into());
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

/// Which database this command uses. One resolver for everything in this binary.
/// One specific memory file. `GENIUZ_STATION` is its older name, still honored
/// because older scripts may set it.
fn explicit_db_env() -> Option<String> {
    std::env::var("GENIUZ_DB").or_else(|_| std::env::var("GENIUZ_STATION")).ok()
}

pub fn resolve_db_path() -> Result<PathBuf, String> {
    let flag = IN_FOLDER.get().and_then(|f| f.as_deref());
    let env_db = explicit_db_env();
    let cwd = std::env::current_dir().ok();
    geniuz::folders::Registry::from_env().resolve(flag, env_db.as_deref(), cwd.as_deref())
}

/// An image's bytes, from a file or (for `-`) the pipe. The file is only read, and
/// through a cap: something far larger than an image is refused while it is being
/// read, not after all of it is in memory.
fn read_image(source: &str) -> Result<Vec<u8>, String> {
    if source == "-" {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() {
            return Err("No image on the pipe.\n  Use one of:\n    --image path/to/shot.png\n    cat shot.png | geniuz keep -f <folder> -c \"...\" -g \"...\" --image -".to_string());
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
    // An explicit file path may name a store to be created, as it always could.
    if explicit_db_env().is_some_and(|s| !s.is_empty()) && IN_FOLDER.get().and_then(|f| f.as_deref()).is_none() {
        return db::DatabaseManager::new(&resolve_db_path()?.to_string_lossy());
    }
    open_resolved(resolve_db_path)
}

/// What `keep` and `capture` say without `-f`. A memory is written only where the
/// writer says (Jack, 8 Nov, as relay always did: "station was ALWAYS required for
/// signal. no default station existed"). Reading may fall back; writing never does.
pub const KEEP_NEEDS_FOLDER: &str = "Name the folder to keep this in, with -f <folder>: \
    `geniuz keep -f <folder> -c \"...\" -g \"...\"`. `geniuz folder list` lists them.";

/// The database a memory is written to: exactly the folder named with -f. No
/// fallback to My memory, a .geniuz-folder file or GENIUZ_DB.
pub fn get_db_to_keep() -> Result<db::DatabaseManager, String> {
    let named = IN_FOLDER.get().and_then(|f| f.as_deref()).ok_or_else(|| KEEP_NEEDS_FOLDER.to_string())?;
    let reg = geniuz::folders::Registry::from_env();
    open_resolved(|| reg.find(named).map(|f| f.db_path))
}

/// Open the folder `find` names. If it moved in between, ask once more: it will
/// be at its new path. Never create a store as a side effect of choosing a folder.
pub fn open_resolved(find: impl Fn() -> Result<PathBuf, String>) -> Result<db::DatabaseManager, String> {
    match db::DatabaseManager::open_existing(&find()?.to_string_lossy()) {
        Ok(db) => Ok(db),
        Err(_) => db::DatabaseManager::open_existing(&find()?.to_string_lossy()),
    }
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
    // The pool the dig drew from: the thread, or the whole store.
    let (pool, count) = match thread {
        Some(id) => {
            let t = db.thread_in(id, window, 1)?;
            let label = format!("thread {} · root {}", id.trim().to_uppercase(), &t.root[..8.min(t.root.len())]);
            (Some(label), Some(t.total))
        }
        None => (None, db.count_in(window).ok()),
    };
    let scope = match count {
        Some(n) => geniuz::window::scope_line(pool.as_deref(), n, window, &dig.mode(terms)),
        None => format!("searched: {}", dig.mode(terms)),
    };
    if json {
        let hits: Vec<serde_json::Value> = dig.hits.iter().map(|h| serde_json::json!({
            "uuid": &h.memory_uuid[..8.min(h.memory_uuid.len())], "created_at": h.created_at, "line": h.line,
        })).collect();
        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "ok": true, "action": "grep", "lines": dig.lines, "memories": dig.memories,
            "count": hits.len(), "hits": hits, "searched": scope,
        })).unwrap());
    }
    if dig.hits.is_empty() {
        return Ok(format!("No lines found.\n{scope}"));
    }
    let mut lines: Vec<String> = dig.hits.iter().map(|h| format!(
        "{} · {} · {}", &h.memory_uuid[..8.min(h.memory_uuid.len())], shorten_ts(&h.created_at), h.line,
    )).collect();
    let found: Vec<&str> = dig.hits.iter().map(|h| h.line.as_str()).collect();
    let own: Vec<String> = dig.hits.iter().map(|h| h.memory_uuid.clone()).collect();
    lines.extend(geniuz::dig::Harvest::of(&found, &terms.describe(), &own).resolving(db).lines());
    lines.push(scope);
    Ok(lines.join("\n"))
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
    let label = format!("thread {} · root {}", id.trim().to_uppercase(), &thread.root[..8.min(thread.root.len())]);
    let shown = if thread.entries.len() < thread.total {
        format!("oldest {} shown", thread.entries.len())
    } else {
        "oldest first".to_string()
    };
    let scope = geniuz::window::scope_line(Some(&label), thread.total, window, &shown);

    if json {
        let data: Vec<serde_json::Value> = thread.entries.iter().map(|e| {
            let mut v = serde_json::json!({ "uuid": &e.memory_uuid[..8], "gist": e.gist, "created_at": e.created_at });
            if let Some(ref p) = e.parent_uuid { v["parent"] = serde_json::json!(&p[..8.min(p.len())]); }
            if let Some(ref c) = e.content { v["content"] = serde_json::json!(c); }
                    if e.images_unavailable > 0 && e.content.is_some() { v["images_unavailable"] = serde_json::json!(e.images_unavailable); }
            if !e.images.is_empty() { v["images"] = serde_json::json!(e.images); }
            v
        }).collect();
        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "ok": true, "action": "thread", "root": &thread.root[..8.min(thread.root.len())],
            "total": thread.total, "count": data.len(), "memories": data,
            "searched": { "thread": id, "since": window.since_label, "until": window.until_label },
        })).unwrap());
    }

    if thread.entries.is_empty() {
        return Ok(format!("No memories in that thread inside the window.\n{scope}"));
    }
    let mut lines = Vec::new();
    for e in &thread.entries {
        let parent = e.parent_uuid.as_deref()
            .map(|p| format!(" <- {}", &p[..8.min(p.len())])).unwrap_or_default();
        let mark = if e.content.is_some() { e.image_mark_opened() } else { e.image_mark() };
        lines.push(format!("{} | {} | {}{}{}", &e.memory_uuid[..8], shorten_ts(&e.created_at), e.gist, parent, mark));
        if let Some(ref content) = e.content {
            for line in content.lines() {
                lines.push(format!("           {}", line));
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

fn scope_json(db: &db::DatabaseManager, window: &geniuz::window::Window, mode: &str) -> serde_json::Value {
    serde_json::json!({
        "memories": db.count_in(window).ok(),
        "since": window.since_label, "until": window.until_label,
        "mode": mode,
    })
}

/// `recall --all`: every folder, merged, each result labelled with its address.
fn recall_all(
    query: Option<&str>, keyword: bool, full: bool,
    window: &geniuz::window::Window, limit: usize, json: bool,
) -> Result<String, String> {
    use geniuz::folders::{search_across, Registry, Search};
    let reg = Registry::from_env();
    let backend = match query {
        Some(_) if !keyword => geniuz::embedding::create_backend().ok(),
        _ => None,
    };
    let (search, mode) = match query {
        None => (Search::Recent, "recent".to_string()),
        Some(q) if keyword || backend.is_none() => (Search::Keyword(q), format!("keyword \"{q}\"")),
        Some(q) => (Search::Semantic(q, backend.as_deref()), geniuz::dig::semantic_mode(q)),
    };
    let found = search_across(&reg, &search, window, limit);
    let content = |hit: &geniuz::folders::Hit| -> Option<String> {
        if !full { return None; }
        db::DatabaseManager::open_existing(&hit.folder.db_path.to_string_lossy()).ok()?
            .get_full_content(&hit.entry.memory_uuid).ok().flatten()
    };

    if json {
        let data: Vec<_> = found.hits.iter().map(|h| {
            let mut v = serde_json::json!({
                "address": h.address(),
                "folder": h.folder.name,
                "gist": h.entry.gist,
                "created_at": h.entry.created_at,
            });
            if let Some(s) = h.entry.score { v["score"] = serde_json::json!(format!("{:.3}", s)); }
            if !h.entry.images.is_empty() { v["images"] = serde_json::json!(h.entry.images); }
            if let Some(c) = content(h) { v["content"] = serde_json::json!(c); }
            if h.entry.images_unavailable > 0 && v.get("content").is_some() { v["images_unavailable"] = serde_json::json!(h.entry.images_unavailable); }
            v
        }).collect();
        return serde_json::to_string_pretty(&serde_json::json!({
            "ok": true, "action": "recall", "count": data.len(), "memories": data,
            "searched": { "folders": found.searched, "memories": found.memories, "mode": mode },
            "skipped": found.skipped,
        })).map_err(|e| e.to_string());
    }

    let mut lines = Vec::new();
    for h in &found.hits {
        let score = h.entry.score.map(|s| format!(" ({:.3})", s)).unwrap_or_default();
        let words = content(h);
        let mark = if words.is_some() { h.entry.image_mark_opened() } else { h.entry.image_mark() };
        lines.push(format!("{} | {} | {} | {}{}{}", h.address(), h.folder.name, shorten_ts(&h.entry.created_at), h.entry.gist, score, mark));
        if let Some(c) = words {
            lines.extend(c.lines().map(|l| format!("           {}", l)));
            lines.push(String::new());
        }
    }
    if found.hits.is_empty() {
        lines.push("No memories found.".to_string());
    }
    if !found.skipped.is_empty() {
        lines.push(format!("Couldn't read: {}", found.skipped.join(", ")));
    }
    lines.push(format!("searched: {} · {} · {}", geniuz::dig::count(found.searched, "folder", "folders"), geniuz::dig::count(found.memories, "memory", "memories"), mode));
    Ok(lines.join("\n"))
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
    // Fallback: no timezone conversion possible; keep the old truncation behavior.
    if ts.len() >= 16 { ts[..16].to_string() } else { ts.to_string() }
}

/// The skill, carrying the version of the binary that prints it, so an agent can tell
/// when its instructions are older than its tool. Stamped here, never typed by hand.
fn skill_text() -> String {
    include_str!("../skills/SKILL.md").replace("{{GENIUZ_VERSION}}", env!("CARGO_PKG_VERSION"))
}

fn run(cli: Cli) -> Result<String, String> {
    let _ = IN_FOLDER.set(cli.in_folder.clone());
    match cli.command {
        Command::Skill => {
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
                    let _ = backend.set(geniuz::embedding::create_backend()?);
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

        Command::Folder(cmd) => folder_cli::run(cmd),

        Command::Tui => {
            tui::run()?;
            Ok(String::new())
        }

        Command::Dashboard => {
            launch_dashboard()?;
            Ok(String::new())
        }

        Command::Capture { paths, split, gist_prefix, dry_run, force } => {
            // General mode: capture files and directories
            if paths.is_empty() {
                return Err("No files specified. Use 'geniuz capture <files...>'.".to_string());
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

            let mut files: Vec<PathBuf> = Vec::new();
            let mut rejected: Vec<PathBuf> = Vec::new();
            // A directory is read one level deep: memories can't be removed, so a whole
            // tree is never taken in by accident. Subfolders are named, not passed over,
            // except hidden ones (.git, .obsidian), which are tool state, not documents.
            let mut subdirs: Vec<PathBuf> = Vec::new();
            for p in &paths {
                let path = PathBuf::from(p);
                if path.is_dir() {
                    match std::fs::read_dir(&path) {
                        Ok(entries) => {
                            for entry in entries.flatten() {
                                let ep = entry.path();
                                if ep.is_dir() {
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
                        Err(e) => eprintln!("[capture] Failed to read directory {}: {}", path.display(), e),
                    }
                } else if path.is_file() {
                    if force || is_prose_ext(&path) {
                        files.push(path);
                    } else {
                        rejected.push(path);
                    }
                } else {
                    eprintln!("[capture] Not found: {}", path.display());
                }
            }
            files.sort();
            subdirs.sort();

            if !subdirs.is_empty() {
                eprintln!("[capture] {} subfolder(s) not read (capture reads one level; name a subfolder to include it):", subdirs.len());
                for d in &subdirs {
                    eprintln!("  not read: {}/", d.display());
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
                return Ok(String::new());
            }

            let backend = geniuz::embedding::create_backend()?;
            let prefix = gist_prefix.as_deref().unwrap_or("");
            let mut created = 0usize;
            let mut errors = 0usize;

            for file_path in &files {
                let content = match std::fs::read_to_string(file_path) {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("[capture] Failed to read {}: {}", file_path.display(), e);
                        errors += 1;
                        continue;
                    }
                };
                let content = content.trim();
                if content.is_empty() { continue; }

                let filename = file_path.file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_else(|| "unknown".to_string());

                if split {
                    let sections = adapter::split_sections(content);
                    let root_gist = format!("{}capture: {}", prefix, filename);
                    let root_uuid = match db.keep_with_backend(content, &root_gist, None, Some(backend.as_ref())) {
                        Ok(result) => {
                            created += 1;
                            result.uuid
                        }
                        Err(e) => {
                            eprintln!("[capture] Failed: {}", e);
                            errors += 1;
                            continue;
                        }
                    };
                    for (i, section) in sections.iter().enumerate() {
                        let gist = match &section.header {
                            Some(h) => format!("{}capture: {}: {}", prefix, filename, h),
                            None => format!("{}capture: {} (section {})", prefix, filename, i + 1),
                        };
                        match db.keep_with_backend(&section.content, &gist, Some(&root_uuid), Some(backend.as_ref())) {
                            Ok(_) => { created += 1; }
                            Err(e) => {
                                eprintln!("[capture] Failed: {}", e);
                                errors += 1;
                            }
                        }
                    }
                } else {
                    let gist = format!("{}capture: {}", prefix, filename);
                    match db.keep_with_backend(content, &gist, None, Some(backend.as_ref())) {
                        Ok(_) => { created += 1; }
                        Err(e) => {
                            eprintln!("[capture] Failed: {}", e);
                            errors += 1;
                        }
                    }
                }
            }

            let mut lines = vec![
                format!("\n✅ Captured: {} memories from {} file(s)", created, files.len()),
            ];
            if errors > 0 {
                lines.push(format!("⚠️  {} errors (see above)", errors));
            }
            lines.push("Run 'geniuz backfill' to enable semantic search.".to_string());
            Ok(lines.join("\n"))
        }

        Command::Keep { content, gist, parent, image, image_id, json } => {
            // One pipe can carry the words or one image, not both.
            let piped = image.iter().filter(|i| i.as_str() == "-").count();
            if piped > 1 || (piped == 1 && content == "-") {
                return Err("Only one thing can come from the pipe: the content (-c -) or one image (--image -). Give the others as files.".to_string());
            }
            // Resolve content: @file or stdin
            let resolved = if content == "-" {
                use std::io::{IsTerminal, Read};
                // Fail fast if stdin is an interactive terminal — otherwise read_to_string
                // blocks indefinitely waiting for input, which is the silent-hang case when
                // someone types `geniuz remember -c -` without piping or redirecting stdin.
                if std::io::stdin().is_terminal() {
                    return Err(
                        "No content on stdin.\n  \
                         Use one of:\n    \
                           -c \"inline content\"\n    \
                           -c @path/to/file\n    \
                           echo \"content\" | geniuz remember -c - -g \"...\""
                            .to_string()
                    );
                }
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf)
                    .map_err(|e| format!("Failed to read stdin: {}", e))?;
                buf
            } else if let Some(path) = content.strip_prefix('@') {
                std::fs::read_to_string(path)
                    .map_err(|e| format!("Failed to read '{}': {}", path, e))?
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
            let result = if attach.is_empty() {
                db.keep(&resolved, &gist, parent.as_deref())?
            } else {
                db.keep_with_images(&resolved, &gist, parent.as_deref(), &attach, None)?
            };

            let address = db.address(&result.uuid);
            if json {
                let mut out = serde_json::json!({
                    "ok": true, "action": "remember", "uuid": result.uuid, "address": address,
                    "embedded": result.embedded,
                });
                if !result.images.is_empty() {
                    out["images"] = serde_json::json!(result.images);
                }
                // Said in the JSON too, so a script knows the fix; absent when there's none.
                if !result.embedded {
                    out["note"] = match geniuz::embedding::meaning_cannot_run() {
                        Some(_) => "Found by its words: the built-in search model isn't running on this computer ('geniuz status' says why).".into(),
                        None => "Found by keywords only for now: run 'geniuz backfill' later to make it searchable by meaning.".into(),
                    };
                }
                Ok(serde_json::to_string_pretty(&out).unwrap())
            } else {
                let with = match result.images.len() {
                    0 => String::new(),
                    1 => format!(", with image {}", result.images[0]),
                    n => format!(", with {} images: {}", n, result.images.join(" ")),
                };
                if result.embedded {
                    Ok(format!("✅ Kept {}{}", address, with))
                } else {
                    let how = match geniuz::embedding::meaning_cannot_run() {
                        Some(_) => "found by its words: the built-in search model isn't running on this computer",
                        None => "found by keywords only for now: run 'geniuz backfill' later",
                    };
                    Ok(format!(
                        "✅ Kept {}{} ({})",
                        address, with, how
                    ))
                }
            }
        }

        Command::Image { admin: Some(cli::ImageCommand::Admin { action }), .. } => {
            // Named with -f only, as keeping is: this changes a folder for good. With
            // no -f, say that; with one, whatever went wrong finding it is the answer.
            let db = if IN_FOLDER.get().and_then(|f| f.as_deref()).is_none() {
                return Err("Name the folder with -f <folder>: `geniuz image -f <folder> admin ...`.".to_string());
            } else {
                get_db_to_keep()?
            };
            let (id, file, confirm) = match &action {
                cli::ImageAdmin::Withdraw { id, confirm } => (id, None, confirm),
                cli::ImageAdmin::Replace { id, file, confirm } => (id, Some(file), confirm),
            };
            let Some((info, _)) = db.image(id)? else {
                return Err(format!("No image {} in this folder. `geniuz image -f <folder>` lists them.", id.to_uppercase()));
            };
            let short = info.image_uuid[..8].to_string();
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
                let folder = IN_FOLDER.get().and_then(|f| f.clone()).unwrap_or_default();
                let tail = match file { Some(f) => format!(" {f}"), None => String::new() };
                return Ok(format!(
                    "Nothing was changed. This would {doing} image {short} ({} x {}, kept {}), shown in {} {}: {}\n  \
                     Every one of them changes. An agent that looked at it before may still hold the old image.\n  \
                     It can't be undone, and it doesn't reach backups, exports, or what was already written about the image.\n\
                     To go ahead, once the folder's owner has seen this:\n  \
                     geniuz image -f {folder} admin {doing} {short}{tail} --confirm {}",
                    info.width, info.height, shorten_ts(&info.created_at), shown_in.len(),
                    if shown_in.len() == 1 { "memory" } else { "memories" }, shown_in.join(" "), info.image_uuid
                ));
            };
            if !confirm.trim().eq_ignore_ascii_case(&info.image_uuid) {
                return Err("--confirm takes the image's full ID, and that isn't it. Nothing was changed. Run it without --confirm to see the full ID.".to_string());
            }
            let change = match &with {
                Some(p) => db.replace_image(&info.image_uuid, p)?,
                None => db.withdraw_image(&info.image_uuid)?,
            };
            let log = if change.erased_from_log {
                ""
            } else {
                "\n  Another program had the folder open, so a copy of the old bytes may remain in its log until Geniuz is next closed and opened."
            };
            let n = change.memories.len();
            let memories = if n == 1 { "memory" } else { "memories" };
            Ok(match with {
                Some(_) => format!("Replaced image {short}: {} x {}, in {n} {memories}.{log}", change.image.width, change.image.height),
                None => format!("Withdrew image {short}: it is erased from this folder. It is no longer listed, and {n} {memories} now {} an image is unavailable.{log}", if n == 1 { "says" } else { "say" }),
            })
        }

        Command::Image { id, out, base64, json, .. } => {
            let db = get_db()?;
            let kb = |b: u64| if b < 1024 { format!("{} bytes", b) } else { format!("{} KB", (b + 512) / 1024) };
            let Some(id) = id else {
                let all = db.images()?;
                if json {
                    return Ok(serde_json::to_string_pretty(&serde_json::json!({ "images": all })).unwrap());
                }
                if all.is_empty() {
                    return Ok("No images in this folder yet.\n  To keep one: geniuz keep -f <folder> -c \"what it shows\" -g \"...\" --image <file>".to_string());
                }
                let mut lines = Vec::new();
                for i in &all {
                    let state = match &i.replaced_at {
                        Some(at) => format!("  replaced {}", shorten_ts(at)),
                        None => String::new(),
                    };
                    lines.push(format!(
                        "{}  {} x {}  {}  {}  in {} {}{}",
                        &i.image_uuid[..8], i.width, i.height, kb(i.bytes), shorten_ts(&i.created_at),
                        i.used_by, if i.used_by == 1 { "memory" } else { "memories" }, state
                    ));
                }
                return Ok(lines.join("\n"));
            };
            let Some((info, data)) = db.image(&id)? else {
                return Err(format!("No image {} in this folder. `geniuz image -f <folder>` lists them.", id.to_uppercase()));
            };
            if info.unavailable {
                // There are no bytes to give, and no more to say than that.
                if json {
                    return Ok(serde_json::to_string_pretty(&serde_json::json!({ "image_uuid": info.image_uuid, "unavailable": true })).unwrap());
                }
                let said = format!("Image {} is unavailable.", &info.image_uuid[..8]);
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
                .map(|at| format!("\n  Replaced {} by the folder's owner: it may differ from what an earlier reader saw.", shorten_ts(at)))
                .unwrap_or_default();
            Ok(format!(
                "Image {}\n  {} x {}, {}, {}\n  A model spends about {} tokens to look at it.\n  Kept {}{}\n  Shown in: {}\n  To take it out: geniuz image {} -o <file>.webp",
                &info.image_uuid[..8], info.width, info.height, kb(info.bytes), info.media_type, info.tokens,
                shorten_ts(&info.created_at), replaced, shown_in.join(" "), &info.image_uuid[..8]
            ))
        }

        Command::Recall { query, all, thread, grep, random, keyword: _, full, limit, since, until, json } => {
            // --keyword is still accepted so older scripts run, and does nothing: one
            // search reads a query by meaning and by its words together (5.1.6).
            let keyword = false;
            if query.as_deref() == Some("help") {
                let mut cmd = Cli::build();
                let sub = cmd.find_subcommand_mut("recall").unwrap();
                sub.print_help().ok();
                println!();
                return Ok(String::new());
            }

            let window = geniuz::window::Window::parse(since.as_deref(), until.as_deref())?;

            if all {
                if IN_FOLDER.get().and_then(|f| f.as_deref()).is_some() {
                    return Err("--all searches every folder, so it can't be combined with --in.".to_string());
                }
                // Exact words in every folder: the same listing the MCP tool gives
                // (5.1.6; before it, the command line refused --all with --grep).
                if !grep.is_empty() {
                    let reg = geniuz::folders::Registry::from_env();
                    let terms = geniuz::dig::Terms::parse(&grep)?;
                    let found = mcp::grep_all(&reg, &terms, &window, limit.unwrap_or(50).min(500));
                    if json {
                        let hits: Vec<serde_json::Value> = found.hits.iter().map(|(at, address, folder, line)| serde_json::json!({
                            "address": address, "folder": folder, "created_at": at, "line": line,
                        })).collect();
                        return Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "ok": true, "action": "grep", "count": hits.len(), "hits": hits,
                            "folders_searched": found.searched, "folders_unread": found.skipped,
                            "searched": mcp::grep_all_scope(&found, &grep),
                        })).unwrap());
                    }
                    return Ok(mcp::grep_all_text(&found, &grep));
                }
                return recall_all(query.as_deref(), keyword, full, &window, limit.unwrap_or(20), json);
            }

            // An address names its own folder, wherever this command would
            // otherwise have looked.
            let opened = query.as_deref().and_then(geniuz::folders::parse_address);
            let thread_address = thread.as_deref().and_then(geniuz::folders::parse_address);
            let db = match opened.as_ref().or(thread_address.as_ref()) {
                Some((folder, _)) => {
                    let reg = geniuz::folders::Registry::from_env();
                    open_resolved(|| Ok(reg.find(folder)?.db_path))?
                }
                None => get_db()?,
            };
            let thread = thread_address.map(|(_, memory)| memory).or(thread);
            if let Some((folder, memory)) = &opened {
                if db.get_by_uuid_prefix(memory)?.is_none() {
                    return Err(format!("No memory {} in folder {}.", memory, folder));
                }
            }
            let full = full || opened.is_some();
            let keyword = keyword && opened.is_none();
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
            // under unrelated results. Bypassed by --keyword (explicit keyword mode).
            fn looks_like_uuid(q: &str) -> bool {
                let s = q.trim();
                match s.len() {
                    8 => s.chars().all(|c| c.is_ascii_hexdigit()),
                    36 => {
                        let b = s.as_bytes();
                        b[8] == b'-' && b[13] == b'-' && b[18] == b'-' && b[23] == b'-'
                            && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
                    }
                    _ => false,
                }
            }

            // What kind of search this is, for the scope line.
            let semantic_ready = db.embedding_count().map(|n| n > 0).unwrap_or(false);
            let mut mode = match query.as_deref() {
                _ if random => "random".to_string(),
                None => "recent".to_string(),
                Some(q) if !keyword && looks_like_uuid(q) => format!("id {}", q.trim()),
                Some(q) if keyword || !semantic_ready => format!("keyword \"{q}\""),
                Some(q) => geniuz::dig::semantic_mode(q),
            };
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
                if !keyword && looks_like_uuid(q) {
                    match db.get_by_uuid_prefix(q)? {
                        Some(entry) => vec![entry],
                        None => {
                            eprintln!("[geniuz] No memory found matching UUID {}, so searching for it as words instead.", q);
                            mode = format!("search \"{q}\" (no memory has that id)");
                            db.semantic_search_in(q, &window, limit)?
                        }
                    }
                } else if keyword {
                    db.keyword_search_in(q, &window, limit)?
                } else {
                    db.semantic_search_in(q, &window, limit)?
                }
            };
            db.mark_images(&mut entries);

            if full {
                for entry in &mut entries {
                    if let Ok(Some(content)) = db.get_full_content(&entry.memory_uuid) {
                        entry.content = Some(content);
                    }
                }
            }

            if json {
                let data: Vec<serde_json::Value> = entries.iter().map(|e| {
                    let mut v = serde_json::json!({
                        "uuid": &e.memory_uuid[..8],
                        "gist": e.gist,
                        "created_at": e.created_at,
                    });
                    if let Some(ref p) = e.parent_uuid { v["parent"] = serde_json::json!(&p[..8]); }
                    if !e.images.is_empty() { v["images"] = serde_json::json!(e.images); }
                    if let Some(s) = e.score { v["score"] = serde_json::json!(format!("{:.3}", s)); }
                    if let Some(ref c) = e.content { v["content"] = serde_json::json!(c); }
                    if e.images_unavailable > 0 && e.content.is_some() { v["images_unavailable"] = serde_json::json!(e.images_unavailable); }
                    v
                }).collect();
                let mut out = serde_json::json!({
                    "ok": true, "action": "recall", "count": data.len(), "memories": data,
                    "searched": scope_json(&db, &window, &mode),
                });
                // Report a partial index rather than presenting these results
                // as the whole corpus.
                if let Ok(n) = db.unembedded_count() {
                    if n > 0 { out["unembedded"] = serde_json::json!(n); }
                }
                return Ok(serde_json::to_string_pretty(&out).unwrap());
            }

            let scope = scope_text(&db, &window, &mode);
            if entries.is_empty() {
                return Ok(format!("No memories found.\n{scope}"));
            }
            let harvest = db.harvest(&entries, query.as_deref().unwrap_or(""));

            let mut lines: Vec<String> = Vec::new();
            for e in &entries {
                let uuid_short = &e.memory_uuid[..8];
                let ts = shorten_ts(&e.created_at);
                let mut suffix = String::new();
                if let Some(ref p) = e.parent_uuid {
                    suffix.push_str(&format!(" <- {}", &p[..8.min(p.len())]));
                }
                if let Some(s) = e.score {
                    suffix.push_str(&format!(" ({:.3})", s));
                }
                // Read with its words, a memory also says when an image it showed is unavailable.
                let mark = if e.content.is_some() { e.image_mark_opened() } else { e.image_mark() };
                lines.push(format!("{} | {} | {}{}{}", uuid_short, ts, e.gist, suffix, mark));
                if let Some(ref content) = e.content {
                    for line in content.lines() {
                        lines.push(format!("           {}", line));
                    }
                    lines.push(String::new());
                }
            }
            // Unembedded memories are keyword-findable but invisible to
            // ranking. Say so, so the gap reads as absent rather than as
            // nothing-was-there.
            if let Ok(n) = db.unembedded_count() {
                if n > 0 && geniuz::embedding::meaning_cannot_run().is_some() {
                    // No backfill is advised where the engine can't run it.
                    lines.push("\n(Found by their words: the built-in search model isn't running on this computer.)".to_string());
                } else if n > 0 {
                    lines.push(format!(
                        "\n({} {} not embedded, so these results may be incomplete. Run 'geniuz backfill'.)",
                        n, if n == 1 { "memory" } else { "memories" }
                    ));
                }
            }
            lines.extend(harvest.lines());
            lines.push(scope);
            Ok(lines.join("\n"))
        }

        Command::Recent { limit, full, since, until, json } => {
            let window = geniuz::window::Window::parse(since.as_deref(), until.as_deref())?;
            let db = get_db()?;
            let mut entries = db.recent_in(&window, limit)?;
            db.mark_images(&mut entries);

            if full {
                for entry in &mut entries {
                    if let Ok(Some(content)) = db.get_full_content(&entry.memory_uuid) {
                        entry.content = Some(content);
                    }
                }
            }

            if json {
                let data: Vec<serde_json::Value> = entries.iter().map(|e| {
                    let mut v = serde_json::json!({
                        "uuid": &e.memory_uuid[..8],
                        "gist": e.gist,
                        "created_at": e.created_at,
                    });
                    if let Some(ref p) = e.parent_uuid { v["parent"] = serde_json::json!(&p[..8]); }
                    if !e.images.is_empty() { v["images"] = serde_json::json!(e.images); }
                    if let Some(ref c) = e.content { v["content"] = serde_json::json!(c); }
                    if e.images_unavailable > 0 && e.content.is_some() { v["images_unavailable"] = serde_json::json!(e.images_unavailable); }
                    v
                }).collect();
                return Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true, "action": "recent", "count": data.len(), "memories": data,
                    "searched": scope_json(&db, &window, "recent"),
                })).unwrap());
            }

            let scope = scope_text(&db, &window, "recent");
            if entries.is_empty() && window.is_all() {
                return Ok("No memories yet.".to_string());
            }
            if entries.is_empty() {
                return Ok(format!("No memories found.\n{scope}"));
            }
            let harvest = db.harvest(&entries, "");

            let mut lines: Vec<String> = Vec::new();
            for e in &entries {
                let uuid_short = &e.memory_uuid[..8];
                let ts = shorten_ts(&e.created_at);
                let mut suffix = String::new();
                if let Some(ref p) = e.parent_uuid {
                    suffix.push_str(&format!(" <- {}", &p[..8.min(p.len())]));
                }
                // Read with its words, a memory also says when an image it showed is unavailable.
                let mark = if e.content.is_some() { e.image_mark_opened() } else { e.image_mark() };
                lines.push(format!("{} | {} | {}{}{}", uuid_short, ts, e.gist, suffix, mark));
                if let Some(ref content) = e.content {
                    for line in content.lines() {
                        lines.push(format!("           {}", line));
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
            // whatever the default. With -f too, they must agree.
            let db = match since.as_deref().and_then(geniuz::folders::parse_address) {
                Some((folder, _)) => {
                    let reg = geniuz::folders::Registry::from_env();
                    let named = reg.find(&folder)?;
                    if let Some(flag) = IN_FOLDER.get().and_then(|f| f.as_deref()) {
                        if reg.find(flag)?.uuid != named.uuid {
                            return Err(format!("--since {} is in folder {}, but -f names {}", since.as_deref().unwrap_or_default(), named.name, flag));
                        }
                    }
                    open_resolved(|| Ok(named.db_path.clone()))?
                }
                None => get_db()?,
            };

            if let Some(t) = exec.as_deref().filter(|t| ["'{gist}'", "'{content}'", "'{json}'"].iter().any(|p| t.contains(p))) {
                eprintln!("[watch] Memory text arrives as a shell variable, which single quotes keep from expanding. Use double quotes in: {t}");
            }

            // The cursor is a position in the order memories were written, so every
            // memory written since is seen, whatever its date. Between checks it is held
            // as the last memory's ID and looked up again, because another tool's VACUUM
            // can renumber rows (it keeps their order).
            let mut cursor = if let Some(ref id) = since {
                db.position_of(id)?.ok_or_else(|| format!("Memory not found: {}", id))?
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
                    eprintln!("[watch] Starting after: {}", cursor.0);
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

                if !entries.is_empty() {
                    for e in &entries {
                        if let Some(ref cmd_template) = exec {
                            let (cmd, vars) = watch_exec_command(cmd_template, e);
                            match std::process::Command::new("sh")
                                .arg("-c")
                                .arg(&cmd)
                                .envs(vars)
                                .status()
                            {
                                Ok(status) => {
                                    if !status.success() {
                                        eprintln!("[watch] exec exited with: {}", status);
                                    }
                                }
                                Err(e) => eprintln!("[watch] exec failed: {}", e),
                            }
                        } else if json {
                            let uuid_short = &e.memory_uuid[..8.min(e.memory_uuid.len())];
                            let parent_short = e.parent_uuid.as_deref()
                                .map(|p| &p[..8.min(p.len())]);
                            let mut v = serde_json::json!({
                                "uuid": uuid_short,
                                "gist": &e.gist,
                                "created_at": &e.created_at,
                            });
                            if let Some(p) = parent_short { v["parent"] = serde_json::json!(p); }
                            if !e.images.is_empty() { v["images"] = serde_json::json!(e.images); }
                            if let Some(ref c) = e.content { v["content"] = serde_json::json!(c); }
                    if e.images_unavailable > 0 && e.content.is_some() { v["images_unavailable"] = serde_json::json!(e.images_unavailable); }
                            println!("{}", serde_json::to_string(&v).unwrap());
                        } else {
                            let uuid_short = &e.memory_uuid[..8.min(e.memory_uuid.len())];
                            let ts = shorten_ts(&e.created_at);
                            let mut suffix = String::new();
                            if let Some(ref p) = e.parent_uuid {
                                suffix.push_str(&format!(" <- {}", &p[..8.min(p.len())]));
                            }
                            println!("+ {} | {} | {}{}{}", uuid_short, ts, e.gist, suffix, e.image_mark());
                        }
                    }
                }

                if once {
                    // The help promises 0 = new memories, 1 = none, so a script
                    // or cron can wake only when there is something to read.
                    // Returning it as Err sends the note to stderr and exits 1;
                    // it's an answer, not a failure.
                    if entries.is_empty() {
                        return Err("No new memories.".to_string());
                    } else {
                        return Ok(String::new());
                    }
                }

                std::thread::sleep(std::time::Duration::from_secs(interval));
            }
        }

        Command::Backfill { all } => {
            if all {
                let report = geniuz::folders::backfill_all(&geniuz::folders::Registry::from_env());
                let mut lines: Vec<String> = report.done.iter().map(|d| format!(
                    "[backfill] {}: {} memories, {} gists{}", d.name, d.bodies, d.gists,
                    if d.failed > 0 { format!(", {} failed", d.failed) } else { String::new() }
                )).collect();
                if report.skipped.is_empty() {
                    if lines.is_empty() {
                        return Ok("All memories cached.".to_string());
                    }
                    return Ok(lines.join("\n"));
                }
                // Some folders were not read: never "all cached", and an error, so a
                // script notices.
                lines.push("[backfill] Not done:".to_string());
                lines.extend(report.skipped.iter().map(|(name, why)| format!("  {}: {}", name, why)));
                return Err(lines.join("\n"));
            }
            let db = get_db()?;
            let todo = db.unembedded_memories()?.len() + db.ungisted_memories()?.len();
            if todo == 0 {
                return Ok("All memories cached.".to_string());
            }
            println!("[backfill] {} to embed...", todo);
            let mut loaded: Option<std::rc::Rc<dyn geniuz::embedding::EmbeddingBackend>> = None;
            let mut backend = || -> Result<std::rc::Rc<dyn geniuz::embedding::EmbeddingBackend>, String> {
                if let Some(b) = &loaded { return Ok(b.clone()); }
                let b: std::rc::Rc<dyn geniuz::embedding::EmbeddingBackend> = std::rc::Rc::from(geniuz::embedding::create_backend()?);
                loaded = Some(b.clone());
                Ok(b)
            };
            let (bodies, gists, failed) = db.backfill(&mut backend)?;
            Ok(format!("[backfill] Done. {} memories and {} gists cached, {} failed.", bodies, gists, failed))
        }

        Command::Status => {
            let db = get_db()?;
            let memories = db.count()?;
            let embeddings = db.embedding_count()?;
            let path = resolve_db_path()?.to_string_lossy().to_string();

            let mut lines = vec![
                format!("Folder: {}", path),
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
            Ok(lines.join("\n"))
        }

        Command::Mcp(mcp_cmd) => {
            use cli::McpCommand;
            match mcp_cmd {
                McpCommand::Serve => {
                    mcp::serve();
                    Ok(String::new())
                }
                McpCommand::Install { env } => {
                    mcp::install(&env)
                }
                McpCommand::Status => {
                    mcp::status()
                }
            }
        }

        Command::Settings(settings_cmd) => {
            use cli::SettingsCommand;
            use geniuz::settings::Settings;
            match settings_cmd {
                SettingsCommand::List { json } => {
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

#[cfg(test)]
mod skill_tests {
    #[test]
    fn skill_header_carries_this_binarys_version() {
        let s = super::skill_text();
        assert!(s.starts_with("---\nname: geniuz\n"), "header first: {}", &s[..60.min(s.len())]);
        assert!(s.contains(&format!("\nversion: \"{}\"\n", env!("CARGO_PKG_VERSION"))));
        assert!(!s.contains("{{"), "a placeholder was left unstamped");
    }

    #[test]
    fn every_keep_example_names_its_folder() {
        for line in super::skill_text().lines() {
            // The words after `geniuz keep` on this line, so a "-f" inside quoted text
            // further along can't stand in for the flag: --in or -f must be followed by a value.
            for rest in line.split("geniuz keep ").skip(1) {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let named = words.windows(2).any(|w| (w[0] == "--in" || w[0] == "-f") && !w[1].starts_with('-'));
                assert!(named, "keep without a folder: {line}");
            }
        }
    }
}

#[cfg(test)]
mod watch_exec_tests {
    use super::watch_exec_command;

    fn run(template: &str, gist: &str, content: &str) -> (String, bool) {
        let e = geniuz::db::MemoryEntry {
            memory_uuid: "ABCDEF12-0000-0000-0000-000000000000".into(),
            gist: gist.into(),
            created_at: "2026-11-02 00:00:00".into(),
            parent_uuid: None,
            content: Some(content.into()),
            score: None,
            images: Vec::new(),
            images_unavailable: 0,
        };
        let (cmd, vars) = watch_exec_command(template, &e);
        let out = std::process::Command::new("sh").arg("-c").arg(&cmd).envs(vars).output().unwrap();
        (String::from_utf8_lossy(&out.stdout).trim_end().to_string(), out.status.success())
    }

    /// A memory's words are data: shell syntax in them does not run, in any
    /// placeholder, and the bytes arrive intact.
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

    /// The everyday failure the old pasting caused: an apostrophe or a dollar
    /// sign in a memory broke or mangled the command.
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
