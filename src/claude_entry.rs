//! Geniuz's entry among the servers in Claude Desktop's settings: which one it is, and which
//! ones are the person's own way to a Geniuz somewhere else. Install, uninstall, status and
//! the window all ask here; the Mac menu app holds the same rule in ClaudeConfig.swift.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// The name it is written under. Older versions and the menu app wrote other spellings, so
/// any is matched when reading or replacing.
pub const NAME: &str = "Geniuz";

/// What the program an entry starts has been called: `geniuz.bin` is what an install on Linux
/// wrote until 5.1.0, and `clawmark` what the program was before it was Geniuz (0.2).
const PROGRAMS: [&str; 5] = ["geniuz", "geniuz.exe", "geniuz.bin", "clawmark", "clawmark.exe"];

pub fn is_name(key: &str) -> bool {
    key.eq_ignore_ascii_case(NAME)
}

/// The file another program should start. The install script puts the program at
/// `geniuz.bin` beside a small `geniuz` launcher that tells it where its bundled
/// library is. A build from before 5.1.0 can't find that library when `geniuz.bin`
/// is started directly, and stops (Lunar, 10 Nov 2026: every connection `mcp
/// install` wrote on Linux was dead). Later builds find it themselves, and the
/// launcher is still the name a person knows, so it is still the one written.
pub fn launcher_for(exe: &Path) -> PathBuf {
    if exe.extension().and_then(|e| e.to_str()) == Some("bin") {
        let launcher = exe.with_extension("");
        if launcher.is_file() {
            return launcher;
        }
    }
    exe.to_path_buf()
}

/// What an entry starts, where it names a program at all.
pub fn command(entry: &Value) -> Option<&str> {
    entry.get("command").and_then(|c| c.as_str()).filter(|c| !c.trim().is_empty())
}

/// Whether an entry's program is the Geniuz at `ours`: the same file, or the program behind
/// its launcher; an absolute path at which there is nothing any more; or the bare name.
/// Anything else is a way to a Geniuz that is not this one (ssh, docker, wsl, an address),
/// and is not ours to take out. Nor is a path on a drive that isn't connected just now.
pub fn starts_this(program: &str, ours: &str) -> bool {
    let path = Path::new(program);
    if matches!(program.to_ascii_lowercase().as_str(), "geniuz" | "geniuz.exe") { return true; }
    if !path.is_absolute() { return false; }
    match path.try_exists() {
        Ok(true) => {
            let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            real(&launcher_for(path)) == real(Path::new(ours))
        }
        // Gone, and not only out of reach with the drive it is on.
        Ok(false) => drive_of(path, cfg!(windows)).try_exists().unwrap_or(false),
        // Something is there that can't be asked about, as an app alias on Windows is.
        Err(_) => false,
    }
}

/// Whether an install puts its entry in the place of this one: where it starts this Geniuz
/// (see [`starts_this`]), another copy of it on this computer, by any name the program has
/// had, or nothing at all. So every entry Geniuz itself has written makes way, the ones the
/// Mac menu app wrote as `geniuz` from 1.0.7 on among them. A program of another name (ssh,
/// docker, wsl, a script) and an address lead to a Geniuz the person chose, and stay.
pub fn makes_way(entry: &Value, ours: &str) -> bool {
    match command(entry) {
        Some(program) => starts_this(program, ours) || Path::new(program).file_name()
            .is_some_and(|name| PROGRAMS.iter().any(|own| name.eq_ignore_ascii_case(own))),
        None => entry.get("url").is_none(),
    }
}

/// The entry an install brings up to date: one that makes way, its own name before another
/// spelling of it.
pub fn to_replace<'a>(servers: &'a Map<String, Value>, ours: &str) -> Option<(&'a String, &'a Value)> {
    let mut found = servers.iter().filter(|(key, entry)| is_name(key) && makes_way(entry, ours));
    let first = found.next()?;
    Some(if first.0 == NAME { first } else { found.find(|(key, _)| *key == NAME).unwrap_or(first) })
}

/// Geniuz's entry in the whole settings, for saying what Claude has: the one an install
/// would bring up to date, or else one of the name that leads somewhere else.
pub fn of<'a>(config: &'a Value, ours: &str) -> Option<&'a Value> {
    let servers = config.get("mcpServers")?.as_object()?;
    to_replace(servers, ours).map(|(_, entry)| entry)
        .or_else(|| servers.get(NAME))
        .or_else(|| servers.iter().find(|(key, _)| is_name(key)).map(|(_, entry)| entry))
}

/// What an entry starts, to name it by. Its arguments aren't said, since a key can be among
/// them; some write them into the command itself, and then its first word is what is said.
pub fn leads_to(entry: &Value) -> &str {
    match command(entry) {
        None => "an address",
        Some(program) if Path::new(program).exists() => program,
        Some(program) => program.split_whitespace().next().unwrap_or(program),
    }
}

