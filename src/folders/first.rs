//! The first folder, "My memory": the `memory.db` at the root of the data directory that
//! a Geniuz before 5.3.1 made, read when no folder is named. From 5.3.1 nothing makes
//! one, so a fresh data directory has none; one that is there stays where it is.
//!
//! 5.3.1 does not move it into a directory of its own, though an earlier draft did. A
//! Geniuz already released that opens the root path while such a move is under way goes
//! on under the old name and writes a `-wal` there, which nothing else reads: measured on
//! 12 Dec 2026, 10 keeps from 5.3.0 and 10 from the draft started together, and in one of
//! six trials four keeps said "Kept" and were not in the folder. A
//! program already released can't be guarded from here, so the file is never renamed,
//! moved or linked.

use super::*;

impl Registry {
    /// The first folder in this scan, with its ID where the scan knows it: the root
    /// `memory.db` if anything is there, a link whose file is gone included (the scan
    /// says why it can't be used). `None` for a data directory made by 5.3.1 or later.
    pub(super) fn first_folder_in(&self, scan: &Scan) -> Option<(PathBuf, Option<String>)> {
        let root = self.default_db();
        if std::fs::symlink_metadata(&root).is_err() {
            return None;
        }
        let at = canonical(&root);
        let uuid = scan.folders.iter().find(|f| canonical(&f.db_path) == at).map(|f| f.uuid.clone());
        Some((root, uuid))
    }
}
