//! Time windows for recall: `--since` / `--until`.
//!
//! Relevance with no date is a popularity contest across all time: a week-old
//! answer loses to months of older neighbours.
//! A window narrows the corpus BEFORE ranking, so every reader — recent,
//! keyword, semantic — answers inside it.
//!
//! Bounds are stored as UTC in SQLite's `YYYY-MM-DD HH:MM:SS` form, the shape
//! of `created_at`. `since` is inclusive, `until` exclusive. A bound given as
//! a date or a zone-less time is read in LOCAL time — that is the clock the
//! results are shown in — and an `until` date means through the end of that
//! day.

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

const SQL_TS: &str = "%Y-%m-%d %H:%M:%S";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Window {
    /// Inclusive lower bound, UTC `YYYY-MM-DD HH:MM:SS`.
    pub since: Option<String>,
    /// Exclusive upper bound, UTC `YYYY-MM-DD HH:MM:SS`.
    pub until: Option<String>,
    /// The bounds as the caller wrote them, for saying what was searched.
    pub since_label: Option<String>,
    pub until_label: Option<String>,
}

impl Window {
    /// No bounds: all of time.
    pub fn all() -> Self {
        Self::default()
    }

    pub fn is_all(&self) -> bool {
        self.since.is_none() && self.until.is_none()
    }

    /// Parse `--since` / `--until` as given on a command line or in a tool call.
    /// Accepts `24h`, `7d`, `2w`, a date (`2026-09-23`), a local time
    /// (`2026-09-23 14:00`), or RFC 3339 (`2026-09-23T14:00:00Z`).
    pub fn parse(since: Option<&str>, until: Option<&str>) -> Result<Self, String> {
        Self::parse_at(since, until, Utc::now())
    }

