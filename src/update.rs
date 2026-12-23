//! "Update available", for the Windows and Linux tray (the dashboard).
//!
//! The Mac menu bar asks GitHub for the latest release and writes the answer to
//! `update.json` in the data directory; the dashboard reads that file, so every
//! surface agrees without each one asking. On Windows and Linux the tray does the
//! asking, on the same schedule (daily or weekly, as settings say; "manual" or
//! updates turned off means never) and into the same file. A check sends GitHub
//! this computer's address and the Geniuz version, nothing from any folder. It
//! downloads nothing and installs nothing: Download opens the release in a browser.

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::path::PathBuf;

use crate::settings::Settings;

const LATEST_RELEASE: &str = "https://api.github.com/repos/jackccrawford/Geniuz/releases/latest";
/// Only links under the project's own releases open from Geniuz.
pub const RELEASES_PREFIX: &str = "https://github.com/jackccrawford/Geniuz/releases/";

/// Where Download goes: GitHub's own "latest" addresses, which always resolve
/// to the newest release. A check's answer can be a day old, and a second
/// release can come out in that day; the link must not be as stale as the
/// answer. On Windows it is the installer itself, elsewhere the release page.
pub fn download_link() -> String {
    if cfg!(windows) {
        format!("{}latest/download/Geniuz-Setup.exe", RELEASES_PREFIX)
    } else {
        format!("{}latest", RELEASES_PREFIX)
    }
}

/// A release newer than this one.
#[derive(Debug, Clone, PartialEq)]
pub struct Available {
    pub version: String,
    pub url: String,
}

fn file() -> PathBuf {
    crate::data_dir().join("update.json")
}

/// The last answer, always as an object: anything else in the file counts as empty.
fn read() -> Value {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write(v: &Value) -> Result<(), String> {
    let path = file();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, v.to_string())
        .and_then(|_| crate::rename_over(&tmp, &path))
        .map_err(|e| format!("Couldn't save {}: {}", path.display(), e))
}

fn time(v: &Value, key: &str) -> Option<DateTime<Utc>> {
    v.get(key)?.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&Utc))
}

