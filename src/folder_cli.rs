//! `geniuz folder`: the command-line face of the folder registry.

use crate::cli::FolderCommand;
use geniuz::folders::{AtRoot, Checked, FirstMove, Folder, MoveFirstReport, Registry, Scan};
use std::path::PathBuf;

const CLIPPED: usize = 200;

pub fn run(cmd: FolderCommand) -> Result<String, String> {
    let reg = Registry::from_env();
    match cmd {
        FolderCommand::List { words, archived, json } => {
            let words = words.join(" ");
            if archived { list_archived(&reg, words.trim(), json) } else { list(&reg, words.trim(), json) }
        }
        FolderCommand::Show { name, json } => show(&reg, name.as_deref(), json),
        FolderCommand::Create { name, description, at } => {
            let f = reg.create(&name, &description, at.as_deref())?;
            Ok(created(&reg, &f))
        }
        FolderCommand::Add { path } => {
            let found = reg.add(&path)?;
            let mut lines = vec![format!("Added {}. Found {}:", path.display(), plural(found.len()))];
            lines.extend(found.iter().map(|f| format!("  {} ({})", f.name, f.short_id())));
            Ok(lines.join("\n"))
        }
        FolderCommand::Export { all: Some(dir), .. } => export_all(&reg, &dir),
        FolderCommand::Export { name, to, all: None } => {
            // `folder export --folder Garden out.db`: the folder is named already, so the one word
            // that is left is the file.
            let (name, to) = match (name, to, crate::folder_flag()) {
                (Some(file), None, Some(named)) => (Some(named.to_string()), Some(PathBuf::from(file))),
                (Some(_), Some(_), Some(_)) => return Err("The folder is named twice: with --folder, and before the file. Name it once.".to_string()),
                (name, to, _) => (name, to),
            };
            let name = name.ok_or("Name the folder to export, or use --all <DIRECTORY>.")?;
            let to = to.ok_or_else(|| format!("Say where to write it: geniuz folder export {} <FILE>", name))?;
            let f = reg.find(&name)?;
            exported(&f, &to)
        }
        FolderCommand::Import { file, name } => {
            let got = reg.import(&file, name.as_deref())?;
            let f = &got.folder;
            let mut out = format!("Imported {} ({}): {}.", f.name, f.short_id(), memories(got.memories));
            if let Some(old) = &got.was_called {
                out.push_str(&format!(" It was called \"{}\"; its ID is the same.", old));
            }
            out.push_str(&format!(
                "\nIt holds what the folder held when it was exported. {} wasn't changed; keep it as a backup.\nRead it with: geniuz recall --folder {}",
                file.display(), f.short_id()
            ));
            Ok(out)
        }
        FolderCommand::Check { name, all, json } => check(&reg, name.as_deref(), all, json),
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
        FolderCommand::Edit { folder, name, description, face, pin, unpin } => {
            if name.is_none() && description.is_none() && face.is_none() && !pin && !unpin {
                return Err("Say what to change: --name, --description, --icon, --pin or --unpin. Nothing was changed.".to_string());
            }
            edit(&reg, &folder, name, description, face, if pin { Some(true) } else if unpin { Some(false) } else { None })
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
            Ok(format!("Updated {}. The earlier wording stays in its history.", f.name))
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
                "Archived. Nothing was deleted; it's at {}.\nBring it back with: geniuz folders {} --restore",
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
        FolderCommand::MoveFirst { json, check: true } => Ok(first_move_check(&reg.first_move_check(geniuz::folders::SERVER_MOVES_UP_TO), json)),
        FolderCommand::MoveFirst { json, check: false } => move_first(&reg, json),
        FolderCommand::Restore { name } => {
            let f = reg.restore(&name)?;
            Ok(format!("Restored {}.", f.name))
        }
    }
}

/// `geniuz folders`, with the options the MCP folders tool has. A word that is a folder's
/// name or ID is that folder; any other finds those that mention it.
pub fn folders(args: crate::cli::FoldersArgs) -> Result<String, String> {
    let reg = Registry::from_env();
    let words = args.words.join(" ");
    let named = match (words.trim(), crate::folder_flag()) {
        ("", None) => None,
        ("", Some(flag)) => Some(flag.to_string()),
        (_, Some(_)) if args.create.is_none() => return Err("The folder is named twice: with --folder, and by itself. Name it once.".to_string()),
        (w, _) => Some(w.to_string()),
    };
    let pinned = if args.pin { Some(true) } else if args.unpin { Some(false) } else { None };
    if let Some(name) = &args.create {
        // `folders Garden --create`: the name is there, before the option.
        if name.is_empty() || !words.is_empty() {
            let all = [name.as_str(), words.as_str()].join(" ");
            return Err(match all.trim() {
                "" => "A new folder needs a name: geniuz folders --create NAME".to_string(),
                all => crate::on_screen(&format!("The new folder's name goes after --create, in quotes where it has a space: geniuz folders --create \"{all}\"")),
            });
        }
        return create(&reg, name, args.description.as_deref().unwrap_or(""), args.icon.as_deref(), args.pin);
    }
    let changes = args.rename.is_some() || args.description.is_some() || args.icon.is_some() || pinned.is_some();
    let Some(name) = named else {
        if args.check {
            return check(&reg, None, true, args.json);
        }
        if changes || args.archive || args.restore || args.export.is_some() {
            return Err("Say which folder: `geniuz folders NAME ...`. `geniuz folders` lists them.".to_string());
        }
        return if args.archived { list_archived(&reg, "", args.json) } else { list(&reg, "", args.json) };
    };
    if (args.archive || args.restore || args.export.is_some() || args.check) && changes {
        return Err("One thing at a time: change the folder first, then archive, restore, export or check it. Nothing was changed.".to_string());
    }
    // Only a folder's own name or ID is changed, put away or copied. A word that others
    // merely mention is refused, and they are named, since one of them may be meant.
    let acts = changes || args.archive || args.export.is_some() || args.check;
    if let (true, Err(why)) = (acts, reg.find(&name)) {
        let near: Vec<String> = reg.scan().folders.iter().filter(|f| f.mentions(&name)).map(|f| crate::on_screen(&format!("  {} | {}", f.short_id(), f.name))).collect();
        if near.is_empty() || !why.starts_with("No folder") { return Err(why); }
        // Each line on its own: a line break inside one is shown as a mark, not as a break.
        return Err(format!("{}\n{}\nGive its whole name or its ID.", crate::on_screen(&format!("No folder is called \"{name}\", so nothing was done. {} it:",
            if near.len() == 1 { "One mentions" } else { "These mention" })), near.join("\n")));
    }
    if args.archive { return run(FolderCommand::Archive { name }); }
    if args.restore { return run(FolderCommand::Restore { name }); }
    if let Some(to) = args.export {
        let f = reg.find(&name)?;
        return exported(&f, &to);
    }
    if args.check { return check(&reg, Some(&name), false, args.json); }
    if changes { return edit(&reg, &name, args.rename, args.description, args.icon, pinned); }
    if args.archived { return list_archived(&reg, &name, args.json); }
    // As data it is always the list, whether one folder or several are in it.
    if args.json { return list(&reg, &name, true); }
    match reg.find(&name) {
        Ok(f) => {
            let mut said = show(&reg, Some(&f.uuid), false)?;
            let others = reg.scan().folders.iter().filter(|o| o.uuid != f.uuid && o.mentions(&name)).count();
            if others > 0 {
                said.push_str("\n\n");
                said.push_str(&crate::on_screen(&format!("{others} more {} \"{name}\": geniuz folder list {name}", if others == 1 { "mentions" } else { "mention" })));
            }
            Ok(said)
        }
        // Only where nothing in use has the name: a folder that is there and can't be used, or
        // two of one name, is said, and not covered by an archived one.
        Err(why) => match reg.archived_called(&name).filter(|_| why.starts_with("No folder called")) {
            Some(f) => Ok(format!("{}\n\nArchived: it is read only by its name or a memory's address, and nothing can be kept in it. To bring it back: geniuz folders {} --restore", card(&f)?, f.short_id())),
            None => list(&reg, &name, false),
        },
    }
}

/// A new folder, with what it is given. What would be refused is looked at first, so that a
/// refusal leaves no folder behind.
pub fn create(reg: &Registry, name: &str, description: &str, icon: Option<&str>, pin: bool) -> Result<String, String> {
    if let Some(icon) = icon { geniuz::folders::validate_face(icon)?; }
    let f = reg.create(name, description, None)?;
    if let Some(icon) = icon { reg.set_face(&f.uuid, icon)?; }
    if pin { reg.set_pinned(&f.uuid, true)?; }
    Ok(created(reg, &f))
}

fn created(reg: &Registry, f: &Folder) -> String {
    format!("Created {} ({})\nKeep a memory in it with: geniuz keep --folder {} -c \"...\" -g \"...\"{}", f.name, f.short_id(), f.short_id(), archived_namesake(reg, &f.name))
}

/// Said with a new folder where an archived one has its name: that one can't come back while
/// the name is in use, and it may be the one that was wanted.
pub fn archived_namesake(reg: &Registry, name: &str) -> String {
    let away: Vec<String> = reg.archived().iter().filter(|a| a.name.trim().eq_ignore_ascii_case(name.trim())).map(Folder::short_id).collect();
    if away.is_empty() { return String::new(); }
    format!("\n{}", crate::on_screen(&format!("An archived folder has this name too ({}), with everything in it. To bring that one back, this one needs another name first.", away.join(", "))))
}

/// Whether one folder's file is sound, in a line and the reasons.
pub fn soundness(f: &Folder) -> Result<String, String> {
    let checked = f.check()?;
    Ok(check_report(&[(f.clone(), checked)], &[], false, false).0)
}

/// One folder written to a file, and what is said of it.
pub fn exported(f: &Folder, to: &std::path::Path) -> Result<String, String> {
    let bytes = export_one(f, to)?;
    Ok(format!("Exported {} ({}) to {} ({}).\nIt is a backup to keep: every memory and image, in one file.",
        f.name, f.short_id(), to.display(), size(bytes)))
}

/// `folder edit`: each change in turn, on the folder by its ID, since its name may be one of
/// them. Where one is refused, those made before it stay, and are said with the reason.
pub fn edit(reg: &Registry, folder: &str, name: Option<String>, description: Option<String>, face: Option<String>, pinned: Option<bool>) -> Result<String, String> {
    let was = reg.find(folder)?;
    let id = was.uuid.clone();
    let mut done: Vec<String> = Vec::new();
    // The name first: it is the change most often refused, and then nothing else was made.
    let mut change = || -> Result<(), String> {
        if let Some(n) = &name {
            let f = reg.rename(&id, n)?;
            done.push(format!("Renamed to {}. Its ID is still {}.", f.name, f.short_id()));
        }
        if let Some(d) = &description {
            reg.describe(&id, d)?;
            // Every connected AI reads a description, so what was changed is shown, whoever did it.
            done.push(if was.description.trim().is_empty() { "Description set.".to_string() } else {
                format!("Description changed. The earlier one stays in its history. It was:\n{}", was.description)
            });
        }
        if let Some(f) = &face {
            let f = reg.set_face(&id, f)?;
            done.push(if f.face.is_empty() { "Icon cleared.".to_string() } else { format!("Icon: {}", f.face) });
        }
        if let Some(on) = pinned {
            reg.set_pinned(&id, on)?;
            done.push(if on { "Pinned." } else { "Unpinned." }.to_string());
        }
        Ok(())
    };
    match change() {
        Ok(()) => Ok(done.join("\n")),
        Err(why) if done.is_empty() => Err(format!("{why}\nNothing was changed.")),
        Err(why) => Err(format!("{}\nThen: {why}", done.join("\n"))),
    }
}

fn in_use() -> Option<PathBuf> {
    crate::resolve_db_path().ok().map(|p| std::fs::canonicalize(&p).unwrap_or(p))
}

fn is_in_use(f: &Folder, using: &Option<PathBuf>) -> bool {
    let path = std::fs::canonicalize(&f.db_path).unwrap_or_else(|_| f.db_path.clone());
    using.as_ref() == Some(&path)
}

fn list(reg: &Registry, words: &str, json: bool) -> Result<String, String> {
    let mut scan = reg.scan();
    let any = !scan.is_empty();
    if !words.is_empty() {
        scan.folders.retain(|f| f.mentions(words));
    }
    let using = in_use();
    if json {
        return list_json(reg, &scan, &using);
    }
    // Pinned first, as pinning promises, then last used first, for whoever looks for the
    // folder of a while ago. The JSON keeps the order it had, which the menu bar's app
    // reads: pinned first, then by name.
    let pinned = reg.pinned();
    let below = |f: &Folder| !pinned.iter().any(|p| p.eq_ignore_ascii_case(&f.uuid));
    let last = |f: &Folder| f.stats().ok().and_then(|(_, last)| last);
    let mut dated: Vec<(Option<String>, Folder)> = scan.folders.drain(..).map(|f| (last(&f), f)).collect();
    dated.sort_by(|(a, f), (b, g)| below(f).cmp(&below(g)).then_with(|| b.cmp(a)).then_with(|| f.name.to_lowercase().cmp(&g.name.to_lowercase())));
    scan.folders = dated.into_iter().map(|(_, f)| f).collect();
    // Put away, and still there: they stand in the list, marked, as a directory called Archive
    // would. (Jack, 28 Dec 2026: in a file system one sees what has been put away.)
    let away: Vec<Folder> = reg.archived().into_iter().filter(|f| words.is_empty() || f.mentions(words)).collect();
    if scan.folders.is_empty() && away.is_empty() && any && !words.is_empty() {
        return Ok(crate::on_screen(&format!("No folder has \"{words}\" in its name or description. `geniuz folders` lists them all.")));
    }
    Ok(list_text(reg, &scan, &away, &using))
}

fn list_text(reg: &Registry, scan: &Scan, away: &[Folder], using: &Option<PathBuf>) -> String {
    let pinned = reg.pinned();
    let mut lines = Vec::new();
    for f in &scan.folders {
        let mark = if is_in_use(f, using) { "*" } else { " " };
        let held = match f.stats() {
            Ok((count, last)) => {
                let last = last.map(|t| crate::on_screen(&crate::shorten_ts(&t))).unwrap_or_else(|| "never".to_string());
                format!("{} · {}", memories(count), last)
            }
            // Not a false 0: the reason the memories couldn't be counted.
            Err(why) => why,
        };
        let pin = if pinned.iter().any(|p| p.eq_ignore_ascii_case(&f.uuid)) { " · pinned" } else { "" };
        let mut line = format!("{} {} | {} | {}{}", mark, f.short_id(), f.name, held, pin);
        let summary = clip(&f.description);
        if !summary.is_empty() {
            line.push_str(&format!(" · {}", summary));
        }
        lines.push(line);
    }
    for f in away {
        lines.push(format!("  {}", archived_row(f)));
    }
    if !away.is_empty() {
        lines.push("The archived ones are read only by name. To bring one back: geniuz folders NAME --restore".to_string());
    }
    // An empty list would read as nothing having happened. Said only when there is
    // nothing else to say: a folder out of reach or unreadable is named below instead.
    if scan.is_empty() && away.is_empty() {
        lines.push("No folders yet. Make one with: geniuz folders --create NAME".to_string());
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
    // Said only where a folder is still at the root of the data directory.
    if let Some(line) = at_root_line(reg, scan) {
        lines.push(line);
    }
    if scan.first_name_clashes() {
        lines.push(CLASH.to_string());
    }
    // Said only when GENIUZ_HOME puts it somewhere else, so the usual list doesn't change.
    if !same_place(reg.home(), &geniuz::default_data_dir()) {
        lines.push(format!("Data directory: {} (from GENIUZ_HOME)", data_dir(reg).display()));
    }
    as_listed(&lines)
}

/// Said by `folder list` while "My memory" names more than one folder, whatever is at the
/// root: an older Geniuz made a first folder again, or a name was changed in its file.
const CLASH: &str = "More than one folder is called My memory, so a keep or a read that names it is refused. `geniuz folder rename ID <new name>` gives one of them another name.";

/// The lines of a list as they are printed. A list names paths and gives reasons, and a
/// path is whatever a directory or a file was called: every line is shown as a folder's
/// name is, with a placeholder where a terminal would act on a character, and where a
/// line break or a line separator in a path would start a line that reads as another
/// entry. Each entry is one line: nothing the list says runs over two.
fn as_listed(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| crate::on_screen(l).replace(['\u{2028}', '\u{2029}'], "\u{FFFD}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The data directory as a whole path, for telling two of them apart.
fn data_dir(reg: &Registry) -> PathBuf {
    std::path::absolute(reg.home()).unwrap_or_else(|_| reg.home().to_path_buf())
}

fn same_place(a: &std::path::Path, b: &std::path::Path) -> bool {
    let full = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    full(a) == full(b)
}

/// An archived folder's line in a list of the others. The mark stands before the ID, where
/// nothing an owner writes can: a description beginning "archived" can't pass for it, and a
/// script that takes the first word for an ID fails at once.
pub fn archived_row(f: &Folder) -> String {
    let held = f.stats().map(|(count, last)| format!("{} · {}", memories(count), last.map(|t| crate::shorten_ts(&t)).unwrap_or_else(|| "never".to_string()))).unwrap_or_else(|why| why);
    let summary = clip(&f.description);
    crate::on_screen(&format!("archived {} | {} | {}{}{}", f.short_id(), f.name, held, if summary.is_empty() { "" } else { " · " }, summary))
}

pub fn list_archived(reg: &Registry, words: &str, json: bool) -> Result<String, String> {
    let mut archived = reg.archived();
    let any = !archived.is_empty();
    archived.retain(|f| words.is_empty() || f.mentions(words));
    if json {
        let rows: Vec<_> = archived.iter().map(|f| folder_json(f, false)).collect();
        return serde_json::to_string_pretty(&rows).map_err(|e| e.to_string());
    }
    if archived.is_empty() {
        return Ok(if any { crate::on_screen(&format!("No archived folder has \"{words}\" in its name or description.")) } else { "No archived folders.".to_string() });
    }
    let lines: Vec<_> = archived
        .iter()
        .map(|f| {
            let held = f.stats().map(|(count, _)| memories(count)).unwrap_or_else(|why| why);
            format!("{} | {} | {} · {}", f.short_id(), f.name, held, clip(&f.description))
        })
        .collect();
    Ok(as_listed(&lines))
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
    let mut out = serde_json::json!({
        "folders": folders,
        "archived": reg.archived().iter().map(|f| folder_json(f, false)).collect::<Vec<_>>(),
        "blocked": blocked,
        "unavailable": scan.unavailable,
        "first_folder_problem": scan.first_folder_problem,
        "old_format": scan.old_format,
        "unreadable": unreadable,
        "data_dir": data_dir(reg),
        "pending_moves": scan.pending_moves,
    });
    // Present only where a folder is still at the root of the data directory.
    if let (Some(at), Some(line)) = (reg.at_root(), at_root_line(reg, scan)) {
        let (kind, path) = match at {
            AtRoot::FirstFolder(p) => ("first_folder", p),
            AtRoot::MadeAgain(p) => ("made_by_an_older_geniuz", p),
            AtRoot::Empty(p) => ("empty_file_left_by_an_older_geniuz", p),
        };
        // The command is named only where it has something to do.
        let command = (kind != "empty_file_left_by_an_older_geniuz").then_some(geniuz::folders::MOVE_FIRST);
        out["at_root"] = serde_json::json!({ "what": kind, "path": path, "command": command, "message": line });
    }
    // Present only while it is so.
    if scan.first_name_clashes() {
        out["name_clash"] = serde_json::json!({ "name": "My memory", "message": CLASH });
    }
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

fn folder_json(f: &Folder, using: bool) -> serde_json::Value {
    // A count that couldn't be read is null, with the reason: never a false 0. The
    // reason is the first one met; images are null too in a file from before them.
    let (count, last, mut problem) = match f.stats() {
        Ok((count, last)) => (Some(count), last, None),
        Err(e) => (None, None, Some(e)),
    };
    let images = f.images().unwrap_or_else(|e| {
        problem.get_or_insert(e);
        None
    });
    let mut row = serde_json::json!({
        "id": f.short_id(),
        "uuid": f.uuid,
        "name": f.name,
        "description": f.description,
        "face": f.face,
        "created": f.created,
        "created_utc": created_utc(&f.created),
        "memories": count,
        "last_written_utc": last.as_deref().and_then(geniuz::folders::stored_as_utc),
        "last_written": last,
        "images": images,
        "path": f.db_path,
        "in_use": using,
    });
    if let Some(why) = problem {
        row["problem"] = serde_json::json!(why);
    }
    row
}

/// A folder's creation time, stored as UTC to the second, in RFC 3339; `None` when
/// it isn't known or isn't in that form.
fn created_utc(created: &str) -> Option<String> {
    chrono::NaiveDateTime::parse_from_str(created, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|t| t.and_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// The folder named, or without a name the one a read would use; and the path in
/// use, for marking it.
/// With several and none chosen, they are listed and the program ends.
fn chosen(reg: &Registry, name: Option<&str>, command: &str, json: bool) -> Result<(Folder, Option<PathBuf>), String> {
    // Resolved once: the path in use, or the reason there isn't one.
    let resolved = crate::resolve_db_path().map(|p| std::fs::canonicalize(&p).unwrap_or(p));
    let using = resolved.as_ref().ok().cloned();
    let folder = match name {
        Some(q) => reg.find(q)?,
        None => {
            // Say why there's no folder in use, as the command that resolves it would.
            if let Err(e) = &resolved {
                if e == geniuz::folders::NO_FOLDER_NAMED && !reg.scan().is_empty() {
                    crate::list_to_choose(command, json);
                }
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
    Ok((folder, using))
}

fn show(reg: &Registry, name: Option<&str>, json: bool) -> Result<String, String> {
    let (folder, using) = chosen(reg, name, "folder show", json)?;
    if json {
        return serde_json::to_string_pretty(&folder_json(&folder, is_in_use(&folder, &using)))
            .map_err(|e| e.to_string());
    }
    card(&folder)
}

/// A folder in full, as `folders NAME` shows it.
fn card(folder: &Folder) -> Result<String, String> {
    let (count, last) = folder.stats()?;
    let mut lines = vec![
        folder.name.clone(),
        format!("ID: {}", folder.uuid),
        format!("Memories: {}", count),
        format!("Last written: {}", last.map(|t| crate::on_screen(&crate::shorten_ts(&t))).unwrap_or_else(|| "never".to_string())),
        format!("Location: {}", display_dir(folder)),
    ];
    if !folder.face.is_empty() {
        lines.insert(1, format!("Face: {}", folder.face));
    }
    if !folder.description.is_empty() {
        lines.push(String::new());
        lines.push(folder.description.clone());
    }
    // Added after the lines it always had, the description included, so they keep
    // their places; a blank line ends the description first.
    let mut added = Vec::new();
    if !folder.created.is_empty() {
        added.push(crate::on_screen(&format!("Created: {}", crate::shorten_ts(&folder.created))));
    }
    match folder.images() {
        Ok(Some(n)) if n > 0 => added.push(format!("Images: {}", n)),
        Ok(_) => {}
        // What was read is still shown; the images, with the reason they weren't.
        Err(why) => added.push(crate::on_screen(&format!("Images: {}", why))),
    }
    if !folder.description.is_empty() && !added.is_empty() {
        lines.push(String::new());
    }
    lines.extend(added);
    Ok(lines.join("\n"))
}

/// `folder check`: the folder named (or the one a read would use), or every folder.
/// The report goes to standard output; when anything is not sound or couldn't be
/// checked, the summary goes to standard error and the command exits 1.
fn check(reg: &Registry, name: Option<&str>, all: bool, json: bool) -> Result<String, String> {
    let (folders, mut not_checked) = if all {
        let scan = reg.scan();
        let left = geniuz::folders::not_checked(&scan);
        (scan.folders, left)
    } else {
        (vec![chosen(reg, name, "folder check", json)?.0], Vec::new())
    };
    // A file that couldn't be read wasn't checked: it is named with the places, not
    // called damaged.
    let mut checked: Vec<(Folder, Checked)> = Vec::new();
    for f in folders {
        match f.check() {
            Ok(c) => checked.push((f, c)),
            Err(why) => not_checked.push((f.db_path.display().to_string(), why)),
        }
    }
    match check_report(&checked, &not_checked, all, json) {
        (out, None) => Ok(out),
        (out, Some(summary)) => {
            println!("{}", out);
            Err(summary)
        }
    }
}

/// The report, and the summary when not every folder was checked and found sound.
fn check_report(checked: &[(Folder, Checked)], not_checked: &[(String, String)], all: bool, json: bool) -> (String, Option<String>) {
    let bad = checked.iter().filter(|(_, c)| !c.sound()).count();
    let ok = bad == 0 && not_checked.is_empty();
    let mut summary = if bad == 0 {
        format!("{} sound", plural(checked.len()))
    } else {
        format!("{} of {} not sound", bad, plural(checked.len()))
    };
    if !not_checked.is_empty() {
        let places = if not_checked.len() == 1 { "1 place".to_string() } else { format!("{} places", not_checked.len()) };
        summary.push_str(&format!("; {} not checked", places));
    }
    summary.push('.');
    let out = if json {
        let folders: Vec<_> = checked.iter().map(|(f, c)| serde_json::json!({
            "id": f.short_id(), "uuid": f.uuid, "name": f.name, "path": f.db_path, "sound": c.sound(),
            "integrity": c.integrity, "integrity_cut": c.integrity_cut, "guards_missing": c.guards_missing,
            "tables_missing": c.tables_missing, "guards_changed": c.guards_changed,
        })).collect();
        let left: Vec<_> = not_checked.iter().map(|(path, why)| serde_json::json!({ "path": path, "reason": why })).collect();
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": ok, "action": "check", "folders": folders, "not_checked": left,
        })).unwrap_or_default()
    } else {
        let mut lines = Vec::new();
        for (f, c) in checked {
            lines.push(format!("{} ({}): {}", f.name, f.short_id(), if c.sound() { "sound" } else { "not sound" }));
            // SQLite names the file's own tables and indexes, and a file written elsewhere chose them.
            lines.extend(c.integrity.iter().map(|row| crate::on_screen(&format!("  integrity check: {}", row))));
            if c.integrity_cut {
                lines.push(format!("  integrity check: more problems than these {} were found", geniuz::folders::MOST_PROBLEMS));
            }
            if !c.tables_missing.is_empty() {
                lines.push(format!("  tables missing: {}", c.tables_missing.join(", ")));
            }
            if !c.guards_missing.is_empty() {
                lines.push(format!("  guards missing: {}", c.guards_missing.join(", ")));
            }
            if !c.guards_changed.is_empty() {
                lines.push(format!("  guards changed: {}", c.guards_changed.join(", ")));
            }
        }
        lines.extend(not_checked.iter().map(|(place, why)| crate::on_screen(&format!("? Not checked: {}: {}", place, why))));
        if all && ok {
            lines.push(summary.clone());
        }
        lines.join("\n")
    };
    (out, (!ok).then_some(summary))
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
    // An archived folder still holds its memories ("Nothing was deleted"), so a backup
    // of everything takes it too, apart in archived/, where it can't be taken for a
    // folder in use.
    let archived = reg.archived();
    for (path, why) in reg.archived_unreadable() {
        lines.push(format!("  {}: {}", path.display(), why));
    }
    if !archived.is_empty() {
        let shelf = dir.join("archived");
        let (mut kept, mut bytes) = (0, 0u64);
        match std::fs::create_dir_all(&shelf) {
            Err(e) => lines.push(format!("  {}: {}", shelf.display(), e)),
            Ok(()) => for f in &archived {
                match export_one(f, &shelf.join(export_name(f))) {
                    Ok(b) => { kept += 1; bytes += b; }
                    Err(e) => lines.push(format!("  {} ({}, archived): {}", f.name, f.short_id(), e)),
                }
            },
        }
        let noun = if archived.len() == 1 { "archived folder" } else { "archived folders" };
        out.push_str(&format!("\nAnd {} of {} {} to {} ({}).", kept, archived.len(), noun, shelf.display(), size(bytes)));
    }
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

    /// The keys the Mac menu reads from `move-first --check --json`.
    #[test]
    fn the_checks_json_has_the_keys_the_menu_reads() {
        use geniuz::folders::{FirstWait, InTheWay};
        let v: serde_json::Value = serde_json::from_str(&first_move_check(&FirstWait::Programs(vec![InTheWay { pid: 42766, program: "geniuz mcp serve".into(), why: "older" }]), true)).unwrap();
        assert_eq!(v, serde_json::json!({ "state": "waits_for_programs", "programs": [{ "pid": 42766, "program": "geniuz mcp serve", "why": "older" }] }));
        let v: serde_json::Value = serde_json::from_str(&first_move_check(&FirstWait::Stays("full".into()), true)).unwrap();
        assert_eq!(v, serde_json::json!({ "state": "stays", "why": "full" }));
        assert_eq!(first_move_check(&FirstWait::Ready, true), r#"{"state":"ready"}"#);
        assert_eq!(first_move_check(&FirstWait::Nothing, true), r#"{"state":"nothing"}"#);
    }

    fn folder(name: &str, db: &std::path::Path) -> Folder {
        Folder {
            uuid: "13625F6B-0000-4000-8000-000000000000".into(), name: name.into(),
            description: String::new(), face: String::new(), tint: String::new(), created: String::new(),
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
    /// An archived folder is in the backup too, apart from the folders in use.
    #[test]
    fn export_all_takes_archived_folders_apart() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        let work = reg.create("Work", "", None).unwrap();
        let old = reg.create("Old", "", None).unwrap();
        geniuz::db::DatabaseManager::open_existing(&old.db_path.to_string_lossy()).unwrap().keep("kept before archiving", "g", None).unwrap();
        reg.archive("Old").unwrap();
        let out = tmp.path().join("backup");
        let said = export_all(&reg, &out).unwrap();
        assert!(said.starts_with("Exported 1 of 1 folder"), "{said}");
        assert!(said.contains("And 1 of 1 archived folder to"), "{said}");
        assert!(out.join(export_name(&work)).exists());
        let shelved = out.join("archived").join(format!("Old-{}.db", old.short_id()));
        assert!(shelved.exists(), "{said}");
        let copy = geniuz::db::DatabaseManager::open_existing(&shelved.to_string_lossy()).unwrap();
        assert_eq!(copy.count().unwrap(), 1, "the archived folder's memories are in the copy");
        // An archived folder that can't be read is named, and the run fails.
        let broken = reg.create("Broken", "", None).unwrap();
        let shelf = reg.archive("Broken").unwrap();
        std::fs::write(shelf.join("memory.db"), b"not a database").unwrap();
        let fresh = tmp.path().join("backup2");
        let err = export_all(&reg, &fresh).unwrap_err();
        assert!(err.contains("an archived folder whose file can't be read"), "{err}");
        let _ = broken;
        // Run again: the archived copy is there already, so it is named and the run fails.
        std::fs::remove_file(out.join(export_name(&work))).unwrap();
        let again = export_all(&reg, &out).unwrap_err();
        assert!(again.contains("Old (") && again.contains("archived):"), "{again}");
    }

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
        assert!(list_text(&reg, &scan, &[], &None).lines().any(|l| l == format!("? Not listed: {}", why)));
        let json: serde_json::Value = serde_json::from_str(&list_json(&reg, &scan, &None).unwrap()).unwrap();
        assert_eq!(json["unreadable"], serde_json::json!([{ "path": db, "reason": why }]));
    }

    /// A folder's row says its images and when it was made, in UTC; folder show says
    /// both after the lines it had.
    #[test]
    fn a_folders_row_has_its_images_and_creation_and_no_false_zero() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        let work = reg.create("Work", "", None).unwrap();
        let db = geniuz::db::DatabaseManager::open_existing(&work.db_path.to_string_lossy()).unwrap();
        db.keep_with_backend("kept", "kept", None, None).unwrap();
        rusqlite::Connection::open(&work.db_path).unwrap().execute(
            "INSERT INTO images (image_uuid, sha256, media_type, width, height, data) VALUES (?1, ?2, 'image/webp', 1, 1, x'00')",
            ["1B2C3D4E-0000-4000-8000-000000000000".to_string(), "a".repeat(64)],
        ).unwrap();
        let row = folder_json(&work, false);
        assert_eq!((row["memories"].as_i64(), row["images"].as_i64()), (Some(1), Some(1)), "{row}");
        let utc = row["created_utc"].as_str().unwrap_or_else(|| panic!("{row}"));
        assert_eq!(utc, format!("{}Z", work.created.replace(' ', "T")));
        assert!(row.get("problem").is_none(), "{row}");
        let shown = show(&reg, Some("Work"), false).unwrap();
        let lines: Vec<_> = shown.lines().collect();
        let at = lines.iter().position(|l| l.starts_with("Location: ")).unwrap();
        assert_eq!(&lines[at + 1..], [format!("Created: {}", crate::shorten_ts(&work.created)), "Images: 1".to_string()], "{shown}");
    }

    /// Images that can't be read don't stop folder show, and aren't taken for a file
    /// from before images: the reason is given.
    #[test]
    fn images_that_cannot_be_read_are_said_so_and_the_rest_is_shown() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        let work = reg.create("Work", "", None).unwrap();
        rusqlite::Connection::open(&work.db_path).unwrap().execute_batch(
            "DROP VIEW image_info; DROP VIEW memory_image; DROP TABLE memory_images; DROP TABLE images;
             CREATE TABLE images (x);").unwrap();
        let row = folder_json(&work, false);
        assert_eq!(row["memories"].as_i64(), Some(0), "{row}");
        assert!(row["images"].is_null(), "{row}");
        assert!(row["problem"].as_str().is_some_and(|p| p.contains("withdrawn_at")), "{row}");
        let shown = show(&reg, Some("Work"), false).unwrap();
        assert!(shown.lines().any(|l| l.starts_with("Images: Couldn't read ") && l.contains("withdrawn_at")), "{shown}");
    }

    /// A folder whose memories can't be counted is never said to hold none: null, and
    /// the reason, in --json; the reason in the list.
    #[test]
    fn a_folder_whose_memories_cannot_be_counted_is_not_said_to_hold_none() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        let work = reg.create("Work", "", None).unwrap();
        rusqlite::Connection::open(&work.db_path).unwrap().execute_batch("DROP TABLE memories;").unwrap();
        let row = folder_json(&work, false);
        assert!(row["memories"].is_null(), "{row}");
        assert!(row["problem"].as_str().is_some_and(|p| p.contains("no such table")), "{row}");
        let line = list_text(&reg, &reg.scan(), &[], &None).lines().find(|l| l.contains("| Work |")).unwrap().to_string();
        assert!(!line.contains("0 memories") && line.contains("no such table"), "{line}");
    }

    /// The lines folder show always had keep their places, the description included:
    /// when it was made, and its images, come after them.
    #[test]
    fn folder_show_keeps_the_description_where_it_was() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        let work = reg.create("Work", "Client notes\nsecond line", None).unwrap();
        let shown = show(&reg, Some("Work"), false).unwrap();
        let lines: Vec<_> = shown.lines().collect();
        let at = lines.iter().position(|l| l.starts_with("Location: ")).unwrap();
        assert_eq!(lines[at + 1..], ["", "Client notes", "second line", "", &format!("Created: {}", crate::shorten_ts(&work.created))], "{shown}");
    }

    /// When a folder was made, what SQLite's check says of its file, and why a place
    /// wasn't checked are text from the file or the disk: a file someone was sent can
    /// carry control characters in them, and they are shown as U+FFFD.
    #[test]
    fn a_folders_creation_and_its_check_reach_the_terminal_with_their_control_characters_shown() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        let work = reg.create("Work", "", None).unwrap();
        rusqlite::Connection::open(&work.db_path).unwrap().execute(
            "UPDATE _meta SET value = ?1 WHERE key = 'folder_created'",
            ["\u{1b}]0;x\u{7}\u{1b}[2J"],
        ).unwrap();
        let shown = show(&reg, Some("Work"), false).unwrap();
        assert!(shown.contains("Created: \u{FFFD}]0;x\u{FFFD}\u{FFFD}[2J"), "{shown:?}");

        let work = reg.find("Work").unwrap();
        let checked = vec![(work, Checked {
            integrity: vec!["row 1 missing from index i\u{1b}[2J".to_string()],
            integrity_cut: false,
            guards_missing: Vec::new(),
            guards_changed: Vec::new(),
            tables_missing: Vec::new(),
        })];
        let left = vec![("/x/\u{1b}[2J/memory.db".to_string(), "Couldn't open \u{1b}]0;y\u{7}".to_string())];
        let (text, _) = check_report(&checked, &left, true, false);
        for c in ['\u{1b}', '\u{7}'] {
            assert!(!shown.contains(c) && !text.contains(c), "{shown:?}\n{text:?}");
        }
        assert!(text.contains("  integrity check: row 1 missing from index i\u{FFFD}[2J"), "{text:?}");
    }

    /// `folder check --all`: each folder sound or not, with what was found, and every
    /// place that couldn't be checked; exit 1 (an error) unless all were checked and sound.
    #[test]
    fn check_all_says_each_folder_and_fails_unless_every_one_was_checked_and_sound() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::tempdir().unwrap();
        let reg = Registry::new(tmp.path().join("home"));
        reg.ensure_default().unwrap();
        let work = reg.create("Work", "", None).unwrap();
        let first = check(&reg, None, true, false).unwrap();
        assert_eq!(first.lines().last(), Some("2 folders sound."), "{first}");
        assert!(first.lines().any(|l| l == format!("Work ({}): sound", work.short_id())), "{first}");

        rusqlite::Connection::open(&work.db_path).unwrap().execute_batch("DROP TRIGGER prevent_memory_update;").unwrap();
        std::fs::write(reg.home().join("added-folders"), format!("{}\n", tmp.path().join("gone").display())).unwrap();
        let checked: Vec<_> = reg.scan().folders.into_iter().map(|f| { let c = f.check().unwrap(); (f, c) }).collect();
        let left = geniuz::folders::not_checked(&reg.scan());
        let (text, summary) = check_report(&checked, &left, true, false);
        assert!(text.contains(&format!("Work ({}): not sound\n  guards missing: prevent_memory_update", work.short_id())), "{text}");
        assert!(text.lines().any(|l| l == format!("? Not checked: {}: can't be reached right now", tmp.path().join("gone").display())), "{text}");
        assert_eq!(summary.as_deref(), Some("1 of 2 folders not sound; 1 place not checked."));
        assert_eq!(check(&reg, None, true, false).unwrap_err(), "1 of 2 folders not sound; 1 place not checked.");

        let (json, _) = check_report(&checked, &left, true, true);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["action"], "check");
        let w = v["folders"].as_array().unwrap().iter().find(|f| f["name"] == "Work").unwrap();
        assert_eq!((w["id"].as_str(), w["sound"].as_bool()), (Some(work.short_id().as_str()), Some(false)));
        assert_eq!(w["guards_missing"], serde_json::json!(["prevent_memory_update"]));
        assert_eq!(w["tables_missing"], serde_json::json!([]));
        assert_eq!(w["guards_changed"], serde_json::json!([]));
        assert_eq!(w["integrity"], serde_json::json!([]));
        assert_eq!(v["not_checked"][0]["reason"], "can't be reached right now");
        // A folder named is checked alone: what can't be reached elsewhere is not its business.
        assert!(check(&reg, Some("My memory"), false, false).unwrap().starts_with("My memory ("));
    }

    /// An unfinished move the text names is in --json too, where scripts read it.
    #[test]
    fn an_unfinished_move_is_in_the_json_as_in_the_text() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        let staging = dir.path().join("drive").join(".moving-13625F6B-0000-4000-8000-000000000000");
        let scan = Scan { pending_moves: vec![staging.clone()], ..Default::default() };
        assert!(list_text(&reg, &scan, &[], &None).contains(&*staging.display().to_string()));
        let json: serde_json::Value = serde_json::from_str(&list_json(&reg, &scan, &None).unwrap()).unwrap();
        assert_eq!(json["pending_moves"], serde_json::json!([staging]));
    }

    /// A fresh install has no folders: the list says so and how to make one, rather than
    /// printing nothing. Blocked copies are not "no folders".
    #[test]
    fn an_empty_list_says_there_are_no_folders_and_how_to_make_one() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        let text = list_text(&reg, &Scan::default(), &[], &None);
        assert_eq!(text.lines().next(), Some("No folders yet. Make one with: geniuz folders --create NAME"), "{text}");
        let blocked = geniuz::folders::Blocked {
            uuid: "13625F6B-0000-4000-8000-000000000000".into(),
            name: "Work".into(),
            db_path: dir.path().join("a").join("memory.db"),
            other: dir.path().join("b").join("memory.db"),
            reason: "has two copies, and nothing can tell which is the original".into(),
        };
        let scan = Scan { blocked: vec![blocked], ..Default::default() };
        assert!(!list_text(&reg, &scan, &[], &None).contains("No folders yet"));
    }

    /// Two data directories can each hold a "My memory": the list says which one it
    /// read when it isn't the usual one, and --json always does.
    #[test]
    fn the_data_directory_is_named_when_it_is_not_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        let scan = Scan::default();
        let last = list_text(&reg, &scan, &[], &None).lines().last().map(String::from);
        assert_eq!(last, Some(format!("Data directory: {} (from GENIUZ_HOME)", dir.path().display())));
        let json: serde_json::Value = serde_json::from_str(&list_json(&reg, &scan, &None).unwrap()).unwrap();
        assert_eq!(json["data_dir"], serde_json::json!(dir.path()));
        // The usual one changes nothing in the list.
        let usual = Registry::new(geniuz::default_data_dir());
        assert!(!list_text(&usual, &scan, &[], &None).contains("Data directory"));
    }

    /// The list names paths and gives reasons, and a path is whatever a directory was
    /// called: one in a place others can write in can hold what a terminal acts on.
    /// Every line of the list is shown as a folder's name is, with a placeholder there.
    /// (Unix only: Windows allows no such name.)
    #[cfg(unix)]
    #[test]
    fn a_path_in_the_folder_list_is_shown_without_what_a_terminal_would_act_on() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("ho\u{1b}]0;title\u{7}me");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let odd = dir.path().join("dri\u{1b}[2Jve\u{2028}? Not listed: made up\n? Not listed: and another");
        let scan = Scan {
            unavailable: vec![odd.clone()],
            unreadable: vec![(odd.join("x"), format!("Couldn't look in {}: denied", odd.join("x").display()))],
            pending_moves: vec![odd.join("moving")],
            ..Scan::default()
        };
        let text = list_text(&reg, &scan, &[], &None);
        assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "{text:?}");
        assert!(text.contains("dri\u{FFFD}[2Jve\u{FFFD}? Not listed: made up\u{FFFD}? Not listed: and another") && text.contains("ho\u{FFFD}]0;title\u{FFFD}me (from GENIUZ_HOME)"), "{text:?}");
        assert!(!text.contains('\u{2028}'), "{text:?}");
        assert_eq!(text.lines().count(), 4, "one line each, as before: {text:?}");
    }
}

