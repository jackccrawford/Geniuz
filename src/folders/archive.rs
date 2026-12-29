//! Archiving a folder and restoring it: a move into `archive/` beside it and back.

use super::*;

/// Moves a folder's directory. Windows refuses it while any program has a file in it open,
/// which a search has for a moment as it fills in vectors, so there it is tried for two
/// seconds before it is given up.
fn rename_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    let tries = if cfg!(windows) { 20 } else { 1 };
    for _ in 1..tries {
        match std::fs::rename(from, to) {
            Err(e) if held_open(&e) => std::thread::sleep(std::time::Duration::from_millis(100)),
            done => return done,
        }
    }
    std::fs::rename(from, to)
}

/// "Access is denied" (5) and "being used by another process" (32), as Windows says of a
/// directory in which a file is open.
fn held_open(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32))
}

/// Why a folder wasn't put away or brought back.
fn couldnt_move(name: &str, dir: &Path, e: &std::io::Error, windows: bool) -> String {
    if windows && held_open(e) {
        return format!("{name} is busy just now: a program has it open, such as a search that is still running. Nothing was changed. Try again in a moment. ({e})");
    }
    format!("Couldn't move {}: {}", dir.display(), e)
}

impl Registry {
    /// Retire a folder by moving it into `archive/` beside itself, one level
    /// below where Geniuz reads. Nothing is deleted, and `restore` brings it back.
    pub fn archive(&self, query: &str) -> Result<PathBuf, String> {
        self.with_registry_lock(|| self.archive_unlocked(query))
    }

    pub(super) fn archive_unlocked(&self, query: &str) -> Result<PathBuf, String> {
        let folder = self.find_now(query)?;
        let dir = folder
            .db_path
            .parent()
            .ok_or_else(|| "That folder has no parent directory.".to_string())?
            .to_path_buf();
        if canonical(&dir) == canonical(&self.home) {
            return Err("Your first folder can't be archived, because other folders live beside it.".into());
        }
        refuse_symlink(&dir)?;
        if self.added().iter().any(|d| canonical(d) == canonical(&dir)) {
            return Err(format!(
                "{} was added directly. Take it off the list with `geniuz folder remove`.",
                dir.display()
            ));
        }
        let parent = dir
            .parent()
            .ok_or_else(|| "That folder has no parent directory.".to_string())?;
        let archive = parent.join(ARCHIVE_DIR);
        std::fs::create_dir_all(&archive)
            .map_err(|e| format!("Couldn't create {}: {}", archive.display(), e))?;
        let target = archive.join(dir.file_name().unwrap_or_default());
        if target.exists() {
            return Err(format!("{} already exists.", target.display()));
        }
        rename_folder(&dir, &target).map_err(|e| couldnt_move(&folder.name, &dir, &e, cfg!(windows)))?;
        Ok(target)
    }

    /// Folders that were archived and can be restored, in every place Geniuz
    /// reads. A `.moved-` directory is the original of a folder that moved to
    /// another drive, not an archived folder: it duplicates one in use.
    pub fn archived(&self) -> Vec<Folder> {
        self.archived_with(None)
    }

    /// The same, opening an archived folder's file only when it has changed since
    /// `seen` last read it. See [`Remembered`].
    pub fn archived_remembering(&self, seen: &mut Remembered) -> Vec<Folder> {
        self.archived_with(Some(seen))
    }

    fn archived_with(&self, mut seen: Option<&mut Remembered>) -> Vec<Folder> {
        let mut roots = vec![self.home.clone()];
        roots.extend(self.added());
        let mut out: Vec<Folder> = roots.iter().flat_map(|root| archived_in(root, seen.as_deref_mut())).collect();
        out.sort_by_key(|f| f.name.to_lowercase());
        out
    }

