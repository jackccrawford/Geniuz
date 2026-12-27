//! Embedding backend for semantic search
//!
//! Built-in ONNX Runtime with paraphrase-multilingual-MiniLM-L12-v2.
//! 384-dim, INT8 quantized, downloaded once, by [`fetch_model`] and nothing else:
//! loading a backend never waits on a network, so nor does a keep or a search.
//! Falls back to ollama if ONNX fails.
//!
//! The model is a snapshot: one fixed revision, never followed upstream (Jack, 16 Nov
//! 2026: "we snapshot the onnx. no need to update it. we find a way to validate it").
//! Geniuz carries the SHA-256 of each file and loads nothing that doesn't match, so the
//! signed program vouches for the model it runs.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use ort::value::Tensor;

/// The snapshot's revision on Hugging Face. A revision is a commit: what it names
/// cannot change, unlike `main`.
const HF_BASE_URL: &str = "https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2/resolve/e8f8c211226b894fcb81acc59f3b34ba3efd5f42";
pub(crate) const EMBEDDING_DIM: usize = 384;

/// One file of the snapshot: where it is fetched from, and what it must be.
#[derive(Clone, Copy)]
pub(crate) struct Pinned {
    pub remote: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

fn pinned_model() -> Pinned {
    if cfg!(target_arch = "aarch64") {
        Pinned {
            remote: "onnx/model_qint8_arm64.onnx",
            sha256: "783fea82d71a58179b830a4dbd2d58447e640609e98eedf9ffa12622d375a672",
            bytes: 118_412_398,
        }
    } else {
        Pinned {
            remote: "onnx/model_quint8_avx2.onnx",
            sha256: "98a01d88b7de996cdea58c32ca71208c09968d143798814b2ea09d3439dc334f",
            bytes: 118_453_870,
        }
    }
}

const PINNED_TOKENIZER: Pinned = Pinned {
    remote: "tokenizer.json",
    sha256: "2c3387be76557bd40970cec13153b3bbf80407865484b209e655e5e4729076b8",
    bytes: 9_081_518,
};

fn default_models_dir() -> PathBuf {
    crate::data_dir().join("models")
}

/// Where the search model's files live: `GENIUZ_MODELS_PATH`, or `models` in the data directory.
pub(crate) fn models_dir() -> PathBuf {
    #[cfg(test)]
    crate::tests::own_search_setup();
    std::env::var("GENIUZ_MODELS_PATH").map(PathBuf::from).unwrap_or_else(|_| default_models_dir())
}

/// The name of the backend that is an embedding service, standing in for the built-in
/// model. What it makes is not comparable with what the model makes.
pub const SERVICE: &str = "ollama";

pub trait EmbeddingBackend {
    fn embed(&self, text: &str) -> Result<Vec<f32>, String>;
    fn name(&self) -> &str;
    /// Whether it embeds at all. Only [`NotHereYet`] doesn't.
    fn embeds(&self) -> bool { true }
}

/// Why no backend loads while the model's files aren't on this computer.
pub const NOT_HERE_YET: &str = "The search model isn't on this computer yet";

/// A backend that embeds nothing, as while the model's files aren't on this computer: a
/// memory is kept without an embedding, and a search reads its question by its words.
pub struct NotHereYet;

impl EmbeddingBackend for NotHereYet {
    fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Err(NOT_HERE_YET.to_string()) }
    fn name(&self) -> &str { "not here yet" }
    fn embeds(&self) -> bool { false }
}

// =============================================================================
// Built-in ONNX backend
// =============================================================================

pub struct BuiltinBackend {
    session: Mutex<ort::session::Session>,
    tokenizer: tokenizers::Tokenizer,
}

impl BuiltinBackend {
    pub fn new() -> Result<Self, String> {
        let models_dir = models_dir();
        if !model_is_in(&models_dir) {
            return Err(NOT_HERE_YET.to_string());
        }
        let model_path = models_dir.join("model.onnx");
        let tokenizer_path = models_dir.join("tokenizer.json");

        // The engine is started here only once a throwaway copy of this program has
        // started it and lived (see `engine`): on a processor it doesn't expect it can
        // stop the whole program, and a keep must never be lost to that.
        crate::engine::ready(&models_dir)?;
        load_engine_library()?;

        let session = ort::session::Session::builder()
            .map_err(|e| format!("Failed to create ONNX session builder: {}", e))?
            .with_intra_threads(2)
            .map_err(|e| format!("Failed to set thread count: {}", e))?
            .commit_from_file(&model_path)
            .map_err(|e| format!("Failed to load ONNX model: {}", e))?;

        let mut tokenizer = tokenizers::Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| format!("Failed to load tokenizer: {}", e))?;

        // 512 tokens max (model supports it, default is 128)
        let truncation = tokenizers::TruncationParams {
            max_length: 512,
            strategy: tokenizers::TruncationStrategy::LongestFirst,
            ..Default::default()
        };
        tokenizer.with_truncation(Some(truncation))
            .map_err(|e| format!("Failed to set truncation: {}", e))?;

        Ok(Self { session: Mutex::new(session), tokenizer })
    }

    fn infer(&self, text: &str) -> Result<Vec<f32>, String> {
        let encoding = self.tokenizer.encode(for_the_model(text), true)
            .map_err(|e| format!("Tokenization failed: {}", e))?;

        let input_ids: Vec<i64> = encoding.get_ids().iter().map(|&id| id as i64).collect();
        let attention_mask: Vec<i64> = encoding.get_attention_mask().iter().map(|&m| m as i64).collect();
        let token_type_ids: Vec<i64> = encoding.get_type_ids().iter().map(|&t| t as i64).collect();
        let seq_len = input_ids.len();

        let shape = vec![1i64, seq_len as i64];
        let input_ids_tensor = Tensor::from_array((shape.clone(), input_ids))
            .map_err(|e| format!("Failed to create input_ids tensor: {}", e))?;
        let attention_mask_tensor = Tensor::from_array((shape.clone(), attention_mask.clone()))
            .map_err(|e| format!("Failed to create attention_mask tensor: {}", e))?;
        let token_type_ids_tensor = Tensor::from_array((shape, token_type_ids))
            .map_err(|e| format!("Failed to create token_type_ids tensor: {}", e))?;

        let mut session = self.session.lock()
            .map_err(|e| format!("Session lock poisoned: {}", e))?;
        let outputs = session.run(ort::inputs! {
            "input_ids" => input_ids_tensor,
            "attention_mask" => attention_mask_tensor,
            "token_type_ids" => token_type_ids_tensor,
        }).map_err(|e| format!("ONNX inference failed: {}", e))?;

        let output_value = &outputs[0];
        let (output_shape, output_data) = output_value
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("Failed to extract output tensor: {}", e))?;
        // Read as if it were the right shape, an answer of another would be cut into
        // numbers that mean nothing, and stored as this memory's meaning for good.
        right_shape(output_shape, output_data.len(), seq_len)?;

        let mut pooled = vec![0.0f32; EMBEDDING_DIM];
        let mut mask_sum = 0.0f32;
        for token_idx in 0..seq_len {
            let mask_val = attention_mask[token_idx] as f32;
            mask_sum += mask_val;
            let offset = token_idx * EMBEDDING_DIM;
            for dim in 0..EMBEDDING_DIM {
                pooled[dim] += output_data[offset + dim] * mask_val;
            }
        }
        if mask_sum > 0.0 {
            for dim in 0..EMBEDDING_DIM {
                pooled[dim] /= mask_sum;
            }
        }

        let norm: f32 = pooled.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in &mut pooled {
                *v /= norm;
            }
        }

        Ok(pooled)
    }
}