/// The one line `folder list` adds where a folder is still at the root of the data
/// directory, naming the command that gives it a directory of its own.
fn at_root_line(reg: &Registry, scan: &Scan) -> Option<String> {
    Some(match reg.at_root()? {
        AtRoot::FirstFolder(p) => format!(
            "{} is still at the root of the data directory, as a Geniuz before 5.3.1 left it. `{}` gives it a directory of its own.",
            scan.name_of(&p).map(|name| format!("{name}, your first folder,")).unwrap_or_else(|| "Your first folder".to_string()),
            geniuz::folders::MOVE_FIRST
        ),
        // What the command will do: it renames only one called My memory while another
        // folder is. What the clash costs is said on a line of its own (see `CLASH`).
        AtRoot::MadeAgain(p) if scan.first_name_clashes() && scan.has_the_first_name(&p) => format!(
            "{} was made by an older Geniuz that started after your first folder moved. `{}` gives it a directory and a name of its own.",
            p.display(),
            geniuz::folders::MOVE_FIRST
        ),
        AtRoot::MadeAgain(p) => format!(
            "{} was made by an older Geniuz that started after your first folder moved. `{}` gives it a directory of its own.",
            p.display(),
            geniuz::folders::MOVE_FIRST
        ),
        AtRoot::Empty(p) => format!(
            "{} is an empty file an older Geniuz left after your first folder moved. It holds nothing, and is set aside within a few seconds.",
            p.display()
        ),
    })
}

