//! Client for geniuz-embed IPC server
//!
//! Try connecting first. If unavailable, fall back to inline ONNX loading.
//! If GENIUZ_EMBED_SPAWN=1, auto-spawn the server on first use.
//!
//! Cross-platform IPC via interprocess crate:
//!   Unix/macOS: Unix domain socket
//!   Windows:    Named pipe
//! No network surface on any platform — silent to firewalls and netstat.

use std::io::{Read, Write};
use std::time::{Duration, Instant};
use interprocess::local_socket::{traits::Stream as _, Stream};

const EMBEDDING_BYTES: usize = 384 * 4;

/// How long the helper may take to take the text and give its answer before the model is
/// loaded here instead. A healthy helper answers in a fraction of a second, but it serves
/// one caller at a time and gives each up to 6 seconds to send its text, so a caller can
/// wait behind a slow one. A helper that answers nothing at all (stopped, say) must not
/// keep a keep or a search waiting for ever.
const HELPER_TIMEOUT: Duration = Duration::from_secs(10);

/// Embed text via the local IPC server. Returns None if server unavailable.
/// The connection is made only to this user's own helper (see `embed_socket`).
pub fn embed_via_socket(text: &str) -> Option<Vec<f32>> {
    // Try connecting first
    if let Some(s) = crate::embed_socket::connect() {
        return embed_on_stream(s, text);
    }

    // Connection failed — try auto-spawning, where the built-in model is here for it to load
    if std::env::var("GENIUZ_EMBED_SPAWN").ok().as_deref() == Some("1") && crate::embedding::model_is_here() && crate::embedding::meaning_cannot_run().is_none() {
        spawn_server();
    } else {
        return None;
    }

    embed_on_stream(crate::embed_socket::connect()?, text)
}

/// Send text over a connected stream, receive embedding back
fn embed_on_stream(stream: Stream, text: &str) -> Option<Vec<f32>> {
    // On Mac and Linux the connection's own limits (set in `ask`) end a wait. A Windows
    // pipe takes none, so there the whole exchange is watched from beside it: a helper
    // that is stopped, or busy with a caller that sends nothing, was waited for for ever
    // (measured on Windows by a reviewer, 10 Dec 2026). Where it can't be watched, the
    // helper isn't asked.
    let answer = crate::embed_socket::within(&stream, HELPER_TIMEOUT, |stream| ask(stream, text)).flatten();
    if answer.is_none() {
        // What was sent may never be read (a stopped helper). Closing must not wait for it.
        crate::embed_socket::abandon(&stream);
    }
    answer
}

/// The exchange itself: the text out, one embedding back, and then nothing more.
fn ask(stream: &Stream, text: &str) -> Option<Vec<f32>> {
    let deadline = Instant::now() + HELPER_TIMEOUT;
    let limited = stream.set_recv_timeout(Some(HELPER_TIMEOUT)).is_ok()
        && stream.set_send_timeout(Some(HELPER_TIMEOUT)).is_ok();
    // On Mac and Linux a helper that can't be given a limit isn't asked. (On Windows the
    // limit is the watch in `embed_on_stream`.)
    if cfg!(unix) && !limited {
        return None;
    }
    let text_bytes = text.as_bytes();
    let len = text_bytes.len() as u32;
    if !send_by(stream, &len.to_le_bytes(), deadline) || !send_by(stream, text_bytes, deadline) {
        return None;
    }

    let mut buf = vec![0u8; EMBEDDING_BYTES];
    if !read_by(stream, &mut buf, deadline) {
        return None;
    }
    // The answer is one embedding, and then the helper closes the connection. Anything
    // more is an answer of another kind (a helper from before 5.2.0 on Ollama sent the
    // 768 numbers of its model), and a part of it means nothing.
    if !nothing_more(stream, deadline) {
        return None;
    }

    let is_zero = buf.iter().all(|&b| b == 0);
    if is_zero { return None; }

    crate::embedding::blob_to_embedding(&buf).ok()
}

/// Whether the helper closed the connection without sending anything more.
fn nothing_more(stream: &Stream, deadline: Instant) -> bool {
    // Reading and writing work through a borrowed connection.
    let mut stream = stream;
    let mut more = [0u8; 1];
    loop {
        if !limit_to(stream, deadline) {
            return false;
        }
        match stream.read(&mut more) {
            Ok(0) => return true,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            _ => return false,
        }
    }
}

/// Let the next read or write on `stream` wait only until `deadline`; false once it has
/// passed. Where the limit can't be shortened, the one set before still holds: on a Mac
/// that happens once the helper has closed its end, and then nothing waits anyway.
fn limit_to(stream: &Stream, deadline: Instant) -> bool {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return false;
    }
    let _ = stream.set_recv_timeout(Some(left));
    let _ = stream.set_send_timeout(Some(left));
    true
}