/// One row of [`EMBEDDING_DIM`] numbers for each piece of the text, and nothing else.
fn right_shape(shape: &[i64], numbers: usize, pieces: usize) -> Result<(), String> {
    if *shape == [1, pieces as i64, EMBEDDING_DIM as i64] && numbers == pieces * EMBEDDING_DIM {
        return Ok(());
    }
    Err(format!("the search model answered in the shape {:?} where [1, {}, {}] was expected", shape, pieces, EMBEDDING_DIM))
}

/// What of a text the model reads. It reads the first 512 tokens, a few kilobytes of
/// ordinary text, so the tokenizer is given the first 64 KB at most: handed a whole
/// file of hundreds of megabytes, it would use many times that in memory before
/// cutting it to 512 tokens.
fn for_the_model(text: &str) -> &str {
    const ENOUGH: usize = 64 * 1024;
    let text = text.trim();
    if text.len() <= ENOUGH {
        return text;
    }
    let mut end = ENOUGH;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Have the model and its tokenizer in `models_dir`, each exactly the snapshot.
/// Where they aren't here yet, `engine_starts` is asked first whether the engine
/// starts on this computer at all: on a processor that can't run it, the engine stops
/// while its library loads, before any model is read, so a computer that can't use
/// the model finds that out without downloading it.
fn have_model_files(
    models_dir: &Path, base_url: &str, engine_starts: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let model_path = models_dir.join("model.onnx");
    let tokenizer_path = models_dir.join("tokenizer.json");
    if model_is_in(models_dir) {
        return Ok(());
    }
    engine_starts(models_dir)?;
    ensure_verified(&model_path, pinned_model(), "model", base_url)?;
    ensure_verified(&tokenizer_path, PINNED_TOKENIZER, "tokenizer", base_url)?;
    Ok(())
}

/// Start the engine, then load the model and run it once. This is the whole of the
/// engine check, run in the throwaway copy: if the engine can't work on this computer,
/// it is this call that never returns. Without the model here yet, only the engine is
/// started, and the answer is `false`: the model is fetched once that has lived.
pub(crate) fn run_model_once() -> Result<bool, String> {
    load_engine_library()?;
    drop(ort::session::Session::builder().map_err(|e| format!("Failed to start the search engine: {}", e))?);
    if !model_is_here() {
        return Ok(false);
    }
    let backend = BuiltinBackend::new()?;
    let meaning = backend.infer("Is the search engine working on this computer?")?;
    if meaning.len() != EMBEDDING_DIM {
        return Err(format!("the search model answered with {} numbers where {} were expected", meaning.len(), EMBEDDING_DIM));
    }
    Ok(true)
}

/// On Linux the engine is a library file shipped beside Geniuz, opened here the first
/// time the model is wanted and not when the program starts. Until 5.2.0 the program
/// was linked to it, so on a computer where the library couldn't load, nothing ran.
#[cfg(target_os = "linux")]
fn load_engine_library() -> Result<(), String> {
    static LOADED: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    LOADED.get_or_init(|| {
        let lib = crate::engine::library().ok_or_else(|| {
            "the search engine's library (libonnxruntime.so.1.22.0) wasn't found beside Geniuz. \
             It comes in the same download; keep the files together, or set GENIUZ_ENGINE_LIB to it.".to_string()
        })?;
        ort::init_from(&lib)
            .map_err(|e| format!("the search engine's library couldn't be opened ({}): {}", lib.display(), e))?
            .commit();
        leave_before_the_library_is_taken_down();
        Ok(())
    }).clone()
}

/// A library opened while the program runs is taken down, at exit, before the program's
/// own exit code runs. `ort` releases the engine from that exit code, so it would call
/// into a library already dismantled: on a Raspberry Pi 5 every command that had used
/// the model printed its answer and then died with a memory fault (4 Dec 2026). With
/// the library linked at build time, as before 5.2.0, the order is the other way round.
///
/// So once the library is open, the process ends at the first step of exiting, with
/// the status it was exiting with, and nothing of the engine is torn down piece by
/// piece. Rust has flushed its own output by then; the C library's is flushed here.
/// The engine holds nothing that outlives the process: no file is left half-written.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn leave_before_the_library_is_taken_down() {
    extern "C" {
        // glibc: like `atexit`, and the handler is told the exit status.
        fn on_exit(handler: extern "C" fn(libc::c_int, *mut libc::c_void), arg: *mut libc::c_void) -> libc::c_int;
    }
    extern "C" fn leave(status: libc::c_int, _: *mut libc::c_void) {
        unsafe {
            libc::fflush(std::ptr::null_mut());
            libc::_exit(status);
        }
    }
    // Handlers run last-registered first, and the library registered its own when it
    // was opened, a moment ago: this one runs before them.
    unsafe { on_exit(leave, std::ptr::null_mut()); }
}

#[cfg(all(target_os = "linux", not(target_env = "gnu")))]
fn leave_before_the_library_is_taken_down() {}

/// On Mac and Windows the engine is part of the program: nothing to open.
#[cfg(not(target_os = "linux"))]
fn load_engine_library() -> Result<(), String> {
    Ok(())
}

impl EmbeddingBackend for BuiltinBackend {
    fn embed(&self, text: &str) -> Result<Vec<f32>, String> { self.infer(text) }
    fn name(&self) -> &str { "builtin" }
}

/// SHA-256 of a file, as lowercase hex.
pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| format!("couldn't open {}: {}", path.display(), e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("couldn't read {}: {}", path.display(), e))?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{:02x}", b)).collect())
}

/// Where the note that a file was checked is kept: beside the file.
fn checked_note(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".verified");
    path.with_file_name(name)
}

/// The file's size and modification time, as written in the note: a change in either
/// means the file is hashed again.
fn stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{} {}.{:09}", meta.len(), modified.as_secs(), modified.subsec_nanos()))
}

/// Whether only this user can put files in `dir`. Elsewhere, a note that a file was
/// checked is worth nothing: whoever can swap the file can also restore its size and time.
fn only_we_can_write(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        matches!(std::fs::metadata(dir), Ok(m) if m.uid() == unsafe { libc::geteuid() } && m.permissions().mode() & 0o022 == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        true
    }
}

/// Write the note that a file was checked, never through a link someone left in its place.
fn write_checked_note(note: &Path, text: &str) {
    use std::io::Write;
    let _ = std::fs::remove_file(note);
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(note) {
        let _ = f.write_all(text.as_bytes());
    }
}

/// Whether the file at `path` is the pinned one. Hashing 118 MB on every load would
/// slow each keep, so a match is written down with the file's size and time, and the
/// file is hashed again only when those change. That shortcut is taken only in a
/// directory nobody else can write to; anywhere else the file is hashed every time.
/// (Where only its owner can write, anything able to swap the file could as easily
/// patch the program.)
pub(crate) fn is_pinned(path: &Path, pinned: Pinned) -> Result<bool, String> {
    let now = stamp(path).ok_or_else(|| format!("couldn't read {}", path.display()))?;
    let note = checked_note(path);
    let expected = format!("{} {}", pinned.sha256, now);
    let trust_note = path.parent().map(only_we_can_write).unwrap_or(false);
    // A note never vouches for a file of the wrong size, whatever it says.
    let right_size = std::fs::metadata(path).map(|m| m.len() == pinned.bytes).unwrap_or(false);
    if trust_note && right_size && std::fs::read_to_string(&note).map(|s| s.trim() == expected).unwrap_or(false) {
        return Ok(true);
    }
    let matches = right_size && sha256_file(path)? == pinned.sha256;
    if matches {
        if trust_note {
            write_checked_note(&note, &format!("{}\n", expected));
        }
    } else {
        let _ = std::fs::remove_file(&note);
    }
    Ok(matches)
}

