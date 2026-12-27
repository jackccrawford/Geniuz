use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "geniuz",
    // Help says "geniuz" even where the program file is geniuz.bin behind a launcher.
    bin_name = "geniuz",
    version,
    about = "Your AI remembers now",
    long_about = "GENIUZ: Your AI remembers now.\n\nYour AI starts every conversation from zero. Geniuz keeps what matters,\nthe calls you made and the reasons behind them, on your own computer,\nwhere any AI you use can find it: Claude Desktop through MCP, or any\nagent that can run a command. A memory is never edited, so the record holds.",
    before_help = "Start here: 'geniuz recall' shows a folder's newest memories, or your folders where there are several, and 'geniuz folder create <name>' makes a folder to keep them in.",
    after_help = "Examples:\n  geniuz keep -f Work -c \"Chose the smaller vendor: faster support\" -g \"decision: vendor\"\n  geniuz recall \"vendor\"                 Search, by meaning and by words\n  geniuz recall --grep Acme              Literal text: every line that has it\n  geniuz recall 13625F6B:3487B9B0        Open one memory by its address\n  geniuz recall --all \"pricing\"          Every folder at once\n  geniuz capture -f Docs ./policies/     Keep a folder of documents\n\nFolders: 'geniuz folder list' shows them; -f <name> uses one for a command.\n  A project, a team, an agent: each can have its own, or share one.\n\nData: everything stays in .geniuz in your home directory.\n  GENIUZ_HOME moves it; GENIUZ_DB names one memory file.\n\nUse \"geniuz <command> --help\" for more."
)]
pub struct Cli {
    // -f and --folder as well: agents name a folder on most calls, so it gets a short
    // flag. --full keeps its long form only.
    /// Use this folder for the command: a name or its 8-character ID
    #[arg(short = 'f', long = "in", alias = "folder", global = true, value_name = "FOLDER")]
    pub in_folder: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    pub fn build() -> clap::Command {
        let cmd = <Self as clap::CommandFactory>::command();
        let styles = clap::builder::styling::Styles::plain();
        let mut cmd = cmd.styles(styles.clone()).disable_version_flag(true);
        for sub in cmd.get_subcommands_mut() {
            *sub = sub.clone().styles(styles.clone());
        }
        cmd.arg(
            clap::Arg::new("version")
                .short('v').long("version")
                .action(clap::ArgAction::Version)
                .help("Show version information")
        )
    }
}

/// What sits under `geniuz image` besides looking: only `admin`, and it is hidden.
/// Taking an image back is the owner's act and a rare one, so the everyday help
/// doesn't offer it; `geniuz image admin --help` explains it in full.
#[derive(Subcommand)]
pub enum ImageCommand {
    /// For the folder's owner: take an image back, or put another in its place
    #[command(
        hide = true,
        arg_required_else_help = true,
        after_help = "Kept means kept: a memory can't be changed, and neither can its image. No MCP tool does either.\nThis is the one way through, for the person who owns the folder. An agent runs it\nonly when that person asks, after showing them what the first run prints.\n\n  withdraw  Erases the image: its bytes and its size. A memory that showed it\n            says an image is unavailable, and nothing more.\n  replace   Puts another image in its place, marked replaced with the date:\n            for example the same screenshot with a number blurred.\n\nIt takes two runs. The first changes nothing: it prints the image, the memories\nthat show it, and the line to run next. The second carries --confirm with the\nimage's full ID, and does it.\n\n  geniuz image -f Work admin withdraw 1B2C3D4E\n  geniuz image -f Work admin withdraw 1B2C3D4E --confirm <FULL-ID>\n\nBoth change every memory that shows the image, and an agent that looked at it\nbefore may still hold the old one in its context. Neither can be undone, and\nneither reaches backups, exports, or what an agent already wrote about the image.\n\nThe two runs guard against a slip, not against intent: whoever can run programs\nas you can already reach the folder's file."
    )]
    Admin {
        #[command(subcommand)]
        action: ImageAdmin,
    },
}

#[derive(Subcommand)]
pub enum ImageAdmin {
    /// Erase an image for good; memories that showed it say an image is unavailable
    Withdraw {
        /// The image's ID
        id: String,
        /// The image's full ID, as the first run printed it. Without this, nothing changes.
        #[arg(long, value_name = "FULL-ID")]
        confirm: Option<String>,
    },
    /// Put another image in its place, for every memory that shows it
    Replace {
        /// The image's ID
        id: String,
        /// The new image, as a file
        file: String,
        /// The image's full ID, as the first run printed it. Without this, nothing changes.
        #[arg(long, value_name = "FULL-ID")]
        confirm: Option<String>,
    },
}

