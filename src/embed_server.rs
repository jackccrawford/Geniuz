//! geniuz-embed — keeps the ONNX session warm for fast embedding
//!
//! Cross-platform IPC server via interprocess crate:
//!   Unix/macOS: Unix domain socket
//!   Windows:    Named pipe
//! Protocol: send text (u32 LE length prefix + UTF-8 bytes), receive 1536 bytes (384 × f32 LE)
//! Auto-exits after idle timeout (default 5 min, configurable via GENIUZ_EMBED_IDLE)

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use interprocess::local_socket::prelude::*;

use geniuz::{embed_socket, embedding};

const DEFAULT_IDLE_SECS: u64 = 300;
const EMBEDDING_BYTES: usize = 384 * 4;
/// How long one caller may take to send its text or accept the answer. The helper
/// serves one caller at a time, so a stalled one must not hold it.
const CALLER_TIMEOUT: Duration = Duration::from_secs(2);

/// Fill `buf` from the caller, giving up when `deadline` passes.
fn read_by(stream: &interprocess::local_socket::Stream, buf: &mut [u8], deadline: Instant) -> bool {
    // Reading works through a borrowed connection.
    let mut stream = stream;
    let mut filled = 0;
    while filled < buf.len() {
        if Instant::now() >= deadline {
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

/// What a caller sent.
enum Asked {
    /// Nothing that can be answered: it stalled, hung up, or sent what is not text.
    Nothing,
    /// A length no note has. Answered with zeros, as before.
    Unanswerable,
    Text(String),
}

/// Read one request: a length, then that many bytes of text.
fn request(stream: &interprocess::local_socket::Stream, deadline: Instant) -> Asked {
    let mut len_buf = [0u8; 4];
    if !read_by(stream, &mut len_buf, deadline) {
        return Asked::Nothing;
    }
    let text_len = u32::from_le_bytes(len_buf) as usize;
    if text_len == 0 || text_len > 1_000_000 {
        return Asked::Unanswerable;
    }
    let mut text_buf = vec![0u8; text_len];
    if !read_by(stream, &mut text_buf, deadline) {
        return Asked::Nothing;
    }
    String::from_utf8(text_buf).map(Asked::Text).unwrap_or(Asked::Nothing)
}

/// What the helper says of itself. Geniuz's programs start it with no arguments.
const HELP: &str = "\
geniuz-embed keeps Geniuz's search model loaded, so that each keep and each search
doesn't have to load it again.

Geniuz's own programs start it when they want it, and reach it over a socket (a named
pipe on Windows) that only your own programs can use. It takes no arguments, and ends
by itself after five minutes with nothing to do.

Environment:
  GENIUZ_EMBED_IDLE   seconds with nothing to do before it ends (default 300)
  GENIUZ_HOME         the data directory, as for geniuz";

fn main() {
    geniuz::private::by_default();
    // In the throwaway copy that checks the search engine, this runs the check and exits.
    geniuz::engine::answer_check_if_asked();
    // It takes no arguments. Asked for help or its version it answers and ends; given
    // anything else it says so. It used to start serving whatever it was given, so
    // `geniuz-embed --help` held the terminal until it was stopped.
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-h" | "--help" => println!("{}", HELP),
            "-V" | "--version" => println!("geniuz-embed {}", env!("CARGO_PKG_VERSION")),
            other => {
                eprintln!("geniuz-embed takes no arguments (it was given {:?}). `geniuz-embed --help` says what it is.", other);
                std::process::exit(2);
            }
        }
        return;
    }
    // As in the command-line program: the models and the socket live in the data
    // directory, which a GENIUZ_HOME that is not a full path would put anywhere.
    if let Some(why) = geniuz::data_dir_refused() {
        eprintln!("[geniuz-embed] {}", why);
        std::process::exit(1);
    }
    let idle_secs = std::env::var("GENIUZ_EMBED_IDLE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_IDLE_SECS);

    let Some(place) = embed_socket::describe() else {
        eprintln!("[geniuz-embed] No private place for the socket (the path may be too long). Geniuz loads the model itself instead.");
        std::process::exit(1);
    };

    // Check if already running (try connecting)
    if embed_socket::connect().is_some() {
        eprintln!("[geniuz-embed] Already running at {}", place);
        std::process::exit(0);
    }

    // Load ONNX backend (one-time cost). Never fetched here: a search on the command line
    // starts this helper, and must not download anything by it.
    let backend = match embedding::create_backend() {
        // Only the built-in model is served. Whoever asks this helper takes its answers for
        // that model's: stored as such, compared as such, and given older memories to embed.
        // Where a service stands in, each program asks it by its own name.
        Ok(b) if b.name() == embedding::SERVICE => {
            eprintln!("[geniuz-embed] The built-in search model isn't available here, and this helper serves no other.");
            std::process::exit(1);
        }
        Ok(b) => {
            eprintln!("[geniuz-embed] {} ready", b.name());
            b
        }
        Err(e) => {
            eprintln!("[geniuz-embed] Failed: {}", e);
            std::process::exit(1);
        }
    };

    let listener = match embed_socket::listen() {
        Ok(l) => l,
        // Another helper started in the same moment and got there first.
        Err(e) if e == embed_socket::ALREADY_RUNNING => {
            eprintln!("[geniuz-embed] Already running at {}", place);
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("[geniuz-embed] Bind failed: {}", e);
            std::process::exit(1);
        }
    };
    listener.set_nonblocking(interprocess::local_socket::ListenerNonblockingMode::Accept)
        .expect("set_nonblocking");

    eprintln!("[geniuz-embed] {} (idle: {}s)", place, idle_secs);

    let mut last_activity = Instant::now();
    let idle_timeout = Duration::from_secs(idle_secs);
    let mut served: u64 = 0;

    loop {
        match listener.accept() {
            Ok(stream) => {
                // Only this user's own programs are served; anyone else is dropped unread.
                if !embed_socket::may_serve(&stream) {
                    continue;
                }
                last_activity = Instant::now();
                // A connection can inherit the listener's non-blocking mode (it does on macOS),
                // which would drop a caller whose text arrives in more than one piece. Each
                // caller is read in blocking mode, with a limit on how long it may take.
                let limited = stream.set_nonblocking(false).is_ok()
                    && stream.set_recv_timeout(Some(CALLER_TIMEOUT)).is_ok()
                    && stream.set_send_timeout(Some(CALLER_TIMEOUT)).is_ok();
                // On Mac and Linux a caller that can't be given a limit is not served: it
                // could hold the helper. (A Windows pipe takes none of these; there the
                // limit is the watch inside `within`, below.)
                if cfg!(unix) && !limited {
                    eprintln!("[geniuz-embed] Couldn't limit a caller's time; not served.");
                    continue;
                }
                // The limit above is per read. This one is for the whole request, so a
                // caller sending a byte at a time can't hold the helper either. On Windows,
                // where a pipe takes no limit of its own, it is the only one: a caller that
                // connected and sent nothing held the helper, and with it every search of
                // this user, for as long as it stayed (measured on Windows by a reviewer, 10 Dec 2026).
                let whole = CALLER_TIMEOUT * 3;
                let deadline = Instant::now() + whole;
                let Some(asked) = embed_socket::within(&stream, whole, |stream| request(stream, deadline)) else {
                    eprintln!("[geniuz-embed] Couldn't limit a caller's time; not served.");
                    continue;
                };

                // Embed and respond
                let answer = match asked {
                    Asked::Nothing => continue,
                    Asked::Unanswerable => vec![0u8; EMBEDDING_BYTES],
                    Asked::Text(text) => match backend.embed(&text) {
                        Ok(emb) => {
                            served += 1;
                            embedding::embedding_to_blob(&emb)
                        }
                        Err(e) => {
                            eprintln!("[geniuz-embed] Error: {}", e);
                            vec![0u8; EMBEDDING_BYTES]
                        }
                    },
                };
                let sent = embed_socket::within(&stream, CALLER_TIMEOUT, |mut stream| stream.write_all(&answer));
                if !matches!(sent, Some(Ok(()))) {
                    // The caller is not taking its answer. Closing must not wait for it to.
                    embed_socket::abandon(&stream);
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if last_activity.elapsed() > idle_timeout {
                    eprintln!("[geniuz-embed] Idle. {} served. Exiting.", served);
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                eprintln!("[geniuz-embed] Fatal accept error: {}", e);
                break;
            }
        }
    }
}