/// Make sure `path` holds the pinned file: check the one that is there, or fetch it.
/// A file that doesn't match is never loaded. It is set aside, not deleted, and the
/// pinned one is fetched in its place.
pub(crate) fn ensure_verified(path: &Path, pinned: Pinned, what: &str, base_url: &str) -> Result<(), String> {
    if path.exists() && is_pinned(path, pinned)? {
        return Ok(());
    }
    // Another program may be fetching it this moment: wait for it, then look again.
    let one_at_a_time = path.parent().and_then(|dir| one_download_at_a_time(dir, what));
    if path.exists() {
        if is_pinned(path, pinned)? {
            return Ok(());
        }
        let aside = path.with_extension(format!("unverified-{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ")));
        std::fs::rename(path, &aside).map_err(|e| format!(
            "The search {} at {} is not the one Geniuz ships with, and it couldn't be set aside ({}). It was not loaded.",
            what, path.display(), e
        ))?;
        eprintln!(
            "[geniuz] The search {} at {} was not the one Geniuz ships with. It was not loaded, and is kept as {}.",
            what, path.display(), aside.display()
        );
    }
    let url = format!("{}/{}", base_url, pinned.remote);
    eprintln!("[geniuz] Downloading the search {} from {}...", what, url);
    // While this program alone may download here, the file being fetched has one name;
    // otherwise each download has its own, so none can move or remove another's.
    let tmp_path = if one_at_a_time.is_some() {
        path.with_extension("tmp")
    } else {
        static DOWNLOADS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = DOWNLOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        path.with_extension(format!("{}-{}.tmp", std::process::id(), n))
    };
    // Where nobody else can write, what a try that was cut short got is kept, and the
    // next try asks only for the rest: on a slow line no one try may fetch it all.
    let carry_on = one_at_a_time.is_some() && path.parent().map(only_we_can_write).unwrap_or(false);
    download_verified(&url, path, pinned, &tmp_path, carry_on)?;
    eprintln!("[geniuz] Saved and checked: {}", path.display());
    Ok(())
}

/// The file whose lock says that a download is under way.
const DOWNLOAD_LOCK: &str = "download.lock";

/// One download at a time into `dir`, among all of Geniuz's programs: held until what
/// this returns is dropped, or the program ends however it ends. `None` where the system
/// can't lock a file there.
fn one_download_at_a_time(dir: &Path, what: &str) -> Option<std::fs::File> {
    let mut open = std::fs::OpenOptions::new();
    open.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.custom_flags(libc::O_NOFOLLOW);
    }
    let lock = open.open(dir.join(DOWNLOAD_LOCK)).ok()?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            eprintln!("[geniuz] Another Geniuz program is downloading the search {}; waiting for it to finish...", what);
            lock.lock().ok()?;
        }
        Err(_) => return None,
    }
    Some(lock)
}

/// Fetch `url` to `dest` by way of `tmp_path`, and put it in place only if it is exactly
/// the pinned file. Whatever goes wrong, nothing partial is left behind, except, with
/// `carry_on`, the part of the file that arrived before the line failed.
fn download_verified(url: &str, dest: &Path, pinned: Pinned, tmp_path: &Path, carry_on: bool) -> Result<(), String> {
    let result = download_verified_inner(url, dest, pinned, tmp_path, carry_on);
    if result.is_err() && !carry_on {
        let _ = std::fs::remove_file(tmp_path);
    }
    result
}

/// How long a download may go without a byte arriving, its first included, before it is
/// given up. It is a limit on silence and not on the whole: a slow line that still
/// delivers finishes, however long that takes.
const SILENCE: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 5 } else { 30 });

/// What arrives from the server.
enum Arrived {
    /// It answered; true when with only the part asked for.
    Answer { rest: bool },
    Bytes(Vec<u8>),
    End,
    /// It failed; `refused` when the server itself said no.
    Failed { why: String, refused: bool },
}

/// Ask for `url` from byte `have` on, on a thread of its own, and hand over what comes.
/// The library's limits cover each step, but none covers a body that stops arriving,
/// and a connection by way of a proxy has been seen to hang past them. So whoever
/// receives does the waiting, and stops when it chooses. A thread left behind that way
/// ends with its connection's own limits.
fn ask_for(url: &str, have: u64) -> Result<std::sync::mpsc::Receiver<Arrived>, String> {
    use std::io::Read;
    use std::time::Duration;
    let (tx, rx) = std::sync::mpsc::sync_channel(16);
    let url = url.to_string();
    std::thread::Builder::new().name("geniuz-fetch".into()).spawn(move || {
        let agent = ureq::Agent::config_builder()
            .timeout_resolve(Some(Duration::from_secs(10)))
            .timeout_connect(Some(Duration::from_secs(10)))
            // No limit on the answer alone: the library goes on counting it while the
            // file arrives, and would cut a slow line off. The receiver counts silence.
            .timeout_global(Some(Duration::from_secs(12 * 3600)))
            .build()
            .new_agent();
        let mut request = agent.get(&url);
        if have > 0 {
            request = request.header("Range", format!("bytes={}-", have));
        }
        let mut response = match request.call() {
            Ok(r) => r,
            Err(e) => {
                let refused = matches!(e, ureq::Error::StatusCode(_));
                let _ = tx.send(Arrived::Failed { why: format!("Download failed: {}", e), refused });
                return;
            }
        };
        let rest = response.status() == 206
            && response.headers().get("content-range").and_then(|v| v.to_str().ok())
                .is_some_and(|r| r.starts_with(&format!("bytes {}-", have)));
        if tx.send(Arrived::Answer { rest }).is_err() {
            return;
        }
        let mut reader = response.body_mut().as_reader();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let next = match reader.read(&mut buf) {
                Ok(0) => Arrived::End,
                Ok(n) => Arrived::Bytes(buf[..n].to_vec()),
                Err(e) => Arrived::Failed { why: format!("Download failed partway: {}", e), refused: false },
            };
            let last = !matches!(next, Arrived::Bytes(_));
            if tx.send(next).is_err() || last {
                return;
            }
        }
    }).map_err(|e| format!("Download failed: {}", e))?;
    Ok(rx)
}