/// `folder move-first`: what was done, in words or as data. Refused, it exits 1.
/// `folder move-first --check`: what a move Claude's Geniuz makes by itself (up to
/// its size) would do now. Read only. The menu reads the JSON before it offers to
/// restart Claude; `state` is nothing, ready, waits_for_programs or stays.
fn first_move_check(wait: &geniuz::folders::FirstWait, json: bool) -> String {
    use geniuz::folders::FirstWait;
    if json {
        let v = match wait {
            FirstWait::Nothing => serde_json::json!({ "state": "nothing" }),
            FirstWait::Ready => serde_json::json!({ "state": "ready" }),
            FirstWait::Programs(p) => serde_json::json!({
                "state": "waits_for_programs",
                "programs": p.iter().map(|r| serde_json::json!({ "pid": r.pid, "program": r.program, "why": r.why })).collect::<Vec<_>>(),
            }),
            FirstWait::Stays(why) => serde_json::json!({ "state": "stays", "why": why }),
        };
        return v.to_string();
    }
    match wait {
        FirstWait::Nothing => "There is no first folder at the root to move.".to_string(),
        FirstWait::Ready => "The first folder moves the next time a Geniuz starts.".to_string(),
        FirstWait::Programs(p) => {
            let mut lines = vec!["The first folder moves once these Geniuz programs have stopped or started again:".to_string()];
            lines.extend(p.iter().map(|r| format!("  {} (process {}, {})", r.program, r.pid, match r.why {
                "older" => "started before this Geniuz was updated",
                "elsewhere" => "another installation of Geniuz",
                _ => "not known to be current",
            })));
            lines.join("\n")
        }
        FirstWait::Stays(why) => format!("The first folder stays where it is for now: {}", why),
    }
}

