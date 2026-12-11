//! `geniuz folder`: the command-line face of the folder registry.

use crate::cli::FolderCommand;
use geniuz::folders::{Folder, Registry, Scan};
use std::path::PathBuf;

const CLIPPED: usize = 200;

pub fn run(cmd: FolderCommand) -> Result<String, String> {
    let reg = Registry::from_env();
    match cmd {
        FolderCommand::List { archived: true, json } => list_archived(&reg, json),
        FolderCommand::List { archived: false, json } => list(&reg, json),
        FolderCommand::Show { name, json } => show(&reg, name.as_deref(), json),
        FolderCommand::Create { name, description, at } => {
            let f = reg.create(&name, &description, at.as_deref())?;
            Ok(format!("Created {} ({})\nKeep a memory in it with: geniuz keep -f {} -c \"...\" -g \"...\"", f.name, f.short_id(), f.short_id()))
        }
        FolderCommand::Add { path } => {
            let found = reg.add(&path)?;
            let mut lines = vec![format!("Added {}. Found {}:", path.display(), plural(found.len()))];
            lines.extend(found.iter().map(|f| format!("  {} ({})", f.name, f.short_id())));
            Ok(lines.join("\n"))
        }
        FolderCommand::Export { all: Some(dir), .. } => export_all(&reg, &dir),
        FolderCommand::Export { name, to, all: None } => {
            let name = name.ok_or("Name the folder to export, or use --all <DIRECTORY>.")?;
            let to = to.ok_or_else(|| format!("Say where to write it: geniuz folder export {} <FILE>", name))?;
            let f = reg.find(&name)?;
            let bytes = export_one(&f, &to)?;
            Ok(format!("Exported {} ({}) to {} ({}).\nIt is a backup to keep: every memory and image, in one file.",
                f.name, f.short_id(), to.display(), size(bytes)))
        }
        FolderCommand::Import { file, name } => {
            let got = reg.import(&file, name.as_deref())?;
            let f = &got.folder;
            let mut out = format!("Imported {} ({}): {}.", f.name, f.short_id(), memories(got.memories));
            if let Some(old) = &got.was_called {
                out.push_str(&format!(" It was called \"{}\"; its ID is the same.", old));
            }
            out.push_str(&format!(
                "\nIt holds what the folder held when it was exported. {} wasn't changed; keep it as a backup.\nRead it with: geniuz recall -f {}",
                file.display(), f.short_id()
            ));
            Ok(out)
        }
        FolderCommand::Remove { path } => {
            reg.remove(&path)?;
            Ok(format!("Geniuz no longer looks in {}. Its files weren't touched.", path.display()))
        }
        // 5.0.8 has no default folder. The command stays so whoever learned it is told
        // the new way; it changes nothing, and exits with an error so a script notices.
        FolderCommand::Use { .. } => Err(geniuz::folders::NO_DEFAULT_FOLDER.to_string()),
        FolderCommand::Rename { name, new_name } => {
            let f = reg.rename(&name, &new_name)?;
            Ok(format!("Renamed to {}. Its ID is still {}.", f.name, f.short_id()))
        }
        FolderCommand::Face { name, face } => {
            let f = reg.set_face(&name, face.as_deref().unwrap_or(""))?;
            Ok(if f.face.is_empty() {
                format!("{} has no face now. The window shows its mosaic.", f.name)
            } else {
                format!("{} now shows {} beside its name.", f.name, f.face)
            })
        }
        FolderCommand::Describe { name, description } => {
            let f = reg.describe(&name, &description)?;
            Ok(format!("Updated {}. The earlier wording is kept.", f.name))
        }
        FolderCommand::Move { name, to } => {
            let moved = reg.relocate(&name, &to)?;
            let mut out = format!("Moved {} to {}.", moved.folder.name, display_dir(&moved.folder));
            if let Some(old) = moved.left_behind {
                out.push_str(&format!(
                    "\nThe original is at {}. Geniuz won't read it again; delete it when you're satisfied.",
                    old.display()
                ));
            }
            Ok(out)
        }
        FolderCommand::Archive { name } => {
            // Brought back by its ID: an archived folder's name is free, so another
            // archived later can share it.
            let f = reg.find(&name)?;
            let to = reg.archive(&f.uuid)?;
            Ok(format!(
                "Archived. Nothing was deleted; it's at {}.\nBring it back with: geniuz folder restore {}",
                to.display(),
                f.short_id()
            ))
        }
        FolderCommand::Pin { name } => {
            let f = reg.set_pinned(&name, true)?;
            Ok(format!("Pinned {}.", f.name))
        }
        FolderCommand::Unpin { name } => {
            let f = reg.set_pinned(&name, false)?;
            Ok(format!("Unpinned {}.", f.name))
        }
        FolderCommand::Restore { name } => {
            let f = reg.restore(&name)?;
            Ok(format!("Restored {}.", f.name))
        }
    }
}