fn download_verified_inner(url: &str, dest: &Path, pinned: Pinned, tmp_path: &Path, carry_on: bool) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let have = if carry_on { std::fs::metadata(tmp_path).map(|m| m.len()).unwrap_or(0) } else { 0 };
    let have = if have < pinned.bytes { have } else { 0 };
    let arriving = ask_for(url, have)?;
    let next = || arriving.recv_timeout(SILENCE).unwrap_or_else(|_| Arrived::Failed {
        why: format!("Download failed: nothing came from {} for {} seconds", host_of(url), SILENCE.as_secs()),
        refused: false,
    });
    let rest = match next() {
        Arrived::Answer { rest } => have > 0 && rest,
        Arrived::Failed { why, refused } => {
            // A server that won't give the rest gets asked for the whole file next time.
            if have > 0 && refused {
                let _ = std::fs::remove_file(tmp_path);
            }
            return Err(why);
        }
        Arrived::Bytes(_) | Arrived::End => return Err("Download failed: no answer came before the file".to_string()),
    };
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total: u64 = 0;
    let mut file = if rest {
        // What arrived before counts towards the checksum, read back from the file.
        let mut file = std::fs::OpenOptions::new().read(true).append(true).open(tmp_path)
            .map_err(|e| format!("Failed to open temp file: {}", e))?;
        loop {
            let n = file.read(&mut buf).map_err(|e| format!("Failed to read temp file: {}", e))?;
            if n == 0 { break; }
            total += n as u64;
            hasher.update(&buf[..n]);
        }
        file
    } else {
        // Made fresh, never through a link someone left in its place.
        let _ = std::fs::remove_file(tmp_path);
        std::fs::OpenOptions::new().write(true).create_new(true).open(tmp_path)
            .map_err(|e| format!("Failed to create temp file: {}", e))?
    };
    loop {
        let bytes = match next() {
            Arrived::Bytes(b) => b,
            Arrived::Failed { why, .. } => return Err(why),
            Arrived::End | Arrived::Answer { .. } => break,
        };
        total += bytes.len() as u64;
        // A file larger than the pinned one is already wrong; don't fill the disk finding out.
        if total > pinned.bytes {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("The download from {} is larger than the file Geniuz expects. It was discarded.", host_of(url)));
        }
        hasher.update(&bytes);
        file.write_all(&bytes).map_err(|e| format!("Failed to write model file: {}", e))?;
    }
    drop(file);
    let got: String = hasher.finalize().iter().map(|b| format!("{:02x}", b)).collect();
    if got != pinned.sha256 {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "The download from {} is not the file Geniuz expects (its checksum differs). It was discarded.",
            host_of(url)
        ));
    }
    std::fs::rename(&tmp_path, dest)
        .map_err(|e| format!("Failed to finalize download: {}", e))?;
    if let Some(now) = stamp(dest) {
        write_checked_note(&checked_note(dest), &format!("{} {}\n", pinned.sha256, now));
    }
    Ok(())
}

// =============================================================================
// Ollama fallback
// =============================================================================

pub struct OllamaBackend { url: String, model: String }

// Ollama's current embedding API is POST /api/embed with {model, input} and
// the response is {embeddings: [[...]]} — always a batched array, even for
// single input. The legacy /api/embeddings returned {embedding: [...]} for
// a {model, prompt} request. Newer Ollama versions (0.3+) may return 500
// on the legacy endpoint for some models, so we use the current API.
#[derive(Serialize)]
struct OllamaReq<'a> { model: &'a str, input: &'a str }
#[derive(Deserialize)]
struct OllamaResp { embeddings: Vec<Vec<f32>> }

impl OllamaBackend {
    pub fn new() -> Self {
        #[cfg(test)]
        crate::tests::own_search_setup();
        Self {
            url: std::env::var("GENIUZ_EMBED_URL")
                .unwrap_or_else(|_| "http://localhost:11434/api/embed".to_string()),
            model: std::env::var("GENIUZ_EMBED_MODEL")
                .unwrap_or_else(|_| "paraphrase-multilingual:278m".to_string()),
        }
    }
}

const SERVICE_ANSWERS_WITHIN: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 2 } else { 60 });

impl EmbeddingBackend for OllamaBackend {
    fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        // A service that takes the text and never answers must not hold a search. Loading
        // a model for the first time can take it a while.
        let mut response = ureq::post(&self.url)
            .config()
            .timeout_connect(Some(std::time::Duration::from_secs(5)))
            .timeout_global(Some(SERVICE_ANSWERS_WITHIN))
            .build()
            .send_json(&OllamaReq { model: &self.model, input: text.trim() })
            .map_err(|e| format!("Ollama request failed: {}", e))?;
        let resp: OllamaResp = response.body_mut().read_json()
            .map_err(|e| format!("Failed to parse Ollama response: {}", e))?;
        let embedding = resp.embeddings.into_iter().next()
            .ok_or_else(|| "Ollama returned no embeddings".to_string())?;
        if embedding.is_empty() { return Err("Ollama returned empty embedding".to_string()); }
        // Geniuz's index holds 384 numbers a memory. A model of another size (Ollama's
        // default here answers with 768) was stored anyway until 5.2.0, and every search
        // then skipped it as corrupted while the keep reported it searchable by meaning.
        // Kept through the helper, it was worse: the client took the first 384 numbers,
        // which search ranks as if they meant something (the client now refuses them).
        if embedding.len() != EMBEDDING_DIM {
            return Err(format!(
                "Ollama's model {} answers with {} numbers a text, and Geniuz's index holds {}. Search by meaning needs a {}-number model (GENIUZ_EMBED_MODEL)",
                self.model, embedding.len(), EMBEDDING_DIM, EMBEDDING_DIM
            ));
        }
        Ok(embedding)
    }
    fn name(&self) -> &str { SERVICE }
}

// =============================================================================
// Backend selection + search
// =============================================================================

/// `scheme://host:port` of an address, without any user, password, path or query.
fn host_of(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if scheme.is_empty() { host.to_string() } else { format!("{}://{}", scheme, host) }
}

// For this library's own tests, which have no model: what create_backend gives on the
// thread that sets it.
#[cfg(test)]
thread_local! {
    pub(crate) static TESTS_BACKEND: std::cell::Cell<Option<fn() -> Box<dyn EmbeddingBackend>>> = const { std::cell::Cell::new(None) };
}
#[cfg(test)]
fn tests_backend() -> Option<Result<Box<dyn EmbeddingBackend>, String>> {
    TESTS_BACKEND.get().map(|make| Ok(make()))
}

/// Set once this program has loaded the model.
static MODEL_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The model as this program has it loaded, for as long as anything here uses it: a
/// second user gets the same one. A session of its own for each would hold the model in
/// memory twice, and more than one in a program has given vectors of the wrong size on
/// Windows. Nothing is kept loaded that nobody holds.
fn shared_builtin() -> Result<Shared, String> {
    static LOADED: Mutex<std::sync::Weak<BuiltinBackend>> = Mutex::new(std::sync::Weak::new());
    // Held while it loads, so that two who ask at once don't both load it.
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(model) = loaded.upgrade() {
        return Ok(Shared(model));
    }
    let model = std::sync::Arc::new(BuiltinBackend::new()?);
    *loaded = std::sync::Arc::downgrade(&model);
    MODEL_LOADED.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(Shared(model))
}

struct Shared(std::sync::Arc<BuiltinBackend>);

impl EmbeddingBackend for Shared {
    fn embed(&self, text: &str) -> Result<Vec<f32>, String> { self.0.embed(text) }
    fn name(&self) -> &str { self.0.name() }
}

/// A backend for one question asked in many folders: the question is embedded once, and
/// one that couldn't be is not tried again for each folder. (A service that takes a text
/// and never answers holds its caller for a minute.) Other texts go to the backend, but
/// not after it has failed.
pub struct ForOneQuestion<'a> {
    backend: &'a dyn EmbeddingBackend,
    question: &'a str,
    answer: std::cell::OnceCell<Result<Vec<f32>, String>>,
}

impl<'a> ForOneQuestion<'a> {
    pub fn new(backend: &'a dyn EmbeddingBackend, question: &'a str) -> Self {
        Self { backend, question, answer: std::cell::OnceCell::new() }
    }
}

impl EmbeddingBackend for ForOneQuestion<'_> {
    fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        if text == self.question {
            return self.answer.get_or_init(|| self.backend.embed(text)).clone();
        }
        match self.answer.get() {
            Some(Err(why)) => Err(why.clone()),
            _ => self.backend.embed(text),
        }
    }
    fn name(&self) -> &str { self.backend.name() }
    fn embeds(&self) -> bool { self.backend.embeds() }
}

