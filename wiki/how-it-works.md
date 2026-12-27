# How it works

Your AI saves what matters as you work, and finds it again in the next conversation. Underneath, Geniuz is a Rust core and SQLite files, and everything else is a way of reaching them.

## How your AI knows to use it

When an AI tool connects, Geniuz explains itself to it: that a recall with no query shows a folder's newest memories, a quick way to see what is already known; that many people like to be asked once whether notes should be kept; that what is worth keeping is what a later chat would need and couldn't get from the files, such as decisions and why, preferences and what to pick up next; and that memories live in folders and can't be moved or removed afterwards. It explains, and leaves the choice to the AI and the person. This is part of the [MCP server](../src/mcp.rs). Tool descriptions alone weren't enough: in our tests, agents ignored them until they had this guidance. The five tools are listed in [Using it](using-it.md#the-tools-your-ai-gets).

## What a memory is

A memory has two parts: a **gist**, which is how you find it later, and **content**, which is the full detail. It can also have a **parent**, which links it to an earlier memory to form a thread, and up to five **images**.

Memories are stored in the `memories` table of [`schema/schema.sql`](../schema/schema.sql). Database triggers refuse any update, delete or replace, including from other tools that open the file. Changing the past takes a deliberate step: dropping the trigger.

Images are stored beside them in the same file: the bytes in `images`, and which memory shows which image in `memory_images`. An image is kept once and can be shown by many memories. The same triggers guard them, with one way through: the folder's owner can withdraw or replace an image (see [Using it](using-it.md)). A withdrawn image's bytes are erased from the file, and the memory's words are untouched. If another program has the folder open at that moment, a copy of the old bytes can stay in the file's log until Geniuz is next closed and opened; the command says so when that happens.

## What a folder is

A folder is a directory holding one `memory.db`. Its identity is inside that file: a UUID, a name, a description and when it was made, in the `_meta` table of [`schema/schema.sql`](../schema/schema.sql). So a folder can be renamed, or moved anywhere, and is still the same folder. A folder Geniuz makes lives in a directory named by its UUID; one brought in with `geniuz folder add` stays in the directory it was in, under that directory's name; and the first folder of an older Geniuz is the data directory's own `memory.db` until it is moved (below). Pinned folders come first in `geniuz folder list`.

Before 5.3.1 every data directory had a first folder, "My memory", which is `~/.geniuz/memory.db` itself. On a computer that used an older Geniuz it has the same ID inside, but no directory named by it. From 5.3.2 Geniuz gives it one by itself (see below); until then it keeps its ID and every address into it, and an older Geniuz still running goes on using it as before. While it is there, `geniuz folder list` says so in one line, and `folder archive` and `folder move` refuse it, because its file sits at the root beside every other folder. A fresh install makes no first folder: every folder is one you made.

`geniuz folder move-first` gives it a directory of its own, named by its ID, like every other folder. On macOS and Linux Geniuz does the same by itself, from 5.3.2: the window and the MCP server try it as they start. They wait for a later start while an older Geniuz is still running (one started before the update, or from another installation) or while the folder is in use, or when the drive has no room for its backup, and stop trying after three. The server leaves a folder larger than 500 MB to the window or the command. Whatever it waits for is said in that program's log. They can see only the programs running on this computer: if your data directory is on a drive or in a synced folder that other computers use too, update Geniuz on all of them first. On Windows the installer does it once the new version is in place, unless you clear its box. A list or a read never moves anything. On macOS and Linux it first makes sure the drive can give a file a second name, which the move needs (exFAT and FAT can't): if not, it says so and nothing is copied or moved.

It then takes the file out of WAL mode (which SQLite refuses while another program is using it: then nothing moves) and holds it, so no other program can read or write it. Holding it, it copies the file with SQLite's own backup into `backups/` in the data directory, as `first-folder-<short ID>-<date>-<time>.db`, and checks the copy (SQLite's integrity check, the folder's ID, and as many memories as the original); if the copy can't be made or doesn't check out, nothing moves. The backup is never removed, and no scan takes it for a folder.

Then it notes the folder's ID in a `first-folder` file, and moves it into its directory.

