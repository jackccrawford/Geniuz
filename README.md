# Geniuz

Memory that lasts beyond a chat, kept on the person's own computer. An AI keeps what matters as it works: decisions and the reasons behind them, preferences, what to pick up next. Any AI the person uses can find it again later, by meaning, by exact words, or by address.

Free and open source, under the MIT license. No account and no telemetry. Memories are kept on this computer, in Geniuz's own data folder, not in the cloud. When a cloud model is in use, that provider's privacy terms apply to what is kept or recalled during the session.

**This page is written for an agent:** one that has been asked what Geniuz is, to set it up, or to start using it. People are welcome to read it too. Two things are always more current than this page: `geniuz --version` says what is installed, and `geniuz guide` prints the guide that belongs to that version (`geniuz skill` up to 5.5.0).

## What it is

- **One program, two ways in.** The `geniuz` command, for anything that can run a shell, and an MCP server, `geniuz mcp serve`, for anything that speaks MCP. Both read and write the same memories.
- **Memories live in folders.** A folder is a separate store with a description that says what belongs in it: one for work, one per project, one where agents leave each other messages. A new computer starts with no folders.
- **A memory has a gist and content.** The gist is how it is found later, and the content is the full detail. A memory can also have a parent, which makes a thread, and up to five images.
- **Nothing is edited or deleted.** The database itself refuses. A correction is a new note, threaded under the one it corrects, so what is found can be trusted. The one exception is an image, which the folder's owner can withdraw or replace. A memory's words can't be taken back, so passwords and other secrets don't belong here.
- **A search reads the query two ways at once:** by meaning, with a small model that runs on the computer, and by its words. `--grep` shows every line that holds exact text.
- **Every memory has an address,** `FOLDER:MEMORY`, such as `13625F6B:3487B9B0`. It opens that memory from any folder, so it is the thing to pass along.
- **For the person** there is a dashboard (`geniuz dashboard`) and, on a Mac, a menu bar app.

You write a note. Once kept, it's a memory, and it stays.

## Install

Installing changes the person's computer, so it is their decision.