    /// Bring an archived folder back to where it was. Refused if that would
    /// duplicate a folder in use, by UUID, short ID or name, or if more than one
    /// archived folder answers to the query.
    pub fn restore(&self, query: &str) -> Result<Folder, String> {
        self.with_registry_lock(|| self.restore_unlocked(query))
    }

    pub(super) fn restore_unlocked(&self, query: &str) -> Result<Folder, String> {
        let q = query.trim().to_lowercase();
        let archived = self.archived();
        // IDs first, as find does. An archived folder's name is free, so two archived
        // folders can share one (or a short ID): then neither is guessed at.
        let by_id: Vec<_> = archived.iter().filter(|f| f.uuid.to_lowercase() == q).collect();
        let by_short: Vec<_> = archived
            .iter()
            .filter(|f| q.len() == SHORT_ID && f.uuid.to_lowercase().starts_with(&q))
            .collect();
        // Folders a short ID can't tell apart are told apart by their whole IDs.
        let (matches, whole) = if !by_id.is_empty() {
            (by_id, true)
        } else if !by_short.is_empty() {
            (by_short, true)
        } else {
            (archived.iter().filter(|f| name_key(&f.name) == name_key(query)).collect(), false)
        };
        let folder = match matches.as_slice() {
            [one] => *one,
            [] => return Err(format!("No archived folder called \"{}\".", query)),
            many => {
                let which: Vec<String> = many
                    .iter()
                    .map(|f| if whole { f.uuid.clone() } else { format!("{} (created {})", f.short_id(), f.created) })
                    .collect();
                return Err(format!(
                    "More than one archived folder matches \"{}\": {}. Restore one by its ID.",
                    query,
                    which.join(", ")
                ));
            }
        };
        if !is_folder_id(&folder.uuid) {
            return Err(format!("Not restored. {} has a folder ID Geniuz can't read.", folder.db_path.display()));
        }

        let scan = self.scan();
        let same_id = |u: &str| u.eq_ignore_ascii_case(&folder.uuid);
        if let Some(other) = scan.blocked.iter().find(|b| same_id(&b.uuid)) {
            return Err(format!("Not restored. The same folder is in use at {}.", other.db_path.display()));
        }
        if let Some(other) = scan.folders.iter().find(|f| same_id(&f.uuid)) {
            return Err(format!(
                "Not restored. The same folder is in use at {}.",
                other.db_path.display()
            ));
        }
        // An address names a folder by the first eight characters of its ID alone.
        let short = folder.short_id();
        let same_short = |u: &str| u.chars().take(SHORT_ID).collect::<String>().eq_ignore_ascii_case(&short);
        let mut taken = scan.folders.iter().map(|f| (&f.name, &f.uuid)).chain(scan.blocked.iter().map(|b| (&b.name, &b.uuid)));
        if let Some((name, _)) = taken.find(|(_, u)| same_short(u)) {
            return Err(format!(
                "Not restored. Its ID begins with {}, as the ID of {} does, and an address names a folder by those eight characters alone.",
                short, name
            ));
        }
        // Nor beside a file that can't be read just now and may be this very folder: once
        // it could be read again there would be two copies, and both would be blocked. A
        // directory named for another folder's ID holds that folder, and stops nothing.
        let maybe_it = scan.unreadable.iter().find(|(p, _)| {
            let dir = if p.is_dir() { Some(p.as_path()) } else { p.parent() };
            let name = dir.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if is_folder_id(&name) { same_short(&name) } else { !p.is_dir() }
        });
        if let Some((at, why)) = maybe_it {
            return Err(format!(
                "Not restored. {} {}, so Geniuz can't tell whether this folder is already in use there. Nothing was changed.",
                at.display(),
                unreadable_reason(at, why)
            ));
        }
        if scan.folders.iter().any(|f| name_key(&f.name) == name_key(&folder.name)) {
            return Err(format!(
                "Not restored. There's already a folder called \"{}\". Rename that one first.",
                folder.name
            ));
        }

        let dir = folder.db_path.parent().ok_or("That folder has no parent directory.")?;
        let root = dir
            .parent()
            .and_then(Path::parent)
            .ok_or("That folder has no parent directory.")?;
        let target = root.join(dir.file_name().unwrap_or_default());
        if target.exists() {
            return Err(format!("{} already exists.", target.display()));
        }
        rename_folder(dir, &target).map_err(|e| couldnt_move(&folder.name, dir, &e, cfg!(windows)))?;
        self.find_now(&folder.uuid)
    }
}