/// What embeds, from what is already on this computer. It never begins a download:
/// whoever keeps or searches must not wait on a network (see [`fetch_model`]).
pub fn create_backend() -> Result<Box<dyn EmbeddingBackend>, String> {
    #[cfg(test)]
    if let Some(made) = tests_backend() {
        return made;
    }
    match shared_builtin() {
        Ok(b) => Ok(Box::new(b)),
        // The built-in model comes first. A service only stands in for it once it is known
        // that the model can't be had here: until then nobody's text goes to one, and
        // nothing answers in the model's place while it could still be fetched.
        Err(e) if e == NOT_HERE_YET => {
            if model_cannot_be_had() { ollama_if_it_answers().map_err(|_| e) } else { Err(e) }
        }
        Err(e) => {
            // A computer whose processor can't run the engine was told so once, by the
            // check that found it. Saying it again on every keep would bury the keep.
            // Only that explanation is not repeated: a model file that fails its checksum, or
            // a download that fails, comes before the engine is asked and is always said.
            let known = crate::engine::status_line(&models_dir()).as_deref() == Some(e.as_str());
            if !known {
                eprintln!("[geniuz] The built-in search model couldn't load ({}); trying Ollama.", e);
            }
            ollama_if_it_answers()
        }
    }
}

/// Fetch the search model's files, each exactly the snapshot, and check that the engine
/// runs them. This is the only thing that downloads, and it can take minutes, so it is
/// never asked for before a memory is written or a search answered. Of several programs
/// one fetches; the others wait for it here and find the files.
pub fn fetch_model() -> Result<(), String> {
    let models_dir = models_dir();
    let had = model_is_in(&models_dir);
    let got = std::fs::create_dir_all(&models_dir)
        .map_err(|e| format!("Failed to create models directory: {}", e))
        .and_then(|()| have_model_files(&models_dir, HF_BASE_URL, crate::engine::starts));
    let failed = models_dir.join(FETCH_FAILED);
    match &got {
        Ok(()) => { let _ = std::fs::remove_file(&failed); }
        Err(why) => write_checked_note(&failed, why),
    }
    FETCH_HAS_FAILED.store(got.is_err(), std::sync::atomic::Ordering::Relaxed);
    if let Err(why) = got {
        return Err(why);
    }
    crate::engine::ready(&models_dir)?;
    // Said once, when the model arrives; every later load is quiet, so a keep prints
    // only what it kept.
    if !had {
        eprintln!("[geniuz] ✨ Search by meaning is ready. From now on, memories are found by what they mean, not only by their words.");
    }
    Ok(())
}

/// The note a fetch that failed leaves beside the model's files.
const FETCH_FAILED: &str = "fetch.failed";

/// Whether a fetch failed in the last ten minutes. On a network that lets nothing
/// through, each keep on the command line would otherwise try again, and hold its caller
/// until the try is given up.
pub fn fetch_failed_lately() -> bool {
    std::fs::metadata(models_dir().join(FETCH_FAILED)).and_then(|m| m.modified()).ok()
        .and_then(|at| at.elapsed().ok())
        .is_some_and(|ago| ago < std::time::Duration::from_secs(600))
}

/// Set when a fetch in this program failed, for where the note of it can't be written.
static FETCH_HAS_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether what is known says that the model can't be had: the last try at fetching it
/// failed, whenever that was, its folder can't be made, or it couldn't run here. A keep
/// goes on trying (see [`fetch_failed_lately`]).
fn model_cannot_be_had() -> bool {
    let dir = models_dir();
    FETCH_HAS_FAILED.load(std::sync::atomic::Ordering::Relaxed)
        || dir.join(FETCH_FAILED).exists()
        || std::fs::create_dir_all(&dir).is_err()
        || meaning_cannot_run().is_some()
}

/// Whether there is nowhere to put the model: its folder can't be made or written to. No
/// fetch can succeed until that changes, so none is promised.
pub fn nowhere_for_the_model() -> bool {
    !can_write_in(&models_dir())
}

/// Whether a file can be made in `dir`, which is made if need be. Tried with a new file
/// only: one that is already at that name, or a link to one somewhere else, is neither
/// opened nor removed, and settles nothing against the folder.
fn can_write_in(dir: &Path) -> bool {
    let probe = dir.join(format!("probe.{}", std::process::id()));
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => { let _ = std::fs::remove_file(&probe); true }
        Err(e) => e.kind() == std::io::ErrorKind::AlreadyExists,
    }
}

/// Whether another of Geniuz's programs is fetching the model this moment.
pub fn another_is_fetching() -> bool {
    std::fs::File::open(models_dir().join(DOWNLOAD_LOCK))
        .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Whether search by meaning only waits for the model to be fetched: it isn't here, and
/// nothing has shown that it couldn't run here.
pub fn waiting_for_model() -> bool {
    // What this program has loaded is here, and needs no second look at its files.
    !MODEL_LOADED.load(std::sync::atomic::Ordering::Relaxed) && !model_is_here() && meaning_cannot_run().is_none()
}

/// [`create_backend`], fetching the model first if it isn't here: for work whose whole
/// purpose is the vectors (backfill), and once a kept memory is written.
pub fn create_backend_fetching() -> Result<Box<dyn EmbeddingBackend>, String> {
    if !waiting_for_model() {
        // Where the engine can't run here there is nothing to fetch, and that is why:
        // not that the model isn't here yet.
        return create_backend().map_err(|e| if e == NOT_HERE_YET { meaning_cannot_run().unwrap_or(e) } else { e });
    }
    let fetched = fetch_model();
    // Where it couldn't be fetched, a service may stand in.
    create_backend().map_err(|e| fetched.err().unwrap_or(e))
}

/// The same choice as [`create_backend`], for the vectors the window makes when it
/// opens: without the built-in model's files here, the embedding service is asked at once.
pub fn create_backend_without_download() -> Result<Box<dyn EmbeddingBackend>, String> {
    if model_is_here() { create_backend() } else { ollama_if_it_answers() }
}

fn ollama_if_it_answers() -> Result<Box<dyn EmbeddingBackend>, String> {
    let backend = OllamaBackend::new();
    // Verify ollama is reachable before claiming ready
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(2)))
        .build()
        .new_agent();
    // Reachability probe targets /api/tags regardless of which embed
    // endpoint the user configured — handles both /api/embed (current)
    // and /api/embeddings (legacy) URL shapes.
    let tags_url = backend.url
        .replace("/api/embed", "/api/tags")
        .replace("/api/tagsdings", "/api/tags"); // fix over-replace on legacy URL
    match agent.get(&tags_url).call() {
        Ok(_) => Ok(Box::new(backend)),
        // Only the host is named: the configured address may carry a password
        // or token, and this message can end up in logs.
        Err(_) => Err(format!("Search by meaning is unavailable: Ollama didn't answer at {}", host_of(&tags_url))),
    }
}

#[cfg(test)]
mod host_tests {
    /// Whether the models folder can be written to is found out without touching anything
    /// in it: not a file at the name the look uses, nor what a link there points at.
    #[test]
    fn looking_whether_a_folder_can_be_written_to_touches_nothing_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        assert!(super::can_write_in(&models), "it is made, and can be written to");
        assert_eq!(std::fs::read_dir(&models).unwrap().count(), 0, "nothing is left behind");

        let precious = dir.path().join("precious");
        std::fs::write(&precious, "precious").unwrap();
        let probe = models.join(format!("probe.{}", std::process::id()));
        #[cfg(unix)]
        std::os::unix::fs::symlink(&precious, &probe).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(&precious, &probe).unwrap();
        assert!(super::can_write_in(&models));
        assert_eq!(std::fs::read_to_string(&precious).unwrap(), "precious");
        assert_eq!(std::fs::read_to_string(&probe).unwrap(), "precious", "what was there still is");

        assert!(!super::can_write_in(&precious.join("models")), "a file stands where the folder would go");
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("geniuz-pin-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Ours alone, whatever the umask: a note is trusted only in a directory
        // nobody else can write to, and Ubuntu's default umask (002) makes a new
        // directory group-writable. Geniuz itself creates its own with 700.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        dir
    }

