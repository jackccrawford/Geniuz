//! Whether the search model's engine can run on this computer.
//!
//! Search by meaning runs a language model through ONNX Runtime, a library tuned
//! closely to the processor it finds. On a processor it doesn't expect, that library
//! can stop the whole program while it starts, with no error to catch: on a Raspberry
//! Pi 3 one build fails a bounds check and another meets an instruction the chip lacks
//! (found 4 Dec 2026). Geniuz must not be taken down by that. So the engine is never
//! started in this process until a throwaway copy of the program has started it,
//! run the model once, and lived. What that check found is written down beside the
//! model (in the data directory, where the models folder can't be written to), and
//! asked again only when the program or the engine's library changes.
//!
//! Where the engine can't run, keeping, recent and word search work as before, and
//! `create_backend` says once why the built-in model is unavailable.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Set in the throwaway copy. It tells that copy to run the check and exit, and
/// tells the check itself not to ask for another.
const ASKED: &str = "GENIUZ_ENGINE_CHECK";
/// What the copy prints when the model ran. A program that doesn't know about the
/// check would exit without it, and must not be taken for a pass.
const RAN: &str = "geniuz-engine-ran";
/// What the copy prints when its engine started and there was no model yet to run:
/// asked before the model is fetched, so a computer that can't run the engine doesn't
/// download it first.
const STARTED: &str = "geniuz-engine-started";
/// What the copy prints before an ordinary error, one Geniuz reported itself.
const SAID: &str = "geniuz-engine-said: ";
/// Long enough for a slow card to read the model; a healthy check takes under a second.
const PATIENCE: Duration = Duration::from_secs(300);
/// After a check that ran out of patience, how long before another is tried. Without
/// this, an engine that hangs would cost every keep the whole of `PATIENCE`.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// One check at a time in a process: a second caller waits for the first one's answer.
static CHECKING: Mutex<()> = Mutex::new(());
/// Tells apart the output files of checks started by one process.
static CHECKS_STARTED: AtomicU32 = AtomicU32::new(0);

/// What the check found.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    Works,
    /// The engine can't run here. The text is for the person.
    Fails(String),
}

/// What a note says: what a check found, or that a check at this time (seconds since
/// 1970) settled nothing, why, and that another shouldn't be tried yet.
#[derive(Debug, Clone, PartialEq)]
enum Noted {
    Found(Found),
    NotNow { at: u64, why: String },
    /// The engine started, before there was a model to run: the model may be fetched.
    Starts,
}

/// What a finished copy means.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Verdict {
    /// The model ran.
    Works,
    /// The engine started; there was no model yet to run.
    Starts,
    /// The engine can't run on this computer: remembered until the program, the engine
    /// or the processor changes.
    Fails(String),
    /// Something went wrong that another day might not: remembered for a day.
    NotNow(String),
    /// Nothing was learned and nothing is remembered.
    Nothing,
}

const TOO_LONG: &str = "The built-in search model couldn't be checked on this computer: starting its engine took too long. Geniuz will try again in a day.";

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Whether a check that settled nothing at `at` still holds off the next one.
fn still_waiting(at: u64) -> bool {
    now().saturating_sub(at) < TRY_AGAIN_AFTER.as_secs()
}

/// How the throwaway copy ended.
#[derive(Debug, PartialEq)]
pub(crate) enum Ended {
    /// It exited 0. `ran` is whether it printed the mark.
    Clean { ran: bool },
    /// It exited 0 having started the engine, with no model yet to run.
    Started,
    /// It reported an error of its own and exited.
    Said(String),
    /// It exited with another code, printing this last.
    Code(i32, String),
    /// The system stopped it (Unix: the signal's number), printing this last. On Windows
    /// a stopped program ends with a code instead, so this is never made there.
    #[cfg_attr(not(unix), allow(dead_code))]
    Stopped(i32, String),
    /// It was still going when patience ran out.
    TooLong,
    /// It couldn't be started.
    NotStarted(String),
}

/// Called first thing by every program that can load the model. In the throwaway
/// copy this runs the check and never returns; everywhere else it does nothing.
pub fn answer_check_if_asked() {
    if std::env::var(ASKED).ok().as_deref() != Some("1") {
        return;
    }
    // Windows, by default, holds a crashed program open while it gathers a report and may
    // show "has stopped working". The copy exists to crash if the engine can't run: it
    // must die at once with its code, or the check would wait out its whole patience.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX};
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
    // If the program that asked has gone (a window closed mid-check), nobody is left to
    // end a copy whose engine hangs. It ends itself a little after patience runs out.
    std::thread::spawn(|| {
        std::thread::sleep(PATIENCE + Duration::from_secs(30));
        std::process::exit(4);
    });
    match crate::embedding::run_model_once() {
        Ok(ran) => {
            println!("{}", if ran { RAN } else { STARTED });
            std::process::exit(0);
        }
        Err(e) => {
            println!("{}{}", SAID, e.replace('\n', " "));
            std::process::exit(3);
        }
    }
}

