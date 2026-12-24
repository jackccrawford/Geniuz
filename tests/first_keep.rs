//! The first keep on a new computer: the search model isn't there, and the network may
//! let nothing through. The memory is written before anything is waited for.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Generous, for a busy computer, and still well under the half minute after which a
/// fetch that brings nothing is given up.
const SOON: Duration = Duration::from_secs(20);

/// A proxy every download goes through: it takes each connection, says `first` and then
/// nothing more. How many connections it has taken is counted.
fn proxy(first: &'static [u8]) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let taken = Arc::new(AtomicUsize::new(0));
    let count = taken.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            count.fetch_add(1, Ordering::SeqCst);
            let mut stream = stream;
            let _ = stream.write_all(first);
            held.push(stream);
        }
    });
    (url, taken)
}

/// A proxy that isn't there: every connection is refused.
fn refusing() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

fn geniuz(home: &Path, proxy: &str, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_geniuz"));
    c.args(args)
        .env("GENIUZ_HOME", home)
        .env("GENIUZ_EMBED_SOCKET", format!("first-keep-test-{}", std::process::id()))
        .current_dir(home)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for name in ["GENIUZ_DB", "GENIUZ_STATION", "GENIUZ_EMBED_SPAWN", "GENIUZ_EMBED_URL", "GENIUZ_EMBED_MODEL", "GENIUZ_MODELS_PATH", "XDG_RUNTIME_DIR", "no_proxy", "NO_PROXY"] {
        c.env_remove(name);
    }
    for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        c.env_remove(name.to_lowercase()).env(name, proxy);
    }
    c
}

/// A data directory with one folder, Work, and no search model.
fn new_home() -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let out = geniuz(home.path(), "http://127.0.0.1:9", &["folder", "create", "Work"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let db = std::fs::read_dir(home.path()).unwrap().flatten().map(|e| e.path().join("memory.db")).find(|p| p.is_file()).unwrap();
    (home, db)
}

fn kept(db: &Path) -> i64 {
    rusqlite::Connection::open(db).unwrap().query_row("SELECT count(*) FROM memories", [], |r| r.get(0)).unwrap()
}

/// Everything the child says on standard output until `enough` is satisfied, or it ends.
fn said_soon(child: &mut Child, enough: fn(&str) -> bool) -> String {
    let mut out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut byte = [0u8; 1];
        while out.read(&mut byte).is_ok_and(|n| n == 1) && tx.send(byte[0]).is_ok() {}
    });
    let (started, mut said) = (Instant::now(), Vec::new());
    while !enough(&String::from_utf8_lossy(&said)) {
        let left = SOON.saturating_sub(started.elapsed());
        match rx.recv_timeout(left) {
            Ok(b) => said.push(b),
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&said).into_owned()
}

/// Until the fetch has reached the proxy: then the program is waiting on the network.
fn wait_for_the_fetch(taken: &AtomicUsize) {
    let started = Instant::now();
    while taken.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < Duration::from_secs(120), "the model was never asked for");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// On the command line the memory is in the file, and its address is said, while the
/// fetch still waits: with a network that answers nothing, or begins to and stops. Ended
/// then, the command has lost nothing, and the memory is found by its words.
#[test]
fn a_keep_is_written_and_said_before_the_model_is_fetched() {
    std::thread::scope(|s| {
        for first in [&b""[..], b"HTTP/1.1 200 Conn"] {
            for args in [
                &["keep", "-f", "Work", "-c", "the harbor plan", "-g", "harbor"][..],
                &["keep", "-f", "Work", "-c", "the harbor plan", "-g", "harbor", "--json"],
                &["capture", "-f", "Work", "harbor.md"],
            ] {
                s.spawn(move || {
                    let (home, db) = new_home();
                    std::fs::write(home.path().join("harbor.md"), "the harbor plan").unwrap();
                    let (url, taken) = proxy(first);
                    let mut child = geniuz(home.path(), &url, args).spawn().unwrap();
                    let said = said_soon(&mut child, |s| s.trim_end().lines().last().is_some_and(|l| l == "}" || (!s.starts_with('{') && l.contains("once the search model is") && s.ends_with('\n'))));
                    wait_for_the_fetch(&taken);
                    let running = child.try_wait().unwrap().is_none();
                    let there = kept(&db);
                    child.kill().unwrap();
                    child.wait().unwrap();
                    assert!(running, "{args:?}: it ended before it was stopped: {said}");
                    assert_eq!(there, 1, "{args:?}: the memory waited for the network: {said}");
                    assert!(said.contains("once the search model is"), "{args:?}: {said}");
                    if args.contains(&"--json") {
                        let v: serde_json::Value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said}"));
                        assert_eq!(v["embedded"], false);
                    }

                    // A search answers by the words, says so, and asks nothing of the network.
                    let before = taken.load(Ordering::SeqCst);
                    let started = Instant::now();
                    let out = geniuz(home.path(), &url, &["recall", "-f", "Work", "harbor"]).output().unwrap();
                    let text = String::from_utf8_lossy(&out.stdout);
                    assert!(out.status.success() && text.contains("harbor") && text.contains("keyword \"harbor\""), "{text}");
                    assert!(text.contains("isn't on this computer yet") && text.contains("The next keep brings it"), "{text}");
                    assert!(started.elapsed() < SOON, "the search waited");
                    assert_eq!(taken.load(Ordering::SeqCst), before, "the search went to the network");
                });
            }
        }
    });
}

