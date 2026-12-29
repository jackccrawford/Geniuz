# Using it

## Install

| You have | Do this |
|---|---|
| A Mac with Apple silicon (M1 or later) | Download [Geniuz.dmg](https://github.com/jackccrawford/geniuz/releases/latest/download/Geniuz.dmg) and drag it to Applications. The app sets up the `geniuz` command for Terminal by itself the first time it runs: open a new Terminal window and type `geniuz`. If it couldn't, the menubar menu shows **Install the geniuz command for Terminal**. |
| Linux | Run the command below, or see the [releases](https://github.com/jackccrawford/geniuz/releases/latest) for `.deb`, AppImage and tarballs (x86_64 and arm64). The arm64 build runs on a Raspberry Pi 4 or later, with a 64-bit OS. On Ubuntu 24.04 and later the AppImage needs `sudo apt install libfuse2t64` first; the `.deb` needs nothing extra. |
| Windows 11 | Download [Geniuz-Setup.exe](https://github.com/jackccrawford/geniuz/releases/latest/download/Geniuz-Setup.exe). It installs per user, with no admin prompt. |

```bash
curl -fsSL https://raw.githubusercontent.com/jackccrawford/geniuz/main/install.sh | bash
```

The script installs to `~/.geniuz/bin/`. To build from source, see [below](#from-source).

### From source

```bash
git clone https://github.com/jackccrawford/geniuz && cd geniuz
cargo build --release --bin geniuz
cp target/release/geniuz ~/.local/bin/
```

To build the dashboard as well: `cd desktop/dashboard && cargo tauri build`.

### Updates

On a Mac, the menubar tells you when a newer Geniuz is out, and **Download** opens it. Install it the same way, by dragging it to Applications. On Windows and Linux the dashboard's tray icon does the same: when a newer Geniuz is out, a **Download** line at the top of its menu opens it. In the dashboard's Settings, under **Updates**, you choose how often it checks (daily, weekly, or only when you ask) or check now. The dashboard's Status page shows the same answer. A check asks GitHub for the latest release and sends nothing from your folders.

## Connect your AI

| You use | Next step |
|---|---|
| Claude Code, Cursor, Windsurf | `geniuz guide` prints instructions to give your agent |
| Claude Desktop | Connects by itself when Geniuz opens. Restart Claude Desktop once. To connect by hand: `geniuz mcp install`. It keeps a data folder the entry already names (before 5.3.5 it dropped it); `--env GENIUZ_HOME=<that folder, as a full path>` sets or changes it, `--env GENIUZ_HOME=` with nothing after it goes back to the default, and `geniuz mcp status` says which data folder the entry gives Claude, or that it names none. An entry called "geniuz" that you wrote yourself, one that reaches another computer for example, stays as it is, and install says so. If Claude doesn't show Geniuz: [When something isn't right](help.md) |
| Your own agents | Call `geniuz keep` and `geniuz recall` from a shell, or run `geniuz mcp serve` |

Then keep talking. Your AI saves what matters as you go. Tomorrow, in a new chat, ask it what you told it today.

### The tools your AI gets

Over MCP there are six tools. The server also explains to a connecting AI when each is useful.

| Tool | What it does |
|---|---|
| `recall` | Finds memories by meaning and by their words. With no query it shows a folder's newest. The best three of a search come with their words, a long one in the part that was asked about, and the rest a line each. An address in the query opens that memory, and `open` takes up to 50 addresses and returns each memory in full, whichever folders they are in, in one call |
| `keep` | Saves a memory. It names its folder, its gist and its content every time, and can name the memory it replies to and up to five images |
| `folders` | Lists the folders with their descriptions, and `create` makes a new one. `name` reads one in full and `check` looks over its file. `archived` lists the ones put away |
| `change_folder` | Changes a folder that is there: `rename`, `description`, `icon`, `pin`, `unpin`, `archive`, `restore`. A tool of its own, so that "always allow" for `folders` doesn't cover it. On the command line both are `geniuz folders`, with the same names as options. A backup is made by you, in the dashboard or with `geniuz folders Work --export FILE`: a chat app that could copy a whole folder to any place could be talked into it by a page it reads |
| `story` | Returns the method for telling the story of a topic from the memories: what happened, in order, what was decided and why, what changed along the way, and what is still open, each fact traced to its memory. The AI then does the reading |
| `welcome` | A short first visit, for a person who asks to be shown Geniuz: a few steps that keep one note of theirs and find it again, and a ready-made page. The same welcome is an MCP prompt, in apps that list prompts |

A parameter a tool doesn't take is refused by name, and nothing is done. Before 5.3.3 it was ignored, so a misspelled `folder` could read the wrong place without a word. A name that starts with `_` is let through: those are left for the app that calls the tool.

## Commands

```bash
geniuz keep --folder Work -c "what happened" -g "category: short summary"
geniuz keep --folder Work -c "@notes.md" -g "session: review"
echo "content" | geniuz keep --folder Work -c - -g "piped: from a process"
geniuz keep --folder Work -c "follow-up" -g "update" -p 98672A90
geniuz keep --folder Work -c "On 21 Mar we decided ..." -g "decision, 21 Mar: pricing"
geniuz --folder Work keep -c "for the Work folder" -g "note: client call"

geniuz recall "topic"
geniuz recall "topic" --since 7d
geniuz recall --grep Cubic --grep PR
geniuz recall --thread 98672A90
geniuz recall --random
geniuz recall --full "topic"
geniuz recall --json "topic"

geniuz recall
geniuz recall -l 5
geniuz recall --all "topic"
geniuz recall 13625F6B:3487B9B0

geniuz keep --folder Work -c "The error dialog" -g "bug: save dialog" --image shot.png
geniuz keep --folder Work -c "Same dialog, fixed" -g "fix: save dialog" --image-id 1B2C3D4E
geniuz image --folder Work
geniuz image --folder Work 1B2C3D4E -o shot.webp

geniuz dashboard
geniuz capture --folder Docs ./docs/
geniuz backfill --all
geniuz status --folder Docs
geniuz watch --folder Docs
geniuz watch --since 13625F6B:9D778206 --exec 'echo "{uuid}" "{gist}"'
geniuz watch --once --since 13625F6B:9D778206
geniuz mcp install
geniuz mcp status
geniuz mcp serve
geniuz settings
```

On Windows, in cmd or Windows PowerShell 5.1, keep long text from a file in place of the pipe, with the file's name in double quotes: `-c "@notes.md"`. cmd's `echo` keeps the quote marks, and that PowerShell turns every character outside ASCII (an accent, a dash) into a question mark on its way through a pipe. The quotes are for PowerShell, which reads an unquoted `@notes.md` as something of its own and stops with an error; they do no harm in cmd. That PowerShell also splits text given on the line where it holds double quotes, and a file has to be saved as UTF-8: what it writes with `>` isn't.

`keep` answers with the new memory's address, such as `Kept 13625F6B:F96D91B4`. Anyone can open it from any folder with `geniuz recall 13625F6B:F96D91B4`, so it's the thing to pass along.

A memory is dated when it's kept. To record something that happened earlier, say when in the gist or content, as above.

Every command that uses a folder takes `--folder NAME` (`-f` for short, or `--in`, its name up to 5.5.0), anywhere on the line, to use that folder for one command. `watch --since` takes an address and shows only what came after it. Give it the last address you saw and it continues where you stopped, even after a restart. `--once` checks a single time and exits with 0 if there's something new, which suits a script. It exits with 1 if there is nothing new or if something went wrong. A command that `--exec` could not start for one of the new memories, or that starts and then fails, is reported on stderr (which names the memories), and the exit is still 0, because the commands for the others ran.

`geniuz remember` still works as another name for `keep`, and `geniuz recent` for `recall` with no search.

## Folders

```bash
geniuz folders
geniuz folders invoices        # those with the word in the name or description
geniuz folders --archived
geniuz folders Work            # that folder in full
geniuz folders --create Work -d "Client projects. No passwords here."
geniuz folders Work --rename Clients -d "Client projects, and who owns them." --icon 🧰
geniuz folders Clients --pin
geniuz folders Clients --unpin
geniuz folders Clients --archive
geniuz folders Clients --restore
geniuz folders Clients --export ~/Backups/clients.db
geniuz folders --check         # is every folder's file sound? reads only
```

What is about where a folder's file sits has commands of its own:

```bash
geniuz folder create Notes --at ~/notes
geniuz folder move Clients --to /some/directory
geniuz folder import ~/Backups/clients.db
geniuz folder add /some/directory
geniuz folder remove /some/directory
```

Up to 5.5.0 each of the first list was a command too, such as `geniuz folder rename` and `geniuz folder archive`. They all still work, after `folder` or `folders`. A folder whose name is one of those words, such as `list`, is named by its ID.

A pinned folder comes first in `geniuz folders`, before the ones used last, and in what an AI is shown when there are many. It doesn't change the order in the dashboard.

**A name or an ID, either one.** Wherever a command takes a folder, you can give its name or the first 8 characters of its ID, in any case: `Work`, `work` and `95e6e59c` all open the same folder, and so does the full ID. A typo is an error, never a near match. If two folders share a name, use the ID; if two IDs share their first 8 characters (very unlikely), use the name or the full ID.

The first time the dashboard opens with no folders, it offers three to begin with, Work, Home and A project, each with a description you can change before it is made, or an empty one of your own.

In the dashboard, folders are in the sidebar and in the Folders menu. Each folder has a face. Its writer can choose one emoji for it (`geniuz folders Work --icon 🧰`, or the folders tool in a chat); without one it is a small mosaic of nine tiles laid out from the folder's ID, so every folder has its own and it stays the same when the folder is renamed. Hover a folder and click **···** to change its icon, edit its name and description, or copy its ID. The sidebar is one list. **Recent**, **A–Z** and **Largest** above it change the order: by when something was last kept, by name, or by how many memories. Click the one in use again to turn it round. Keep has a pulldown for choosing a folder, and Find can search any selection of them.

Find is the box at the top of the sidebar. It looks in every folder, and the page of results narrows to a folder or a span of days. A memory is always kept in a folder, so **Keep something…** is at the top of a folder's page (in the middle of an empty one), and **Keep in this folder…** in its menu, the three dots on its row, with "Find in this folder" beside it. The Keep page's title says which folder it keeps in. With only one folder the button is on Lately too. Choosing a folder shows it in place: the sidebar stays as it is and the list changes.

**Lately**, above the folders, shows what was kept in every folder in one list, newest first, by day. Memories that follow one another in the same folder stand under that folder's face and name; click the name to go to the folder, or a memory to open it. **New** marks what was kept since you last looked at this page, here and beside a folder in the sidebar until you open it or look here again. It reads the folders newest first and opens only the ones that can hold something newer than what it has found, so a few hundred folders don't slow it. At its top is a mosaic with a square for each day, brighter the more was kept; press one to start the list from that day.

A folder's own page has the same mosaic for that folder alone, in the folder's colour, once something has been kept there on two days or more. Newest first, the list goes back from the day you press; oldest first, it goes on from it.

A memory that has been answered says so. Its window names the newest reply above its words, and the last memory further on in the thread where there is one, and a click opens it. A memory can't be changed, so a correction is a reply, and this is how the reader of the old one learns of it.

To change a folder's face in the dashboard, click the face beside its name at the top of its page, or choose **Change icon…** from its menu. The sheet that opens has a row of eight colours, the folder's mosaic in each of them, and emoji in groups. Type in its box to search them, or paste any emoji. An emoji with a colour stands on a tile of that colour. **Pick for me** chooses a face from the folder's name and description: by meaning where the search model is on this computer, by the words they share where it isn't. Press it again for another. **Reset** goes back to the folder's own mosaic. Each choice is kept as it is made. The colour is kept in the folder, as its face is; the command line shows the face without it, and so does a Geniuz from before 5.4.0.

The list of memories follows its folder while the window is open. What your AI or the command line keeps appears by itself when you are at the top of the list. When you are reading further down, a line above the list says how many are new and nothing moves until you click it. The Status page's first line says whether anything needs your attention. Under it is a line for each kind of AI app that uses Geniuz: Claude Desktop, and on a Mac or Linux also Claude Code and any other that is connected. An app that was open during an update goes on with the Geniuz from before it, which goes on working. For Claude Desktop or an editor the page asks you to quit it and open it again; a Claude Code session has the new one when it is next opened, so nothing is asked. Then come this copy of Geniuz, whether the window is older than the Geniuz now installed, how all your folders and the one last open stand, and which data location Claude Desktop was given.

On a Mac, the menubar shows the newest memories of all your folders, each with its folder and when it was kept; its pulldown narrows that to one folder. Click a memory there to open it in the dashboard.

To give a project its own folder for reading, put the folder's name or ID in a `.geniuz-folder` file in the project: `recall` run there, by you or an agent, reads that folder when none is named. It has to be a plain file with nothing else in it. A link, or a file with more in it, isn't used: `recall` says so and asks you to name a folder. Keeping still names its folder every time.

### Where a memory goes

Wherever the writer says. Every keep names its folder: `--folder Work` on the command line, the folder in the dashboard's Keep pulldown, or the folder your AI chooses with its folders tool. On the command line and from your AI, a keep that names no folder is refused; nothing is kept by guess. The easiest way to keep something is to ask your AI to save it: it knows your folders and picks the right one.

Reading is more forgiving. `recall` with no folder (and `recent`, `watch` and `image`) reads the database `GENIUZ_DB` names, else the project's `.geniuz-folder`, else the only folder there is. With several and none of these, it reads nothing and lists them, so that what you keep apart isn't shown by accident; the command line then ends with exit code 3. `folder show` and `folder check` do the same, `status` tells of all the folders together, and `backfill` asks for a folder or `--all`. No folder is used without a word because it was the first, as My memory was in some commands up to 5.5.0. `recall --all` always reads every folder.

### Reading a folder

The memories view loads 100 at a time, newest or oldest first, and loads more as you scroll. Memories are numbered by age, so #1 is always the oldest, whichever way you sort.

Editing a description keeps the old wording. Your first folder, "My memory", if you have one from before 5.3.1, starts out at the root of the data directory. Geniuz 5.3.2 or later gives it a directory of its own by itself, as it starts (on Windows the installer does, unless you clear its box), and `geniuz folder move-first` does it at once. `geniuz folder move-first --check` says whether the move Geniuz makes by itself as it starts would happen now, on a Mac or Linux, and what holds it back; it changes nothing. There it can be renamed, but it can't be moved or archived, because other files live beside it. The command backs it up into `backups/` first, checks the backup, then gives it a directory of its own, like every other folder; after that it can be moved and archived like any folder, and it is still the one read when none is named. Run it when nothing else is using Geniuz if you can: it refuses while another program has the file open, and says which other Geniuz programs it found running. It is safe to run again.

## Images

A memory can show up to five images: a screenshot, a chart, a photo of a whiteboard. The words are still what search finds, so say in the content what the image shows.

**In the dashboard**, the Keep page has an Images row. Paste an image, drag one onto it, or choose a file. A memory that has images shows a small mark in the list, and the images themselves when you open it.

**From the command line**, add `--image FILE` to `keep`, once per image, or `--image-id ID` to show an image that is already kept. One image can serve many memories. `geniuz image --folder NAME` lists a folder's images, and `geniuz image --folder NAME ID -o file.webp` takes one out.

**Through an AI tool**, `keep` takes `images` (file paths, or the IDs of images already kept), and `recall` takes `image` to hand one back to look at. A result line names a memory's images after the gist, such as `· image 1B2C3D4E`. The picture is only loaded when it is asked for by that ID, so recalling a memory costs nothing extra.

Geniuz reads PNG, JPEG, GIF, WebP, BMP and TIFF files of up to 40 MB. It keeps each one as WebP, no wider or taller than 1568 pixels, inside the folder's own file. There are no loose image files to lose, and Export carries them.

When an AI looks at an image, or at anything it recalls, the company that provides it may add a notice of its own, for instance not to reproduce protected material. Geniuz doesn't write that notice and never sees it. It is no judgement on the image or on whoever kept it, and no reason to stop using a folder.

### Taking an image back

An image is the one thing in Geniuz that can be removed. If you kept a picture you shouldn't have, its owner can have it erased, or have another put in its place, such as the same screenshot with a number blurred.

```bash
geniuz image --folder Work admin withdraw 1B2C3D4E
geniuz image --folder Work admin withdraw 1B2C3D4E --confirm <FULL-ID>
geniuz image --folder Work admin replace 1B2C3D4E blurred.png
```

It takes two runs. The first changes nothing: it prints the image, the memories that show it, and the line to run next. The second carries `--confirm` with the image's full ID, and does it. If you use Geniuz through an AI agent that can run commands, ask it to do this for you. It is not offered through MCP, so an AI tool that can't run commands can't do it.

Afterwards the image is gone from the folder. A memory that showed it says `1 image unavailable` when read in full, and nothing more. What it doesn't reach: backups, exports, and anything already written about the image, in a memory or in a conversation. The memory's words stay.

## Keyboard shortcuts

In the dashboard. **Help → Keyboard Shortcuts** shows them all; click one there to change it, and the menu follows at once. Settings has a row that opens the same list.

| What it does | Keys, on a Mac |
|---|---|
| Export this folder | ⇧⌘E |
| Find | ⌘K |
| Keep | ⌘N |
| Lately: what was kept in every folder | ⌘L |
| Memories in this folder | ⌘0 |
| New folder | ⇧⌘N |
| Refresh | ⌘R |
| Settings | ⌘, |
| Show or hide the sidebar | ⌘B |
| Status | ⇧⌘S |
| Text: bigger, smaller, default size (the View menu; all text in the window) | ⌘=, ⌘−, ⇧⌘0 |
| The first nine folders in the Folders menu, in the order it shows them (not changeable) | ⌘1 to ⌘9 |

On Windows and Linux, use Ctrl in place of ⌘.

## Good to know

**Note on `geniuz watch --exec`.** Your command runs through the shell with your own rights, and makes its files as your own shell would. Every placeholder, `{uuid}`, `{gist}`, `{content}`, `{created_at}`, `{parent}` and `{json}`, reaches it as a shell variable, so the shell watch starts never reads its value as part of the command. A placeholder in double quotes gives its value as it is. Text in single quotes is often a command for a second program, as in `sh -c '...'`, `ssh host '...'` or `sqlite3 db '...'`, and that program reads whatever is put there as part of its command, so inside single quotes `{gist}`, `{content}` and `{json}` stay as the text `${GENIUZ_GIST}`, `${GENIUZ_CONTENT}` and `${GENIUZ_JSON}`, just as 5.2.0 left them. A shell your command runs, as in `sh -c 'echo "{gist}"'`, turns that text into the value; any other program gets the text, and watch says so on stderr when it starts. `{uuid}`, `{created_at}` and `{parent}` give their value inside single quotes, as they did in 5.2.0, even inside a longer string such as `'{"id":"{uuid}"}'`, but only a value that holds nothing but what a Geniuz ID or time holds: for any other, the command is not run for that memory, and watch says so on stderr. To tell where single quotes are, watch reads your command as the shell would in plain cases, comments included, but not inside a here-document, `$'...'`, or quotes nested within `$(...)`: there, write the variable itself, such as `"$GENIUZ_UUID"`, which your command always gets. A placeholder left outside quotes is split into words at each space, with wildcards such as `*` expanded, and a word that starts with `-` can be read by your program as an option, so quote every placeholder. Shell syntax in a memory, or in its ID or time, does not run in the shell watch starts. A program your command hands a value to as part of its own code, as in `sh -c "echo {gist}"`, reads it as code: hand it the variable instead, as in `sh -c 'echo "$GENIUZ_GIST"'`. A memory larger than about 128 KiB on Linux, or about half a MiB on macOS, is too large for a shell variable: a command that uses `{content}` or `{json}` cannot be run for it, and watch says so on stderr and goes on to the next memory. A command that uses neither still runs for it, with every variable except `GENIUZ_CONTENT` and `GENIUZ_JSON`, which hold the words, and watch says so on stderr. The command is run by `sh`: on Windows that means running Geniuz from a shell that has one, such as Git Bash, and where there is none `watch --exec` says so and stops.

**Do not store secrets.** A memory cannot be removed through Geniuz. An image can be taken back (see Images above); the words kept with it cannot.

## Where your data lives

Everything is under `~/.geniuz/` unless you moved it: one directory per folder, named by its ID, `archive/`, `models/`, `settings.json` and `bin/`, and, on a computer that used a Geniuz before 5.3.1, `memory.db`: My memory, until Geniuz 5.3.2 or later gives it a directory like the others. After that, on macOS and Linux, `memory.db` is a link to its new place, for older versions, `backups/` holds the copy made before the move (`first-folder-<short ID>-<date>-<time>.db`), and a small file, `first-folder`, at the top of the data directory, holds the folder's ID. A few small files hold your choices: `added-folders`, `pinned-folders` and `shortcuts.json`. A `current` file from before 5.0.8 is no longer read.

**To back up**, use Export under Data & Export in the dashboard, which saves the folder on screen as one complete file, or `geniuz folder export Work ~/Backups/work.db` from the command line. `geniuz folder export --all ~/Backups/2026-11-17` writes one file per folder into that directory, and each archived folder into its `archived/` directory; anything it can't write is named, and the run fails. Imported again, an archived folder's copy comes back as a folder in use. An export never overwrites a file, from the dashboard or the command line, so a nightly job gives each run a new directory, named for its date, and removes old ones itself. Time Machine and similar tools are fine too. A backup is a file to keep, not a folder to use: it holds the same permanent IDs, so Geniuz refuses it while the original is present.

**With a backup or sync script of your own**, go by the folders' own files, `<data directory>/<folder ID>/memory.db`, each with its `memory.db-wal` when there is one, and take both together: recent memories can still be in the second. Better, let the script run the export above, which is one complete file per folder. Two things at the top of the data directory can stop a script on macOS and Linux once My memory has moved into a directory of its own: `memory.db` there is a link to it, and `memory.db-wal`, `-shm` and `-journal` are empty directories, on purpose. A tool that opens those as files fails, so leave these four out.

**To bring a folder to another computer**, export it there and import the file here: `geniuz folder import ~/Downloads/clients.db`. It arrives as the same folder: the same ID, and every memory with its own ID and its thread, so an address written anywhere still opens. The file you import from isn't changed. Good to know:

- **It holds what the folder held when it was exported.** Nothing is merged, now or later, so stop keeping at the source first, or what is kept there afterwards stays there.
- **A folder that is already here is refused**, in use or archived. Importing never replaces anything.
- **Every place Geniuz reads must be reachable.** If a drive you added is unplugged, plug it in or take it off the list first: Geniuz won't import while it can't check that the folder isn't already there.
- **A name already in use is refused too**, with the way forward: `--as "Another name"` imports it under a name of your choosing (the ID is unchanged), or, if the folder with that name is an empty placeholder you made for the one arriving, archive the placeholder first.

**Do not copy a folder by hand to use it elsewhere.** A copy of a live database can lose recent memories, and copies aren't supported. Use `geniuz folder move` on one computer, and export then import between two.

Read the schema freely, and write through Geniuz, which keeps embeddings and identity right.

**A memory file from before Geniuz 4.0** isn't opened: Geniuz says so and names [`schema/migrate-before-4.0.sql`](../schema/migrate-before-4.0.sql), which brings it forward once, with a backup first. The steps are in the script, written so an AI agent can carry them out. A `station.db` that a later Geniuz already used in place is in the current format, and needs only renaming to `memory.db`: Geniuz says that instead. One beside the first folder's `memory.db` is named too, with the way to import its memories.

## Settings

Your choices are in one place: the dashboard's Settings page. On a Mac, the gear in the menubar opens it.

| Setting | What it does |
|---|---|
| Launch Geniuz at login | Starts the menubar app when you sign in |
| Open where I left off | The window opens on the page and the folder it was closed on. Off, or if that folder isn't there, it opens on Lately |
| Recent memories in the menu bar | How many the menubar shows; 0 hides them |
| Autocorrect as you type | Off unless you turn it on. What you keep is read by an AI, which understands a typo; autocorrect can change a word you meant |
| Check for updates automatically, and how often | Daily, weekly, or only when you ask |
| Keyboard shortcuts | Opens the list, where you can change one |

`geniuz settings` shows the same choices from the command line, and `geniuz settings set NAME <value>` changes one. They are kept in `settings.json`.

These variables are for unusual setups:

| Variable | What it does |
|---|---|
| `GENIUZ_DB` | Read one specific memory file, for the CLI and MCP. It has to be there: a path with a slip in it is said, and no file is made |
| `GENIUZ_EMBED_SPAWN`, `GENIUZ_EMBED_IDLE` | Control the embed helper |
| `GENIUZ_EMBED_SOCKET` | A name for the embed helper's socket. On Mac and Linux it is a file inside Geniuz's own private directory; on Windows it is part of a pipe name that only you may open. It cannot name a path |
| `GENIUZ_EMBED_URL`, `GENIUZ_EMBED_MODEL` | The embedding service to try if the built-in model fails to load or couldn't be downloaded, or isn't on this computer yet when the dashboard makes missing embeddings as it opens |
| `GENIUZ_ENGINE_LIB` | Linux: the search engine's library file. If set, Geniuz uses this file instead of searching for one beside the program. See [Where the model can't run](how-it-works.md#where-the-model-cant-run) |
| `GENIUZ_HOME` | Where Geniuz keeps its files. It must be a full path: Geniuz refuses one like `~/.geniuz` that a shell left unexpanded, which would otherwise give each directory memories of its own. Empty counts as not set |
| `GENIUZ_MODELS_PATH` | Where the model is stored |

## Known issues

### Linux: the top-bar menu shows blank items

**What you see.** On Ubuntu (GNOME), clicking the Geniuz icon in the top bar opens a menu with the right number of rows and no text. The items still work if you click them; you can't read them.

**Who gets it.** Seen on one Ubuntu 26.04 computer with Geniuz installed from the `.deb` (5.1.1 and 5.1.7), while the desktop used subpixel ("rgba") font smoothing, which is Ubuntu's default. Another Ubuntu 26.04 computer with the same settings and the same package shows the menu correctly. So the setting alone doesn't cause it, the cause isn't known yet, and two computers can't say how common it is. The window itself is not affected: open Geniuz from the app list and everything in it reads normally.

**What has fixed it.** Switching font smoothing to grayscale, then restarting Geniuz:

```bash
gsettings set org.gnome.desktop.interface font-antialiasing 'grayscale'
```

Quit Geniuz (**File → Quit** in its window, or the last row of the blank menu) and open it again from the app list. If you prefer to click: install GNOME Tweaks (`sudo apt install gnome-tweaks`), open **Fonts**, and set **Antialiasing** to **Standard (grayscale)**.

On 5.1.7 this was tested with font hinting set to medium, not with Ubuntu's default. If the menu is still blank after the step above, set hinting to medium as well and restart Geniuz again:

```bash
gsettings set org.gnome.desktop.interface font-hinting 'medium'
```

What was tested, on the one computer that shows it: 5.1.7 with grayscale and medium hinting, and 5.1.1 with grayscale and Ubuntu's default hinting. Both made the menu readable.

**What it changes.** Text across your desktop is smoothed in grey instead of in colour at the edges. Most people don't notice.

**To undo.** This returns both settings to your system's defaults:

```bash
gsettings reset org.gnome.desktop.interface font-antialiasing
gsettings reset org.gnome.desktop.interface font-hinting
```

A proper fix is being worked on, so that the menu reads correctly with any font setting.

## Taking Geniuz off a computer

Claude Desktop goes on trying to start Geniuz until its entry is gone from Claude's settings. The Windows uninstaller takes it out. On a Mac or Linux, quit Geniuz and run `geniuz mcp uninstall` before the program is removed. It takes out only the entry that starts this Geniuz, or one whose program is gone, and leaves everything else in the file. For Claude Code: `claude mcp remove --scope user Geniuz`.

Your memories stay in `~/.geniuz`, on every system, whatever is removed.