fn move_first(reg: &Registry, json: bool) -> Result<String, String> {
    let report = reg.move_first();
    let refused = matches!(report.outcome, FirstMove::Refused { .. });
    let text = if json { move_first_json(&report) } else { move_first_text(&report) };
    if refused {
        if json {
            println!("{}", text);
            return Err("Nothing was moved.".to_string());
        }
        return Err(text);
    }
    Ok(text)
}

/// The other Geniuz programs running, said for what happened. After a move, one from
/// before 5.3.1 is to be started again. After a refusal nothing is to be done to them
/// on that account: they are named as what may have the folder open, where that is why
/// it was refused, unless the refusal named them itself, and then nothing is said twice.
/// A refusal for any other reason says nothing of them.
fn running_lines(report: &MoveFirstReport) -> Vec<String> {
    let said = match &report.outcome {
        FirstMove::Moved { .. } => {
            "Other Geniuz programs are running. If one is a version before 5.3.1, quit it and start it again, so that it finds your first folder where it now is:"
        }
        FirstMove::Refused { why, .. } if why.starts_with(geniuz::folders::OTHERS_RUNNING) => return Vec::new(),
        FirstMove::Refused { why, .. } if geniuz::folders::refused_as_in_use(why) => {
            "These Geniuz programs are running, in case one of them is why:"
        }
        _ => return Vec::new(),
    };
    match &report.running {
        Ok(list) if list.is_empty() => Vec::new(),
        Ok(list) => {
            let mut lines = vec![said.to_string()];
            lines.extend(list.iter().map(|r| format!("  {} (process {})", r.program, r.pid)));
            lines
        }
        Err(why) => vec![format!("Couldn't list the other programs running: {}", why)],
    }
}