On macOS and Linux the root is never empty during the move: the file is given its new name beside its old one, and a link, `memory.db`, leading to the new place, then replaces the old name in one step, so a Geniuz before 5.3.1 still finds its first folder. Beside the link stand three empty directories, at `memory.db-wal`, `-shm` and `-journal`, for exactly as long as the link does: a program that opened the old path before the move fails at its next write instead of writing where nothing reads, while every program that opens the path now goes through the link and never meets them.

Every scan keeps the two together: if the folder is archived or moved elsewhere, the link and the directories go; if it comes back, they come back. An empty `memory.db` an older Geniuz leaves at the root after the move is renamed `memory.db.empty-<date>` by the next scan once it has stayed empty a few seconds.

On Windows there is no link: the command refuses while any other Geniuz program is running (quit Claude Desktop, the window and the menu app first), asks again just before the move, and rests on Windows refusing to rename a file another program has open. An older Geniuz started there afterwards makes a new, empty `memory.db` at the root; `folder list` names it, the moved folder is still the one read when none is named, and until one of the two has a name of its own, a keep or a read that names My memory is refused. `folder move-first` moves the new one too, whether or not it holds anything, and names it for what it is. While more than one folder is called My memory, `folder list` says so, with the command that gives one of them another name, and so does `move-first` when the folder it moved is one of them. If your first folder was archived, the file an older Geniuz makes at the root becomes the first folder when you move it.

The command is safe to run again: with nothing at the root, or only the link it left, it says so and changes nothing. `--json` gives the same as data.

The same file serves many uses: a project, a standard, a knowledge base, personal notes, what an agent keeps between sessions, messages between agents. There are no folder types. The description says what a folder is for, and the prompt for writing one is "What should whoever comes here next know?"

Geniuz looks in two places: its data directory, and directories you added on purpose. It reads each one level down and never searches your disk. That decides what Geniuz shows. Your file permissions decide who can read, so a file it can't read isn't listed as a folder; `geniuz folder list` names it after the folders, with the reason. The rules are in [`src/folders/`](../src/folders/).