/// Send all of `buf`, giving up when `deadline` passes.
fn send_by(stream: &Stream, mut buf: &[u8], deadline: Instant) -> bool {
    let mut stream = stream;
    while !buf.is_empty() {
        if !limit_to(stream, deadline) {
            return false;
        }
        match stream.write(buf) {
            Ok(0) => return false,
            Ok(n) => buf = &buf[n..],
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    true
}

/// Fill `buf` from the helper, giving up when `deadline` passes.
fn read_by(stream: &Stream, buf: &mut [u8], deadline: Instant) -> bool {
    let mut stream = stream;
    let mut filled = 0;
    while filled < buf.len() {
        if !limit_to(stream, deadline) {
            return false;
        }
        match stream.read(&mut buf[filled..]) {
            Ok(0) => return false,
            Ok(n) => filled += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    true
}

/// Try to spawn geniuz-embed in background
fn spawn_server() {
    let self_path = std::env::current_exe().ok();
    let embed_name = if cfg!(windows) { "geniuz-embed.exe" } else { "geniuz-embed" };
    let embed_path = self_path.as_ref()
        .and_then(|p| p.parent())
        .map(|dir| dir.join(embed_name));

    let binary = match embed_path {
        Some(p) if p.exists() => p,
        _ => return,
    };

    // The helper works out where to listen the same way this program does.
    let Ok(helper) = helper_command(&binary).spawn() else {
        return;
    };
    wait_until_listening(helper, || crate::embed_socket::connect().is_some());
}

/// Wait for the helper to start listening (up to 5 seconds), but not for one that
/// has already given up: a helper that can't have its socket (someone else holds the
/// name, say) exits once it has loaded the model and found that out, and waiting out
/// the rest of the five seconds would slow every keep.
///
/// A helper still running is then waited for on a thread of its own, so that when it
/// ends (after its idle minutes) it doesn't linger as a zombie process under a program
/// that runs for hours, such as the terminal app.
fn wait_until_listening(mut helper: std::process::Child, listening: impl Fn() -> bool) {
    for _ in 0..50 {
        if listening() {
            break;
        }
        if matches!(helper.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // If no thread can be had, the helper is left as it always was.
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = helper.wait();
    });
}

/// How the helper is started. On Mac and Linux it gets a process group of its own: every
/// program of this user shares the helper, so Ctrl-Z or Ctrl-C on the terminal job that
/// happened to start it must not stop it or end it.
fn helper_command(binary: &std::path::Path) -> std::process::Command {
    let mut command = std::process::Command::new(binary);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    // A console program started by a parent with no console (the window app) gets a new,
    // visible one on Windows. The helper's output goes nowhere; it needs no window.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use interprocess::local_socket::{prelude::*, Listener, ListenerOptions, Stream};
    use std::time::Duration;

    /// Where a fake helper listens: a socket file on Mac and Linux, a pipe's name on Windows.
    #[cfg(unix)]
    type Place = std::path::PathBuf;
    #[cfg(windows)]
    type Place = String;

    /// A helper's socket in a scratch directory of this test's own. The real place is
    /// not used: other tests keep, and would find it.
    #[cfg(unix)]
    fn fake_helper(tag: &str) -> (Place, Listener) {
        use interprocess::local_socket::GenericFilePath;
        let dir = std::env::temp_dir().join(format!("geniuz-cl-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        let name = path.as_os_str().to_fs_name::<GenericFilePath>().unwrap();
        let listener = ListenerOptions::new().name(name).create_sync().expect("listen");
        (path, listener)
    }

    /// A helper's pipe under a name of this test's own.
    #[cfg(windows)]
    fn fake_helper(tag: &str) -> (Place, Listener) {
        use interprocess::local_socket::GenericNamespaced;
        let place = format!("geniuz-cl-{}-{}", tag, std::process::id());
        let name = place.as_str().to_ns_name::<GenericNamespaced>().unwrap();
        let listener = ListenerOptions::new().name(name).create_sync().expect("listen");
        (place, listener)
    }

    #[cfg(unix)]
    fn connect(place: &Place) -> Stream {
        use interprocess::local_socket::GenericFilePath;
        Stream::connect(place.as_os_str().to_fs_name::<GenericFilePath>().unwrap()).expect("connect")
    }

    #[cfg(windows)]
    fn connect(place: &Place) -> Stream {
        use interprocess::local_socket::GenericNamespaced;
        Stream::connect(place.as_str().to_ns_name::<GenericNamespaced>().unwrap()).expect("connect")
    }

    /// Take the fake helper's place away again. A pipe's name goes with its listener.
    fn clear(place: &Place) {
        #[cfg(unix)]
        let _ = std::fs::remove_dir_all(place.parent().unwrap());
        #[cfg(windows)]
        let _ = place;
    }

    /// What embed_on_stream answers, or None if it was still waiting after `limit`.
    fn answer_within(stream: Stream, text: String, limit: Duration) -> Option<Option<Vec<f32>>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(super::embed_on_stream(stream, &text)); });
        rx.recv_timeout(limit).ok()
    }

    #[test]
    fn a_helper_that_never_answers_is_given_up_on() {
        // A stopped helper (Ctrl-Z on the job that started it, a debugger) still takes
        // connections: the system queues them. Nothing reads them, and nothing answers.
        // A text too long for the socket's buffer waits in sending, a short one in reading.
        // Each has a helper of its own: a Windows pipe that nobody is accepting on takes
        // one caller, and a second would wait to connect, which is not what is tried here.
        // (On Windows this waited for ever: measured on Windows by a reviewer, 10 Dec 2026.)
        let limit = super::HELPER_TIMEOUT + Duration::from_secs(5);
        let waiting: Vec<_> = [5, 1_000_000].into_iter().map(|size| {
            let (place, listener) = fake_helper(&format!("mute{}", size));
            let stream = connect(&place);
            (size, place, listener, std::thread::spawn(move || answer_within(stream, "x".repeat(size), limit)))
        }).collect();
        for (size, place, listener, waiter) in waiting {
            let got = waiter.join().unwrap();
            assert_eq!(got, Some(None), "a {}-byte text is still waiting for a helper that never answers", size);
            drop(listener);
            clear(&place);
        }
    }

    #[test]
    fn a_helper_that_has_already_closed_is_read_as_closed() {
        // The check that nothing follows the answer is one more read. When the helper has
        // closed its end before that read starts, the read must say "closed". On Windows,
        // with the pipe library at 2.4.0, it ended the whole program instead: about one
        // search in five, with nothing on stderr (measured on Windows by a reviewer, 10 Dec 2026).
        use interprocess::local_socket::traits::Listener as _;
        let (place, listener) = fake_helper("closed");
        let helper = std::thread::spawn(move || drop(listener.accept().unwrap()));
        let stream = connect(&place);
        helper.join().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        assert!(super::nothing_more(&stream, deadline), "a connection the helper closed was not read as closed");
        clear(&place);
    }

    #[test]
    fn a_helper_that_answers_is_heard() {
        use interprocess::local_socket::traits::Listener as _;
        use std::io::{Read, Write};
        let (place, listener) = fake_helper("ok");
        let helper = std::thread::spawn(move || {
            let mut s = listener.accept().unwrap();
            let mut len = [0u8; 4];
            s.read_exact(&mut len).unwrap();
            let mut text = vec![0u8; u32::from_le_bytes(len) as usize];
            s.read_exact(&mut text).unwrap();
            let v: Vec<f32> = (0..384).map(|i| i as f32 / 384.0 + 0.001).collect();
            let blob = crate::embedding::embedding_to_blob(&v);
            // In two pieces, as a busy system may deliver it.
            s.write_all(&blob[..100]).unwrap();
            s.flush().unwrap();
            std::thread::sleep(Duration::from_millis(50));
            s.write_all(&blob[100..]).unwrap();
            (String::from_utf8(text).unwrap(), v)
        });
        let got = answer_within(connect(&place), "hello".to_string(), Duration::from_secs(30));
        let (sent, v) = helper.join().unwrap();
        assert_eq!(sent, "hello");
        assert_eq!(got, Some(Some(v)));
        clear(&place);
    }

    #[test]
    fn a_reply_longer_than_one_embedding_is_refused() {
        // A helper from before 5.2.0 on its Ollama fallback answered with the model's 768
        // numbers, unchecked; only the first 384 were read, and kept as if they meant
        // something.
        use interprocess::local_socket::traits::Listener as _;
        use std::io::{Read, Write};
        let (place, listener) = fake_helper("long");
        let helper = std::thread::spawn(move || {
            let mut s = listener.accept().unwrap();
            let mut len = [0u8; 4];
            s.read_exact(&mut len).unwrap();
            let mut text = vec![0u8; u32::from_le_bytes(len) as usize];
            s.read_exact(&mut text).unwrap();
            let v: Vec<f32> = (0..768).map(|i| i as f32 / 768.0 + 0.001).collect();
            let _ = s.write_all(&crate::embedding::embedding_to_blob(&v));
        });
        let got = answer_within(connect(&place), "hello".to_string(), Duration::from_secs(30));
        helper.join().unwrap();
        assert_eq!(got.as_ref().map(|g| g.as_ref().map(Vec::len)), Some(None), "a part of a longer answer was taken");
        clear(&place);
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_has_ended_is_not_left_behind() {
        // A program that runs for hours (the terminal app) starts a helper, which ends
        // after its idle minutes. Until someone collects how it ended, it stays in the
        // process table, one more each time.
        let child = super::helper_command(std::path::Path::new("/bin/sleep")).arg("0.2").spawn().unwrap();
        let pid = child.id() as libc::pid_t;
        super::wait_until_listening(child, || true);
        std::thread::sleep(Duration::from_millis(1500));
        let still_there = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!still_there, "helper {} has ended but is still in the process table", pid);
    }

    #[cfg(unix)]
    #[test]
    fn the_helper_is_out_of_reach_of_the_terminal_job_that_starts_it() {
        // Ctrl-Z stops a terminal's whole foreground process group. A helper left in the
        // group of the script that happened to start it would be stopped with the script,
        // and every keep and search of this user would wait on it.
        let mut child = super::helper_command(std::path::Path::new("/bin/sleep")).arg("5").spawn().unwrap();
        let pid = child.id() as libc::pid_t;
        let group = unsafe { libc::getpgid(pid) };
        let ours = unsafe { libc::getpgrp() };
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(group, pid, "the helper is in process group {} (this program's is {})", group, ours);
    }
}