fn move_first_text(report: &MoveFirstReport) -> String {
    let mut lines = Vec::new();
    match &report.outcome {
        FirstMove::Moved { uuid, name, from, to, backup, memories: n, linked, made_again, name_clash } => {
            // A folder an older Geniuz made again is named for that, with its ID: the
            // ID is not said a second time after such a name.
            let says_id = name.ends_with(&format!("(from an older Geniuz, {})", short(uuid)));
            let called = if says_id { name.clone() } else { format!("{} ({})", name, short(uuid)) };
            lines.push(format!("Moved {} from {} to {}.", called, from.display(), to.display()));
            lines.push(format!("Its ID and its {} are the same, and so is every address into it.", memories(*n)));
            lines.push(format!("A backup, checked by SQLite and holding the same {}, is at {}. It is never removed.", memories(*n), backup.display()));
            if *linked {
                lines.push(format!("A link at {} leads older versions of Geniuz to your first folder.", from.display()));
            }
            if *made_again {
                lines.push("An older Geniuz made it when it started after your first folder had moved.".to_string());
                // Only where no link stands at the old place: with one, an older Geniuz
                // that starts again is led to the first folder and makes nothing.
                if !*linked {
                    lines.push(
                        "One that starts again will make another, until every Geniuz on this computer is 5.3.1 or later.".to_string(),
                    );
                }
            }
            if *name_clash {
                lines.push(format!(
                    "More than one folder is called My memory, so a keep or a read that names it is refused. `geniuz folder rename {} <new name>` gives this one another name.",
                    short(uuid)
                ));
            }
        }
        FirstMove::SetAside(to) => lines.push(format!(
            "An empty memory.db an older Geniuz left at the root was renamed {}. Nothing was in it.",
            to.display()
        )),
        FirstMove::Nothing => lines.push("There is no first folder at the root of the data directory, so there is nothing to move.".to_string()),
        FirstMove::Already { uuid, at } => lines.push(format!(
            "Your first folder ({}) already has a directory of its own, at {}. Nothing was changed.",
            short(uuid),
            at.display()
        )),
        FirstMove::Refused { why, backup } => {
            lines.push(why.clone());
            if let Some(b) = backup {
                lines.push(format!("A backup was made first, and is kept at {}.", b.display()));
            }
        }
    }
    // Said where something was moved or tried: where nothing needed moving it is noise.
    lines.extend(running_lines(report));
    as_listed(&lines)
}