/// The example of keeping what comes through a pipe. It is not shown on Windows: cmd.exe's
/// echo keeps the quote marks, and Windows PowerShell 5.1 turns letters outside ASCII into
/// question marks on the way through (both measured on Windows by a reviewer, 10 Dec 2026).
/// There, text that is long or has such letters goes in from a file.
#[cfg(not(windows))]
macro_rules! pipe_example {
    () => {
        "  echo \"content\" | geniuz keep -f Work -c - -g \"piped: from process\"\n"
    };
}
#[cfg(windows)]
macro_rules! pipe_example {
    () => {
        ""
    };
}

/// The example of keeping from a file. On Windows the file's name is in double quotes:
/// Windows PowerShell reads an unquoted @notes.md as something of its own and stops with
/// an error, and the quotes do no harm in cmd.exe (both measured on Windows, 11 Dec 2026).
#[cfg(not(windows))]
macro_rules! file_example {
    () => {
        "  geniuz keep -f Work -c @notes.md -g \"session: review\"\n"
    };
}
#[cfg(windows)]
macro_rules! file_example {
    () => {
        "  geniuz keep -f Work -c \"@notes.md\" -g \"session: review\"\n"
    };
}

#[derive(Subcommand)]
pub enum Command {
    /// Keep a memory: what you learned, decided, or discovered
    #[command(
        alias = "remember",
        arg_required_else_help = true,
        after_help = concat!(
            "Examples:\n  geniuz keep -f Work -c \"Token refresh order\" -g \"fix: auth token refresh\"\n",
            file_example!(),
            pipe_example!(),
            "  geniuz keep -f Work -c \"The error after the upgrade\" -g \"bug: login screen\" --image shot.png\n\nThe folder and the gist are required: name where it goes, and write the gist for whoever finds it next. `geniuz folder list` lists the folders."
        )
    )]
    Keep {
        /// Content to save. @FILE reads it from a file, and - from a pipe. To keep words
        /// that begin with @, start them with a space, which is not kept
        #[arg(short, long)]
        content: String,

        /// The short line it's found by: write it for whoever reads it next (required)
        #[arg(short, long)]
        gist: String,

        /// Thread to a parent memory (UUID prefix)
        #[arg(short, long)]
        parent: Option<String>,

        /// An image to keep with it: a file, or - to read one from a pipe. Repeat for more, up to 5.
        /// It is stored in the folder, downscaled; the file itself is left as it is
        #[arg(short, long, value_name = "FILE")]
        image: Vec<String>,

        /// An image this folder already holds, by its ID, so this memory shows it too
        #[arg(long, value_name = "ID")]
        image_id: Vec<String>,

        /// Output as JSON
        #[arg(long)]
        json: bool,
    },

    /// See the images kept in a folder, or take one out as a file
    #[command(
        after_help = "Examples:\n  geniuz image -f Work                     Every image in the folder\n  geniuz image -f Work 1B2C3D4E            One image: its size, and the memories that show it\n  geniuz image -f Work 1B2C3D4E -o shot.webp   Write it to a file\n  geniuz image -f Work 1B2C3D4E --base64   The block a model is handed\n\nTo keep an image: geniuz keep -f Work -c \"what it shows\" -g \"...\" --image shot.png\nThe words are how it's found later: say what the image shows."
    )]
    Image {
        /// The image's ID (8 characters or more). Leave it out to list the folder's images
        id: Option<String>,

        #[command(subcommand)]
        admin: Option<ImageCommand>,

        /// Write the image to this file, or - for a pipe
        #[arg(short, long, value_name = "FILE", requires = "id")]
        out: Option<String>,

        /// Print it as the Base64 block a model is handed
        #[arg(long, conflicts_with = "out", requires = "id")]
        base64: bool,

        /// Output as JSON
        #[arg(long)]
        json: bool,
    },

    /// Search your memories, by meaning and by their words together
    #[command(
        after_help = "Examples:\n  geniuz recall \"auth token\"                  Search: by meaning and by words, together\n  geniuz recall --random                       Discover something\n  geniuz recall --full \"auth\"                   Include full content\n  geniuz recall --since 7d \"reviewers\"          Only the past week\n  geniuz recall --since 2026-09-01 --until 2026-09-15\n  geniuz recall --thread 17DB510B              The whole conversation, oldest first\n  geniuz recall --grep Cubic --since 7d        Lines naming Cubic, past week\n  geniuz recall --all --grep Cubic             The same, in every folder\n  geniuz recall --count --grep Cubic           How many memories name Cubic: the number alone"
    )]
    Recall {
        /// Search query, or an address like 13625F6B:3487B9B0 to open that memory
        query: Option<String>,

        /// Search every folder. Each result shows the address that opens it.
        /// With --grep: every folder's matching lines
        #[arg(long, conflicts_with_all = ["thread", "random"])]
        all: bool,

        /// Show the whole thread this memory belongs to (a UUID, prefix or address):
        /// up to its root, then everything under it, oldest first
        #[arg(long, value_name = "ID", conflicts_with_all = ["query", "random", "keyword"])]
        thread: Option<String>,

        /// Exact match over full content, case-blind: show the matching
        /// LINES. Repeat for more terms; every term must appear in a memory.
        /// Combines with --since/--until and --thread
        #[arg(long, value_name = "TERM", conflicts_with_all = ["query", "random", "keyword"])]
        grep: Vec<String>,

        /// Discover a random memory
        #[arg(long)]
        random: bool,

        /// No longer needed: search reads a query by meaning and by words together
        #[arg(short, long, hide = true)]
        keyword: bool,

        /// Include full content (no short form: -f names the folder)
        #[arg(long)]
        full: bool,

        /// Only memories from this time on: 24h, 7d, 2w, a date (2026-09-23),
        /// a time to the minute or second (2026-09-23 14:00:05) or RFC 3339.
        /// A time without a zone is local time; one ending in Z
        /// (2026-09-23T14:00:05Z) is universal time
        #[arg(long, value_name = "WHEN")]
        since: Option<String>,

        /// Only memories up to this time, including the whole day, minute or second
        /// it names (same forms, local unless it ends in Z; 24h, 7d and 2w are exact)
        #[arg(long, value_name = "WHEN")]
        until: Option<String>,

        /// Max results [default: 20; 100 with --thread; 50 lines with --grep]
        #[arg(short, long)]
        limit: Option<usize>,

        /// Print only how many memories: in the window, holding the --grep terms, or in the thread
        #[arg(long, conflicts_with_all = ["random", "full", "limit"])]
        count: bool,

        /// Output as JSON. Each memory, and each line --grep finds, has the memory's
        /// full ID (memory_uuid), its address, and created_utc, the time it was kept in
        /// universal time
        #[arg(long)]
        json: bool,
    },

    /// Show recent memories (same as `recall` with no search)
    #[command(
        hide = true,
        after_help = "Examples:\n  geniuz recent                              Latest 20 memories\n  geniuz recent -l 5                         Latest 5\n  geniuz recent --full                       Include full content\n  geniuz recent --since 24h                  Everything from the last day\n  geniuz recent --json                       JSON output"
    )]
    Recent {
        /// Max results
        #[arg(short, long, default_value = "20")]
        limit: usize,

        /// Only memories from this time on: 24h, 7d, 2w, a date (2026-09-23),
        /// a time to the minute or second (2026-09-23 14:00:05) or RFC 3339.
        /// A time without a zone is local time; one ending in Z
        /// (2026-09-23T14:00:05Z) is universal time
        #[arg(long, value_name = "WHEN")]
        since: Option<String>,

        /// Only memories up to this time, including the whole day, minute or second
        /// it names (same forms, local unless it ends in Z; 24h, 7d and 2w are exact)
        #[arg(long, value_name = "WHEN")]
        until: Option<String>,

        /// Include full content (no short form: -f names the folder)
        #[arg(long)]
        full: bool,

        /// Output as JSON
        #[arg(long)]
        json: bool,
    },

    /// See and manage your folders
    #[command(subcommand, alias = "folders")]
    Folder(FolderCommand),

    /// Capture files or directories into a folder
    #[command(
        arg_required_else_help = true,
        after_help = "Examples:\n  geniuz capture -f Docs notes.md                      Single file\n  geniuz capture -f Docs ./docs/                       All .md files in directory\n  geniuz capture -f Docs *.md                          Shell glob\n  geniuz capture -f Docs --split notes.md              Split by ## headers\n  geniuz capture -f Docs --gist-prefix \"docs:\" a.md    Prefix all gists\n  geniuz capture -f Docs --dry-run ./notes/            Preview without importing\n\nEach file becomes a memory. With --split, each ## section becomes\na threaded memory under the file's root; a file with one section or\nnone is kept whole, once. A directory is read one level deep, and\nlinks found in it are not followed."
    )]
    Capture {
        /// Files or directories to capture
        paths: Vec<String>,

        /// Split files by ## headers into threaded memories
        #[arg(long)]
        split: bool,

        /// Prefix for auto-generated gists
        #[arg(long)]
        gist_prefix: Option<String>,

        /// Preview what would be captured without writing
        #[arg(long)]
        dry_run: bool,

        /// Capture non-prose file extensions (.html, .js, .css, .json, etc.)
        /// Default: only .md/.markdown/.txt/.rst/.org are accepted.
        /// Non-prose files produce noisy embeddings that pollute semantic recall.
        #[arg(long)]
        force: bool,
    },

    /// Watch for new memories in real time
    #[command(
        after_help = "Examples:\n  geniuz watch                                  Poll every 5 minutes\n  geniuz watch --interval 60                    Poll every 60 seconds\n  geniuz watch --since 13625F6B:9D778206        Only memories after this one\n  geniuz watch --exec 'echo \"{uuid}\" \"{gist}\"'  Run command on each new memory\n  geniuz watch --once --since 9D778206          Check once and exit\n\nPlaceholders for --exec:\n  {uuid}       UUID (short)\n  {gist}       Gist\n  {content}    Full content\n  {created_at} Timestamp\n  {parent}     Parent UUID (empty if none)\n  {json}       Full memory as JSON"
    )]
    Watch {
        /// Poll interval in seconds (default: 300 = 5 minutes)
        #[arg(short, long, default_value = "300")]
        interval: u64,

        /// Only show memories after this one (a UUID or an address FOLDER:MEMORY)
        #[arg(short, long)]
        since: Option<String>,

        /// Run command for each new memory (supports {uuid}, {gist}, {content}, {created_at}, {parent}, {json}; each arrives as a shell variable, so put it in double quotes)
        #[arg(short, long)]
        exec: Option<String>,

        /// Check once and exit (exit code 0 = new memories, 1 = none, 3 = no folder was named and there are several); needs --since
        #[arg(long)]
        once: bool,

        /// Output as JSON
        #[arg(long)]
        json: bool,
    },

    /// Make memories without an embedding searchable by meaning
    #[command(
        after_help = "Makes the vectors search by meaning uses, for memories that lack them:\none for a memory's words and one for its gist.\nThe first run downloads the search model (about 127 MB). Later runs only do what is new.\n\n  geniuz backfill          This folder\n  geniuz backfill --all    Every folder"
    )]
    Backfill {
        /// Every folder, not only this one
        #[arg(long)]
        all: bool,
    },

    /// Show usage guide for agents
    Skill,

    /// Pick a gist from a note's own text: the sentence closest in meaning to the whole.
    /// Hidden: a building block for the window, not yet a promise
    #[command(hide = true)]
    Gist {
        /// The note. Leave it out, or give -, to read it from standard input
        text: Vec<String>,
    },

    /// Show stats for the folder in use
    #[command(
        after_help = "With --json, as data: the folder (its ID, name, path and when it was made), its memories,\nthe search index (by_meaning, not_yet, gists), images (count, bytes, withdrawn), threads\n(started, replies, alone, parent_missing), and search_by_meaning: ready, partial, empty,\nor cannot_run with the reason. Where a .geniuz-folder here isn't used, passed_over says\nwhich and why, as status does.\n\n  geniuz status -f Work --json\n  geniuz folder check Work       Whether its file is sound"
    )]
    Status {
        /// Output as JSON: the folder, its search index, images and threads
        #[arg(long)]
        json: bool,
    },

    /// The terminal UI, removed in 5.4.0: says what took its place
    #[command(
        hide = true,
        after_help = "The terminal app was removed in 5.4.0. The dashboard (geniuz dashboard) shows your folders\nand memories, and geniuz recall reads them in a terminal."
    )]
    Tui,

    /// Launch the graphical dashboard app
    #[command(
        alias = "gui",
        after_help = "Launches the Geniuz Dashboard window. The dashboard is the\ngraphical companion to the CLI: the same memories, in a window with\nyour folders in a sidebar, what was kept lately, a box that finds in\nevery folder, and pages for Status, Data & export, and Settings.\n\nResolves the dashboard binary from known install locations per\nplatform. Errors with a helpful message if the dashboard isn't\ninstalled (e.g. CLI-only install via curl install.sh)."
    )]
    Dashboard,

    /// Connect your AI through MCP: run the server, install it, or check it
    #[command(subcommand)]
    Mcp(McpCommand),

    /// Your settings: read or change them
    #[command(subcommand)]
    Settings(SettingsCommand),
}

