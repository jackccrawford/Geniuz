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

    /// The bounds applied, as RFC 3339 in universal time: from (inclusive) and before
    /// (exclusive). None where there is no bound.
    pub fn applied_utc(&self) -> (Option<String>, Option<String>) {
        (self.since.as_deref().and_then(utc_rfc3339), self.until.as_deref().and_then(utc_rfc3339))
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

/// A stored `created_at`, or a bound of a window, as RFC 3339 in universal time,
/// `2026-12-09T03:14:07Z`, which `--since` and `--until` take back as it is. A stored
/// time with no zone is universal time, as Geniuz writes it. A fraction of a second is
/// kept. None when the text can't be read as a time: it is never guessed at. None too
/// for a time the window's SQL can't read (see [`sqlite_reads`]), since that window
/// would never find the memory by it.
pub fn utc_rfc3339(stored: &str) -> Option<String> {
    stored_utc(stored).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
}

/// Whether SQLite's datetime(), which every window's SQL reads a stored time with,
/// reads this shape: `YYYY-MM-DD`, a space or `T`, `HH:MM:SS`, an optional fraction,
/// an optional `Z` or offset of at most 14 hours, every field with all its digits and
/// nothing before it. Chrono is more forgiving (`2026-12-9`, a leading space, a leap
/// second, `+0200`), and SQLite gives NULL for those.
fn sqlite_reads(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !(b.len() >= 19 && digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10)
        && matches!(b[10], b' ' | b'T') && digits(11..13) && b[13] == b':' && digits(14..16)
        && b[16] == b':' && digits(17..19) && b[17] <= b'5')
    {
        return false;
    }
    let mut rest = &b[19..];
    if let Some(after) = rest.strip_prefix(b".") {
        let n = after.iter().take_while(|d| d.is_ascii_digit()).count();
        if n == 0 {
            return false;
        }
        rest = &after[n..];
    }
    match rest {
        [] | [b'Z' | b'z'] => true,
        [b'+' | b'-', h1, h0, b':', m1, m0] => {
            [h1, h0, m1, m0].iter().all(|d| d.is_ascii_digit()) && (h1 - b'0') * 10 + (h0 - b'0') <= 14 && *m1 <= b'5'
        }
        _ => false,
    }
}

/// A stored `created_at` as an instant: see [`utc_rfc3339`].
pub fn stored_utc(stored: &str) -> Option<DateTime<Utc>> {
    // SQLite allows spaces after a time, not before it.
    let s = stored.trim_end();
    if !sqlite_reads(s) {
        return None;
    }
    let naive = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f").map(|t| t.and_utc());
    naive(s)
        .or_else(|_| DateTime::parse_from_rfc3339(s).map(|t| t.with_timezone(&Utc)))
        .or_else(|_| naive(&s.replacen('T', " ", 1)))
        .ok()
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
    fn a_stored_time_in_universal_time_goes_back_into_the_window_that_finds_it() {
        assert_eq!(utc_rfc3339("2026-12-09 03:14:07").as_deref(), Some("2026-12-09T03:14:07Z"));
        assert_eq!(utc_rfc3339("2026-12-09T03:14:07").as_deref(), Some("2026-12-09T03:14:07Z"));
        assert_eq!(utc_rfc3339("2026-12-09T03:14:07+02:00").as_deref(), Some("2026-12-09T01:14:07Z"));
        assert_eq!(utc_rfc3339("2026-12-09 03:14:07.250").as_deref(), Some("2026-12-09T03:14:07.250Z"));
        for unreadable in ["", "yesterday", "2026-12-09", "2026-12-09 03:14"] {
            assert_eq!(utc_rfc3339(unreadable), None, "{unreadable}");
        }
        for stored in ["2026-12-09 03:14:07", "2026-12-09T03:14:07", "2026-12-09T05:14:07+02:00"] {
            let at = utc_rfc3339(stored).unwrap();
            assert!(Window::parse_at(Some(&at), None, now()).unwrap().contains(stored), "--since {at}");
            assert!(Window::parse_at(None, Some(&at), now()).unwrap().contains(stored), "--until {at}");
        }
    }

    /// A time is given only when the window's own SQL reads it: whatever `created_utc`
    /// says goes back into `--since` and `--until` and finds the memory in SQLite.
    /// Shapes another program might write, read here by SQLite itself.
    #[test]
    fn a_time_is_given_only_when_the_windows_sql_finds_it_by_that_time() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let samples = [
            "2026-12-09 03:14:07", "2026-12-09T03:14:07", "2026-12-09T03:14:07Z", "2026-12-09T03:14:07z",
            "2026-12-09T05:14:07+02:00", "2026-12-09T03:14:07-00:00", "2026-12-09 03:14:07.250",
            "2026-12-09T03:14:07.123456789Z", "2026-12-09 03:14:07 ", "2026-12-09T03:14:07+14:30",
            // Fields without their leading zero, and spaces where SQLite wants a digit.
            "2026-12-9 03:14:07", "2026-12-09 3:14:07", "2026-12-09 03:4:07", "2026-12-09 03:14:7",
            "2026-1-09 03:14:07", " 2026-12-09 03:14:07", "2026-12-09  3:14:07", "2026-12- 9 03:14:07",
            // A leap second, an offset SQLite doesn't take, a year in another form.
            "2026-12-09 03:14:60", "2026-12-09T03:14:07+0200", "2026-12-09T03:14:07+15:00",
            "+2026-12-09 03:14:07", "02026-12-09 03:14:07", "2026-12-09t03:14:07", "2026-12-09 03:14:07.",
        ];
        // Geniuz's own shape and those SQLite reads too are given; the rest are not.
        for (i, stored) in samples.iter().enumerate() {
            assert_eq!(utc_rfc3339(stored).is_some(), i < 10, "{stored:?}");
        }
        for stored in samples {
            let Some(at) = utc_rfc3339(stored) else { continue };
            for w in [Window::parse_at(Some(&at), None, now()).unwrap(), Window::parse_at(None, Some(&at), now()).unwrap()] {
                let (cond, params) = w.sql("?2", 1);
                let found: bool = conn
                    .query_row(&format!("SELECT coalesce({cond}, 0)"), rusqlite::params![params[0], stored], |r| r.get(0))
                    .unwrap_or_else(|e| panic!("{stored:?}: {e}"));
                assert!(found, "{stored:?} gives created_utc {at}, and the window from it leaves it out");
            }
        }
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