/// Whether the engine may be started in this process. `Err` carries what to tell
/// the person. The first failing check also explains itself on stderr, once.
pub fn ready(models_dir: &Path) -> Result<(), String> {
    check(models_dir, false)
}

/// Whether the model may be fetched: asked before it is downloaded, with the same
/// check run before there is a model to run. Only an engine that has started here
/// lets the download go ahead; a check that learns nothing lets it go ahead as before.
pub fn starts(models_dir: &Path) -> Result<(), String> {
    check(models_dir, true)
}

fn check(models_dir: &Path, before_model: bool) -> Result<(), String> {
    // The copy is the one finding out. Under `cargo test` this program is the test
    // runner, which has no check to answer and would run every test again as the copy.
    if cfg!(test) || std::env::var(ASKED).ok().as_deref() == Some("1") {
        return Ok(());
    }
    // One check at a time: a second caller in this process waits here, then reads the
    // note the first one wrote. (A poisoned lock only means a caller panicked; go on.)
    let _one_at_a_time = CHECKING.lock().unwrap_or_else(|e| e.into_inner());
    check_here(models_dir, &crate::data_dir(), &fingerprint(), before_model, |dir| {
        let exe = std::env::current_exe().map_err(|e| format!("Couldn't find this program to check the search engine: {}", e))?;
        Ok(run_copy(&exe, dir, PATIENCE))
    })
}

/// The check itself, for this program (`who`). `run` starts the copy, its output kept in
/// the directory it is given. `own` is this user's own data directory: where the copy's
/// output and the note go when they can't be put beside the model, as in a models
/// folder someone else set up. A note written nowhere would have every keep check again.
fn check_here(
    models_dir: &Path, own: &Path, who: &str, before_model: bool,
    run: impl Fn(&Path) -> Result<Ended, String>,
) -> Result<(), String> {
    let elsewhere = own != models_dir;
    let note = |noted: &Noted| {
        if !write_note(&note_path(models_dir), who, noted) && elsewhere {
            write_note(&note_path(own), who, noted);
        }
    };
    match read_notes(models_dir, own, who) {
        Some(Noted::Found(Found::Works)) => return Ok(()),
        Some(Noted::Starts) if before_model => return Ok(()),
        Some(Noted::Found(Found::Fails(why))) => return Err(why),
        Some(Noted::NotNow { at, why }) if still_waiting(at) => return Err(why),
        _ => {}
    }
    let mut ended = run(models_dir)?;
    if matches!(ended, Ended::NotStarted(_)) && elsewhere {
        ended = run(own)?;
    }
    let not_started = match &ended {
        Ended::NotStarted(e) => format!("The built-in search model couldn't be checked: {}. It will be tried again next time.", e.trim_end_matches('.')),
        _ => NOT_CHECKED.to_string(),
    };
    match judge(ended) {
        Verdict::Works => {
            note(&Noted::Found(Found::Works));
            Ok(())
        }
        Verdict::Starts => {
            note(&Noted::Starts);
            if before_model { Ok(()) } else { Err(NOT_CHECKED.to_string()) }
        }
        Verdict::Fails(why) => {
            note(&Noted::Found(Found::Fails(why.clone())));
            eprintln!("[geniuz] {}", why);
            eprintln!("[geniuz] Keeping, recent memories and word search work as before. Geniuz will check again when it, its engine or this computer's processor changes.");
            Err(why)
        }
        // Not a verdict on this computer, but not something to repeat on every keep.
        Verdict::NotNow(why) => {
            note(&Noted::NotNow { at: now(), why: why.clone() });
            eprintln!("[geniuz] {}", why);
            eprintln!("[geniuz] Keeping, recent memories and word search work as before.");
            Err(why)
        }
        // Nothing learned and nothing written: the next use asks again. Before the
        // model is fetched that is no reason to hold the download back.
        Verdict::Nothing if before_model => Ok(()),
        Verdict::Nothing => Err(not_started),
    }
}

const NOT_CHECKED: &str = "The built-in search model couldn't be checked just now; it will be tried again next time.";

/// What a check found, in a line for `geniuz status`. `None` before any check.
pub fn status_line(models_dir: &Path) -> Option<String> {
    match read_notes(models_dir, &crate::data_dir(), &fingerprint())? {
        Noted::Found(Found::Works) => None,
        Noted::Found(Found::Fails(why)) => Some(why),
        Noted::NotNow { at, why } if still_waiting(at) => Some(why),
        Noted::NotNow { .. } | Noted::Starts => None,
    }
}