#[derive(Subcommand)]
pub enum FolderCommand {
    /// List your folders. * marks the one set for this directory, or My memory: used when no -f is given, though recall, recent, watch and image read My memory only by name
    List {
        /// List archived folders instead
        #[arg(long)]
        archived: bool,

        /// Output as JSON
        #[arg(long)]
        json: bool,
    },

    /// Show one folder in full (without a name: the one a read uses, named by -f, a .geniuz-folder file or GENIUZ_DB, else the first folder of a Geniuz from before 5.3.1)
    Show {
        /// Name or 8-character ID
        name: Option<String>,

        /// Output as JSON
        #[arg(long)]
        json: bool,
    },

    /// Create a folder
    #[command(after_help = "Examples:\n  geniuz folder create Work\n  geniuz folder create Clients -d \"One thread per client. No passwords here.\"\n  geniuz folder create Notes --at ~/notes")]
    Create {
        /// Its name
        name: String,

        /// What should whoever comes here next know?
        #[arg(short, long, default_value = "")]
        description: String,

        /// Directory to create it in, which is also added to your list
        #[arg(long, value_name = "DIR")]
        at: Option<PathBuf>,
    },

    /// Make Geniuz look in a directory for folders. Refuses duplicates
    Add {
        /// The directory
        path: PathBuf,
    },

