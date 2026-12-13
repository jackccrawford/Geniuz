//! What the MCP server does when a client starts it.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};


/// A data directory made by 5.3.1 or later has no first folder: the folder these tests
/// keep in, "My memory", is made the way a person would make it.
fn make_my_memory(home: &std::path::Path) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_geniuz"))
        .args(["folder", "create", "My memory"])
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9")
        .env_remove("GENIUZ_DB")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// The server, with a data directory of its own, the search model's files where `models`
/// says, and nothing of the person's: no GENIUZ_DB, no search helper (on Windows its pipe
/// is not in the data directory, and on Linux its socket may be under XDG_RUNTIME_DIR, so
/// it gets a name of its own), no embedding service.
fn mcp_server(home: &Path, models: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_geniuz"));
    c.args(["mcp", "serve"])
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_MODELS_PATH", models)
        .env("GENIUZ_EMBED_SOCKET", format!("mcp-serve-test-{}", std::process::id()))
        .env("GENIUZ_EMBED_URL", "http://127.0.0.1:9/api/embed")
        .env_remove("GENIUZ_DB")
        .env_remove("GENIUZ_STATION")
        .env_remove("GENIUZ_EMBED_SPAWN")
        .env_remove("XDG_RUNTIME_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// The server's downloads go through `proxy`, whatever the person running the tests has
/// set. Each lowercase name is removed before the uppercase one is set: on Windows the
/// two are one name, and the later of the two is what the server gets.
fn through_proxy(mut c: Command, proxy: &str) -> Command {
    for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        c.env_remove(name.to_lowercase()).env(name, proxy);
    }
    c.env_remove("no_proxy").env("NO_PROXY", "127.0.0.1,localhost");
    c
}

/// The server answers the client's handshake before it loads the search model. On a
/// first start that load fetches about 130 MB, and a client waiting on `initialize`
/// gives up and ends the server, download and all. The model is fetched the first time
/// a keep needs it, beside the keep. Here it can't be fetched at all (its folder can't
/// be made), so the try shows on stderr.
#[test]
fn the_server_answers_before_it_loads_the_search_model() {
    let home = tempfile::tempdir().unwrap();
    make_my_memory(home.path());
    let not_a_folder = home.path().join("not-a-folder");
    std::fs::write(&not_a_folder, "").unwrap();
    let mut server = mcp_server(home.path(), &not_a_folder.join("models"))
        .spawn()
        .unwrap();
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"folders","arguments":{}}}"#,
    ];
    let mut stdin = server.stdin.take().unwrap();
    for line in requests {
        writeln!(stdin, "{}", line).unwrap();
    }
    drop(stdin);
    let out = server.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stdout.lines().count(), 3, "{stdout}");
    assert!(stdout.contains(r#""id":1"#) && stdout.contains(r#""id":2"#) && stdout.contains(r#""id":3"#), "{stdout}");
    assert!(!stderr.contains("couldn't load") && !stderr.contains("unavailable"), "the model was loaded before it was needed: {stderr}");

    // A keep is what needs it.
    let mut server = mcp_server(home.path(), &not_a_folder.join("models"))
        .spawn()
        .unwrap();
    let mut stdin = server.stdin.take().unwrap();
    writeln!(stdin, "{}", requests[0]).unwrap();
    writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"keep","arguments":{"folder":"My memory","content":"a first memory","gist":"first"}}}"#).unwrap();
    // The fetch runs beside the keep, so the server is left running until it has said so.
    let (tx, said) = std::sync::mpsc::channel();
    let stderr = server.stderr.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut fetched = false;
    while let Ok(line) = said.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
        if line.contains("couldn't be fetched") {
            fetched = true;
            break;
        }
    }
    assert!(fetched, "the keep didn't fetch it");
    // Once the fetch has ended, the next keep builds the model from what it left, with no
    // download of its own: here, none at all.
    writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"keep","arguments":{"folder":"My memory","content":"a second memory","gist":"second"}}}"#).unwrap();
    drop(stdin);
    let out = server.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(r#""id":4"#) && stdout.contains(r#""id":5"#), "{stdout}");
    assert_eq!(stdout.matches(r#""isError":false"#).count(), 2, "{stdout}");
    let rest: Vec<String> = said.iter().collect();
    assert!(rest.iter().any(|l| l.contains("Embedding backend unavailable")), "the second keep didn't build it: {rest:?}");
    assert!(!rest.iter().any(|l| l.contains("couldn't be fetched")), "the second keep fetched it again: {rest:?}");
}

/// A keep never waits for the search model to be fetched. A client gives up on a call
/// after a minute or so and may send the keep again, and the first is still kept: a
/// memory kept twice can never be removed. Without the model's files here, the keep is
/// answered at once without an embedding, and the fetch starts beside it. Here the fetch
/// goes through a proxy that never answers, so nothing is downloaded and the fetch never
/// ends, and the proxy shows that it was started. Where the search engine can't start
/// (on Linux, without its library beside the program), the fetch ends before it asks for
/// anything, and says so.
#[test]
fn a_keep_does_not_wait_for_the_search_model_to_be_fetched() {
    use std::io::{BufRead, BufReader};
    use std::time::{Duration, Instant};
    let home = tempfile::tempdir().unwrap();
    make_my_memory(home.path());
    let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let heard = asked.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in proxy.incoming().flatten() {
            let mut first = String::new();
            let mut reader = BufReader::new(stream);
            let _ = reader.read_line(&mut first);
            heard.lock().unwrap().push(first);
            held.push(reader);
        }
    });

    let mut server = through_proxy(mcp_server(home.path(), &home.path().join("models")), &proxy_url).spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let saying = said.clone();
    let stderr = server.stderr.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            saying.lock().unwrap().push(line);
        }
    });
    let (tx, answers) = std::sync::mpsc::channel();
    let stdout = server.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#).unwrap();
    assert!(answers.recv_timeout(Duration::from_secs(30)).unwrap().contains(r#""id":1"#));
    for id in [2, 3] {
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"keep","arguments":{{"folder":"My memory","content":"a first memory","gist":"first"}}}}}}"#).unwrap();
        let answer = answers.recv_timeout(Duration::from_secs(30)).unwrap_or_else(|_| {
            let _ = server.kill();
            panic!("keep {id} was not answered in 30 s: it waited for the model to be fetched (asked of the proxy: {:?})", asked.lock().unwrap());
        });
        assert!(answer.contains(&format!(r#""id":{id}"#)) && answer.contains(r#""isError":false"#), "{answer}");
        assert!(answer.contains("without an embedding"), "{answer}");
    }

    // The fetch was started, beside the keeps.
    let started = Instant::now();
    while !asked.lock().unwrap().iter().any(|line| line.contains("huggingface.co"))
        && !said.lock().unwrap().iter().any(|line| line.contains("couldn't be fetched"))
    {
        if started.elapsed() > Duration::from_secs(120) {
            let _ = server.kill();
            panic!("the model was never fetched: {:?} {:?}", asked.lock().unwrap(), said.lock().unwrap());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = server.kill();
    let _ = server.wait();
    assert!(!home.path().join("models").join("model.onnx").exists());
}

/// A server here never reaches the search helper of the person running the tests. On
/// Linux that helper listens under XDG_RUNTIME_DIR, and on Windows on a pipe named for
/// the user, wherever the data directory is. A stand-in listens where the person's
/// would, and a keep is made that asks for the helper: the model's files are here, so
/// nothing is fetched, but they aren't the model's and can't be set aside (their folder
/// can't be written to), so no model loads.
#[cfg(unix)]
#[test]
fn a_server_here_never_reaches_the_persons_search_helper() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    make_my_memory(home.path());
    let models = home.path().join("models");
    std::fs::create_dir(&models).unwrap();
    std::fs::write(models.join("model.onnx"), "not the model").unwrap();
    std::fs::write(models.join("tokenizer.json"), "{}").unwrap();
    std::fs::set_permissions(&models, std::fs::Permissions::from_mode(0o500)).unwrap();
    let writable = std::fs::write(models.join("probe"), "").is_ok();
    // Left as it was found, so the scratch home can be cleared.
    struct Writable<'a>(&'a Path);
    impl Drop for Writable<'_> {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o700));
        }
    }
    let _writable = Writable(&models);
    if writable {
        eprintln!("skipped: this user can write in a folder closed to writing (root?), so the files would be set aside and fetched");
        return;
    }
    let run = tempfile::tempdir().unwrap();
    std::fs::set_permissions(run.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir(run.path().join("geniuz")).unwrap();
    std::fs::set_permissions(run.path().join("geniuz"), std::fs::Permissions::from_mode(0o700)).unwrap();
    let helper = std::os::unix::net::UnixListener::bind(run.path().join("geniuz").join("embed.sock")).unwrap();
    helper.set_nonblocking(true).unwrap();

    // As a Linux desktop session sets it for everything the person runs, cargo test too.
    // (Rust's own lock makes this safe beside the other tests' servers starting.)
    std::env::set_var("XDG_RUNTIME_DIR", run.path());
    let mut server = through_proxy(mcp_server(home.path(), &models), "http://127.0.0.1:9").spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#).unwrap();
    writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"keep","arguments":{"folder":"My memory","content":"a first memory","gist":"first"}}}"#).unwrap();
    drop(stdin);
    let out = server.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains(r#""id":2"#) && stdout.contains(r#""isError":false"#), "{stdout}");
    // The server's own try, then the keep's, which asks the helper first.
    assert_eq!(stderr.matches("couldn't load").count(), 2, "the keep never asked for the helper: {stderr}");
    assert!(helper.accept().is_err(), "the keep reached the helper under XDG_RUNTIME_DIR");
}