| The computer | How |
|---|---|
| A Mac with Apple silicon, macOS 14 (Sonoma) or later | Download [Geniuz.dmg](https://github.com/jackccrawford/Geniuz/releases/latest/download/Geniuz.dmg), open it and drag Geniuz to Applications. The app sets up the `geniuz` command for Terminal the first time it runs |
| Windows 11 | Download and run [Geniuz-Setup.exe](https://github.com/jackccrawford/Geniuz/releases/latest/download/Geniuz-Setup.exe). It installs for the one user, with no admin prompt |
| Linux, x86_64 or arm64 (a Raspberry Pi 4 or later, with a 64-bit OS) | Run the command below. It installs to `~/.geniuz/bin/` |

```bash
curl -fsSL https://raw.githubusercontent.com/jackccrawford/geniuz/main/install.sh | bash
```

`geniuz --version` shows that it worked. On Linux, in a graphical session on x86_64, the script also installs the dashboard as a system package and asks for the sudo password to do it. Putting `GENIUZ_NO_DASHBOARD=1` before `bash` skips that. If the shell can't find the command afterwards, the script's last lines name the directory to add to `PATH`. The [latest release](https://github.com/jackccrawford/Geniuz/releases/latest) also has a `.deb`, an AppImage and tarballs.

### Updating

Install the new version the same way, over the old one. Memories aren't stored in the app, so they stay where they are.

Then restart whatever runs Geniuz for the AI, once: quit and reopen Claude Desktop, or start a new agent session. A Geniuz server that is already running keeps the code it started with.

On a computer that used Geniuz before 5.3.1, the first folder, My memory, is a single file at the top of the data directory. Geniuz 5.3.2 or later gives it a directory of its own, like every other folder, after a checked backup and once no older Geniuz is running. On Windows the installer offers to do it. On a Mac or Linux, `geniuz folder move-first --check` says whether that move would happen now and what holds it back, and changes nothing.

`.geniuz` in the home directory is where the memories live. Removing the app never removes it, and nothing should delete it.

## Connect an AI

| The AI | How |
|---|---|
| Claude Desktop | Connects by itself when Geniuz opens. Restart Claude Desktop once. If its icon stays in the Dock after you quit it (macOS 27), Control-click it and choose **Stop Running in Background**, then open it again. `geniuz mcp status` shows whether it is set and, from 5.3.5, which data folder the entry gives Claude. By hand: `geniuz mcp install`. From 5.3.5 it keeps a data folder the entry already names. Before that it dropped it, so where the memories are somewhere other than `~/.geniuz` (on Windows, a data folder chosen at install), add `--env GENIUZ_HOME=<that folder, as a full path>`, or Claude will read the default folder and the memories will seem to be gone |
| Anything else that speaks MCP | Add `geniuz mcp serve` as a stdio server |
| An agent with a shell (Claude Code, Cursor, Windsurf, Aider, your own) | `geniuz guide` prints the full guide (`geniuz skill` up to 5.5.0, and still). The commands below are enough to start |

Through MCP there are six tools:

| Tool | What it does |
|---|---|
| `recall` | Finds memories by meaning and by their words. With no query it shows a folder's newest, which is a quick way to see what is already known. `open` returns up to 50 memories in full, by address, in one call |
| `keep` | Saves a note. It names its folder, its gist and its content every time |
| `folders` | Lists the folders with their descriptions, reads one, and makes a new one |
| `change_folder` | Renames, describes, pins, archives or brings back a folder. It is a tool of its own, so an app can ask before it is used |
| `story` | Returns the method for telling the story of a topic from the memories: what happened, in order, what was decided and why, what is still open, each fact traced to its memory |
| `welcome` | A short first visit, for a person who asks to be shown Geniuz. The same welcome is an MCP prompt, in apps that list prompts |

A parameter a tool doesn't take is refused by name, and nothing is done, so a misspelled `folder` can't quietly read the wrong place. A name that starts with `_` is let through: those are left for the app that calls the tool.

## First use

```bash
geniuz folders
geniuz folders --create Work -d "Client projects. No passwords here."

geniuz keep --folder Work -g "client: Acme rounding" -c "Acme wants invoices rounded down. They failed an audit over it in 2024."
geniuz keep --folder Work -g "client: Acme contact" -c "Dana is the contact at Acme."

geniuz recall --folder Work "how does Acme want amounts rounded"
geniuz recall --all "who do I talk to at Acme"
geniuz recall --grep Acme
geniuz recall
```

- **A keep names its folder and its gist every time.** Without either it is refused, and the refusal says what to add. It answers with the new memory's address, such as `Kept 13625F6B:F96D91B4`.
- **A recall with no query shows a folder's newest memories.** `--all` reads every folder, an address in place of the query opens that one memory, and `--thread` with a memory's address shows the whole thread it belongs to.
- **The first keep downloads the search model,** about 130 MB, once, after the memory is written. After that, search runs on the computer.
- **Which folder a recall reads when none is named, in order:** the file `GENIUZ_DB` names, then the folder named in a `.geniuz-folder` file in this directory or a parent, then the only folder, where there is one. With several, nothing is read: the answer lists them, and `--in` reads one or `--all` every one. To give a project its own folder for reading, put the folder's name or ID in a `.geniuz-folder` file in the project.
- **For scripts,** `--json` gives every memory with its full ID, its address and the time it was kept, and `--count` prints the number alone.

## Working with it

What tends to go well, for an agent keeping notes for someone:

- **Asking first.** Most people like to be asked, once, whether notes should be kept. In a scheduled or unattended run, with no one to ask, keeping what the next run will need is what Geniuz is for.
- **Reading before writing.** The newest memories, and each folder's description, show what is already known and where a new note belongs.
- **Keeping what the files can't say.** A decision and why, a preference, what broke and how it was fixed, what to pick up next. A note that says "fixed auth bug" saves nobody any time. One that says what broke, why, and how it was fixed saves an hour.
- **Writing for a reader who knows nothing.** The next session starts cold, and the gist is all it sees until it opens the memory.
- **Remembering that a memory is permanent.** It can't be moved, changed or removed afterwards. A mistake is corrected by a new note under it, with `-p` and the first memory's ID.

## Where the memories are

Everything is under `~/.geniuz/` unless it was moved: one directory per folder, named by the folder's ID, with the search model and the settings beside them. `GENIUZ_HOME` moves it, and takes a full path.

```bash
geniuz folder check --all                      # is every folder's file sound? reads only
mkdir -p ~/Backups
geniuz folder export Work ~/Backups/work.db    # one complete file, safe to take while Geniuz is in use
geniuz folder export --all ~/Backups/today     # every folder, archived ones included
geniuz folder import ~/Downloads/work.db       # on another computer: the same folder, the same addresses
```

A folder is moved between computers by export and import. The file holds what the folder held when it was exported, and nothing is merged later. So stop keeping on the first computer before the export, or what is kept there afterwards stays there. A copy of a live folder made by hand can miss recent memories.

## The idea, if you only take one thing

One table: a UUID, a JSON payload, a parent, a time. Rows are added and never changed. That shape holds far more kinds of work than you'd expect, and it spares you most of the design a normalized schema demands up front.

Borrow it and tailor it. Make something updatable only where a concrete need says so, and write that need down beside the schema. Ours is [`schema/schema.sql`](schema/schema.sql).

## Build from source

```bash
git clone https://github.com/jackccrawford/Geniuz && cd Geniuz
cargo build --release --bin geniuz
cargo test
```

`rust-toolchain.toml` names the one Rust version Geniuz is built with, and rustup installs it if it is missing. The tests make a data directory of their own and never touch the memories on the computer. [Contributing](CONTRIBUTING.md) has the rest.

## Learn more

- **For an agent:** [llms.txt](https://geniuz.life/llms.txt) is a short index, and [llms-full.txt](https://geniuz.life/llms-full.txt) is every page of geniuz.life, the wiki included, as one text file.
- **[The wiki](https://geniuz.life/wiki/)** explains how it works, every command, and why it is built this way. It lives in this repo too, in [`wiki/`](wiki/).
- **[geniuz.life](https://geniuz.life)** is the short version for a person, and [the longer story](https://geniuz.life/why/).
- **[Issues](https://github.com/jackccrawford/Geniuz/issues)** are where to report a problem or suggest a change.

MIT licensed. See [LICENSE](LICENSE).