    /// Write a complete copy of a folder to one file, safe to take while Geniuz is in use
    #[command(
        after_help = "The copy is one file holding every memory and image of the folder, with the same IDs.\nIt is a backup to keep, not a folder to use: 'folder add' refuses it while the original is here.\nA plain copy of a folder's files can miss recent memories; this can't.\nAn existing file is never overwritten.\n\n  geniuz folder export Work ~/Backups/work.db\n  geniuz folder export --all ~/Backups/2026-11-17     One file per folder, in that directory;
                                                     archived folders in its archived/ directory"
    )]
    Export {
        /// Name or 8-character ID (leave out with --all)
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        name: Option<String>,
        /// The file to write; with --all, the directory to write one file per folder into
        to: Option<PathBuf>,
        /// Every folder, each to its own file in a directory
        #[arg(long, value_name = "DIRECTORY")]
        all: Option<PathBuf>,
    },

    /// Bring an exported folder in: the same folder, with the same IDs, on this computer
    #[command(
        after_help = "Takes the one file `geniuz folder export` (or the window's Export) wrote, and puts a copy of it here as a folder.\nThe folder keeps its ID, and every memory keeps its ID and its thread, so addresses still open.\nThe file you import from isn't changed. Nothing is merged: a folder that is already here is refused.\nIt holds what the folder held when it was exported, and nothing kept there since.\n\n  geniuz folder import ~/Backups/work.db\n  geniuz folder import ~/Downloads/notes.db --as \"Field notes\"     Under another name; the ID is the same"
    )]
    Import {
        /// The exported file
        file: PathBuf,
        /// The name to give it here, if not the one it carries
        #[arg(long = "as", value_name = "NAME")]
        name: Option<String>,
    },

    /// Check a folder's file for damage. Exit 0 when sound
    #[command(
        after_help = "Runs SQLite's own integrity check on the folder's file, and looks for the guards that\nkeep every memory as it was kept. A file without them is not sound, even when SQLite\nfinds nothing wrong. The file is only read: nothing is repaired or changed.\n\nExits 1 when a folder is not sound, or when one couldn't be checked.\n\n  geniuz folder check            The folder chosen for reading, as folder show\n  geniuz folder check Work\n  geniuz folder check --all      Every folder"
    )]
    Check {
        /// Name or 8-character ID (without one: the folder chosen for reading)
        #[arg(conflicts_with = "all")]
        name: Option<String>,
        /// Every folder
        #[arg(long)]
        all: bool,
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },

    /// Stop looking in an added directory. Its files aren't touched
    Remove {
        /// The directory
        path: PathBuf,
    },

    /// Removed in 5.0.8 (there is no default folder). Kept, hidden, so it can say what to do instead
    #[command(hide = true)]
    Use {
        /// Ignored
        name: Option<String>,
        /// Ignored
        #[arg(long)]
        none: bool,
    },

    /// Rename a folder. Its ID and addresses don't change
    Rename {
        /// Name or 8-character ID
        name: String,
        /// The new name
        new_name: String,
    },

    /// Choose the face shown beside a folder's name in the window: one emoji. Leave it out to clear it
    #[command(after_help = "Example:\n  geniuz folder face Work 🧰\n\nA folder's own writer chooses its face. Without one, the window shows a small mosaic that is the folder's alone.")]
    Face {
        /// Name or 8-character ID
        name: String,
        /// One emoji
        face: Option<String>,
    },

    /// Change what a folder says about itself. Earlier wording stays in its history
    Describe {
        /// Name or 8-character ID
        name: String,
        /// What should whoever comes here next know?
        description: String,
    },

    /// Move a folder safely. Use this rather than copying the files: a copy of a live database can lose memories
    Move {
        /// Name or 8-character ID
        name: String,
        /// Directory to move it to
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },

    /// Give My memory, the first folder a Geniuz before 5.3.1 made, a directory of its own like every other folder, after a verified backup; safe to run again
    #[command(
        name = "move-first",
        after_help = "A Geniuz before 5.3.1 kept its first folder, My memory, as memory.db at the root of the data\ndirectory. This moves it into a directory named by its ID, like every other folder. Its ID, its\nmemories and every address into it stay the same, and reads that name no folder still go to it.\n\nFirst it holds the file, so no other program can read or write it, copies it with SQLite's own\nbackup into the backups directory of the data directory, and checks the copy. Nothing moves if the\ncopy fails, or while another program is using the file. The backup is never removed.\n\nRun again, or where there is nothing to move, it says so and changes nothing.\n\n  geniuz folder move-first\n  geniuz folder move-first --json"
    )]
    MoveFirst {
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Say what a move Claude's Geniuz makes by itself would do now, and change nothing
        #[arg(long)]
        check: bool,
    },

    /// Archive a folder: hide it. Nothing is deleted; `folder restore` brings it back
    Archive {
        /// Name or 8-character ID
        name: String,
    },

    /// Put a folder first in `folder list`, and among those an AI is shown of a long list
    Pin {
        /// Name or 8-character ID
        name: String,
    },

    /// Put a folder back in its place in the list
    Unpin {
        /// Name or 8-character ID
        name: String,
    },

    /// Bring an archived folder back
    Restore {
        /// Name or 8-character ID
        name: String,
    },
}