/// Whether `candidate` is a newer version than `current`, by number: 5.0.10 > 5.0.9.
/// A pre-release suffix counts as not newer.
pub fn version_newer(candidate: &str, current: &str) -> bool {
    let clean = |v: &str| v.trim().trim_start_matches(['v', 'V']).to_string();
    let (cand, cur) = (clean(candidate), clean(current));
    if cand.contains('-') {
        return false;
    }
    let parts = |v: &str| -> Vec<u64> { v.split('-').next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parts(&cand), parts(&cur));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// The last check's answer, if it found a release newer than this one.
pub fn available() -> Option<Available> {
    available_in(&read())
}

/// The recorded link only shows the answer came from a release of ours; what
/// Download opens is always `download_link()`, never the address of the one
/// release the check happened to see.
fn available_in(v: &Value) -> Option<Available> {
    let version = v.get("latest")?.as_str()?.to_string();
    let url = v.get("url")?.as_str()?;
    (url.starts_with(RELEASES_PREFIX) && version_newer(&version, env!("CARGO_PKG_VERSION")))
        .then(|| Available { version, url: download_link() })
}

/// Whether a check is due now. A failed check waits an hour; a clock set back
/// can't stop checks for good.
pub fn due(settings: &Settings, now: DateTime<Utc>) -> bool {
    if !settings.autoupdate_enabled {
        return false;
    }
    let every = match settings.update_check_frequency.as_str() {
        "daily" => Duration::days(1),
        "weekly" => Duration::days(7),
        _ => return false,
    };
    due_given(&read(), every, now)
}

fn due_given(v: &Value, every: Duration, now: DateTime<Utc>) -> bool {
    let by_this = |key: &str| v.get(key).and_then(Value::as_str) == Some(env!("CARGO_PKG_VERSION"));
    let waiting = time(v, "retry_at").is_some_and(|retry| retry > now && retry - now <= Duration::hours(1));
    // This version's own failed check waits its hour, even before it has had an answer.
    if waiting && by_this("retry_by") {
        return false;
    }
    // An answer recorded by another version of Geniuz was worked out against
    // that version: "nothing newer than 5.0.8" says nothing once this is 5.0.9.
    // So the first run after an upgrade asks again, even inside another version's wait.
    if !by_this("checked_by") {
        return true;
    }
    if waiting {
        return false;
    }
    match time(v, "checked_at") {
        Some(last) => now - last >= every || last > now,
        None => true,
    }
}

/// A failed check doesn't count as a check: try again in an hour.
/// The version that failed is recorded with the wait, so that a version with no answer
/// of its own yet waits too.
fn record_failure(v: &mut Value, now: DateTime<Utc>) {
    v["retry_at"] = json!((now + Duration::hours(1)).to_rfc3339_opts(SecondsFormat::Secs, true));
    v["retry_by"] = json!(env!("CARGO_PKG_VERSION"));
}

/// Ask GitHub for the latest release and record the answer in `update.json`.
/// Blocks for up to 15 seconds, so call it off the UI thread.
pub fn check() -> Result<Option<Available>, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .new_agent();
    let answer: Result<Value, String> = agent
        .get(LATEST_RELEASE)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", &format!("Geniuz/{}", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| e.to_string())
        .and_then(|mut r| r.body_mut().read_json::<Value>().map_err(|e| e.to_string()));
    let mut v = read();
    let now = Utc::now();
    let release = match answer {
        Ok(r) if !r["draft"].as_bool().unwrap_or(false) && !r["prerelease"].as_bool().unwrap_or(false) => r,
        Ok(_) | Err(_) => {
            record_failure(&mut v, now);
            write(&v)?;
            return Err("Couldn't get the latest release from GitHub".to_string());
        }
    };
    let latest = release["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string();
    // The answer must be a release of ours; what Download opens is the "latest" link.
    let from_us = release["html_url"].as_str().unwrap_or("").starts_with(RELEASES_PREFIX);
    let found = (version_newer(&latest, env!("CARGO_PKG_VERSION")) && from_us)
        .then(|| Available { version: latest, url: download_link() });
    let out = json!({
        "checked_at": now.to_rfc3339_opts(SecondsFormat::Secs, true),
        "checked_by": env!("CARGO_PKG_VERSION"),
        "latest": found.as_ref().map(|f| f.version.clone()),
        "url": found.as_ref().map(|f| f.url.clone()),
    });
    write(&out)?;
    Ok(found)
}

/// The link Download should open right now. The installer's own address is
/// used only if it answers: for a few minutes after a release is published its
/// installer may not be uploaded yet, and a release can lack one. Otherwise the
/// latest release's page, which always exists.
pub fn link_to_open(url: &str) -> String {
    let page = format!("{}latest", RELEASES_PREFIX);
    if url == page {
        return page;
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(6)))
        .build()
        .new_agent();
    match agent.head(url).call() {
        Ok(r) if r.status().is_success() => url.to_string(),
        _ => page,
    }
}