    /// [`Window::parse`] against a fixed "now", for tests.
    pub fn parse_at(
        since: Option<&str>,
        until: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Self, String> {
        let since = since.map(str::trim).filter(|s| !s.is_empty());
        let until = until.map(str::trim).filter(|s| !s.is_empty());
        let lo = since.map(|s| bound(s, now, false).map_err(|e| format!("--since {e}"))).transpose()?;
        let hi = until.map(|s| bound(s, now, true).map_err(|e| format!("--until {e}"))).transpose()?;
        if let (Some(lo), Some(hi)) = (lo, hi) {
            if lo >= hi {
                return Err(format!(
                    "--since {} is not before --until {}: that window holds nothing",
                    since.unwrap_or_default(),
                    until.unwrap_or_default()
                ));
            }
        }
        Ok(Window {
            since: lo.map(|t| t.format(SQL_TS).to_string()),
            until: hi.map(|t| t.format(SQL_TS).to_string()),
            since_label: since.map(String::from),
            until_label: until.map(String::from),
        })
    }

    /// Whether a stored `created_at` falls inside the window. A timestamp that
    /// cannot be read is outside any bounded window (and inside the unbounded one).
    pub fn contains(&self, created_at: &str) -> bool {
        if self.is_all() {
            return true;
        }
        let Some(ts) = normalize(created_at) else { return false };
        self.since.as_deref().map_or(true, |lo| ts.as_str() >= lo)
            && self.until.as_deref().map_or(true, |hi| ts.as_str() < hi)
    }

    /// A SQL condition on `col` with its parameters, numbered from `first`
    /// (`?first`, `?first+1`). `("1", [])` when unbounded.
    pub fn sql(&self, col: &str, first: usize) -> (String, Vec<String>) {
        let mut parts = Vec::new();
        let mut params = Vec::new();
        if let Some(ref lo) = self.since {
            parts.push(format!("datetime({col}) >= ?{}", first + params.len()));
            params.push(lo.clone());
        }
        if let Some(ref hi) = self.until {
            parts.push(format!("datetime({col}) < ?{}", first + params.len()));
            params.push(hi.clone());
        }
        if parts.is_empty() {
            ("1".to_string(), params)
        } else {
            (parts.join(" AND "), params)
        }
    }

    /// How the window reads to a person: `since 7d`, `2026-09-01 – 2026-09-30`.
    /// Empty when unbounded.
    pub fn describe(&self) -> String {
        match (&self.since_label, &self.until_label) {
            (Some(s), Some(u)) => format!("since {s} until {u}"),
            (Some(s), None) => format!("since {s}"),
            (None, Some(u)) => format!("until {u}"),
            (None, None) => String::new(),
        }
    }
}

/// The closing line of every recall answer: what was searched, so that
/// "nothing found" carries its scope and a short list says how big the pool
/// was (search feature 5). For example
/// `searched: PILOT · 312 memories · since 7d · search "reviewers"`.
pub fn scope_line(folders: Option<&str>, memories: usize, window: &Window, mode: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(s) = folders.filter(|s| !s.is_empty()) {
        parts.push(s.to_string());
    }
    parts.push(format!("{memories} {}", if memories == 1 { "memory" } else { "memories" }));
    parts.push(if window.is_all() { "all time".to_string() } else { window.describe() });
    parts.push(mode.to_string());
    format!("searched: {}", parts.join(" · "))
}

/// One bound as a UTC instant. An `until` that names a day or a minute covers
/// all of it, so the exclusive bound is the start of the next one.
fn bound(raw: &str, now: DateTime<Utc>, is_until: bool) -> Result<DateTime<Utc>, String> {
    if let Some(d) = relative(raw) {
        // A huge offset is an error, not a panic.
        return now.checked_sub_signed(d).ok_or_else(|| format!("`{raw}` reaches before any date there is"));
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(raw) {
        let t = t.with_timezone(&Utc);
        return Ok(if is_until { t + Duration::seconds(1) } else { t });
    }
    if let Ok(d) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        let day = if is_until { d.succ_opt().ok_or("is past the end of the calendar")? } else { d };
        return day_start(&Local, day);
    }
    let norm = raw.replacen('T', " ", 1);
    if let Ok(t) = NaiveDateTime::parse_from_str(&norm, "%Y-%m-%d %H:%M:%S") {
        return local(t).map(|t| if is_until { t + Duration::seconds(1) } else { t });
    }
    if let Ok(t) = NaiveDateTime::parse_from_str(&norm, "%Y-%m-%d %H:%M") {
        return local(t).map(|t| if is_until { t + Duration::minutes(1) } else { t });
    }
    Err(format!(
        "`{raw}`: expected 24h, 7d, 2w, a date (2026-09-23), a time (2026-09-23 14:00) or RFC 3339"
    ))
}

/// `24h`, `7d`, `2w`.
fn relative(raw: &str) -> Option<Duration> {
    // Split before the last character, not the last byte: input can end in any
    // character, and a byte index inside one panics.
    let (cut, _) = raw.char_indices().last()?;
    let (n, unit) = raw.split_at(cut);
    // Digits only: "+3d" or " 3d" is not a relative time.
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = n.parse().ok()?;
    match unit {
        "h" => Duration::try_hours(n),
        "d" => Duration::try_days(n),
        "w" => Duration::try_weeks(n),
        _ => None,
    }
}

fn local(t: NaiveDateTime) -> Result<DateTime<Utc>, String> {
    // Where the clocks go back, a time happens twice: take the earlier reading.
    // A time the clocks skip never happened, and is refused; some zone data
    // reads the very moment they jump on the old clock, and some does not.
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| format!("`{t}` does not exist in local time"))
}

/// The first instant of a local day. Where the clocks go forward at midnight,
/// the day starts when they change: the first minute it has. Zone data differs
/// on whether midnight itself reads as that moment, so it is looked for, not
/// assumed.
fn day_start<Tz: TimeZone>(tz: &Tz, d: NaiveDate) -> Result<DateTime<Utc>, String> {
    let midnight = d.and_hms_opt(0, 0, 0).unwrap();
    // A whole day can be skipped, so look as far as the next midnight.
    (0..=24 * 60)
        .find_map(|m| tz.from_local_datetime(&(midnight + Duration::minutes(m))).earliest())
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| format!("`{midnight}` does not exist in local time"))
}