fn in_use() -> Option<PathBuf> {
    crate::resolve_db_path().ok().map(|p| std::fs::canonicalize(&p).unwrap_or(p))
}

fn is_in_use(f: &Folder, using: &Option<PathBuf>) -> bool {
    let path = std::fs::canonicalize(&f.db_path).unwrap_or_else(|_| f.db_path.clone());
    using.as_ref() == Some(&path)
}

fn list(reg: &Registry, json: bool) -> Result<String, String> {
    let scan = reg.scan();
    let using = in_use();
    if json {
        return list_json(reg, &scan, &using);
    }
    Ok(list_text(reg, &scan, &using))
}

fn list_text(reg: &Registry, scan: &Scan, using: &Option<PathBuf>) -> String {
    let pinned = reg.pinned();
    let mut lines = Vec::new();
    for f in &scan.folders {
        let mark = if is_in_use(f, using) { "*" } else { " " };
        let (count, last) = f.stats().unwrap_or((0, None));
        let last = last.map(|t| crate::on_screen(&crate::shorten_ts(&t))).unwrap_or_else(|| "never".to_string());
        let pin = if pinned.iter().any(|p| p.eq_ignore_ascii_case(&f.uuid)) { " · pinned" } else { "" };
        let mut line = format!("{} {} | {} | {} · {}{}", mark, f.short_id(), f.name, memories(count), last, pin);
        let summary = clip(&f.description);
        if !summary.is_empty() {
            line.push_str(&format!(" · {}", summary));
        }
        lines.push(line);
    }
    for b in &scan.blocked {
        lines.push(format!("! Blocked: {} {}: {} and {}. Move one of them.", b.name, b.reason, b.db_path.display(), b.other.display()));
    }
    for dir in &scan.pending_moves {
        lines.push(format!("? An unfinished move at {} is waiting for its original to be reachable.", dir.display()));
    }
    if let Some(why) = &scan.first_folder_problem {
        lines.push(format!("? {}", why));
    }
    for db in &scan.old_format {
        lines.push(format!(
            "? {} {}: {}.",
            db.display(),
            geniuz::folders::old_store_why(db),
            geniuz::folders::old_store_advice(db)
        ));
    }
    // The data directory comes first in `unavailable` when the first folder failed;
    // its reason is already said above.
    let skip = usize::from(scan.first_folder_problem.is_some());
    for dir in scan.unavailable.iter().skip(skip) {
        if dir.is_dir() {
            lines.push(format!("? {} {}.", dir.display(), geniuz::folders::out_of_reach_why(dir)));
        } else {
            lines.push(format!("? Can't reach {} right now.", dir.display()));
        }
    }
    for (_, why) in &scan.unreadable {
        lines.push(format!("? Not listed: {}", why));
    }
    // Said only when GENIUZ_HOME puts it somewhere else, so the usual list doesn't change.
    if !same_place(reg.home(), &geniuz::default_data_dir()) {
        lines.push(format!("Data directory: {} (from GENIUZ_HOME)", data_dir(reg).display()));
    }
    lines.join("\n")
}

/// The data directory as a whole path, for telling two of them apart.
fn data_dir(reg: &Registry) -> PathBuf {
    std::path::absolute(reg.home()).unwrap_or_else(|_| reg.home().to_path_buf())
}

fn same_place(a: &std::path::Path, b: &std::path::Path) -> bool {
    let full = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    full(a) == full(b)
}