    // "hello\n", so the expected value can be checked with `printf 'hello\n' | shasum -a 256`.
    const HELLO: super::Pinned = super::Pinned {
        remote: "hello.txt",
        sha256: "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03",
        bytes: 6,
    };

    #[test]
    fn a_file_is_pinned_only_while_it_is_exactly_the_snapshot() {
        let dir = scratch("exact");
        let file = dir.join("hello.txt");
        std::fs::write(&file, "hello\n").unwrap();
        assert_eq!(super::sha256_file(&file).unwrap(), HELLO.sha256);
        assert!(super::is_pinned(&file, HELLO).unwrap());
        assert!(dir.join("hello.txt.verified").exists(), "a match is written down");
        assert!(super::is_pinned(&file, HELLO).unwrap(), "and trusted again while size and time hold");

        // Same length, different bytes: the note must not vouch for it.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&file, "jello\n").unwrap();
        assert!(!super::is_pinned(&file, HELLO).unwrap());
        assert!(!dir.join("hello.txt.verified").exists(), "a mismatch clears the note");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_note_copied_from_elsewhere_does_not_vouch_for_a_wrong_file() {
        let dir = scratch("forged");
        let file = dir.join("hello.txt");
        std::fs::write(&file, "nope!\n").unwrap();
        // A note naming the right hash but the wrong size and time is ignored.
        std::fs::write(dir.join("hello.txt.verified"), format!("{} 6 1.000000000\n", HELLO.sha256)).unwrap();
        assert!(!super::is_pinned(&file, HELLO).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A note written for a file cut short (by a download that was put in place before
    /// it finished, as two at once could) vouches for nothing: the size is wrong.
    #[test]
    fn a_note_does_not_vouch_for_a_file_of_the_wrong_size() {
        let dir = scratch("short");
        let file = dir.join("hello.txt");
        std::fs::write(&file, "hel").unwrap();
        std::fs::write(dir.join("hello.txt.verified"), format!("{} {}\n", HELLO.sha256, super::stamp(&file).unwrap())).unwrap();
        assert!(!super::is_pinned(&file, HELLO).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_file_is_set_aside_and_never_left_in_place() {
        let dir = scratch("aside");
        let file = dir.join("hello.txt");
        std::fs::write(&file, "not the snapshot").unwrap();
        // Nothing listens on port 9, so the fetch fails: the point is what happened to the file.
        let err = super::ensure_verified(&file, HELLO, "model", "http://127.0.0.1:9").unwrap_err();
        assert!(err.contains("Download failed"), "{}", err);
        assert!(!file.exists(), "the wrong file is not left where it would be loaded");
        let kept: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("unverified-")).collect();
        assert_eq!(kept.len(), 1, "it is kept, not deleted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in for the server the model comes from, on this computer. Each request is
    /// answered with the first half of HELLO; the rest follows when the test sends on the
    /// channel that request's turn arrives with. A request for the part from byte 3 on
    /// is answered with just that part. Every request's head is kept.
    fn serve_in_halves() -> (String, std::sync::mpsc::Receiver<std::sync::mpsc::Sender<()>>, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (turns_tx, turns) = std::sync::mpsc::channel();
        let kept = asked.clone();
        std::thread::spawn(move || for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut byte).map(|n| n == 1).unwrap_or(false) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            kept.lock().unwrap().push(head.clone());
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let _ = turns_tx.send(go);
            std::thread::spawn(move || {
                if head.contains("range: bytes=3-") {
                    let _ = s.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nConnection: close\r\n\r\n");
                } else {
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nhel");
                }
                let _ = s.flush();
                if wait.recv().is_ok() {
                    let _ = s.write_all(b"lo\n");
                }
            });
        });
        (base, turns, asked)
    }

    /// Two programs fetching the model at the same moment (two chat apps starting on a
    /// fresh install, say) once shared one partial file: the first to finish put the
    /// other's half-written file in place, with a note vouching for it.
    #[test]
    fn two_downloads_at_once_never_put_a_partial_file_in_place() {
        use std::time::Duration;
        let dir = scratch("together");
        let file = dir.join("hello.txt");
        let (base, turns, _) = serve_in_halves();
        let (f, b) = (file.clone(), base.clone());
        let first = std::thread::spawn(move || super::ensure_verified(&f, HELLO, "model", &b));
        let first_turn = turns.recv().unwrap();
        std::thread::sleep(Duration::from_millis(200)); // its first half is written
        let (f, b) = (file.clone(), base.clone());
        let second = std::thread::spawn(move || super::ensure_verified(&f, HELLO, "model", &b));
        let second_turn = turns.recv_timeout(Duration::from_millis(500)).ok();
        std::thread::sleep(Duration::from_millis(200)); // a second download, if one began, has its file
        first_turn.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Ok(()));
        assert_eq!(std::fs::read(&file).unwrap(), b"hello\n", "what was put in place is the whole file");
        let second_fetched = second_turn.is_some();
        if let Some(turn) = second_turn {
            let _ = turn.send(());
        }
        assert_eq!(second.join().unwrap(), Ok(()), "the second has the file too");
        assert!(!second_fetched, "it waited for the first and fetched nothing");
        assert!(super::is_pinned(&file, HELLO).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// On a line too slow to fetch the model within one try, each try once threw away
    /// what it had and the next began again from nothing, so the model never arrived.
    #[test]
    fn a_download_cut_short_is_carried_on_from_where_it_stopped() {
        let dir = scratch("resume");
        let file = dir.join("hello.txt");
        let (base, turns, asked) = serve_in_halves();
        let (f, b) = (file.clone(), base.clone());
        let first = std::thread::spawn(move || super::ensure_verified(&f, HELLO, "model", &b));
        drop(turns.recv().unwrap()); // the line drops after the first half
        let err = first.join().unwrap().unwrap_err();
        assert!(err.contains("Download failed partway"), "{}", err);
        assert!(!file.exists(), "nothing unfinished is put in place");
        let (f, b) = (file.clone(), base.clone());
        let second = std::thread::spawn(move || super::ensure_verified(&f, HELLO, "model", &b));
        turns.recv().unwrap().send(()).unwrap();
        assert_eq!(second.join().unwrap(), Ok(()));
        assert_eq!(std::fs::read(&file).unwrap(), b"hello\n");
        let asked = asked.lock().unwrap();
        assert!(asked[1].contains("range: bytes=3-"), "the second try asked only for the rest: {}", asked[1]);
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!names.iter().any(|n| n.ends_with(".tmp")), "nothing partial is left: {:?}", names);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A line that goes silent is given up, and what came is kept for the next try; one that
    /// is slow but goes on delivering finishes, though the whole takes longer than any
    /// silence allowed.
    #[test]
    fn a_silent_download_is_given_up_and_a_slow_one_finishes() {
        use std::io::{Read, Write};
        // What each server says, a piece at a time, `pause` after each; then it holds on.
        let serve = |pieces: &'static [&'static str], pause: std::time::Duration| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let mut head = [0u8; 4096];
                let _ = s.read(&mut head);
                for piece in pieces {
                    let _ = s.write_all(piece.as_bytes());
                    let _ = s.flush();
                    std::thread::sleep(pause);
                }
                std::thread::sleep(super::SILENCE * 4);
            });
            base
        };
        const ANSWER: &str = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n";
        let zero = std::time::Duration::ZERO;
        std::thread::scope(|scope| {
            for (name, pieces, left) in [("mute", &[][..], None), ("stops", &[ANSWER, "hel"][..], Some("hel"))] {
                scope.spawn(move || {
                    let dir = scratch(name);
                    let started = std::time::Instant::now();
                    let err = super::ensure_verified(&dir.join("hello.txt"), HELLO, "model", &serve(pieces, zero)).unwrap_err();
                    assert!(err.contains("nothing came") || err.contains("timeout"), "{name}: {err}");
                    assert!(started.elapsed() < super::SILENCE * 3, "{name}: {:?}", started.elapsed());
                    assert_eq!(std::fs::read_to_string(dir.join("hello.tmp")).ok().as_deref(), left, "{name}");
                    let _ = std::fs::remove_dir_all(&dir);
                });
            }
            scope.spawn(move || {
                let dir = scratch("slow");
                let started = std::time::Instant::now();
                super::ensure_verified(&dir.join("hello.txt"), HELLO, "model", &serve(&[ANSWER, "h", "e", "l", "l", "o", "\n"], super::SILENCE / 4)).unwrap();
                assert!(started.elapsed() > super::SILENCE, "the test needs a download longer than the silence allowed");
                let _ = std::fs::remove_dir_all(&dir);
            });
        });
    }

    /// Asked in many folders, a question is embedded once, and one that failed fails at once.
    #[test]
    fn a_question_for_many_folders_is_embedded_once() {
        use super::EmbeddingBackend;
        struct Counts(std::cell::Cell<usize>, bool);
        impl EmbeddingBackend for Counts {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> {
                self.0.set(self.0.get() + 1);
                if self.1 { Ok(vec![1.0; 384]) } else { Err("no answer".into()) }
            }
            fn name(&self) -> &str { "counts" }
        }
        let works = Counts(Default::default(), true);
        let asked = super::ForOneQuestion::new(&works, "harbor");
        for _ in 0..3 { asked.embed("harbor").unwrap(); }
        asked.embed("a gist").unwrap();
        assert_eq!(works.0.get(), 2);
        let hangs = Counts(Default::default(), false);
        let asked = super::ForOneQuestion::new(&hangs, "harbor");
        for text in ["harbor", "a gist", "harbor"] { asked.embed(text).unwrap_err(); }
        assert_eq!(hangs.0.get(), 1);
    }

    /// A service that takes a text and never answers is given up.
    #[test]
    fn a_service_that_never_answers_is_given_up() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/embed", listener.local_addr().unwrap());
        std::thread::spawn(move || { let held: Vec<_> = listener.incoming().collect(); drop(held) });
        let started = std::time::Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let service = super::OllamaBackend { url, model: "m".into() };
            let _ = tx.send(super::EmbeddingBackend::embed(&service, "harbor"));
        });
        let answer = rx.recv_timeout(super::SERVICE_ANSWERS_WITHIN * 10).expect("it is still waiting");
        assert!(answer.is_err() && started.elapsed() >= super::SERVICE_ANSWERS_WITHIN / 2, "{answer:?}");
    }

    #[test]
    fn an_answer_of_another_shape_is_not_read_as_a_vector() {
        assert!(super::right_shape(&[1, 7, 384], 7 * 384, 7).is_ok());
        for (shape, numbers) in [(&[1, 7, 768][..], 7 * 768), (&[1, 384], 384), (&[1, 6, 384], 6 * 384), (&[1, 7, 384], 6 * 384)] {
            assert!(super::right_shape(shape, numbers, 7).is_err(), "{shape:?}");
        }
    }

    #[test]
    fn the_model_is_not_fetched_where_the_engine_cannot_start() {
        let dir = scratch("nofetch");
        // Nothing listens on port 9: had a fetch been tried, it would say "Download failed".
        let err = super::have_model_files(&dir, "http://127.0.0.1:9", |asked| {
            assert_eq!(asked, dir.as_path());
            Err("The built-in search model can't run on this computer".to_string())
        }).unwrap_err();
        assert_eq!(err, "The built-in search model can't run on this computer", "the engine is asked before any fetch");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing was fetched or started");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Both files are there and neither is the snapshot's: the model is not here, so work
    /// that must not download doesn't load it, and the engine is asked before a fetch.
    #[test]
    fn files_that_are_not_the_snapshot_are_not_the_model() {
        let dir = scratch("notours");
        for name in ["model.onnx", "tokenizer.json"] {
            std::fs::write(dir.join(name), "from somewhere else").unwrap();
        }
        assert!(!super::model_is_in(&dir));
        let err = super::have_model_files(&dir, "http://127.0.0.1:9", |_| Err("The engine can't run here".to_string())).unwrap_err();
        assert_eq!(err, "The engine can't run here");
        assert!(dir.join("model.onnx").is_file() && dir.join("tokenizer.json").is_file(), "neither was set aside for a download");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn where_the_engine_starts_the_model_is_fetched() {
        let dir = scratch("fetch");
        let mut asked = 0;
        let err = super::have_model_files(&dir, "http://127.0.0.1:9", |_| { asked += 1; Ok(()) }).unwrap_err();
        assert_eq!(asked, 1);
        assert!(err.contains("Download failed"), "{}", err);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The helper answers a search as it answers a keep; without it the model is loaded
    /// here, as before.
    #[test]
    fn a_search_asks_the_helper_and_loads_the_model_only_when_it_does_not_answer() {
        use super::EmbeddingBackend;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static LOADS: AtomicUsize = AtomicUsize::new(0);
        struct Here;
        impl EmbeddingBackend for Here {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Ok(vec![2.0; 384]) }
            fn name(&self) -> &str { "here" }
        }
        fn load() -> Result<Box<dyn EmbeddingBackend>, String> {
            LOADS.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Here))
        }
        fn helper(text: &str) -> Option<Vec<f32>> { (text != "after the helper left").then(|| vec![1.0; 384]) }
        fn no_helper(_: &str) -> Option<Vec<f32>> { None }
        fn no_model() -> Result<Box<dyn EmbeddingBackend>, String> { Err("Search by meaning is unavailable".to_string()) }

        let be = super::search_backend_with("pricing", helper, load).unwrap();
        assert_eq!(be.embed("pricing").unwrap()[0], 1.0, "the query is the helper's");
        assert_eq!(be.embed("a gist to fill in").unwrap()[0], 1.0, "and so are the gists");
        assert_eq!(LOADS.load(Ordering::SeqCst), 0, "no model is loaded here while the helper answers");
        assert!(be.embed("after the helper left").is_err(), "a helper gone mid-search is not mixed with a model loaded here");

        let be = super::search_backend_with("pricing", no_helper, load).unwrap();
        assert_eq!(be.embed("pricing").unwrap()[0], 2.0, "without the helper, the model loaded here");
        assert_eq!(LOADS.load(Ordering::SeqCst), 1);
        assert_eq!(super::search_backend_with("pricing", no_helper, no_model).err().as_deref(), Some("Search by meaning is unavailable"));
    }

    /// The model reads 512 tokens of a memory. The tokenizer, handed a whole text,
    /// works through all of it before cutting it to 512, using many times its size in
    /// memory: a keep of a file of hundreds of megabytes could run out of memory first.
    #[test]
    fn the_tokenizer_is_given_only_the_part_of_a_long_text_the_model_reads() {
        use std::str::FromStr;
        let mut tokenizer = tokenizers::Tokenizer::from_str(r#"{
            "version": "1.0", "truncation": null, "padding": null, "added_tokens": [],
            "normalizer": null, "pre_tokenizer": {"type": "WhitespaceSplit"},
            "post_processor": null, "decoder": null,
            "model": {"type": "WordLevel", "vocab": {"[UNK]": 0, "a": 1, "b": 2, "é": 3}, "unk_token": "[UNK]"}
        }"#).unwrap();
        tokenizer.with_truncation(Some(tokenizers::TruncationParams { max_length: 512, ..Default::default() })).unwrap();
        let long = format!("  x{}", "é a b ".repeat(10_000) + &"é ".repeat(400_000)); // 1.3 MB; 64 KB falls inside an é
        let read = super::for_the_model(&long);
        assert!(read.len() <= 64 * 1024, "the tokenizer was handed {} bytes", read.len());
        assert!(long.trim().starts_with(read));
        let ids = |t: &str| tokenizer.encode(t, true).unwrap().get_ids().to_vec();
        assert_eq!(ids(read), ids(long.trim()), "the model reads the same tokens");
        assert_eq!(super::for_the_model("  short text \n"), "short text");
    }

    #[test]
    fn an_address_is_named_by_its_host_only() {
        assert_eq!(super::host_of("http://user:secret@gpu.lan:11434/api/tags?token=x"), "http://gpu.lan:11434");
        assert_eq!(super::host_of("http://localhost:11434/api/tags"), "http://localhost:11434");
    }
}