On the command line and over MCP, a keep goes to the folder it names with `-f <folder>` (or `--in`, or MCP's folder), and only there: without one it's refused. In the dashboard, Keep writes to the folder its pulldown names, which starts on the folder on screen. Reading uses the first of these that applies: `-f`, the `GENIUZ_DB` file path, a `.geniuz-folder` file in this directory or a parent. That file is used only if it is a plain file, not a link, that holds one folder's name or ID and nothing else, and, on macOS and Linux, only if it is your own or the system's: one another account put in a parent everyone can write to, such as /tmp, is passed over. The nearest file decides. If it is a link, holds more than a name or can't be read, the read is refused and says why: another folder is never read in its place.

With none of these, `recall`, `recent`, `watch` and `image` (and MCP's recall) read the only folder there is; with several (one on a drive that isn't there counts) they read nothing and list them (up to 5.4.3 they read every folder, or My memory). An answer from one folder says which it read. A command that needs one folder, such as `status`, uses "My memory" where a Geniuz before 5.3.1 made one, and otherwise asks you to name it. A folder can be named or given by its short ID, and one that matches nothing is an error, so a typo can't send a memory somewhere else. In the dashboard, Keep has a pulldown for the folder, and an open window stays with the folder it shows.

### One of each

A folder's UUID is permanent, and so is the UUID of every memory in it, and addresses like `13625F6B:3487B9B0` rely on both. So a folder can be moved but not copied. `folder add` refuses a directory holding a folder already here, or one whose ID begins with the same 8 characters as one here, since an address names a folder by those alone. It uses the files where they are, so it also refuses one carrying triggers, views, table rules or computed columns Geniuz didn't write, or a table under a name Geniuz gives a view or a trigger; `folder import` makes a copy without its triggers and views. If a copy turns up later, every copy is blocked until one is moved, because nothing can tell which is the original, and using the wrong one would split the history in two. Names are unique too, ignoring case.

`folder move` is the safe way to relocate one. SQLite keeps recent writes in a `-wal` file beside the database, so copying a live `memory.db` by hand can lose them. Moving flushes that file and holds off writers first. Across drives it also checks the new copy's integrity, identity and memory count, closes the original to further writes, then moves it to `archive/` for you to delete when you're satisfied. If a move across drives is interrupted, Geniuz finishes or undoes it the next time it runs, and waits if the original is out of reach and the copy can't be shown to be final. Since 5.1.7 each such move has a random token, written in two places: in a `move-token` file in the copy, before anything is copied, and under the key `moving_to` in the original's `_meta` table, as the original is closed. So a closed original says which copy it was closed for: a copy left by an earlier, different move of the same folder is never put in place for it. An original closed by an older Geniuz names no copy, and then a copy is used only if it holds every memory the original holds; if either can't be read, Geniuz waits. While a move is under way the copy's directory holds three small files of Geniuz's own (`move-owner`, `move-committed`, `move-token`), removed when it is done, so a folder whose directory already holds a file with one of those names is not moved until that file is renamed. Links to folders aren't moved: move the folder itself.

`folder archive` moves a folder into `archive/` beside itself, one level below where Geniuz reads. Nothing is deleted, and `folder restore` puts it back.

`folder import` is how a folder crosses to another computer. It copies an exported file into the data directory under the folder's own UUID, which is read from inside the file. The file is copied as plain bytes and never opened as a database, so it isn't changed; what can be told from outside is checked first (that it is one regular file, with no unsaved changes beside it), and every other check (integrity, that it is a Geniuz folder, that neither the folder nor any of its memories is already here, in use or archived, and that its name is free) is made on the copy in a hidden directory, and the copy takes its place in one step only when all have passed. A file with a non-empty `-wal` or `-journal` beside it is refused as a folder in use rather than an export. A database file can carry triggers and views of its writer's choosing, which would run inside Geniuz on every later keep, so the copy is opened without trusting its schema, every trigger and view it came with is dropped unrun, and Geniuz's own are applied in their place; they hold no notes. A table with a rule no Geniuz writes (a conflict clause, which could remove or drop memories as they are kept, or a foreign key) is refused. If a place Geniuz reads can't be looked in right now (an added drive that is unplugged, an added directory left empty, as a mount point is with nothing mounted on it, an unfinished move, a folder's file that can't be read), nothing is imported, because "not already here" can't be said of a place that can't be seen. A directory Geniuz isn't allowed to look in stops an import only when it is named for the ID of the folder being imported, since that folder is most likely in it, or for an ID that begins with the same eight characters, since an address names a folder by those alone; any other doesn't, and where a folder could be, `folder list` names it. Nothing is merged: the same UUIDs in two places would be two copies of one folder, with no way to tell the original.

## An agent's own folder

An AI agent that works with you across many sessions gets a folder of its own: its home. It is where the agent keeps what only it needs to carry forward: what it decided and why, what it was in the middle of, a letter to the next session that picks up its work. A new session reads it first and starts where the last one stopped, not from zero.

An agent's home is an ordinary folder. What makes it the agent's is where it lives and how the agent finds it:

- **It is one folder among the others.** The dashboard's sidebar lists every folder the same way. It is one list, in the order you choose: by when something was last kept, by name or by number of memories, either way round. Each has a face: an emoji its writer chose, or else a small mosaic laid out from the folder's ID, in a pattern that never changes. Either can be given a colour. Find groups a folder that sits in a directory named `agents` under **Agents** and the rest under **Shared**, and can search either group, or both.
- **The agent names it.** Every keep names its folder, so an agent keeps at home with `-f <its folder>` (or the folder parameter in MCP). Its bootstrap carries its folder's ID. A `.geniuz-folder` file in the agent's working directory still decides what `recall` reads when no folder is named.
- **It isn't the only folder the agent uses.** Work shared with people or with other agents goes in a shared folder: a project, a team's room, a knowledge base. The agent keeps there what others need, and keeps in its home what only it needs.

Agents point at each other's memories by address, such as `13625F6B:3487B9B0`, so a note in a shared folder can lead straight to the reasoning in someone's home, and the other way round.

## When you keep

1. The command reads your text, which can be inline, from a file (`-c @notes.md`) or piped in (`-c -`).
2. [`keep_with_backend`](../src/db.rs) refuses empty content and creates an ID. If you named a parent, it looks it up in the same folder. A parent it can't find, or one in another folder, is refused with the reason: a reply never quietly becomes a new thread.
3. The text is turned into an embedding, a list of numbers that represents its meaning, and the gist into a second one. Geniuz asks the small background helper first, then falls back to loading the model itself.
4. If embedding fails, the memory is still saved and can be found by keyword until it is embedded later.
5. The memory and its embeddings are written in one transaction.
6. Geniuz answers with the memory's address, folder then memory, such as `13625F6B:F96D91B4`.

A memory is dated the moment it's kept, and nobody chooses that time. Something about the past goes in the gist and content ("21 Mar meeting: ..."). What matters most is order: memories written in the same second share a time, and Geniuz still keeps them in the order they were written.

## When you watch

`geniuz watch` checks a folder every five minutes, or as often as `--interval` says, and shows each memory kept since the last check, or runs a command for it with `--exec`. With `--since` and an address it starts after that memory, so a watcher that saves the last address it saw picks up exactly where it stopped. An address also says which folder to watch. Two memories kept in the same second are both seen, in the order they were written.

## When you recall

`geniuz recall "topic"` is one search that reads your query two ways together, so there is no mode to choose:

- **By meaning.** Your query is compared with each memory's two embeddings, one for its words and one for its gist, and the closer one counts. A long memory covers many things; its gist says what it is.
- **By words.** Memories holding the query's words are lifted, rare words counting for more. Where at least ten memories are being searched, a word held by more than half of them is ignored.

The two make one score, which is the number shown beside a result. A few details:

- **Accents may be left out.** "Mulltonnen" and "Muelltonnen" find "Mülltonnen". Where one memory holds the word as it was typed and another with other accents, the first counts for more. A word that is only like another, as "house" is like "horse", is not taken for it, so a misspelt word is found by its meaning at best. Without the search model, those that hold the word as typed are shown first, and the others after them.
- **Short notes step back.** A note of a word or two lies near many questions. When one word is asked for, it stands behind the memories that hold that word.
- **Names come first.** Capitalized names in a query are matched exactly and put at the top, because searching by meaning alone tends to miss them. "I" is always capitalized, so it is not taken for a name.
- **An answered memory says so.** A result carries its number of replies, and one memory opened names its newest reply, since a correction is kept as a reply.
- **Memories not yet embedded still count.** They are found by keyword and given a share of the results.
- **Time windows.** `--since 7d` limits results to a period.

Other kinds of recall are not searches:

| Flag | What it does |
|---|---|
| `--grep Cubic --grep PR` | Memories holding every term, showing each line with any of them |
| `--random` | Something you may have forgotten |
| `--thread 98672A90` | A whole thread, starting at its root |

Where the memories a recall lists point onward, its answer ends with that when it read one folder: `names seen:`, the names that come up in more than one of them, and `pointers:`, the addresses they mention. From 5.3.3 a bare 8-character ID that names a memory in another folder is shown there as its full address, so it opens as it stands.

Two more forms reach across folders. `recall --all "topic"` searches every folder and shows each result with its address. `recall 13625F6B:3487B9B0` opens that memory in full, whichever folder it is in. In the dashboard, Find can search any selection of folders, and an address in a memory's text can be clicked.

Memories kept before 5.1.6 have no embedding for their gist. Geniuz makes those during a search of the folder, for memories that already have an embedding for their words; the dashboard makes them for every folder when it opens; and `geniuz backfill --all` makes every missing embedding, words and gist, at once.

## The model

Search by meaning runs locally through ONNX Runtime, using a BERT sentence model that covers more than 50 languages. It downloads once from Hugging Face, about 130 MB, into `models/` in the data directory (`~/.geniuz/models/` by default; `GENIUZ_HOME` or `GENIUZ_MODELS_PATH` move it), after your first `keep`, or the first search by meaning in the MCP server or the dashboard. A memory is always written first: no keep and no search waits for that download, or is lost with it. On the command line the kept memory's address is shown, and the model is fetched after; stopping it there loses nothing. In the MCP server and the dashboard the model is fetched alongside. A search on the command line never downloads it. Every search says when it went by words for want of it. Until it is here, memories are found by their words, and once it is they get their embeddings by themselves. A download that brings nothing for half a minute is given up, and a later keep carries on from what arrived. The model is one fixed snapshot: Geniuz carries the SHA-256 of each file and loads nothing that doesn't match, so a changed or tampered file is set aside and fetched again. A file is hashed when it arrives and again whenever its size or time changes; on Mac and Linux, in a models directory that others can write to, it is hashed on every load. Someone who can write there could still swap a file between that check and the load, so the models directory is best kept as one only you can write to, as the default one is. Loading a model takes a second or two. A helper called `geniuz-embed` can keep it ready, and exits after five idle minutes. It is off unless you set `GENIUZ_EMBED_SPAWN=1`. With it, the first keep or search starts the helper and waits as before; after that, keeping a memory no longer waits for the model to load (about eight times faster on a small Linux machine). A search with a question asks the helper too, and loads the model itself only when the helper isn't in use or doesn't answer. A keep or a search waits at most ten seconds for the helper before it loads the model itself, so a helper that has stopped can't hold them up. The helper can be reached only by you: on Mac and Linux it listens on a socket inside a directory only you can enter, and on Windows on a pipe only you may open. Each side checks that the other is you before any text passes.

If the built-in model fails to load, Geniuz tries an embedding service instead: Ollama on your own machine by default. It also stands in where the model couldn't be downloaded, and a later keep goes on trying to download it. While the model could still come, no service is asked. The one exception is the dashboard as it opens: when it makes the embeddings its folders lack it never downloads the model, and if the model isn't on this computer yet it uses the embedding service straight away, and makes nothing if that doesn't answer. See [Using it](using-it.md#settings).

### Where the model can't run

The model's engine is tuned closely to the processor it finds, and on a processor it doesn't expect it can stop a program outright, with no error to catch. A Raspberry Pi 3 is one such computer. So before Geniuz starts the engine, a throwaway copy of the program starts it and runs the model once. The first time, before the model is downloaded, the copy starts only the engine, so a computer that can't run it isn't made to fetch the model first. If the copy lives, Geniuz goes ahead. If it doesn't, Geniuz tells you once that the built-in model can't run on this computer, and carries on: keeping, recent memories and word search all work, and a search with a question answers by its words. What the check found is written beside the model, in a file named for the program (`engine-geniuz.checked` for `geniuz`, `engine-geniuz-embed.checked` for the helper), or in the data directory where the models folder can't be written to, and asked again only when Geniuz, its engine or the computer's processor changes. Only a processor refusing the engine is remembered that way. A check that took too long, or that the system cut short, is tried again a day later. `geniuz status` says what it found.

On Linux the engine is a library file, `libonnxruntime.so.1.22.0`, that ships beside the program. Geniuz opens it the first time the model is wanted, looking beside the program, then in `../lib/geniuz`, then in `../lib`, then in `/usr/lib/geniuz`. It never takes a library from the system's own directories (`/usr/lib`, `/usr/local/lib`) by name. `GENIUZ_ENGINE_LIB` names a file to use instead of searching. Before 5.2.0 the Linux program needed that library just to start. On Mac and Windows the engine is part of the program.

## Your data stays on your machine

When Geniuz runs, it stores all your data locally, in a file on your computer. There is no account, no cloud and no telemetry. On Mac and Linux the files in the default data directory are readable by you alone: Geniuz creates them that way, and closes a directory an earlier version left open to other users of the computer. A directory you chose yourself with `GENIUZ_HOME`, or by making `~/.geniuz` a link, is left as you set it, and `geniuz status` tells you if others can read it. On Windows your profile is private already; a directory chosen elsewhere is not checked.

For completeness, Geniuz reaches the network in a few small ways, and none of them sends your memories:

- **Hugging Face:** to download the model, once, from one fixed revision, checked against the checksum Geniuz carries.
- **GitHub:** when you run the install script or download a release, and when Geniuz checks for a newer version. The Mac menubar checks, and on Windows and Linux the dashboard's tray icon does, daily from the first start; **Check now** in the dashboard's Settings checks too. A check sends the version you have and nothing from your folders. In Settings you can make it weekly, only when you ask, or turn it off.

Geniuz itself sends memory text to another address in only one case: if `GENIUZ_EMBED_URL` points at another machine and the built-in model fails to load or couldn't be downloaded (or, for the embeddings the dashboard makes when it opens, isn't on this computer yet), text goes there to be embedded: what is being kept, what a search asks and the gists it fills in, and what a backfill embeds. By default that address is your own machine. What you keep or recall through an AI tool goes wherever that tool sends it: when it is a cloud model, that provider's privacy terms apply to it.