fn list_archived(reg: &Registry, json: bool) -> Result<String, String> {
    let archived = reg.archived();
    if json {
        let rows: Vec<_> = archived.iter().map(|f| folder_json(f, false)).collect();
        return serde_json::to_string_pretty(&rows).map_err(|e| e.to_string());
    }
    if archived.is_empty() {
        return Ok("No archived folders.".to_string());
    }
    let lines: Vec<_> = archived
        .iter()
        .map(|f| {
            let (count, _) = f.stats().unwrap_or((0, None));
            format!("{} | {} | {} · {}", f.short_id(), f.name, memories(count), clip(&f.description))
        })
        .collect();
    Ok(lines.join("\n"))
}

fn list_json(reg: &Registry, scan: &Scan, using: &Option<PathBuf>) -> Result<String, String> {
    let pinned = reg.pinned();
    let folders: Vec<_> = scan
        .folders
        .iter()
        .map(|f| {
            let mut row = folder_json(f, is_in_use(f, using));
            row["pinned"] = serde_json::json!(pinned.iter().any(|p| p.eq_ignore_ascii_case(&f.uuid)));
            row
        })
        .collect();
    let blocked: Vec<_> = scan
        .blocked
        .iter()
        .map(|b| serde_json::json!({ "name": b.name, "uuid": b.uuid, "path": b.db_path, "other": b.other, "reason": b.reason }))
        .collect();
    let unreadable: Vec<_> = scan
        .unreadable
        .iter()
        .map(|(path, why)| serde_json::json!({ "path": path, "reason": why }))
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "folders": folders,
        "blocked": blocked,
        "unavailable": scan.unavailable,
        "first_folder_problem": scan.first_folder_problem,
        "old_format": scan.old_format,
        "unreadable": unreadable,
        "data_dir": data_dir(reg),
        "pending_moves": scan.pending_moves,
    }))
    .map_err(|e| e.to_string())
}

fn folder_json(f: &Folder, using: bool) -> serde_json::Value {
    let (count, last) = f.stats().unwrap_or((0, None));
    serde_json::json!({
        "id": f.short_id(),
        "uuid": f.uuid,
        "name": f.name,
        "description": f.description,
        "face": f.face,
        "created": f.created,
        "memories": count,
        "last_written": last,
        "path": f.db_path,
        "in_use": using,
    })
}

fn show(reg: &Registry, name: Option<&str>, json: bool) -> Result<String, String> {
    // Resolved once: the path in use, or the reason there isn't one.
    let resolved = crate::resolve_db_path().map(|p| std::fs::canonicalize(&p).unwrap_or(p));
    let using = resolved.as_ref().ok().cloned();
    let folder = match name {
        Some(q) => reg.find(q)?,
        None => {
            // Say why there's no folder in use, as the command that resolves it would.
            if let Err(e) = &resolved {
                return Err(e.clone());
            }
            reg.scan()
                .folders
                .into_iter()
                .find(|f| is_in_use(f, &using))
                .ok_or_else(|| "The database in use isn't one of your folders: an explicit database file \
                                (GENIUZ_DB or GENIUZ_STATION) names a file outside them.".to_string())?
        }
    };
    if json {
        return serde_json::to_string_pretty(&folder_json(&folder, is_in_use(&folder, &using)))
            .map_err(|e| e.to_string());
    }
    let (count, last) = folder.stats()?;
    let mut lines = vec![
        folder.name.clone(),
        format!("ID: {}", folder.uuid),
        format!("Memories: {}", count),
        format!("Last written: {}", last.map(|t| crate::on_screen(&crate::shorten_ts(&t))).unwrap_or_else(|| "never".to_string())),
        format!("Location: {}", display_dir(&folder)),
    ];
    if !folder.face.is_empty() {
        lines.insert(1, format!("Face: {}", folder.face));
    }
    if !folder.description.is_empty() {
        lines.push(String::new());
        lines.push(folder.description.clone());
    }
    Ok(lines.join("\n"))
}

fn display_dir(f: &Folder) -> String {
    f.db_path.parent().unwrap_or(&f.db_path).display().to_string()
}

fn memories(n: i64) -> String {
    if n == 1 { "1 memory".to_string() } else { format!("{} memories", n) }
}