fn move_first_json(report: &MoveFirstReport) -> String {
    let (outcome, mut v) = match &report.outcome {
        FirstMove::Moved { uuid, name, from, to, backup, memories, linked, made_again, name_clash } => ("moved", serde_json::json!({
            "uuid": uuid, "id": short(uuid), "name": name, "from": from, "to": to,
            "backup": backup, "memories": memories, "linked_for_older_versions": linked,
            "made_by_an_older_geniuz": made_again, "shares_its_name": name_clash,
        })),
        FirstMove::SetAside(to) => ("set_aside", serde_json::json!({ "to": to })),
        FirstMove::Nothing => ("nothing_to_move", serde_json::json!({})),
        FirstMove::Already { uuid, at } => ("already_moved", serde_json::json!({ "uuid": uuid, "id": short(uuid), "path": at })),
        FirstMove::Refused { why, backup } => ("refused", serde_json::json!({ "reason": why, "backup": backup })),
    };
    v["ok"] = serde_json::json!(outcome != "refused");
    v["action"] = serde_json::json!("move-first");
    v["outcome"] = serde_json::json!(outcome);
    v["message"] = serde_json::json!(move_first_text(report));
    match &report.running {
        Ok(list) => {
            v["other_programs"] = serde_json::json!(list.iter().map(|r| serde_json::json!({ "pid": r.pid, "program": r.program })).collect::<Vec<_>>());
        }
        Err(why) => {
            v["other_programs"] = serde_json::Value::Null;
            v["other_programs_unknown"] = serde_json::json!(why);
        }
    }
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

fn short(uuid: &str) -> String {
    uuid.chars().take(8).collect::<String>().to_uppercase()
}

#[cfg(test)]
mod move_first_words {
    use super::*;
    use geniuz::folders::Running;

    fn report(outcome: FirstMove) -> MoveFirstReport {
        let running = vec![
            Running { pid: 8408, program: "geniuz-dashboard.exe".to_string() },
            Running { pid: 52570, program: "geniuz mcp serve".to_string() },
        ];
        MoveFirstReport { outcome, running: Ok(running) }
    }

    /// A refusal that names the programs in the way says it once. It did say it twice,
    /// and the second time told the person to start an older program again "once this
    /// is done", as if the move were going ahead (seen on Windows with the window open).
    #[test]
    fn a_refusal_that_names_the_programs_running_says_it_once() {
        let why = format!(
            "{}: geniuz-dashboard.exe (process 8408), geniuz mcp serve (process 52570). Quit them, then run this again. Nothing was moved.",
            geniuz::folders::OTHERS_RUNNING
        );
        let text = move_first_text(&report(FirstMove::Refused { why: why.clone(), backup: None }));
        assert_eq!(text, why);
    }

    /// Refused for any other reason, the programs running are named as what may have
    /// the folder open, and nobody is told to start anything again.
    #[test]
    fn another_refusal_names_the_programs_as_what_may_have_it_open() {
        let why = "/home/memory.db is open in another program, so it is left where it is. Nothing was moved.".to_string();
        let text = move_first_text(&report(FirstMove::Refused { why: why.clone(), backup: None }));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], why);
        assert_eq!(lines[1], "These Geniuz programs are running, in case one of them is why:");
        assert_eq!(lines[2..], ["  geniuz-dashboard.exe (process 8408)", "  geniuz mcp serve (process 52570)"]);
        assert!(!text.contains("start it again"), "{text}");
    }

    /// After a move, an older program still running is to be started again, and that is
    /// said as something to do now.
    #[test]
    fn after_a_move_an_older_program_is_to_be_started_again() {
        let moved = FirstMove::Moved {
            uuid: "88477a9d-5bce-4740-8c21-bfca93543aed".to_string(),
            name: "My memory".to_string(),
            from: "/home/memory.db".into(),
            to: "/home/88477A9D-5BCE-4740-8C21-BFCA93543AED/memory.db".into(),
            backup: "/home/backups/first-folder-88477A9D.db".into(),
            memories: 5,
            linked: false,
            made_again: false,
            name_clash: false,
        };
        let text = move_first_text(&report(moved));
        assert!(text.contains("If one is a version before 5.3.1, quit it and start it again, so that it finds your first folder where it now is:"), "{text}");
        assert!(text.ends_with("  geniuz mcp serve (process 52570)"), "{text}");
        assert!(!text.contains("once this is done"), "{text}");
    }

    /// The message in the JSON is the whole of what a person is told: what to do about a
    /// Geniuz still running too, which the list of programs alone doesn't say. And a line
    /// separator in a path starts no line of its own.
    #[test]
    fn the_json_message_says_all_a_person_is_told_and_a_path_starts_no_line() {
        let moved = report(FirstMove::Moved {
            uuid: "88477a9d-5bce-4740-8c21-bfca93543aed".to_string(),
            name: "My memory".to_string(),
            from: "/ho\u{2028}me\u{2029}/memory.db".into(),
            to: "/home/88477A9D-5BCE-4740-8C21-BFCA93543AED/memory.db".into(),
            backup: "/home/backups/first-folder-88477A9D.db".into(),
            memories: 5,
            linked: true,
            made_again: false,
            name_clash: false,
        });
        let text = move_first_text(&moved);
        assert!(text.contains("/ho\u{FFFD}me\u{FFFD}/memory.db") && !text.contains(['\u{2028}', '\u{2029}']), "{text}");
        let json: serde_json::Value = serde_json::from_str(&move_first_json(&moved)).unwrap();
        assert_eq!(json["message"], text.as_str());
        assert!(text.contains("quit it and start it again"), "{text}");
    }

    /// The Windows installer runs `folder move-first --json` and looks for these words in
    /// the answer (installer/windows/Geniuz.iss, FirstFolderSaid): the form stays as it is,
    /// and a name that holds the same words can't pass for them.
    #[test]
    fn the_json_keeps_the_form_the_windows_installer_looks_for() {
        let installer = include_str!("../installer/windows/Geniuz.iss");
        let moved = |made_again, name: &str| FirstMove::Moved {
            uuid: "88477a9d-5bce-4740-8c21-bfca93543aed".to_string(),
            name: name.to_string(),
            from: "/home/memory.db".into(),
            to: "/home/88477A9D/memory.db".into(),
            backup: "/home/backups/b.db".into(),
            memories: 1,
            linked: false,
            made_again,
            name_clash: false,
        };
        let outcomes = [
            (moved(false, "My memory"), "\"outcome\": \"moved\""),
            (moved(true, "My memory"), "\"made_by_an_older_geniuz\": true"),
            (FirstMove::Nothing, "\"outcome\": \"nothing_to_move\""),
            (FirstMove::Already { uuid: "88477a9d".to_string(), at: "/home/x/memory.db".into() }, "\"outcome\": \"already_moved\""),
            (FirstMove::SetAside("/home/memory.db.empty-1".into()), "\"outcome\": \"set_aside\""),
            (FirstMove::Refused { why: "no".to_string(), backup: None }, "\"outcome\": \"refused\""),
        ];
        for (outcome, words) in outcomes {
            let json = move_first_json(&report(outcome));
            assert!(json.contains(words), "{words} in {json}");
            assert!(installer.contains(&format!("'{words}'")), "the installer looks for {words}");
        }
        let json = move_first_json(&report(moved(false, "\"made_by_an_older_geniuz\": true")));
        assert!(!json.contains("\"made_by_an_older_geniuz\": true"), "{json}");
    }

    /// A refusal that has nothing to do with another program says nothing of the
    /// programs running: named beside it, they read as its cause.
    #[test]
    fn a_refusal_for_another_reason_says_nothing_of_the_programs_running() {
        let why = "/home/memory.db has no folder ID, so it is left where it is.".to_string();
        let text = move_first_text(&report(FirstMove::Refused { why: why.clone(), backup: None }));
        assert_eq!(text, why);
    }

    /// A folder an older Geniuz made again is moved under a name that carries its ID,
    /// which is then not said twice, and the person is told why it was there and that
    /// another may come.
    #[test]
    fn a_folder_an_older_geniuz_made_again_is_named_once_and_explained() {
        let moved = FirstMove::Moved {
            uuid: "52d00aef-fc51-4403-b572-30a5966f9029".to_string(),
            name: "My memory (from an older Geniuz, 52D00AEF)".to_string(),
            from: "/home/memory.db".into(),
            to: "/home/52D00AEF-FC51-4403-B572-30A5966F9029/memory.db".into(),
            backup: "/home/backups/first-folder-52D00AEF.db".into(),
            memories: 0,
            linked: false,
            made_again: true,
            name_clash: false,
        };
        let again = "One that starts again will make another, until every Geniuz on this computer is 5.3.1 or later.";
        let text = move_first_text(&MoveFirstReport { outcome: moved.clone(), running: Ok(Vec::new()) });
        let first = text.lines().next().unwrap();
        assert_eq!(first, "Moved My memory (from an older Geniuz, 52D00AEF) from /home/memory.db to /home/52D00AEF-FC51-4403-B572-30A5966F9029/memory.db.");
        assert!(text.contains("An older Geniuz made it when it started after your first folder had moved."), "{text}");
        assert!(text.contains(again), "{text}");
        // Where a link stands at the old place, an older Geniuz that starts again is
        // led to the first folder and makes nothing, so that is not said.
        let FirstMove::Moved { uuid, name, from, to, backup, memories, .. } = moved else { unreachable!() };
        let with_link = FirstMove::Moved { uuid, name, from, to, backup, memories, linked: true, made_again: true, name_clash: false };
        let text = move_first_text(&MoveFirstReport { outcome: with_link, running: Ok(Vec::new()) });
        assert!(text.contains("leads older versions of Geniuz to your first folder") && !text.contains(again), "{text}");
    }

    /// A folder made again that keeps the name My memory, because the first has another
    /// name, is explained just the same; and where the name could not be written and two
    /// folders have it, that is said, with the command that ends it.
    #[test]
    fn a_folder_made_again_is_explained_whatever_it_is_called_and_a_clash_left_is_said() {
        let moved = |name_clash| {
            move_first_text(&MoveFirstReport {
                outcome: FirstMove::Moved {
                    uuid: "52d00aef-fc51-4403-b572-30a5966f9029".to_string(),
                    name: "My memory".to_string(),
                    from: "/home/memory.db".into(),
                    to: "/home/52D00AEF-FC51-4403-B572-30A5966F9029/memory.db".into(),
                    backup: "/home/backups/first-folder-52D00AEF.db".into(),
                    memories: 0,
                    linked: false,
                    made_again: true,
                    name_clash,
                },
                running: Ok(Vec::new()),
            })
        };
        for text in [moved(false), moved(true)] {
            assert!(text.starts_with("Moved My memory (52D00AEF) from "), "{text}");
            assert!(text.contains("An older Geniuz made it when it started after your first folder had moved."), "{text}");
            assert!(text.contains("One that starts again will make another"), "{text}");
        }
        assert!(!moved(false).contains("folder rename"));
        assert!(moved(true).contains("`geniuz folder rename 52D00AEF <new name>` gives this one another name."), "{}", moved(true));
    }

    /// The words that decide whether the programs running are listed after a refusal
    /// are read from the refusals themselves: each kind that may be another program's
    /// doing is caught, and one about something else is not.
    #[test]
    fn the_refusals_that_may_be_another_programs_doing_are_told_from_the_rest() {
        for why in [
            "/home/memory.db is open in another program, so it is left where it is. Nothing was moved.",
            "/home/memory.db was put back in WAL mode by another program while it was being taken, so it is left where it is.",
            "Another program is changing the folders just now. Nothing was moved; try again in a moment.",
            "Couldn't save name: database is locked Nothing was moved.",
            "/home/memory.db can't be held alone, so it is left where it is. Nothing was moved.",
            "/home/memory.db is an empty file made a moment ago, perhaps by an older Geniuz starting now. Nothing was moved; run this again in a few seconds.",
        ] {
            assert!(geniuz::folders::refused_as_in_use(why), "{why}");
        }
        for why in [
            "/home/memory.db has no folder ID, so it is left where it is.",
            "/home/X is already there, so the folder at /home/memory.db stays where it is. Nothing was moved.",
            "The backup couldn't be made: disk full Nothing was moved.",
        ] {
            assert!(!geniuz::folders::refused_as_in_use(why), "{why}");
        }
    }

    /// Where nothing needed moving, the programs running are not mentioned.
    #[test]
    fn where_nothing_was_moved_or_tried_the_programs_running_are_not_named() {
        for outcome in [FirstMove::Nothing, FirstMove::Already { uuid: "88477a9d".to_string(), at: "/home/x/memory.db".into() }] {
            let text = move_first_text(&report(outcome));
            assert!(!text.contains("process 8408"), "{text}");
        }
    }
}