/// Cosine similarity — full computation, not dot-product shortcut.
/// The ONNX backend L2-normalizes, but the ollama fallback does not.
/// Full cosine is correct for both.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || b.is_empty() || a.len() != b.len() { return 0.0; }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let mag_a: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let mag_b: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if mag_a == 0.0 || mag_b == 0.0 { return 0.0; }
    dot / (mag_a * mag_b)
}

pub struct CachedEmbedding {
    pub memory_uuid: String,
    pub gist: String,
    pub created_at: String,
    pub embedding: Vec<f32>,
    /// The length of the text the vector was made from.
    pub bytes: usize,
}

pub struct ScoredMemory {
    pub memory_uuid: String,
    pub gist: String,
    pub created_at: String,
    pub score: f32,
}

pub fn semantic_search_cached(
    query: &str, cached: Vec<CachedEmbedding>, limit: usize,
) -> Result<Vec<ScoredMemory>, String> {
    let backend = create_backend()?;
    let query_embedding = backend.embed(query)?;
    Ok(rank_cached(&query_embedding, cached, limit))
}

/// Rank cached embeddings against an already-embedded query, best first.
pub fn rank_cached(
    query_embedding: &[f32], cached: Vec<CachedEmbedding>, limit: usize,
) -> Vec<ScoredMemory> {
    let mut scored: Vec<ScoredMemory> = cached.into_iter().map(|c| {
        let score = cosine_similarity(query_embedding, &c.embedding);
        ScoredMemory { memory_uuid: c.memory_uuid, gist: c.gist, created_at: c.created_at, score }
    }).collect();
    scored.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit);
    scored
}