/// Where the drive a path is on would be mounted, by the places systems use for that.
fn drive_of(path: &Path, windows: bool) -> PathBuf {
    let depth = match windows {
        true => 2,                                                   // C:\ or \\server\share\
        false if path.starts_with("/run/media") => 5,                // /run/media/USER/DRIVE
        false if path.starts_with("/media") => 4,                    // /media/USER/DRIVE
        false if path.starts_with("/Volumes") || path.starts_with("/mnt") => 3,
        false => 1,
    };
    path.components().take(depth).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_connection_names_the_launcher_not_the_program_behind_it() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("geniuz.bin");
        std::fs::write(&program, b"").unwrap();
        // No launcher beside it: the program itself is all there is.
        assert_eq!(launcher_for(&program), program);
        let launcher = dir.path().join("geniuz");
        std::fs::write(&launcher, b"").unwrap();
        assert_eq!(launcher_for(&program), launcher);
        // An ordinary install has no .bin and is left alone.
        assert_eq!(launcher_for(&launcher), launcher);
        // An entry an install before 5.1.0 wrote names the program: it is this Geniuz, so an
        // uninstall takes it out and an install repairs it. In another place, only the second.
        let (program, launcher) = (program.to_str().unwrap(), launcher.to_str().unwrap());
        assert!(starts_this(program, launcher) && makes_way(&json!({ "command": program }), launcher));
        assert!(!starts_this(program, "/x/geniuz") && makes_way(&json!({ "command": program }), "/x/geniuz"));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_is_looked_for_on_its_own_drive() {
        for (path, drive) in [
            ("/usr/local/bin/geniuz", "/"), ("/Volumes/Work/bin/geniuz", "/Volumes/Work"), ("/mnt/work/geniuz", "/mnt/work"),
            ("/media/sam/WORK/bin/geniuz", "/media/sam/WORK"), ("/run/media/sam/WORK/bin/geniuz", "/run/media/sam/WORK"),
        ] {
            assert_eq!(drive_of(Path::new(path), false), PathBuf::from(drive), "{path}");
        }
        assert!(starts_this("/gone/geniuz", "/x/geniuz") && !starts_this("/media/nobody/OUT/geniuz", "/x/geniuz"));
        // There, and not to be asked about: a directory that may not be entered.
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::TempDir::new().unwrap();
        let shut = tmp.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unknown = shut.join("geniuz");
        if unknown.try_exists().is_err() { assert!(!starts_this(unknown.to_str().unwrap(), "/x/geniuz")); }
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// Every entry a Geniuz has written, by the name and the program it had then, while that
    /// program is still there: an install replaces each, and leaves one entry called Geniuz.
    #[test]
    fn every_entry_geniuz_ever_wrote_makes_way() {
        let dir = tempfile::tempdir().unwrap();
        for (key, program) in [
            ("geniuz", "clawmark"), ("geniuz", "clawmark.exe"),        // 0.2, March 2026
            ("Geniuz", "geniuz"), ("Geniuz", "geniuz.exe"),            // from 1.0.0
            ("geniuz", "geniuz"),                                      // the Mac menu app, 1.0.7 to 4
            ("Geniuz", "geniuz.bin"),                                  // Linux, until 5.1.0
        ] {
            let there = dir.path().join(program);
            std::fs::write(&there, "").unwrap();
            let config = json!({"mcpServers": {key: {"command": there, "args": ["mcp", "serve"]}}});
            assert_eq!(to_replace(config["mcpServers"].as_object().unwrap(), "/x/geniuz").map(|(k, _)| k.as_str()), Some(key), "{program}");
        }
    }

    /// Install and everything that says what Claude has choose the same entry: ours, and one
    /// that leads elsewhere only where there is no other.
    #[test]
    fn with_two_spellings_the_one_that_is_ours_is_chosen() {
        let (ours, there) = (json!({"command": "/old/geniuz"}), json!({"command": "ssh", "env": {"GENIUZ_HOME": "/theirs"}}));
        for config in [json!({"mcpServers": {"Geniuz": there, "geniuz": ours}}), json!({"mcpServers": {"Geniuz": ours, "geniuz": there, "GENIUZ": {"command": "geniuz"}}})] {
            assert_eq!(of(&config, "/x/geniuz"), Some(&ours), "{config}");
        }
        assert_eq!(of(&json!({"mcpServers": {"geniuz": there, "other": ours}}), "/x/geniuz"), Some(&there));
        for none in [json!({"mcpServers": {"other": ours}}), json!({"mcpServers": []}), json!([])] { assert_eq!(of(&none, "/x/geniuz"), None); }
    }

    #[test]
    fn what_an_entry_leads_to_is_said_without_its_arguments() {
        for (entry, said) in [
            (json!({"command": "docker run -e KEY=secret geniuz mcp serve"}), "docker"), (json!({"command": "wsl", "args": ["KEY=secret"]}), "wsl"),
            (json!({"url": "https://example.org/?key=secret"}), "an address"),
        ] {
            assert_eq!(leads_to(&entry), said);
        }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("my notes.sh");
        std::fs::write(&script, "").unwrap();
        assert_eq!(leads_to(&json!({ "command": script })), script.to_str().unwrap(), "a path that is there is said whole");
        // A command with nothing in it starts nothing.
        assert!(makes_way(&json!({"command": ""}), "/x/geniuz") && makes_way(&json!({"command": " "}), "/x/geniuz"));
    }
}