/// Open a release link in the browser, without a shell in between. Only the
/// project's own release links are opened.
pub fn open(url: &str) -> Result<(), String> {
    if !url.starts_with(RELEASES_PREFIX) {
        return Err("Not a Geniuz release link".to_string());
    }
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    // A browser started here makes its files with the person's own umask, not Geniuz's.
    let mut opener = std::process::Command::new(program);
    opener.arg(url);
    let mut child = crate::private::as_the_person(&mut opener).spawn().map_err(|e| e.to_string())?;
    // Waited on, so the finished opener doesn't linger as a zombie process.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_by_number() {
        assert!(version_newer("5.0.10", "5.0.9"));
        assert!(version_newer("v5.1", "5.0.3"));
        assert!(!version_newer("5.0.3", "5.0.3"));
        assert!(!version_newer("5.0.2", "5.0.3"));
        assert!(!version_newer("5.0.7-rc.1", "5.0.6"));
    }

    /// Two releases in one day: a PC that had checked that morning offered the
    /// first one's installer all evening, and after installing it said "up to date".
    #[test]
    fn a_days_old_answer_still_downloads_the_newest_and_an_upgrade_asks_again() {
        let now = Utc::now();
        let day = Duration::days(1);
        let stamp = |t: DateTime<Utc>| t.to_rfc3339_opts(SecondsFormat::Secs, true);
        // Recorded by an earlier version, with that release's own installer address.
        let old = json!({
            "checked_at": stamp(now - Duration::hours(3)),
            "latest": "99.0.0",
            "url": "https://github.com/jackccrawford/Geniuz/releases/download/v99.0.0/Geniuz-Setup.exe",
        });
        let found = available_in(&old).expect("still newer than this version");
        assert_eq!(found.url, download_link(), "the link is the latest one, not the recorded one");
        assert!(found.url.contains("/releases/latest"));
        assert!(due_given(&old, day, now), "an answer with no version on it was worked out by another Geniuz");
        let other = json!({ "checked_at": stamp(now - Duration::hours(3)), "checked_by": "0.0.1", "latest": null, "url": null });
        assert!(due_given(&other, day, now), "checked three hours ago, but by another version");
        let mine = json!({ "checked_at": stamp(now - Duration::hours(3)), "checked_by": env!("CARGO_PKG_VERSION"), "latest": null, "url": null });
        assert!(!due_given(&mine, day, now), "this version checked three hours ago");
        // A failed check waits an hour, but not across an upgrade.
        let waiting = |by: &str| json!({ "checked_at": stamp(now - Duration::minutes(5)), "checked_by": by, "retry_at": stamp(now + Duration::minutes(50)) });
        assert!(!due_given(&waiting(env!("CARGO_PKG_VERSION")), day, now), "this version is waiting out a failed check");
        assert!(due_given(&waiting("0.0.1"), day, now), "another version's wait doesn't hold this one back");
        assert!(due_given(&mine, day, now + day), "and is due again a day later");
        // An answer that didn't come from a release of ours offers nothing.
        let elsewhere = json!({ "latest": "99.0.0", "url": "https://example.com/Geniuz-Setup.exe" });
        assert!(available_in(&elsewhere).is_none());
    }

    /// A version that has not yet had an answer of its own (just upgraded, or just
    /// installed) and whose check failed waits its hour too, not the tray's 5 minutes.
    #[test]
    fn a_failed_check_waits_an_hour_before_this_version_has_an_answer() {
        let now = Utc::now();
        let day = Duration::days(1);
        let stamp = |t: DateTime<Utc>| t.to_rfc3339_opts(SecondsFormat::Secs, true);
        let upgraded = json!({ "checked_at": stamp(now - Duration::hours(3)), "checked_by": "0.0.1", "latest": null, "url": null });
        for (what, mut v) in [("after an upgrade", upgraded), ("on a first install", json!({}))] {
            assert!(due_given(&v, day, now), "{what}: due before the first check");
            record_failure(&mut v, now);
            assert!(!due_given(&v, day, now + Duration::minutes(5)), "{what}: the next pass waits: {v}");
            assert!(due_given(&v, day, now + Duration::minutes(61)), "{what}: and asks again after the hour: {v}");
        }
    }

    /// Asks the real GitHub. Run by hand: cargo test --lib update -- --ignored
    #[test]
    #[ignore]
    fn asks_github_and_records_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("GENIUZ_HOME", dir.path());
        let found = check().expect("GitHub answered");
        let recorded: Value = serde_json::from_str(&std::fs::read_to_string(file()).unwrap()).unwrap();
        assert!(time(&recorded, "checked_at").is_some(), "{recorded}");
        assert_eq!(found.is_some(), recorded["latest"].is_string(), "{recorded}");
        let settings = Settings::default();
        assert!(!due(&settings, Utc::now()), "just checked, so not due");
        eprintln!("recorded: {recorded}");
    }
}
