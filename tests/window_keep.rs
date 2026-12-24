//! The calls the window makes, in a program that goes on running. A file of its own: it
//! sets this program's own environment, which tests beside it would share.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// With no search model and a network that answers nothing, a keep and a search made
/// through the library return at once, the memories are written, and one fetch goes on
/// beside them.
#[test]
fn a_keep_through_the_library_never_waits_for_the_network() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let taken = Arc::new(AtomicUsize::new(0));
    let count = taken.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            count.fetch_add(1, Ordering::SeqCst);
            held.push(stream);
        }
    });
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("GENIUZ_HOME", home.path());
    std::env::set_var("GENIUZ_EMBED_SOCKET", format!("window-keep-test-{}", std::process::id()));
    for name in ["GENIUZ_DB", "GENIUZ_STATION", "GENIUZ_EMBED_SPAWN", "GENIUZ_EMBED_URL", "GENIUZ_EMBED_MODEL", "GENIUZ_MODELS_PATH",
                 "XDG_RUNTIME_DIR", "no_proxy", "NO_PROXY", "all_proxy", "https_proxy", "http_proxy"] {
        std::env::remove_var(name);
    }
    for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        std::env::set_var(name, &proxy);
    }

    let folder = geniuz::folders::Registry::from_env().create("Work", "", None).unwrap();
    let db = geniuz::db::DatabaseManager::open_existing(&folder.db_path.to_string_lossy()).unwrap();
    let started = Instant::now();
    let first = db.keep_with_images("the harbor plan", "harbor", None, &[], None).unwrap();
    assert!(!first.embedded && first.waiting_for_model);
    let reply = db.keep("a reply about the harbor", "harbor reply", Some(&first.uuid)).unwrap();
    assert!(geniuz::embedding::create_backend().is_err(), "a backend was made without a model");
    let found = db.search("harbor", &geniuz::window::Window::all(), 10, None).unwrap();
    assert!(started.elapsed() < Duration::from_secs(20), "something waited for the network");
    assert!(found.by_words && found.entries.len() == 2);
    assert_eq!(db.get_by_uuid_prefix(&reply.uuid).unwrap().unwrap().parent_uuid.as_deref(), Some(first.memory_uuid.as_str()));

    let started = Instant::now();
    while taken.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < Duration::from_secs(120), "the model was never asked for");
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(taken.load(Ordering::SeqCst), 1, "more than one fetch was begun");
}