/// Where this program's answer is written. Each program has its own note: the helper
/// and the command-line program are separate files, each with its own answer, and one
/// shared note had each of them overwriting the other's and checking again every time.
fn note_path(models_dir: &Path) -> PathBuf {
    let name = std::env::current_exe().ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "geniuz".to_string());
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    models_dir.join(format!("engine-{}.checked", safe))
}

/// Turn how the copy ended into what it means here.
///
/// Only an engine the processor refuses is remembered as "can't run": an instruction it
/// lacks, an abort, a memory fault. Those don't change until the hardware or the engine
/// does. An error Geniuz reported itself, or the system ending the copy (as it does
/// when memory runs short), may not happen tomorrow, so it holds for a day.
pub(crate) fn judge(ended: Ended) -> Verdict {
    const CANT: &str = "The built-in search model can't run on this computer";
    const NOT_NOW: &str = "The built-in search model couldn't start on this computer just now";
    let with = |last: &str| if last.is_empty() { String::new() } else { format!(" It said: {}", last) };
    match ended {
        Ended::Clean { ran: true } => Verdict::Works,
        // A program without the check started instead (an older helper, say): no verdict.
        Ended::Clean { ran: false } => Verdict::Nothing,
        Ended::Started => Verdict::Starts,
        Ended::Said(e) => Verdict::NotNow(format!("{}: {}. Geniuz will try again in a day.", NOT_NOW, e.trim_end_matches('.'))),
        // 9 and 15 are the system or a person ending it, not the processor refusing it.
        Ended::Stopped(signal @ (9 | 15), _) => Verdict::NotNow(format!(
            "{}: {}. Geniuz will try again in a day.", NOT_NOW, signal_name(signal)
        )),
        Ended::Stopped(signal, last) => Verdict::Fails(format!(
            "{}: its engine stopped while starting ({}).{}", CANT, signal_name(signal), with(&last)
        )),
        Ended::Code(code, last) => Verdict::Fails(format!(
            "{}: its engine stopped while starting ({}).{}", CANT, code_name(code), with(&last)
        )),
        Ended::TooLong => Verdict::NotNow(TOO_LONG.to_string()),
        Ended::NotStarted(_) => Verdict::Nothing,
    }
}

/// Windows reports a stopped program as an exit code; the common ones are named.
fn code_name(code: i32) -> String {
    match code as u32 {
        0xC000_001D => "an instruction this processor doesn't have".to_string(),
        0xC000_0005 => "a memory fault".to_string(),
        0xC000_0409 | 0xC000_0374 => "it aborted".to_string(),
        _ => format!("exit code {:#x}", code),
    }
}

fn signal_name(signal: i32) -> String {
    match signal {
        4 => "an instruction this processor doesn't have".to_string(),
        6 => "it aborted".to_string(),
        7 | 11 => "a memory fault".to_string(),
        9 => "the system ended its engine, likely for lack of memory".to_string(),
        15 => "its engine was asked to stop".to_string(),
        n => format!("signal {}", n),
    }
}

/// Start `program` as the throwaway copy and wait for it. Its output goes to two
/// files beside the model, so a talkative engine can't fill a pipe and hang it.
pub(crate) fn run_copy(program: &Path, models_dir: &Path, patience: Duration) -> Ended {
    run_as_copy(Command::new(program), models_dir, patience)
}

pub(crate) fn run_as_copy(mut command: Command, models_dir: &Path, patience: Duration) -> Ended {
    let tag = format!("{}-{}", std::process::id(), CHECKS_STARTED.fetch_add(1, Ordering::Relaxed));
    let out_path = models_dir.join(format!("engine.check.{}.out", tag));
    let err_path = models_dir.join(format!("engine.check.{}.err", tag));
    // A console program started by a parent with no console gets a new, visible one on
    // Windows. The copy's output goes to files; it needs no window.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let open = |p: &Path| fresh_file(p).map_err(|e| format!("{}: {}", p.display(), e));
    let (out, err) = match (open(&out_path), open(&err_path)) {
        (Ok(o), Ok(e)) => (o, e),
        (Err(e), _) | (_, Err(e)) => return Ended::NotStarted(e),
    };
    let started = command
        .env(ASKED, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err))
        .spawn();
    let mut child = match started {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
            return Ended::NotStarted(e.to_string());
        }
    };
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if begun.elapsed() >= patience => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => break None,
        }
    };
    let printed = std::fs::read_to_string(&out_path).unwrap_or_default();
    let complained = std::fs::read_to_string(&err_path).unwrap_or_default();
    let _ = std::fs::remove_file(&out_path);
    let _ = std::fs::remove_file(&err_path);
    let Some(status) = status else { return Ended::TooLong };

    if let Some(said) = printed.lines().find_map(|l| l.strip_prefix(SAID)) {
        return Ended::Said(said.trim().to_string());
    }
    if status.success() {
        let ran = printed.lines().any(|l| l.trim() == RAN);
        if !ran && printed.lines().any(|l| l.trim() == STARTED) {
            return Ended::Started;
        }
        return Ended::Clean { ran };
    }
    let last = last_line(&complained);
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return Ended::Stopped(signal, last);
        }
    }
    Ended::Code(status.code().unwrap_or(-1), last)
}

