pub mod embedding;
pub mod engine;
pub mod embed_client;
pub mod embed_socket;
pub mod db;
pub mod later;
pub mod folders;
pub mod settings;
pub mod update;
pub mod window;
pub mod dig;
pub mod gist;
pub mod pictures;
pub mod private;
pub mod claude_entry;

use std::path::PathBuf;

/// User's home directory, cross-platform.
/// On Windows this is %USERPROFILE% (HOME is not standard there).
pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// Resolve the Geniuz data directory. Precedence:
///   1. GENIUZ_HOME env var (set by the installer's directory picker,
///      and propagated to the MCP subprocess via the Claude Desktop config
///      entry's env block — critical on Windows where HOME is not set).
///   2. ~/.geniuz on every platform.
///
/// The data directory holds memory.db, the embedding model cache, and any
/// other per-user state. Both the binary and the library (e.g. the
/// embedding backend looking for its model file) must agree on this path,
/// which is why it lives at library scope — the MCP subprocess inherits
/// a different environment from the user's interactive shell, and having
/// two path resolvers with different env-var precedence produced a real
/// bug (v1.1.6 and prior: embedding backend read `HOME` directly, missed
/// `GENIUZ_HOME`, tried to `create_dir_all` in the MSIX-sandboxed CWD,
/// failed with access-denied, fell through to the Ollama fallback, which
/// produced wrong-dimension embeddings only the MCP path ever saw).
///
/// An empty GENIUZ_HOME counts as not set, as it does for the menu-bar app and
/// the install script. One that is not a full path is refused at start, by
/// [`data_dir_refused`]: read against whatever directory a program starts in,
/// it would give each directory memories of its own.
pub fn data_dir() -> PathBuf {
    // A test run uses a data directory made for it, whatever GENIUZ_HOME says: a person
    // sets GENIUZ_HOME to move their own data directory, and the Windows installer sets it
    // for good, so finding it set is no sign that it was chosen for the run.
    #[cfg(test)]
    return tests::own_home();
    #[cfg(not(test))]
    data_dir_from(std::env::var("GENIUZ_HOME").ok())
}

fn data_dir_from(home: Option<String>) -> PathBuf {
    home.filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_data_dir)
}

/// Put the file `from` in the place of `to`. Windows refuses while another program has
/// `to` open, if only for a moment to look at it (a virus scanner, a reader), or while
/// another save is taking its place: there it is tried again for up to a second.
pub fn rename_over(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let began = std::time::Instant::now();
    loop {
        match std::fs::rename(from, to) {
            // 32: in use by another program.
            Err(e) if cfg!(windows)
                && (e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32))
                && began.elapsed() < std::time::Duration::from_secs(1) => std::thread::sleep(std::time::Duration::from_millis(20)),
            done => return done,
        }
    }
}

/// The data directory when GENIUZ_HOME isn't set: `~/.geniuz`.
pub fn default_data_dir() -> PathBuf {
    home_dir().join(".geniuz")
}

/// Why a value can't be used as GENIUZ_HOME, if it can't. `~` is not expanded:
/// a shell that leaves it as it is (zsh after `=`) gave no full path, and
/// Geniuz doesn't guess one.
pub fn home_refused(value: &str) -> Option<String> {
    (!value.is_empty() && !std::path::Path::new(value).is_absolute()).then(|| format!(
        "GENIUZ_HOME is \"{}\", which is not a full path, so each directory Geniuz starts in would keep memories of its own; set it to a full path, or unset it.",
        value
    ))
}

/// Why the GENIUZ_HOME this program was started with can't be used, if it can't.
/// The command line (and the MCP server in it), the search helper and the dashboard
/// ask this before they read or write anything; the Mac menu-bar app, which is not
/// written in Rust, does not.
pub fn data_dir_refused() -> Option<String> {
    std::env::var("GENIUZ_HOME").ok().and_then(|v| home_refused(&v))
}