#[derive(Subcommand)]
pub enum SettingsCommand {
    /// Show all settings as `key = value` lines (or JSON with --json)
    List {
        /// Output as JSON (used by GUIs that prefer structured input)
        #[arg(long)]
        json: bool,
    },

    /// Print a single setting's value (for scripting)
    Get {
        /// Setting key (launch_at_login, recent_memories_count)
        key: String,
    },

    /// Set a single setting and save
    #[command(after_help = "Examples:\n  geniuz settings set recent_memories_count 10\n\nValid keys:\n  launch_at_login          true | false\n  autoupdate_enabled       true | false\n  update_check_frequency   daily | weekly | manual\n  recent_memories_count    non-negative integer\n  autocorrect              true | false   (in the window: correct words as you type; off keeps a memory as typed)\n  open_where_left          true | false   (the window opens on the page and folder it was closed on)")]
    Set {
        /// Setting key
        key: String,
        /// New value
        value: String,
    },

    /// Print the path to the settings file
    Path,
}

#[derive(Subcommand)]
pub enum McpCommand {
    /// Run as an MCP server over stdio (how Claude Desktop starts Geniuz)
    Serve,

    /// Install Geniuz into Claude Desktop config
    #[command(
        after_help = "Adds Geniuz as an MCP server in Claude Desktop's config file.\nAfter running this, restart Claude Desktop to activate.\n\nYour Claude will have five new tools: keep, recall, folders, story, welcome.\n\nUse --env KEY=VALUE to embed environment variables in the MCP entry:\nthe Windows installer uses this to pass GENIUZ_HOME so the sandboxed\nClaude knows where the user's data directory lives.\n\nAn entry that is already there keeps what it hands Geniuz, so its data folder\nstays. One Geniuz can't use (not a full path, or not text) is left out, and\ninstall says so. A name given with --env replaces the one kept, and\n--env GENIUZ_HOME= goes back to the default folder."
    )]
    Install {
        /// Embed an environment variable in the MCP server entry. Repeatable.
        /// Example: --env GENIUZ_HOME=C:\Users\you\.geniuz
        #[arg(long, value_name = "KEY=VALUE")]
        env: Vec<String>,
    },

    /// Check if Geniuz is configured in Claude Desktop
    Status,
}