/// The last thing the copy wrote, kept short: it goes into a note and a message.
fn last_line(text: &str) -> String {
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut short: String = line.chars().take(160).collect();
    if line.chars().count() > 160 {
        short.push('…');
    }
    short
}

/// What a check's answer holds for: this program, this engine library, this kind of
/// computer. Any of them changing asks the question again.
fn fingerprint() -> String {
    let exe = std::env::current_exe().ok();
    format!(
        "v2 {} {} cpu={} program={} engine={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        cpu(),
        exe.as_deref().map(stamp).unwrap_or_else(|| "unknown".to_string()),
        library().as_deref().map(stamp).unwrap_or_else(|| "built-in".to_string()),
    )
}

/// The processor, as far as it can be told apart cheaply. The same program and engine
/// work on a Raspberry Pi 5 and not on a Pi 3, and a card or a home directory moves
/// between computers: an answer found on one must not be trusted on the other.
fn cpu() -> String {
    let told = cpu_told();
    if told.is_empty() {
        return "unknown".to_string();
    }
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(told.as_bytes());
    hash.iter().take(8).map(|b| format!("{:02x}", b)).collect()
}

/// Intel and AMD processors, on every system: asked of the processor itself. Its maker,
/// its family, model and stepping, and the feature words the engine cares about (AVX2
/// among them). Never the environment: on Windows `PROCESSOR_IDENTIFIER` says the same,
/// but a program started by a launcher that passes on only some variables (Claude
/// Desktop starting `geniuz mcp serve`, a scheduled task) doesn't have it, and the
/// answer then changed with whoever started the program, each undoing the other's note.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn cpu_told() -> String {
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::{__cpuid, __cpuid_count};
    #[cfg(target_arch = "x86")]
    use std::arch::x86::{__cpuid, __cpuid_count};
    #[allow(unused_unsafe)]
    unsafe {
        let l0 = __cpuid(0);
        let mut maker = Vec::with_capacity(12);
        for word in [l0.ebx, l0.edx, l0.ecx] {
            maker.extend_from_slice(&word.to_le_bytes());
        }
        let l1 = __cpuid(1);
        let (b7, c7) = if l0.eax >= 7 { let l7 = __cpuid_count(7, 0); (l7.ebx, l7.ecx) } else { (0, 0) };
        format!("{} {:08x} {:08x} {:08x} {:08x} {:08x}", String::from_utf8_lossy(&maker), l1.eax, l1.ecx, l1.edx, b7, c7)
    }
}

/// Linux on other processors (ARM): the lines of /proc/cpuinfo that name the processor
/// and what it can do. The kernel writes that file; the environment has no part in it.
#[cfg(all(target_os = "linux", not(any(target_arch = "x86_64", target_arch = "x86"))))]
fn cpu_told() -> String {
    let text = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let mut seen = std::collections::BTreeSet::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let key = key.trim();
        if matches!(key, "CPU implementer" | "CPU architecture" | "CPU variant" | "CPU part" | "Features" | "Model") {
            seen.insert(format!("{}={}", key, value.trim()));
        }
    }
    seen.into_iter().collect::<Vec<_>>().join(";")
}

/// Mac on Apple silicon: the processor's name, as the system reports it.
#[cfg(all(target_os = "macos", not(any(target_arch = "x86_64", target_arch = "x86"))))]
fn cpu_told() -> String {
    let mut buf = [0u8; 256];
    let mut len = buf.len();
    let name = b"machdep.cpu.brand_string\0";
    let got = unsafe {
        libc::sysctlbyname(name.as_ptr().cast(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0)
    };
    if got != 0 {
        return String::new();
    }
    String::from_utf8_lossy(&buf[..len.min(buf.len())]).trim_end_matches('\0').trim().to_string()
}

/// Anything else (Windows on ARM, which Geniuz is not built for today): not told apart.
#[cfg(not(any(
    target_arch = "x86_64", target_arch = "x86",
    all(target_os = "linux", not(any(target_arch = "x86_64", target_arch = "x86"))),
    all(target_os = "macos", not(any(target_arch = "x86_64", target_arch = "x86"))),
)))]
fn cpu_told() -> String {
    String::new()
}

/// A file's path, size and time of last change: enough to notice it was replaced.
fn stamp(path: &Path) -> String {
    let (len, changed) = std::fs::metadata(path)
        .map(|m| {
            let t = m.modified().ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| format!("{}.{:09}", d.as_secs(), d.subsec_nanos()))
                .unwrap_or_default();
            (m.len(), t)
        })
        .unwrap_or((0, String::new()));
    format!("{}:{}:{}", path.display(), len, changed)
}