/// A stored `created_at` in the window's form, whatever shape it was written in.
fn normalize(created_at: &str) -> Option<String> {
    let s = created_at.trim();
    if let Ok(t) = NaiveDateTime::parse_from_str(s, SQL_TS) {
        return Some(t.format(SQL_TS).to_string());
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&Utc).format(SQL_TS).to_string());
    }
    NaiveDateTime::parse_from_str(&s.replacen('T', " ", 1), SQL_TS)
        .ok()
        .map(|t| t.format(SQL_TS).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 9, 30, 12, 0, 0).unwrap()
    }

    #[test]
    fn relative_bounds_count_back_from_now() {
        let w = Window::parse_at(Some("7d"), Some("24h"), now()).unwrap();
        assert_eq!(w.since.as_deref(), Some("2026-09-23 12:00:00"));
        assert_eq!(w.until.as_deref(), Some("2026-09-29 12:00:00"));
        assert_eq!(Window::parse_at(Some("2w"), None, now()).unwrap().since.as_deref(), Some("2026-09-16 12:00:00"));
    }

    #[test]
    fn rfc3339_until_is_inclusive_to_the_second() {
        let w = Window::parse_at(None, Some("2026-09-30T10:00:00Z"), now()).unwrap();
        assert!(w.contains("2026-09-30 10:00:00"));
        assert!(!w.contains("2026-09-30 10:00:01"));
    }

    #[test]
    fn a_local_until_includes_the_minute_or_second_it_names() {
        let at = |h, m, s| Local.with_ymd_and_hms(2026, 9, 30, h, m, s).unwrap().with_timezone(&Utc).format(SQL_TS).to_string();
        let w = Window::parse_at(None, Some("2026-09-30 10:00"), now()).unwrap();
        assert!(w.contains(&at(10, 0, 59)));
        assert!(!w.contains(&at(10, 1, 0)));
        let w = Window::parse_at(None, Some("2026-09-30 10:00:00"), now()).unwrap();
        assert!(w.contains(&at(10, 0, 0)));
        assert!(!w.contains(&at(10, 0, 1)));
    }

    #[test]
    fn a_date_is_a_local_day_and_until_covers_all_of_it() {
        let w = Window::parse_at(Some("2026-09-23"), Some("2026-09-23"), now()).unwrap();
        let start = Local.with_ymd_and_hms(2026, 9, 23, 0, 0, 0).unwrap().with_timezone(&Utc);
        let last = Local.with_ymd_and_hms(2026, 9, 23, 23, 59, 59).unwrap().with_timezone(&Utc);
        assert!(w.contains(&start.format(SQL_TS).to_string()));
        assert!(w.contains(&last.format(SQL_TS).to_string()));
        assert!(!w.contains(&(start - Duration::seconds(1)).format(SQL_TS).to_string()));
        assert!(!w.contains(&(last + Duration::seconds(1)).format(SQL_TS).to_string()));
    }

    /// A zone whose clocks go from -04:00 to -03:00 at midnight on 2038-09-05,
    /// as Santiago's do. `MIDNIGHT_READS_OLD` says whether midnight itself
    /// reads as the moment of the change, as zone files that list the change
    /// have it, or is skipped with the rest of the hour, as the rule for years
    /// past a file's last listed change has it.
    #[derive(Clone)]
    struct SkipsMidnight<const MIDNIGHT_READS_OLD: bool>;

    impl<const M: bool> TimeZone for SkipsMidnight<M> {
        type Offset = chrono::FixedOffset;
        fn from_offset(_: &Self::Offset) -> Self {
            SkipsMidnight
        }
        fn offset_from_local_date(&self, local: &NaiveDate) -> chrono::MappedLocalTime<Self::Offset> {
            self.offset_from_local_datetime(&local.and_hms_opt(0, 0, 0).unwrap())
        }
        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> chrono::MappedLocalTime<Self::Offset> {
            let change = NaiveDate::from_ymd_opt(2038, 9, 5).unwrap().and_hms_opt(0, 0, 0).unwrap();
            if *local < change || (M && *local == change) {
                chrono::MappedLocalTime::Single(chrono::FixedOffset::west_opt(4 * 3600).unwrap())
            } else if *local < change + Duration::hours(1) {
                chrono::MappedLocalTime::None
            } else {
                chrono::MappedLocalTime::Single(chrono::FixedOffset::west_opt(3 * 3600).unwrap())
            }
        }
        fn offset_from_utc_date(&self, utc: &NaiveDate) -> Self::Offset {
            self.offset_from_utc_datetime(&utc.and_hms_opt(0, 0, 0).unwrap())
        }
        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
            let change = NaiveDate::from_ymd_opt(2038, 9, 5).unwrap().and_hms_opt(4, 0, 0).unwrap();
            chrono::FixedOffset::west_opt(if *utc < change { 4 * 3600 } else { 3 * 3600 }).unwrap()
        }
    }

    #[test]
    fn a_day_whose_midnight_is_skipped_starts_when_the_clocks_change() {
        let day = NaiveDate::from_ymd_opt(2038, 9, 5).unwrap();
        let change = Utc.with_ymd_and_hms(2038, 9, 5, 4, 0, 0).unwrap();
        assert_eq!(day_start(&SkipsMidnight::<true>, day), Ok(change));
        assert_eq!(day_start(&SkipsMidnight::<false>, day), Ok(change));
        // An ordinary day starts at its midnight.
        let before = NaiveDate::from_ymd_opt(2038, 9, 4).unwrap();
        assert_eq!(day_start(&SkipsMidnight::<false>, before), Ok(Utc.with_ymd_and_hms(2038, 9, 4, 4, 0, 0).unwrap()));
    }

    #[test]
    fn stored_timestamps_in_other_shapes_still_compare() {
        let w = Window::parse_at(Some("2026-09-30T00:00:00Z"), None, now()).unwrap();
        assert!(w.contains("2026-09-30T08:00:00Z"));
        assert!(w.contains("2026-09-30T08:00:00"));
        assert!(!w.contains("2026-09-29T23:59:59Z"));
        assert!(!w.contains("not a time"));
        assert!(Window::all().contains("not a time"));
    }

    #[test]
    fn an_empty_or_backwards_window_is_refused_with_its_reason() {
        let e = Window::parse_at(Some("1d"), Some("7d"), now()).unwrap_err();
        assert!(e.contains("holds nothing"), "{e}");
        let e = Window::parse_at(Some("last tuesday"), None, now()).unwrap_err();
        assert!(e.starts_with("--since `last tuesday`"), "{e}");
    }

    #[test]
    fn the_scope_line_names_pool_window_and_mode() {
        let w = Window::parse_at(Some("7d"), None, now()).unwrap();
        assert_eq!(
            scope_line(Some("PILOT"), 312, &w, "search \"reviewers\""),
            "searched: PILOT · 312 memories · since 7d · search \"reviewers\""
        );
        assert_eq!(scope_line(None, 1, &Window::all(), "recent"), "searched: 1 memory · all time · recent");
    }

    #[test]
    fn sql_numbers_its_parameters_from_the_given_slot() {
        let w = Window::parse_at(Some("7d"), Some("1d"), now()).unwrap();
        let (cond, params) = w.sql("m.created_at", 3);
        assert_eq!(cond, "datetime(m.created_at) >= ?3 AND datetime(m.created_at) < ?4");
        assert_eq!(params.len(), 2);
        assert_eq!(Window::all().sql("created_at", 1), ("1".to_string(), vec![]));
    }
}