fn plural(n: usize) -> String {
    if n == 1 { "1 folder".to_string() } else { format!("{} folders", n) }
}

/// A description on one line, short enough for a list. By length, not by line:
/// a rule on its second line is still a rule, and agents read this list too.
fn clip(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= CLIPPED {
        return flat;
    }
    let cut: String = flat.chars().take(CLIPPED).collect();
    format!("{}…", cut.trim_end())
}

/// A whole number of bytes as a person reads it.
fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{} bytes", b),
    }
}

/// One folder to one file. Never over a file that is already there: a backup that
/// replaced an older backup by accident is worse than an error.
fn export_one(f: &Folder, to: &std::path::Path) -> Result<u64, String> {
    if to.is_dir() {
        return Err(format!("{} is a directory. Name the file to write, such as {}.",
            to.display(), to.join(export_name(f)).display()));
    }
    // backup_to takes the name in one step that fails if anything is there, and
    // copies through a file beside it, the dashboard's Export as well as this.
    geniuz::folders::backup_to(&f.db_path, to)
}

/// `Work-13625F6B.db`: the name for whoever reads the directory, the ID because
/// two folders can share a name. Characters a file name can't hold become `-`.
fn export_name(f: &Folder) -> String {
    let name: String = f.name.chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' || c == '.' { c } else { '-' })
        .collect();
    format!("{}-{}.db", name.trim(), f.short_id())
}

