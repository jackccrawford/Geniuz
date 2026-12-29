//! What a read does when nobody chose a folder for it. One folder is read. With several,
//! nothing is read and they are listed: which one was meant is not for Geniuz to guess, and
//! what somebody keeps apart is not shown because a call left a word out (27 Dec 2026).
//! Up to 5.4.3 such a read went to "My memory" where there was one, and else to every folder.

use super::*;

/// How many folders a list names. The rest are counted, with the way to find them.
pub const LISTED: usize = 10;
/// How much of a description a list shows.
const DESCRIBED: usize = 120;

/// What a recall reads.
pub enum Reading {
    /// The folder that was named or set for this place, or the only one there is.
    One(Found),
    /// Nobody chose, and there are several.
    Choose(Choices),
    /// There is no folder yet.
    NoFolders,
}

/// The folders to choose from, last used first.
pub struct Choices {
    pub folders: Vec<Choice>,
    /// How many there are, listed or not.
    pub total: usize,
    /// Folders that can't be used right now, each with the reason: see [`not_searched`].
    pub not_usable: Vec<(String, String)>,
}

/// One folder in the list. What its writer gave it is on one line, with control
/// characters out: it may come from somewhere else.
pub struct Choice {
    pub name: String,
    pub id: String,
    /// Another folder has this name too, so only the ID says which.
    pub name_is_shared: bool,
    /// None where its file couldn't be read just now.
    pub memories: Option<i64>,
    /// As the file has it: UTC, unmarked. [`stored_as_utc`] marks it.
    pub last_kept: Option<String>,
    pub description: String,
}

impl Choice {
    /// What names this folder and no other.
    pub fn handle(&self) -> &str {
        if self.name_is_shared { &self.id } else { &self.name }
    }

    /// "42 memories, last 26 Dec".
    pub fn holds(&self) -> String {
        match self.memories {
            None => "couldn't be read just now".to_string(),
            Some(0) => "empty".to_string(),
            Some(n) => {
                let last = self.last_kept.as_deref().and_then(day).map(|d| format!(", last {d}")).unwrap_or_default();
                format!("{}{last}", crate::dig::count(n as usize, "memory", "memories"))
            }
        }
    }
}

/// A stored time marked as what it is, for a script: "2026-12-28T06:53:05Z". None for one
/// that isn't in the form Geniuz writes.
pub fn stored_as_utc(stored: &str) -> Option<String> {
    crate::window::stored_utc(stored).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

impl Folder {
    /// Whether every one of these words is in the folder's name or description, or begins
    /// its ID. Capitals don't matter.
    pub fn mentions(&self, words: &str) -> bool {
        let (name, said, id) = (self.name.to_lowercase(), self.description.to_lowercase(), self.short_id().to_lowercase());
        words.to_lowercase().split_whitespace().all(|w| name.contains(w) || said.contains(w) || id.starts_with(w))
    }
}

/// The day of a stored time, here: "26 Dec", with the year when it is another one.
fn day(stored: &str) -> Option<String> {
    use chrono::Datelike;
    let at = crate::window::stored_utc(stored)?.with_timezone(&chrono::Local);
    let format = if at.year() == chrono::Local::now().year() { "%-d %b" } else { "%-d %b %Y" };
    Some(at.format(format).to_string())
}

impl Registry {
    /// What a recall reads, given what [`Registry::resolve_found`] is given. A folder that
    /// was chosen and can't be used is an error, and never another in its stead.
    pub fn reading(&self, flag: Option<&str>, env_db: Option<&str>, cwd: Option<&Path>) -> Result<Reading, String> {
        if let Some(found) = self.chosen(flag, env_db, cwd)? {
            return Ok(Reading::One(found));
        }
        // A file at the root that can't be told what it is may hold memories: said as ever.
        if self.first_noted().is_none() {
            self.root_problem()?;
        }
        let scan = self.scan();
        if let Some(why) = scan.first_folder_problem {
            return Err(why);
        }
        if scan.is_empty() {
            return Ok(Reading::NoFolders);
        }
        match scan.folders.as_slice() {
            // One that is known of but out of reach counts as another: what is shown must
            // not depend on whether a drive is plugged in.
            [only] if not_searched(&scan).is_empty() => Ok(Reading::One(only.clone().into())),
            _ => Ok(Reading::Choose(self.choices_in(&scan))),
        }
    }

    /// The one folder a command uses: the one named or set for this place, or the only one
    /// there is. With several and none chosen there is none ([`NO_FOLDER_NAMED`]): "My memory"
    /// has no special place (up to 5.5.0 `status`, `folder show`, `folder check` and
    /// `backfill` used it without a word).
    pub fn one(&self, flag: Option<&str>, env_db: Option<&str>, cwd: Option<&Path>) -> Result<Found, String> {
        match self.reading(flag, env_db, cwd)? {
            Reading::One(found) => Ok(found),
            Reading::Choose(_) | Reading::NoFolders => Err(NO_FOLDER_NAMED.to_string()),
        }
    }

    /// The folders there are to choose from.
    pub fn choices(&self) -> Choices {
        self.choices_in(&self.scan())
    }

    fn choices_in(&self, scan: &Scan) -> Choices {
        let mut all: Vec<(&Folder, Option<(i64, Option<String>)>)> = scan.folders.iter().map(|f| (f, f.stats().ok())).collect();
        all.sort_by(|(a, x), (b, y)| {
            let last = |s: &Option<(i64, Option<String>)>| s.as_ref().and_then(|s| s.1.clone());
            last(y).cmp(&last(x)).then_with(|| a.name.cmp(&b.name))
        });
        let shared = |name: &str| scan.folders.iter().filter(|f| name_key(&f.name) == name_key(name)).count() > 1;
        Choices {
            total: scan.folders.len(),
            not_usable: not_searched(scan),
            folders: all.into_iter().take(LISTED).map(|(f, stats)| {
                let said = on_one_line(&f.description.split_whitespace().collect::<Vec<_>>().join(" "));
                let mut description: String = said.chars().take(DESCRIBED).collect();
                if said.chars().count() > DESCRIBED { description.push('…'); }
                Choice {
                    name_is_shared: shared(&f.name),
                    name: f.name.clone(),
                    id: f.short_id(),
                    memories: stats.as_ref().map(|s| s.0),
                    last_kept: stats.and_then(|s| s.1),
                    description,
                }
            }).collect(),
        }
    }
}

/// What can't be read just now, for the lines that say so.
pub fn left_out(missing: &[(String, String)]) -> Vec<String> {
    missing.iter().map(|(folder, why)| format!("Left out: {folder} {why}")).collect()
}
