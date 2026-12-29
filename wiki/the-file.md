# What is in a folder's file

Each folder is one SQLite file named `memory.db`. This page says what the file holds and which Geniuz command shows each part, so that nothing needs to be read from the file directly.

The file's shape can change from one version to the next. What stays is the commands and the fields of their `--json` output: fields are added, and none is renamed or removed. A count that could not be read is `null`, never 0. Since 5.3.0 that holds for `memories` in `folder list` and `folder show` too, which gave 0 before.

## A memory

Table `memories`, one row per memory.

| In the file | What it is | Where Geniuz shows it |
|---|---|---|
| `memory_uuid` | The memory's ID, 36 characters | `memory_uuid` in `--json`. Its first eight characters are `uuid`, and the second half of `address` |
| `payload` | The memory's words and its gist, as JSON text | `content` and `gist`. Opening one memory with `--json` also gives the stored text exactly, as `stored.payload` |
| `created_at` | When it was kept, in universal time, as `YYYY-MM-DD HH:MM:SS` | `created_at` is the stored text. `created_utc` is the same moment written so that it says it is universal time (`2026-12-09T03:14:07Z`) |
| `parent_uuid` | The memory this one replies to. A memory that starts a thread has none, or names itself | `parent_uuid`, which is `null` for a memory that starts a thread, and `parent`, its first eight characters. As stored: `stored.parent_uuid` |

A listing for people shows local time to the minute. Opening one memory also shows the stored time and the whole ID:

```
geniuz recall 13625F6B:3487B9B0
geniuz recall 13625F6B:3487B9B0 --json
```

A time given to `--since` or `--until` without a zone is read as local time. `created_utc` can be given back to them as it is.

## What makes a memory searchable by meaning

Tables `memory_embeddings` and `memory_gist_embeddings` hold one vector for a memory's words and one for its gist. Table `embedding_meta` holds notes about them.

- An opened memory's `--json` says whether it has each: `embedded.words` and `embedded.gist`.
- `geniuz status --json` counts them for the folder, under `index`: `by_meaning`, `not_yet` and `gists`. One that could not be counted, because its table is not in the file, is `null`, never 0. With several folders and none named, `folder` is `null` and the numbers of all of them together are under `all_folders`; `folders` says how many there are, and `folders_not_counted` names any left out.

## Images

Tables `images` and `memory_images` hold the images kept with memories and which memory each belongs to. The `image` command lists and takes them out. `status --json` counts them under `images`, and `folder show --json` gives `images`.

## The folder itself

Table `_meta` holds the folder's own facts: its ID, name, description and when it was made, and the format's version.

```
geniuz folder show Work --json
```

gives `uuid`, `id` (its first eight characters), `name`, `description`, `face`, `created`, `created_utc`, `path`, `memories`, `last_written`, `images` and `in_use`. `memories` is `null` when they could not be counted, and `images` is `null` in a file from before images or when they could not be counted; `problem` is there only when a count could not be read, and says why.

## The guards

A memory is never edited, moved or removed. In the file that is kept by triggers which refuse an update, a delete or a replace on memories, and on images too, except the owner's own withdrawal or replacement of one through `geniuz image admin`. A file without them is not sound for Geniuz, even when SQLite finds nothing wrong with it.

```
geniuz folder check Work
geniuz folder check --all
```

runs SQLite's own integrity check, says whether every guard is there, and exits 0 only when every folder checked is sound and none was left unchecked. It reads each file and never changes it. Finding the folders is done as every command does it, before the check: where a Geniuz before 5.3.1 left a `memory.db` in the data directory itself (My memory), that gives the file an identity in place if it has none yet, and never moves it (only `geniuz folder move-first` does); and it finishes or undoes a move that was interrupted where that can be settled; one that can't be yet stays as it is, and is named.

## Questions people used to ask the file

| The question | The command |
|---|---|
| How many memories: in a time window, holding some words, or in a thread | `geniuz recall --count`, with `--since` and `--until`, `--grep` or `--thread` |
| One memory exactly as stored | `geniuz recall ADDRESS --json` |
| The exact time a memory was kept | `created_utc`, on each memory `recall`, `recent` or `watch` gives with `--json`, and on each line `recall --grep --json` finds |
| Is this folder sound | `geniuz folder check` |
| A folder's own facts | `geniuz folder show NAME --json` |
| How much is searchable by meaning, and how many images | `geniuz status --json` |
| How many threads and replies | `threads` in `geniuz status --json` |
| Whether a memory has been answered | From 5.4.1: `replies`, how many answer it directly, on each memory `recall` or `recent` gives with `--json` and on each line `recall --grep --json` finds; left out where there are none, and in a thread shown whole, which holds them itself. One memory opened alone also has `newest_reply` and, where the thread went on below its direct replies, `further_on`: how many more, and the last of them |

A search by meaning has no count: it ranks every memory, so there is nothing true to count. `--grep` counts the memories that hold the words.