/// Platform-specific path where Claude Desktop stores its MCP server
/// configuration. The dashboard's Status surface reads this file to verify
/// whether Geniuz is wired into Claude Desktop as an MCP server.
///
/// The same place `geniuz mcp install` writes to. None where the system names no directory
/// for settings.
pub fn claude_desktop_config_path() -> Option<PathBuf> {
    let home = home_dir();
    #[cfg(target_os = "macos")]
    return Some(home.join("Library/Application Support/Claude/claude_desktop_config.json"));
    #[cfg(target_os = "windows")]
    {
        // As `geniuz mcp install` has it: the directory can have been moved elsewhere.
        let config = dirs::config_dir().unwrap_or_else(|| home.join("AppData").join("Roaming"));
        Some(config.join("Claude").join("claude_desktop_config.json"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = home;
        dirs::config_dir().map(|config| config.join("Claude").join("claude_desktop_config.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The data directory the tests use, whatever GENIUZ_HOME says: one made for this
    /// run, so that no test reads or changes the folders of whoever runs them. Its
    /// `models` is a file, so the search model (118 MB) is neither loaded nor fetched
    /// there; no test needs it, and without it a memory is kept unembedded, as on
    /// a computer that has no model yet. The directory is left for the system to clear.
    pub(super) fn own_home() -> PathBuf {
        static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        HOME.get_or_init(|| {
            let dir = tempfile::Builder::new().prefix("geniuz-tests-").tempdir().unwrap().keep();
            std::fs::write(dir.join("models"), "No search model in the tests' own data directory.\n").unwrap();
            dir
        }).clone()
    }

    /// Keeps the tests away from the person's search setup, which the data directory
    /// does not hold everywhere: on Linux the helper listens in the system's runtime
    /// directory, and on Windows its pipe is named for the user alone. So the tests'
    /// helper has a name of their own, the embedding service is asked at an address where
    /// nothing answers, no helper is started for them, and the search model is only ever
    /// the one in their data directory. Done once, before any of it is first read.
    pub(crate) fn own_search_setup() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            std::env::set_var("GENIUZ_EMBED_SOCKET", format!("geniuz-tests-{}", std::process::id()));
            std::env::set_var("GENIUZ_EMBED_URL", "http://127.0.0.1:9/api/embed");
            for name in ["GENIUZ_MODELS_PATH", "GENIUZ_EMBED_SPAWN", "XDG_RUNTIME_DIR"] {
                std::env::remove_var(name);
            }
        });
    }

    /// An empty GENIUZ_HOME is no choice at all, as the menu-bar app and the install
    /// script already read it; one that is not a full path is refused, never read
    /// against whatever directory a program happens to start in.
    #[test]
    fn geniuz_home_must_be_a_full_path_or_not_set() {
        assert_eq!(data_dir_from(Some(String::new())), home_dir().join(".geniuz"));
        assert_eq!(data_dir_from(None), home_dir().join(".geniuz"));
        assert!(home_refused("").is_none(), "empty counts as not set");
        for relative in ["~/.geniuz", "notes", ".geniuz", "./notes"] {
            let why = home_refused(relative).expect(relative);
            assert!(why.contains(&format!("\"{}\"", relative)) && why.contains("not a full path"), "{why}");
        }
        #[cfg(windows)]
        {
            // The form the Windows installer writes.
            assert!(home_refused(r"C:\Users\you\.geniuz").is_none());
            assert!(home_refused(r"\\server\share\geniuz").is_none());
        }
        #[cfg(not(windows))]
        assert!(home_refused("/Users/you/.geniuz").is_none());
    }

    /// The tests never read or change the folders of whoever runs them: they use a data
    /// directory made for the run, where the search model can be neither loaded nor
    /// fetched, whatever GENIUZ_HOME says. A GENIUZ_HOME already set is no sign that it
    /// was chosen for the run: it is how a person moves their own data directory, and the
    /// Windows installer sets it for good. Nor do the tests reach the person's search setup.
    #[test]
    fn the_tests_use_a_data_directory_of_their_own() {
        assert_ne!(data_dir(), default_data_dir(), "a test reached the data directory of whoever runs it");
        if let Some(inherited) = std::env::var_os("GENIUZ_HOME").filter(|h| !h.is_empty()) {
            assert_ne!(data_dir(), PathBuf::from(inherited), "a test used the GENIUZ_HOME it was started with, which may be the person's own");
        }
        assert!(data_dir().join("models").is_file(), "the search model could be fetched into it");
        // No place at all (a data directory whose path is too long for a socket) is no helper.
        if let Some(helper) = crate::embed_socket::describe() {
            assert!(helper.contains(&format!("geniuz-tests-{}", std::process::id())), "the tests would reach the person's helper at {helper}");
            #[cfg(unix)]
            assert!(std::path::Path::new(&helper).starts_with(data_dir()), "the tests would reach a helper outside their data directory, at {helper}");
        }
        assert_eq!(crate::embedding::models_dir(), data_dir().join("models"), "the tests would read the search model from GENIUZ_MODELS_PATH");
        let _ = crate::embedding::OllamaBackend::new();
        assert_eq!(std::env::var("GENIUZ_EMBED_URL").as_deref(), Ok("http://127.0.0.1:9/api/embed"), "the tests would send their text to an embedding service");
        assert!(std::env::var_os("GENIUZ_EMBED_SPAWN").is_none(), "the tests would start a helper");
    }
}