/// Where the network refuses, the command ends by itself, and well: the memory is kept.
/// The keeps soon after it don't try again and wait for nothing.
#[test]
fn a_keep_succeeds_where_the_network_refuses() {
    let (home, db) = new_home();
    let url = refusing();
    let keep = ["keep", "-f", "Work", "-c", "the harbor plan", "-g", "harbor"];
    let out = geniuz(home.path(), &url, &keep).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && stderr.contains("couldn't be fetched"), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("✅ Kept ") && stdout.trim_end().lines().count() == 1, "{stdout}");
    let out = geniuz(home.path(), &url, &keep).output().unwrap();
    assert!(out.status.success() && !String::from_utf8_lossy(&out.stderr).contains("etch"), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(kept(&db), 2);
    // A search says what is so: nothing brings the model right after that.
    let recall = || String::from_utf8(geniuz(home.path(), &url, &["recall", "-f", "Work", "harbor"]).output().unwrap().stdout).unwrap();
    let text = recall();
    assert!(text.contains("couldn't be fetched a short while ago") && !text.contains("The next keep brings it"), "{text}");
    let lock = std::fs::File::create(home.path().join("models").join("download.lock")).unwrap();
    lock.lock().unwrap();
    let text = recall();
    assert!(text.contains("It is being fetched now"), "{text}");
}

/// Two servers at once: each keeps at once, and only one of them fetches.
#[test]
fn two_servers_keep_at_once_and_one_fetches() {
    let (home, db) = new_home();
    let (url, taken) = proxy(b"");
    let mut servers = Vec::new();
    for n in 1..=2 {
        let mut server = geniuz(home.path(), &url, &["mcp", "serve"]).spawn().unwrap();
        let mut stdin = server.stdin.take().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":{n},"method":"tools/call","params":{{"name":"keep","arguments":{{"folder":"Work","content":"the harbor plan","gist":"harbor"}}}}}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{{"name":"recall","arguments":{{"folder":"Work","query":"harbor"}}}}}}"#).unwrap();
        let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || while let Some(Ok(l)) = lines.next() { if tx.send(l).is_err() { return } });
        let answer = rx.recv_timeout(SOON).expect("the keep was not answered");
        assert!(answer.contains(r#""isError":false"#) && answer.contains("until the search model is on this computer"), "{answer}");
        assert_eq!(kept(&db), n);
        let found = rx.recv_timeout(SOON).expect("the search was not answered");
        assert!(found.contains("harbor") && found.contains(r#"keyword \"harbor\""#), "{found}");
        servers.push((server, stdin));
    }
    wait_for_the_fetch(&taken);
    std::thread::sleep(Duration::from_secs(3));
    let asked = taken.load(Ordering::SeqCst);
    for (mut server, _stdin) in servers {
        server.kill().unwrap();
        server.wait().unwrap();
    }
    assert_eq!(asked, 1, "both servers fetched the model");
}

/// While another of Geniuz's programs is fetching, a keep on the command line doesn't wait
/// for it, and begins no fetch of its own.
#[test]
fn a_keep_beside_a_fetch_under_way_ends_at_once() {
    let (home, db) = new_home();
    let (url, taken) = proxy(b"");
    std::fs::create_dir_all(home.path().join("models")).unwrap();
    let lock = std::fs::File::create(home.path().join("models").join("download.lock")).unwrap();
    lock.lock().unwrap();
    let started = Instant::now();
    let mut child = geniuz(home.path(), &url, &["keep", "-f", "Work", "-c", "the harbor plan", "-g", "harbor"]).spawn().unwrap();
    let ended = loop {
        if let Some(status) = child.try_wait().unwrap() { break Some(status) }
        if started.elapsed() > SOON { child.kill().unwrap(); child.wait().unwrap(); break None }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(ended.is_some_and(|status| status.success()), "it waited for the other fetch: {ended:?}");
    assert_eq!((kept(&db), taken.load(Ordering::SeqCst)), (1, 0));
}

/// An embedding service that answers at `/api/tags` and never at `/api/embed`. What it was
/// asked is kept.
fn stalling_service() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api/embed", listener.local_addr().unwrap());
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = asked.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(&stream).read_line(&mut line);
            if line.contains("/api/tags") {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            } else {
                held.push(stream);
            }
            kept.lock().unwrap().push(line);
        }
    });
    (url, asked)
}

