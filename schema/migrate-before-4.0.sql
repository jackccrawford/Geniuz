-- Bring a Geniuz memory file from before 4.0 forward, so Geniuz 4.0 and later can open it.
--
-- Files from before 4.0 keep memories in a `signals` table with a `signal_uuid` column,
-- and the first folder's file may be called station.db. Geniuz no longer converts them
-- when it opens them; this script does it, once, on purpose.
--
-- Steps (written so an AI agent can carry them out, and stop if one fails):
--   1. Quit everything that may have the file open (Claude, the Geniuz app).
--   2. Back it up first, as one consistent copy:
--        sqlite3 old.db ".backup 'old-backup.db'"
--   3. Check it is a file from before 4.0. This must print 1:
--        sqlite3 old.db "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='signals';"
--   4. Run this script:
--        sqlite3 old.db < schema/migrate-before-4.0.sql
--   5. If the file is called station.db and no memory.db is beside it, rename it
--      memory.db (and its -wal and -shm files, if any, before anything opens it).
--      A memory.db beside it is another folder, perhaps in use, and renaming over it
--      would replace it: leave this file's name as it is, bring it in with
--      `geniuz folder import /path/to/station.db` in place of step 6, then move it
--      out of that directory. A file with any other name keeps its name.
--   6. Open it with Geniuz, which adds the current views and triggers. Give the file's
--      own path, under the name it has now:
--        GENIUZ_DB=/path/to/that-file.db geniuz status
--      then `geniuz recall -l 3` to see the newest memories are there. The count must be
--      the number of memories you expect: a path that names no file makes a new, empty
--      one, and 0 then means the path is wrong, not that the memories are gone.
-- If step 3 prints 0, the file may be a later variant that already has a `memories`
-- table but still a `signal_uuid` column. Check with:
--        sqlite3 old.db "SELECT count(*) FROM pragma_table_info('memories') WHERE name='signal_uuid';"
--   If that prints 1, don't run this script. Run only these, then go on to step 5:
--        sqlite3 old.db "DROP VIEW IF EXISTS memory_chains; ALTER TABLE memories RENAME COLUMN signal_uuid TO memory_uuid;"
--        sqlite3 old.db "ALTER TABLE memory_embeddings RENAME COLUMN signal_uuid TO memory_uuid;"
--   (the second only if memory_embeddings has a signal_uuid column; check it the same way).
-- If that prints 0 too, check memory_embeddings the same way:
--        sqlite3 old.db "SELECT count(*) FROM pragma_table_info('memory_embeddings') WHERE name='signal_uuid';"
--   If that prints 1, the file was brought part of the way by hand: don't run this script.
--   Run only the second of the two lines above, then go on to step 5.
-- If that prints 0 as well, the file is already in the current format (a later Geniuz
-- brought it forward when it opened it): don't run this script, and go straight on to step 5.
-- If any step fails, stop and restore the backup: nothing else is changed.

-- Stop at the first error, so nothing is half done: the transaction rolls back.
.bail on
BEGIN;
-- The old view and triggers name the old column, so they go first. Geniuz adds
-- the current ones when it next opens the file.
DROP VIEW IF EXISTS signal_chains;
DROP TRIGGER IF EXISTS prevent_signal_delete;
DROP TRIGGER IF EXISTS prevent_signal_update;
DROP TRIGGER IF EXISTS prevent_signal_replace;
ALTER TABLE signals RENAME TO memories;
ALTER TABLE memories RENAME COLUMN signal_uuid TO memory_uuid;
ALTER TABLE signal_embeddings RENAME TO memory_embeddings;
ALTER TABLE memory_embeddings RENAME COLUMN signal_uuid TO memory_uuid;
COMMIT;