/// Embed content — socket first, inline fallback.
/// If geniuz-embed is running, uses the warm session (~3ms).
/// Otherwise loads ONNX inline (~500ms). Either way, it works.
pub fn embed_content(text: &str) -> Result<Vec<f32>, String> {
    // Try socket (warm ONNX session, ~3ms)
    if let Some(emb) = crate::embed_client::embed_via_socket(text) {
        return Ok(emb);
    }
    // Fallback: load model inline (~500ms)
    let backend = create_backend()?;
    backend.embed(text)
}

/// What embeds a search's query and the gists it fills in: the helper, where it is in
/// use and answers the query (see `embed_content`), and otherwise the model loaded
/// here, exactly as `create_backend` does.
pub fn search_backend(query: &str) -> Result<Box<dyn EmbeddingBackend>, String> {
    search_backend_with(query, crate::embed_client::embed_via_socket, create_backend)
}

fn search_backend_with(
    query: &str, ask: fn(&str) -> Option<Vec<f32>>, load: fn() -> Result<Box<dyn EmbeddingBackend>, String>,
) -> Result<Box<dyn EmbeddingBackend>, String> {
    match ask(query) {
        Some(meaning) => Ok(Box::new(Helper { ask, query: query.to_string(), meaning })),
        None => load(),
    }
}

/// The helper, once it has answered a search's query. If it stops answering, the gists
/// it would have filled in wait for a later search: they are not mixed with vectors from
/// a model loaded here, which may not be the one the helper runs.
struct Helper {
    ask: fn(&str) -> Option<Vec<f32>>,
    query: String,
    meaning: Vec<f32>,
}

impl EmbeddingBackend for Helper {
    fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        if text == self.query {
            return Ok(self.meaning.clone());
        }
        (self.ask)(text).ok_or_else(|| "The search helper stopped answering".to_string())
    }
    fn name(&self) -> &str { "helper" }
}

/// Whether the search model's files are already on this computer. Background work
/// asks this first, so that it never starts a download: two downloads at once
/// (a search beginning while a backfill does) would share one partial file.
pub fn model_is_here() -> bool {
    model_is_in(&models_dir())
}

/// Whether both files in `dir` are the snapshot's own. A file of the right name that is
/// anything else would be set aside and fetched again, so it doesn't count: loading
/// would begin a download.
fn model_is_in(dir: &Path) -> bool {
    [("model.onnx", pinned_model()), ("tokenizer.json", PINNED_TOKENIZER)]
        .into_iter()
        .all(|(name, pinned)| is_pinned(&dir.join(name), pinned).unwrap_or(false))
}

/// A gist as the search model should read it. Many gists are written
/// `like_this: with_underscores`, which the model reads as one unknown word.
pub fn gist_text(gist: &str) -> String {
    gist.replace('_', " ")
}

/// Embed a memory's body and its gist with one model load: the helper if it is
/// running, else the model loaded here once for both, if it is here. The third is what a model that
/// loaded said when it refused the body; None when it embedded or none loaded.
/// The last is whether an embedding service made them.
pub fn embed_pair(body: &str, gist: &str) -> (Option<Vec<f32>>, Option<Vec<f32>>, Option<String>, bool) {
    if let Some(b) = crate::embed_client::embed_via_socket(body) {
        return (Some(b), crate::embed_client::embed_via_socket(gist), None, false);
    }
    match create_backend() {
        Ok(be) => match be.embed(body) {
            Ok(v) => (Some(v), be.embed(gist).ok(), None, be.name() == SERVICE),
            Err(e) => (None, None, Some(e), false),
        },
        Err(_) => (None, None, None, false),
    }
}

/// Check the engine now, off to one side, if the model is already here: a program with a
/// window calls this from a background thread when it starts, so the first search doesn't
/// hold the window while the check runs. Never starts a download.
pub fn check_engine_ahead() {
    if model_is_here() {
        let _ = crate::engine::ready(&models_dir());
    }
}

/// Why the built-in search model isn't running on this computer, when a check has found
/// that it can't (or couldn't, for now); `None` otherwise. Messages use it to avoid
/// advising a backfill that can't work. It says nothing of an embedding service set up
/// in its place: a memory that service embedded is reported as searchable by meaning.
pub fn meaning_cannot_run() -> Option<String> {
    crate::engine::status_line(&models_dir())
}

pub fn model_id() -> &'static str { "paraphrase-multilingual-MiniLM-L12-v2-qint8" }

pub fn embedding_to_blob(embedding: &[f32]) -> Vec<u8> {
    let mut blob = Vec::with_capacity(embedding.len() * 4);
    for &val in embedding { blob.extend_from_slice(&val.to_le_bytes()); }
    blob
}

pub fn blob_to_embedding(blob: &[u8]) -> Result<Vec<f32>, String> {
    let expected_bytes = EMBEDDING_DIM * 4;
    if blob.len() != expected_bytes {
        return Err(format!(
            "Corrupted embedding: expected {} bytes ({}×4), got {}",
            expected_bytes, EMBEDDING_DIM, blob.len()
        ));
    }
    Ok(blob.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}