/// The built-in model comes first. A service set up beside it is asked nothing while the
/// model could still be fetched, and doesn't stop the fetch; once a fetch has failed it
/// stands in, and Kept is said before it is waited for.
#[test]
fn a_service_stands_in_only_when_the_model_cannot_be_had() {
    let (home, db) = new_home();
    let (service, asked) = stalling_service();
    let (url, taken) = proxy(b"");
    let with = |proxy: &str, args: &[&str]| { let mut c = geniuz(home.path(), proxy, args); c.env("GENIUZ_EMBED_URL", &service).env("NO_PROXY", "127.0.0.1"); c };
    let keep = ["keep", "-f", "Work", "-c", "the harbor plan", "-g", "harbor"];

    let mut child = with(&url, &keep).spawn().unwrap();
    wait_for_the_fetch(&taken);
    child.kill().unwrap();
    child.wait().unwrap();
    let out = with(&url, &["recall", "-f", "Work", "harbor"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("The next keep brings it"), "{}", String::from_utf8_lossy(&out.stdout));
    assert!(asked.lock().unwrap().is_empty(), "the service was asked: {:?}", asked.lock().unwrap());

    std::fs::write(home.path().join("models").join("fetch.failed"), "no network").unwrap();
    let mut child = with(&url, &keep).spawn().unwrap();
    let said = said_soon(&mut child, |s| s.contains("Kept "));
    let started = Instant::now();
    while !asked.lock().unwrap().iter().any(|l| l.contains("/api/embed")) {
        assert!(started.elapsed() < SOON * 3, "the service never stood in");
        std::thread::sleep(Duration::from_millis(50));
    }
    let running = child.try_wait().unwrap().is_none();
    let there = kept(&db);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(running && said.starts_with("✅ Kept "), "Kept waited for the service: {said:?}");
    assert_eq!(there, 2);
}

/// Where the engine can't run on this computer, a backfill says that, and not that the
/// model isn't here yet.
#[test]
fn a_backfill_says_that_the_engine_cannot_run() {
    let (home, _db) = new_home();
    let url = refusing();
    // The first fetch checks the engine, and leaves a note that names this program and
    // computer; the note is then given the other answer.
    let out = geniuz(home.path(), &url, &["keep", "-f", "Work", "-c", "the harbor plan", "-g", "harbor"]).output().unwrap();
    assert!(out.status.success());
    let note = home.path().join("models").join("engine-geniuz.checked");
    let who = std::fs::read_to_string(&note).unwrap().lines().next().unwrap().to_string();
    std::fs::write(&note, format!("{who}\nfails: The built-in search model can't run on this computer\n")).unwrap();
    let out = geniuz(home.path(), &url, &["backfill", "-f", "Work"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("can't run on this computer"), "{said}");
    assert!(!said.contains("isn't on this computer yet"), "{said}");
}

/// The helper serves the built-in model and nothing else: what it answers is taken for
/// that model's. Where a service stands in, it says so and ends.
#[test]
fn the_helper_does_not_serve_a_service() {
    let (home, _db) = new_home();
    let (service, asked) = stalling_service();
    std::fs::create_dir_all(home.path().join("models")).unwrap();
    std::fs::write(home.path().join("models").join("fetch.failed"), "no network").unwrap();
    let mut helper = Command::new(env!("CARGO_BIN_EXE_geniuz-embed"));
    for (name, value) in geniuz(home.path(), "http://127.0.0.1:9", &[]).get_envs() {
        match value { Some(v) => helper.env(name, v), None => helper.env_remove(name) };
    }
    // Should it serve after all, it ends by itself soon.
    let out = helper.env("GENIUZ_EMBED_URL", &service).env("NO_PROXY", "127.0.0.1").env("GENIUZ_EMBED_IDLE", "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("serves no other"), "{said}");
    assert!(asked.lock().unwrap().iter().any(|l| l.contains("/api/tags")), "no service was found to refuse");
}

/// A search on the command line never downloads: not itself, and not through the helper it
/// may start.
#[test]
fn a_search_on_the_command_line_never_downloads() {
    let (home, _db) = new_home();
    let (url, taken) = proxy(b"");
    let out = geniuz(home.path(), &url, &["recall", "-f", "Work", "harbor"]).env("GENIUZ_EMBED_SPAWN", "1").output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("The next keep brings it"), "{}", String::from_utf8_lossy(&out.stdout));
    let mut helper = Command::new(env!("CARGO_BIN_EXE_geniuz-embed"));
    for (name, value) in geniuz(home.path(), &url, &[]).get_envs() {
        match value { Some(v) => helper.env(name, v), None => helper.env_remove(name) };
    }
    let out = helper.output().unwrap();
    assert!(!out.status.success(), "the helper served without a model");
    assert_eq!(taken.load(Ordering::SeqCst), 0, "something went to the network");
}

/// A server's search by meaning is answered at once by words, and has the model fetched
/// beside it: memories brought from another computer may only ever be asked for. The
/// newest memories, or an address, fetch nothing.
#[test]
fn a_servers_search_fetches_the_model_beside_its_answer() {
    let (home, _db) = new_home();
    let (url, taken) = proxy(b"");
    let mut server = geniuz(home.path(), &url, &["mcp", "serve"]).spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let mut ask = |args: &str| {
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"recall","arguments":{args}}}}}"#).unwrap();
        lines.next().unwrap().unwrap()
    };
    ask(r#"{"folder":"Work"}"#);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(taken.load(Ordering::SeqCst), 0, "listing went to the network");
    let started = Instant::now();
    let said = ask(r#"{"folder":"Work","query":"harbor"}"#);
    assert!(said.contains("Geniuz fetches it in the background"), "{said}");
    assert!(started.elapsed() < SOON, "the answer waited for the fetch");
    wait_for_the_fetch(&taken);
    server.kill().unwrap();
    server.wait().unwrap();
}

/// A server under test, asked one thing at a time.
struct Server { child: Child, stdin: std::process::ChildStdin, answers: std::sync::mpsc::Receiver<String>, said: Arc<std::sync::Mutex<String>> }

impl Server {
    fn start(mut command: Command) -> Self {
        let mut child = command.args(["mcp", "serve"]).spawn().unwrap();
        let (tx, answers) = std::sync::mpsc::channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || for l in BufReader::new(out).lines().map_while(Result::ok) { if tx.send(l).is_err() { return } });
        let said = Arc::new(std::sync::Mutex::new(String::new()));
        let (err, saying) = (child.stderr.take().unwrap(), said.clone());
        std::thread::spawn(move || for l in BufReader::new(err).lines().map_while(Result::ok) { *saying.lock().unwrap() += &(l + "\n"); });
        Server { stdin: child.stdin.take().unwrap(), child, answers, said }
    }
    fn ask(&mut self, tool: &str, args: serde_json::Value) -> String {
        let request = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } });
        writeln!(self.stdin, "{request}").unwrap();
        let answer: serde_json::Value = serde_json::from_str(&self.answers.recv_timeout(SOON).expect("no answer")).unwrap();
        answer["result"]["content"][0]["text"].as_str().unwrap().to_string()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A fetch is said to be under way only while one is. Soon after one that failed, and