/// The engine's library, where Geniuz loads it from a file of its own (Linux).
/// On Mac and Windows the engine is part of the program and this is `None`.
pub fn library() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        linux::library()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod linux {
    use std::path::{Path, PathBuf};

    /// The names the library is shipped under, most exact first.
    const NAMES: [&str; 3] = ["libonnxruntime.so.1.22.0", "libonnxruntime.so.1", "libonnxruntime.so"];

    /// The directories Geniuz looks in, relative to the running program: beside it (the
    /// download, unpacked as it comes), in `../lib/geniuz` (the packages), in `../lib`
    /// (the download arranged as bin and lib, and the AppImage), then `/usr/lib/geniuz`.
    ///
    /// `../lib` is skipped when it is one of the system's own library directories, as
    /// it is for a program installed in `/usr/bin` or `/usr/local/bin`: a distribution's
    /// own `libonnxruntime.so` lives there, and Geniuz must not pick that up by name.
    pub(crate) fn places(exe: Option<&Path>) -> Vec<PathBuf> {
        const SYSTEM: [&str; 4] = ["/", "/usr", "/usr/local", "/opt"];
        let mut dirs = Vec::new();
        if let Some(dir) = exe.and_then(Path::parent) {
            dirs.push(dir.to_path_buf());
            if let Some(up) = dir.parent() {
                dirs.push(up.join("lib").join("geniuz"));
                if !SYSTEM.iter().any(|s| up == Path::new(s)) {
                    dirs.push(up.join("lib"));
                }
            }
        }
        let packaged = PathBuf::from("/usr/lib/geniuz");
        if !dirs.contains(&packaged) {
            dirs.push(packaged);
        }
        dirs
    }

    /// `GENIUZ_ENGINE_LIB` names the file outright; otherwise the first of `NAMES`
    /// found in `places`. A library elsewhere on the system is never picked up by
    /// name: Geniuz runs the engine it was shipped with or one the person chose.
    /// The variable wins over every place searched, the one beside the program included.
    pub(crate) fn library() -> Option<PathBuf> {
        if let Ok(chosen) = std::env::var("GENIUZ_ENGINE_LIB") {
            if !chosen.is_empty() {
                return Some(PathBuf::from(chosen));
            }
        }
        let exe = std::env::current_exe().ok().map(|p| p.canonicalize().unwrap_or(p));
        for dir in places(exe.as_deref()) {
            for name in NAMES {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

/// What this program's note says: beside the model, or, where none there settles it, in
/// this user's own data directory (see `check_here`).
fn read_notes(models_dir: &Path, own: &Path, who: &str) -> Option<Noted> {
    let beside = read_note(&note_path(models_dir), who);
    match beside {
        None | Some(Noted::Starts) if own != models_dir => read_note(&note_path(own), who).or(beside),
        _ => beside,
    }
}

fn read_note(note: &Path, who: &str) -> Option<Noted> {
    let text = std::fs::read_to_string(note).ok()?;
    let mut lines = text.lines();
    if lines.next()? != who {
        return None;
    }
    let verdict = lines.next()?;
    if verdict == "works" {
        Some(Noted::Found(Found::Works))
    } else if verdict == "starts" {
        Some(Noted::Starts)
    } else if let Some(why) = verdict.strip_prefix("fails: ") {
        Some(Noted::Found(Found::Fails(why.to_string())))
    } else {
        let (at, why) = verdict.strip_prefix("not now at ")?.split_once(": ")?;
        Some(Noted::NotNow { at: at.trim().parse().ok()?, why: why.to_string() })
    }
}

/// A new, empty file at `path`, made fresh, never through a link someone left in its
/// place: the models folder may be one others can write in.
fn fresh_file(path: &Path) -> std::io::Result<std::fs::File> {
    let _ = std::fs::remove_file(path);
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// Written whole or not at all, so a reader never sees half a note. `false` if it
/// couldn't be written.
fn write_note(note: &Path, who: &str, noted: &Noted) -> bool {
    let verdict = match noted {
        Noted::Found(Found::Works) => "works".to_string(),
        Noted::Starts => "starts".to_string(),
        Noted::Found(Found::Fails(why)) => format!("fails: {}", why.replace('\n', " ")),
        Noted::NotNow { at, why } => format!("not now at {}: {}", at, why.replace('\n', " ")),
    };
    let tmp = note.with_extension(format!("checked.{}.tmp", std::process::id()));
    let written = fresh_file(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, format!("{}\n{}\n", who, verdict).as_bytes())).is_ok()
        && std::fs::rename(&tmp, note).is_ok();
    let _ = std::fs::remove_file(&tmp);
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("geniuz-engine-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_note_answers_only_for_the_program_it_was_written_about() {
        let dir = scratch("note");
        let note = dir.join("engine.checked");
        write_note(&note, "v1 this program", &Noted::Found(Found::Fails("no good here".into())));
        assert_eq!(read_note(&note, "v1 this program"), Some(Noted::Found(Found::Fails("no good here".into()))));
        assert_eq!(read_note(&note, "v1 a newer program"), None, "a changed program asks again");
        write_note(&note, "v1 this program", &Noted::Found(Found::Works));
        assert_eq!(read_note(&note, "v1 this program"), Some(Noted::Found(Found::Works)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_check_that_took_too_long_holds_off_the_next_for_a_day_and_no_longer() {
        let dir = scratch("later");
        let note = dir.join("engine.checked");
        write_note(&note, "v1 this program", &Noted::NotNow { at: now(), why: TOO_LONG.to_string() });
        let Some(Noted::NotNow { at, why }) = read_note(&note, "v1 this program") else { panic!("should read back") };
        assert_eq!(why, TOO_LONG, "the reason comes back whole, colons and all");
        assert!(still_waiting(at), "a moment ago still holds");
        assert!(!still_waiting(now() - TRY_AGAIN_AFTER.as_secs() - 1), "a day and a second ago does not");
        assert!(!still_waiting(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn two_checks_from_one_process_do_not_share_their_output_files() {
        let dir = scratch("twice");
        let d2 = dir.clone();
        let other = std::thread::spawn(move || run_as_copy(sh("sleep 0.3; echo geniuz-engine-ran"), &d2, Duration::from_secs(20)));
        let mine = run_as_copy(sh("echo 'geniuz-engine-said: mine'; exit 3"), &dir, Duration::from_secs(20));
        assert_eq!(mine, Ended::Said("mine".into()));
        assert_eq!(other.join().unwrap(), Ended::Clean { ran: true });
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// In a models folder someone else can write in, a link left under the name the
    /// check writes to would have the check write over whatever it points at (a
    /// folder's memory.db, say). The names are easy to guess: the process ID and a count.
    #[cfg(unix)]
    #[test]
    fn the_check_never_writes_through_a_link_left_in_its_place() {
        let dir = scratch("links");
        let victim = dir.with_extension("victim");
        std::fs::write(&victim, "every memory").unwrap();
        let next = CHECKS_STARTED.load(Ordering::Relaxed);
        for n in next..next + 64 { // other tests start checks too
            for end in ["out", "err"] {
                let _ = std::os::unix::fs::symlink(&victim, dir.join(format!("engine.check.{}-{}.{}", std::process::id(), n, end)));
            }
        }
        let _ = run_as_copy(sh("echo geniuz-engine-ran; echo said >&2"), &dir, Duration::from_secs(20));
        let note = dir.join("engine-geniuz.checked");
        std::os::unix::fs::symlink(&victim, note.with_extension(format!("checked.{}.tmp", std::process::id()))).unwrap();
        write_note(&note, "v2 this program", &Noted::Found(Found::Works));
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "every memory");
        assert_eq!(read_note(&note, "v2 this program"), Some(Noted::Found(Found::Works)), "the note is written all the same");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&victim);
    }

    #[test]
    fn a_torn_or_foreign_note_is_no_answer() {
        let dir = scratch("torn");
        let note = dir.join("engine.checked");
        std::fs::write(&note, "v1 this program\n").unwrap();
        assert_eq!(read_note(&note, "v1 this program"), None);
        std::fs::write(&note, "v1 this program\nmaybe\n").unwrap();
        assert_eq!(read_note(&note, "v1 this program"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_copy_that_ran_the_model_counts_as_working() {
        assert_eq!(judge(Ended::Clean { ran: true }), Verdict::Works);
        assert_eq!(judge(Ended::Clean { ran: false }), Verdict::Nothing, "an exit 0 without the mark proves nothing");
        assert_eq!(judge(Ended::NotStarted("no such file".into())), Verdict::Nothing);
    }

    #[test]
    fn only_a_processor_refusing_the_engine_is_remembered_as_cant_run() {
        // The processor's own refusals: lasting.
        for ended in [Ended::Stopped(4, String::new()), Ended::Stopped(6, String::new()), Ended::Stopped(11, String::new()),
                      Ended::Code(0xC000_001Du32 as i32, String::new())] {
            assert!(matches!(judge(ended), Verdict::Fails(_)));
        }
        // What another day might not bring: held for a day, never forever.
        for ended in [Ended::TooLong, Ended::Stopped(9, String::new()), Ended::Stopped(15, String::new()),
                      Ended::Said("Failed to load tokenizer: out of memory".into())] {
            let Verdict::NotNow(why) = judge(ended) else { panic!("should be for a day") };
            assert!(why.contains("try again in a day"), "{}", why);
        }
    }

    #[test]
    fn a_stopped_engine_is_named_in_words_a_person_can_use() {
        let Verdict::Fails(why) = judge(Ended::Stopped(4, String::new())) else { panic!("should fail") };
        assert!(why.contains("an instruction this processor doesn't have"), "{}", why);
        assert!(why.starts_with("The built-in search model can't run"), "it names the built-in model, not all search by meaning: {}", why);
        let Verdict::Fails(why) = judge(Ended::Stopped(6, "Assertion '__n < this->size()' failed.".into())) else { panic!("should fail") };
        assert!(why.contains("it aborted") && why.contains("It said: Assertion"), "{}", why);
        let Verdict::Fails(why) = judge(Ended::Code(0xC000_001Du32 as i32, String::new())) else { panic!("should fail") };
        assert!(why.contains("an instruction this processor doesn't have"), "Windows names it too: {}", why);
        let Verdict::Fails(why) = judge(Ended::Code(7, "boom".into())) else { panic!("should fail") };
        assert!(why.contains("exit code 0x7") && why.contains("It said: boom"), "{}", why);
        let Verdict::NotNow(why) = judge(Ended::Stopped(9, String::new())) else { panic!("should be for a day") };
        assert!(why.contains("lack of memory"), "{}", why);
    }

    #[test]
    fn the_processor_is_not_read_from_the_environment() {
        // A launcher may pass on only some variables. Windows' own names for the
        // processor are the ones a program might be tempted to read.
        let before = super::cpu();
        let names = ["PROCESSOR_IDENTIFIER", "PROCESSOR_REVISION", "PROCESSOR_LEVEL", "PROCESSOR_ARCHITECTURE"];
        let saved: Vec<_> = names.iter().map(|n| std::env::var_os(n)).collect();
        for n in names { std::env::remove_var(n); }
        let without = super::cpu();
        for n in names { std::env::set_var(n, "something else entirely"); }
        let changed = super::cpu();
        for (n, v) in names.iter().zip(saved) {
            match v { Some(v) => std::env::set_var(n, v), None => std::env::remove_var(n) }
        }
        assert_eq!(before, without, "removing them changes nothing");
        assert_eq!(before, changed, "nor does setting them to something else");
    }

    #[test]
    fn the_fingerprint_names_the_processor() {
        let who = fingerprint();
        assert!(who.starts_with("v2 "), "{}", who);
        let cpu = who.split(' ').find_map(|part| part.strip_prefix("cpu=")).expect("a cpu part");
        assert_ne!(cpu, "unknown", "this computer's processor can be told: {}", who);
        assert_eq!(cpu, super::cpu(), "and is the same each time");
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        use std::os::unix::process::CommandExt;
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(script);
        // Some of these scripts end themselves with a signal that dumps core. A core limit
        // of exactly 1 is Linux's own mark for "hand this to no crash handler". Without it
        // Ubuntu's crash reporter takes the staged crash of /bin/sh for a real one, keeps a
        // report, and shows "System program problem detected" on the desktop of whoever
        // ran the tests.
        unsafe {
            c.pre_exec(|| {
                let one = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
                libc::setrlimit(libc::RLIMIT_CORE, &one);
                Ok(())
            });
        }
        c
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_is_killed_while_starting_is_seen_as_stopped() {
        let dir = scratch("stopped");
        let ended = run_as_copy(sh("echo 'Assertion failed.' >&2; kill -ABRT $$"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Stopped(6, "Assertion failed.".into()));
        let ended = run_as_copy(sh("kill -ILL $$"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Stopped(4, String::new()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "the copy's output files are cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_is_told_it_is_the_copy_and_its_answers_are_read() {
        let dir = scratch("answers");
        // The mark is printed only if the copy was told it is the copy.
        let ended = run_as_copy(sh("[ \"$GENIUZ_ENGINE_CHECK\" = 1 ] && echo geniuz-engine-ran"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Clean { ran: true });
        let ended = run_as_copy(sh("echo usage: something else"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Clean { ran: false });
        let ended = run_as_copy(sh("echo 'geniuz-engine-said: no library'; exit 3"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Said("no library".into()));
        let ended = run_as_copy(sh("echo boom >&2; exit 7"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Code(7, "boom".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A models folder this user can't write in (one set up by someone else, say): the
    /// check still runs, what it found is kept in the user's own data directory, and the
    /// next keep reads it there instead of checking again.
    #[cfg(unix)]
    #[test]
    fn a_note_that_cannot_be_written_beside_the_model_is_kept_in_the_users_own_place() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return; // a read-only folder doesn't stop the superuser
        }
        let models = scratch("theirs");
        let own = scratch("mine");
        std::fs::set_permissions(&models, std::fs::Permissions::from_mode(0o555)).unwrap();
        let runs = std::cell::Cell::new(0);
        let copy = |dir: &Path| {
            runs.set(runs.get() + 1);
            Ok(run_as_copy(sh("kill -ILL $$"), dir, Duration::from_secs(20)))
        };
        let first = check_here(&models, &own, "v2 this program", false, copy);
        let ran = runs.get();
        let second = check_here(&models, &own, "v2 this program", false, copy);
        std::fs::set_permissions(&models, std::fs::Permissions::from_mode(0o755)).unwrap();
        let why = first.unwrap_err();
        assert!(why.contains("can't run on this computer"), "the check ran: {}", why);
        assert_eq!(second.unwrap_err(), why, "the second use reads what the first found");
        assert_eq!(runs.get(), ran, "the check ran once, not on every use");
        assert_eq!(std::fs::read_dir(&models).unwrap().count(), 0, "nothing was left in the models folder");
        assert!(matches!(read_notes(&models, &own, "v2 this program"), Some(Noted::Found(Found::Fails(_)))), "status reads it too");
        assert_eq!(std::fs::read_dir(&own).unwrap().count(), 1, "the note, and none of the copy's output, is left in the user's own");
        let _ = std::fs::remove_dir_all(&models);
        let _ = std::fs::remove_dir_all(&own);
    }

    /// Where nothing can be written, the check can't run, and the message says why.
    #[cfg(unix)]
    #[test]
    fn a_check_that_cannot_be_started_says_why() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let models = scratch("closed");
        std::fs::set_permissions(&models, std::fs::Permissions::from_mode(0o555)).unwrap();
        let why = check_here(&models, &models, "v2 this program", false, |dir| Ok(run_as_copy(sh("true"), dir, Duration::from_secs(20))));
        std::fs::set_permissions(&models, std::fs::Permissions::from_mode(0o755)).unwrap();
        let why = why.unwrap_err();
        assert!(why.starts_with("The built-in search model couldn't be checked: ") && why.contains(&models.display().to_string()), "{}", why);
        let _ = std::fs::remove_dir_all(&models);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_whose_engine_started_with_no_model_yet_lets_the_model_be_fetched() {
        let dir = scratch("started");
        let ended = run_as_copy(sh("echo geniuz-engine-started"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Started);
        assert_eq!(judge(ended), Verdict::Starts);
        // Starting is not running the model: only the mark that it ran counts as working.
        let ended = run_as_copy(sh("echo geniuz-engine-started; echo geniuz-engine-ran"), &dir, Duration::from_secs(20));
        assert_eq!(ended, Ended::Clean { ran: true });
        let note = dir.join("engine.checked");
        write_note(&note, "v2 this program", &Noted::Starts);
        assert_eq!(read_note(&note, "v2 this program"), Some(Noted::Starts));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_never_finishes_is_ended_and_is_no_verdict() {
        let dir = scratch("slow");
        let begun = Instant::now();
        let ended = run_as_copy(sh("sleep 30"), &dir, Duration::from_millis(300));
        assert_eq!(ended, Ended::TooLong);
        assert!(begun.elapsed() < Duration::from_secs(10), "it is not waited on to the end");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_that_cannot_be_started_is_no_verdict() {
        let dir = scratch("missing");
        let ended = run_copy(Path::new("/nonexistent/geniuz-not-here"), &dir, Duration::from_secs(5));
        assert!(matches!(ended, Ended::NotStarted(_)), "{:?}", ended);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_library_is_looked_for_beside_the_program_first() {
        let places = linux::places(Some(Path::new("/home/me/.local/bin/geniuz")));
        assert_eq!(places, [
            PathBuf::from("/home/me/.local/bin"), PathBuf::from("/home/me/.local/lib/geniuz"),
            PathBuf::from("/home/me/.local/lib"), PathBuf::from("/usr/lib/geniuz"),
        ]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_system_library_directory_is_never_searched_by_name() {
        for exe in ["/usr/bin/geniuz", "/usr/local/bin/geniuz", "/bin/geniuz", "/opt/bin/geniuz"] {
            let places = linux::places(Some(Path::new(exe)));
            for system in ["/usr/lib", "/usr/local/lib", "/lib", "/opt/lib"] {
                assert!(!places.contains(&PathBuf::from(system)), "{} must not search {}", exe, system);
            }
            assert!(places.contains(&PathBuf::from("/usr/lib/geniuz")));
        }
        // Inside an AppImage the program is in <mount>/usr/bin, and <mount>/usr/lib is its own.
        let places = linux::places(Some(Path::new("/tmp/.mount_Geniuz/usr/bin/geniuz-dashboard")));
        assert!(places.contains(&PathBuf::from("/tmp/.mount_Geniuz/usr/lib")));
    }
}