fn export_all(reg: &Registry, dir: &std::path::Path) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {}", dir.display(), e))?;
    let scan = reg.scan();
    let (mut lines, mut done, mut total) = (Vec::new(), 0, 0u64);
    // What Geniuz knows of but can't use right now is not exported, and must be said:
    // a backup that quietly leaves a folder out is the one found missing later.
    // The unavailable come first in not_usable, the first folder's with its own reason.
    for (what, why) in geniuz::folders::not_usable(&scan).into_iter().take(scan.unavailable.len()) {
        lines.push(format!("  {}: {}", what, why));
    }
    for b in &scan.blocked {
        lines.push(format!("  {} ({}): {}", b.name, b.uuid.chars().take(8).collect::<String>(), b.reason));
    }
    for db in &scan.old_format {
        lines.push(format!("  {}: {}", db.display(), geniuz::folders::old_store_why(db)));
    }
    for staging in &scan.pending_moves {
        lines.push(format!("  {}: an unfinished move, waiting until it can be settled", staging.display()));
    }
    // A file that can't be opened or read, a move that is final but stuck, and a
    // directory Geniuz can't look in, which may hold folders: what folder list names.
    for (path, why) in &scan.unreadable {
        lines.push(format!("  {}: {}", path.display(), geniuz::folders::unreadable_reason(path, why)));
    }
    let folders = scan.folders;
    for f in &folders {
        match export_one(f, &dir.join(export_name(f))) {
            Ok(bytes) => { done += 1; total += bytes; }
            Err(e) => lines.push(format!("  {} ({}): {}", f.name, f.short_id(), e)),
        }
    }
    let mut out = format!("Exported {} of {} to {} ({}).", done, plural(folders.len()), dir.display(), size(total));
    if lines.is_empty() {
        Ok(out)
    } else {
        // Some were not written: say which, and fail, so a nightly script notices.
        out.push_str("\nNot exported:\n");
        out.push_str(&lines.join("\n"));
        Err(out)
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;

    fn folder(name: &str, db: &std::path::Path) -> Folder {
        Folder {
            uuid: "13625F6B-0000-4000-8000-000000000000".into(), name: name.into(),
            description: String::new(), face: String::new(), created: String::new(),
            db_path: db.to_path_buf(),
        }
    }

    #[test]
    fn an_export_is_named_for_its_folder_and_never_replaces_a_file() {
        crate::tests_use_their_own_home();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("memory.db");
        geniuz::db::DatabaseManager::new(&db.to_string_lossy()).unwrap()
            .keep_with_backend("kept", "kept", None, None).ok();
        let f = folder("Q3: plans/drafts", &db);
        // What a file name can't hold becomes a dash; the ID tells two "Work"s apart.
        assert_eq!(export_name(&f), "Q3- plans-drafts-13625F6B.db");

        let to = dir.path().join("copy.db");
        assert!(export_one(&f, &to).unwrap() > 0);
        let first = std::fs::read(&to).unwrap();
        assert!(export_one(&f, &to).unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read(&to).unwrap(), first, "a refused export changes nothing");
        // A copy that fails leaves no file behind to block the next try.
        let gone = folder("gone", &dir.path().join("no-such-folder").join("memory.db"));
        let other = dir.path().join("other.db");
        assert!(export_one(&gone, &other).is_err());
        assert!(!other.exists());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("partial")).collect();
        assert!(left.is_empty());
        assert!(export_one(&f, dir.path()).unwrap_err().contains("is a directory"));
        assert_eq!(size(512), "512 bytes");
        assert_eq!(size(217_088), "212 KB");
    }

    // The copy is written through a name beside the export first. In a directory
    // another account can write to, a link put at that name must not be followed.
    #[cfg(unix)]
    #[test]
    fn an_export_never_writes_through_a_link_at_its_partial_name() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("memory.db");
        geniuz::db::DatabaseManager::new(&db.to_string_lossy()).unwrap()
            .keep_with_backend("kept", "kept", None, None).ok();
        let f = folder("Work", &db);
        let precious = dir.path().join("precious.txt");
        std::fs::write(&precious, b"precious").unwrap();
        let to = dir.path().join("copy.db");
        let partial = dir.path().join(format!(".copy.db.partial-{}", std::process::id()));
        std::os::unix::fs::symlink(&precious, &partial).unwrap();

        let r = export_one(&f, &to);
        assert_eq!(std::fs::read(&precious).unwrap(), b"precious", "written through the link: {r:?}");
        assert!(r.is_err(), "{r:?}");
        assert!(std::fs::symlink_metadata(&partial).unwrap().file_type().is_symlink(), "the link is not ours to remove");
        assert!(std::fs::symlink_metadata(&to).is_err(), "nothing is left at the export's name");
    }

    fn files(dir: &std::path::Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
        let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().flatten()
            .map(|e| (e.file_name(), std::fs::read(e.path()).unwrap())).collect();
        all.sort();
        all
    }

    // An error here is what makes the command exit 1 (main), so a nightly script notices.
    #[test]
    fn export_all_into_a_directory_that_holds_the_files_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        reg.ensure_default().unwrap();
        let second = reg.create("Second", "", None).unwrap();
        let out = tmp.path().join("backup");

        let first = export_all(&reg, &out).unwrap();
        assert!(first.starts_with("Exported 2 of 2 folders"), "{first}");
        let before = files(&out);

        // Every file already there: nothing written, and refused.
        let again = export_all(&reg, &out).unwrap_err();
        assert!(again.starts_with("Exported 0 of 2 folders"), "{again}");
        assert!(again.contains("Not exported:") && again.contains("already exists"), "{again}");
        let after = files(&out);
        assert_eq!(before, after, "a refused export changes nothing");

        // Some written and some not: still refused, with the ones left out named.
        std::fs::remove_file(out.join(export_name(&second))).unwrap();
        let part = export_all(&reg, &out).unwrap_err();
        assert!(part.starts_with("Exported 1 of 2 folders"), "{part}");
        assert!(out.join(export_name(&second)).exists());
    }

    // What folder list names with a "?" and export can't write is said too, and fails
    // the export: a folder from before 4.0, and a move that can't be settled yet.
    #[test]
    fn export_all_names_an_old_folder_and_an_unfinished_move_and_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(home.join("Old")).unwrap();
        rusqlite::Connection::open(home.join("Old").join("station.db")).unwrap()
            .execute_batch("CREATE TABLE signals (signal_uuid TEXT);").unwrap();
        let reg = Registry::new(&home);
        reg.ensure_default().unwrap();
        // A copy a move was making, whose original is nowhere Geniuz reads.
        let elsewhere = Registry::new(tmp.path().join("elsewhere")).create("Work", "", None).unwrap();
        let staging = home.join(format!(".moving-{}", elsewhere.uuid));
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::copy(&elsewhere.db_path, staging.join("memory.db")).unwrap();
        let scan = reg.scan();
        assert_eq!((scan.old_format.len(), scan.pending_moves.len()), (1, 1));

        let err = export_all(&reg, &tmp.path().join("backup")).expect_err("a known folder left out must fail the export");
        assert!(err.starts_with("Exported 1 of 1 folder"), "{err}");
        assert!(err.contains(&format!("{}: {}", home.join("Old").join("station.db").display(), geniuz::folders::OLD_FORMAT)), "{err}");
        assert!(err.contains(&*staging.display().to_string()), "{err}");
    }

    // A folder whose file can't be read is in no list of folders, but folder list
    // names it: a backup that leaves it out says so and fails.
    #[test]
    fn export_all_names_a_folder_that_cannot_be_read_and_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        reg.ensure_default().unwrap();
        let work = reg.create("Work", "", None).unwrap();
        std::fs::write(&work.db_path, vec![b'x'; 4096]).unwrap();
        let scan = reg.scan();
        assert_eq!((scan.folders.len(), scan.unreadable.len()), (1, 1), "{:?}", scan.unreadable);

        let err = export_all(&reg, &tmp.path().join("backup")).expect_err("a known folder left out must fail the export");
        assert!(err.starts_with("Exported 1 of 1 folder"), "{err}");
        assert!(err.contains(&format!("\nNot exported:\n  {}: can't be read: ", work.db_path.display())), "{err}");
    }

    // When the first folder can't be opened, its data directory is there: the line
    // gives the reason it couldn't be opened, not that it can't be reached.
    #[test]
    fn export_all_gives_the_first_folders_own_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("memory.db"), vec![b'x'; 4096]).unwrap();
        let reg = Registry::new(&home);
        let scan = reg.scan();
        let why = scan.first_folder_problem.clone().expect("the first folder can't be opened");

        let err = export_all(&reg, &tmp.path().join("backup")).unwrap_err();
        assert!(err.contains(&format!("  {}: {}", home.display(), why)), "{err}");
        assert!(!err.contains("can't be reached right now"), "{err}");
    }

    #[test]
    fn a_folder_that_cannot_be_opened_is_said_after_the_list_with_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        let db = dir.path().join("Work").join("memory.db");
        let why = format!("Couldn't open {}: unable to open database file", db.display());
        let scan = Scan { unreadable: vec![(db.clone(), why.clone())], ..Default::default() };
        assert!(list_text(&reg, &scan, &None).lines().any(|l| l == format!("? Not listed: {}", why)));
        let json: serde_json::Value = serde_json::from_str(&list_json(&reg, &scan, &None).unwrap()).unwrap();
        assert_eq!(json["unreadable"], serde_json::json!([{ "path": db, "reason": why }]));
    }

    /// An unfinished move the text names is in --json too, where scripts read it.
    #[test]
    fn an_unfinished_move_is_in_the_json_as_in_the_text() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        let staging = dir.path().join("drive").join(".moving-13625F6B-0000-4000-8000-000000000000");
        let scan = Scan { pending_moves: vec![staging.clone()], ..Default::default() };
        assert!(list_text(&reg, &scan, &None).contains(&*staging.display().to_string()));
        let json: serde_json::Value = serde_json::from_str(&list_json(&reg, &scan, &None).unwrap()).unwrap();
        assert_eq!(json["pending_moves"], serde_json::json!([staging]));
    }

    /// Two data directories can each hold a "My memory": the list says which one it
    /// read when it isn't the usual one, and --json always does.
    #[test]
    fn the_data_directory_is_named_when_it_is_not_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        let scan = Scan::default();
        let last = list_text(&reg, &scan, &None).lines().last().map(String::from);
        assert_eq!(last, Some(format!("Data directory: {} (from GENIUZ_HOME)", dir.path().display())));
        let json: serde_json::Value = serde_json::from_str(&list_json(&reg, &scan, &None).unwrap()).unwrap();
        assert_eq!(json["data_dir"], serde_json::json!(dir.path()));
        // The usual one changes nothing in the list.
        let usual = Registry::new(geniuz::default_data_dir());
        assert!(!list_text(&usual, &scan, &None).contains("Data directory"));
    }
}