/// where the model has nowhere to go, that is what is said.
#[test]
fn a_server_says_what_became_of_the_fetch() {
    let search = || serde_json::json!({ "folder": "Work", "query": "harbor" });
    let (home, _db) = new_home();
    let mut server = Server::start(geniuz(home.path(), &refusing(), &[]));
    let first = server.ask("recall", search());
    assert!(first.contains("in the background"), "{first}");
    let started = Instant::now();
    while !server.said.lock().unwrap().contains("couldn't be fetched") {
        assert!(started.elapsed() < SOON * 3, "the fetch never failed");
        std::thread::sleep(Duration::from_millis(50));
    }
    // The thread says so just before it ends.
    std::thread::sleep(Duration::from_millis(500));
    for args in [search(), serde_json::json!({ "all": true, "query": "harbor" })] {
        let then = server.ask("recall", args);
        assert!(then.contains("couldn't be fetched just now") && !then.contains("in the background"), "{then}");
    }

    let in_the_way = home.path().join("a-file");
    std::fs::write(&in_the_way, "").unwrap();
    let mut command = geniuz(home.path(), &refusing(), &[]);
    command.env("GENIUZ_MODELS_PATH", in_the_way.join("models"));
    let nowhere = Server::start(command).ask("recall", search());
    assert!(nowhere.contains("can't be written to") && !nowhere.contains("in the background"), "{nowhere}");
}