impl Registry {
    /// What `archived` passes over: an archive directory that can't be read, and an
    /// archived folder whose file can't be read. A backup of everything names these,
    /// since it can't take them.
    pub fn archived_unreadable(&self) -> Vec<(PathBuf, String)> {
        let mut roots = vec![self.home.clone()];
        roots.extend(self.added());
        let mut out = Vec::new();
        for root in roots {
            let shelf = root.join(ARCHIVE_DIR);
            let entries = match std::fs::read_dir(&shelf) {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => { out.push((shelf, format!("the archive can't be read: {}", e))); continue; }
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.contains(MOVED_MARK) || name.contains(ABANDONED_MARK) || !entry.path().is_dir() {
                    continue;
                }
                let db = entry.path().join(DB_FILE);
                if read_identity(&db).is_none() {
                    out.push((db, "an archived folder whose file can't be read".to_string()));
                }
            }
        }
        out
    }
}

/// The folders archived in one place Geniuz reads, which can be restored.
pub(super) fn archived_in(root: &Path, mut seen: Option<&mut Remembered>) -> Vec<Folder> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join(ARCHIVE_DIR)) else { return out };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(MOVED_MARK) || name.contains(ABANDONED_MARK) {
            continue;
        }
        let db = entry.path().join(DB_FILE);
        let before = seen.is_some().then(|| remembered::Stamp::of(&db));
        if let (Some(seen), Some(before)) = (seen.as_deref(), &before) {
            if let Some(folder) = seen.archived(&db, before) {
                out.push(folder);
                continue;
            }
        }
        let read = read_identity(&db);
        if let (Some(seen), Some(before)) = (seen.as_deref_mut(), before) {
            seen.keep_archived(&db, before, read.as_ref());
        }
        if let Some(folder) = read {
            out.push(folder);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that is only busy isn't said to be one the person may not touch.
    #[test]
    fn a_busy_folder_is_said_to_be_busy() {
        for code in [5, 32] {
            let said = couldnt_move("Work", Path::new("/x/Work"), &std::io::Error::from_raw_os_error(code), true);
            assert!(said.starts_with("Work is busy just now") && said.contains("Nothing was changed. Try again in a moment."), "{said}");
        }
        // Another reason, and the same number where it means something else, are said as they are.
        for (code, windows) in [(3, true), (5, false)] {
            assert!(couldnt_move("Work", Path::new("/x/Work"), &std::io::Error::from_raw_os_error(code), windows).starts_with("Couldn't move /x/Work: "));
        }
    }

    /// On Windows a folder with a file open can't be moved: it is refused in those words,
    /// stays whole, and goes once the file is closed. Elsewhere it moves at once.
    #[test]
    fn a_folder_in_which_a_file_is_open_waits_and_then_goes() {
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let work = reg.create("Work", "", None).unwrap();
        let open = std::fs::File::open(&work.db_path).unwrap();
        let first = reg.archive("Work");
        if cfg!(windows) {
            assert!(first.unwrap_err().starts_with("Work is busy just now"));
            // Let go of within the two seconds, it goes without a word.
            let closing = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(500)); drop(open); });
            reg.archive("Work").unwrap();
            closing.join().unwrap();
        } else {
            first.unwrap();
            drop(open);
        }
        assert!(reg.scan().folders.is_empty() && reg.archived().len() == 1);
    }
}