/// A service that answers everything with the same 384 numbers.
fn answering_service() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api/embed", listener.local_addr().unwrap());
    std::thread::spawn(move || for mut stream in listener.incoming().flatten() {
        let mut request = BufReader::new(&stream);
        let (mut line, mut length) = (String::new(), 0);
        while request.read_line(&mut line).is_ok_and(|n| n > 2) {
            if let Some(n) = line.to_lowercase().strip_prefix("content-length:") { length = n.trim().parse().unwrap(); }
            line.clear();
        }
        let _ = request.read_exact(&mut vec![0; length]);
        let body = serde_json::json!({ "embeddings": [vec![0.05; 384]] }).to_string();
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    });
    url
}

/// Where a service read the question, the answer did not go by words, and isn't said to:
/// only that a memory kept before it stood in has no embedding yet.
#[test]
fn an_answer_through_a_service_is_not_said_to_go_by_words() {
    let (home, _db) = new_home();
    let out = geniuz(home.path(), &refusing(), &["keep", "-f", "Work", "-c", "kept before", "-g", "before"]).output().unwrap();
    assert!(out.status.success());
    let mut command = geniuz(home.path(), &refusing(), &[]);
    command.env("GENIUZ_EMBED_URL", answering_service()).env("NO_PROXY", "127.0.0.1");
    let mut server = Server::start(command);
    let kept = server.ask("keep", serde_json::json!({ "folder": "Work", "content": "the harbor plan", "gist": "harbor" }));
    assert!(kept.starts_with("Kept (") && !kept.contains("without"), "{kept}");
    let found = server.ask("recall", serde_json::json!({ "folder": "Work", "query": "the quay" }));
    assert!(found.contains("search \"the quay\""), "{found}");
    assert!(found.contains("(1 memory not embedded yet, so results may be incomplete.)"), "{found}");
    assert!(!found.contains("by words") && !found.contains("in the background") && !found.contains("close to what"), "{found}");
}

/// With the real model, which is looked for where GENIUZ_TEST_MODELS says: memories kept
/// through a server while the model is on its way get their vectors once it is here.
#[test]
#[ignore = "needs the search model: GENIUZ_TEST_MODELS=<directory holding model.onnx and tokenizer.json>"]
fn a_server_fills_in_what_it_kept_once_the_model_is_here() {
    let from = PathBuf::from(std::env::var_os("GENIUZ_TEST_MODELS").expect("GENIUZ_TEST_MODELS"));
    let (home, db) = new_home();
    let models = home.path().join("models");
    std::fs::create_dir_all(&models).unwrap();
    // As another program fetching it would.
    let lock = std::fs::File::create(models.join("download.lock")).unwrap();
    lock.lock().unwrap();
    let (url, taken) = proxy(b"");
    let mut server = geniuz(home.path(), &url, &["mcp", "serve"]).spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    for n in 1..=2 {
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":{n},"method":"tools/call","params":{{"name":"keep","arguments":{{"folder":"Work","content":"harbor plan {n}","gist":"harbor"}}}}}}"#).unwrap();
        assert!(lines.next().unwrap().unwrap().contains("until the search model is on this computer"));
    }
    std::thread::sleep(Duration::from_secs(1));
    for name in ["model.onnx", "tokenizer.json"] {
        std::fs::copy(from.join(name), models.join(name)).unwrap();
    }
    drop(lock);
    let vectors = || -> i64 { rusqlite::Connection::open(&db).unwrap().query_row(
        "SELECT (SELECT count(*) FROM memory_embeddings WHERE length(embedding) = 1536) + (SELECT count(*) FROM memory_gist_embeddings WHERE length(embedding) = 1536)", [], |r| r.get(0)).unwrap() };
    let started = Instant::now();
    while vectors() < 4 {
        assert!(started.elapsed() < Duration::from_secs(120), "{} vectors of 4", vectors());
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(taken.load(Ordering::SeqCst), 0, "it went to the network for a model that was here");
    drop(stdin);
    server.wait().unwrap();
}
