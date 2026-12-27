//! MCP server over stdio — exposes geniuz as keep, recall, folders, story and welcome tools
//!
//! Claude Desktop connects via stdio transport. Tool descriptions guide the
//! model toward proactive memory use — recalling on startup, keeping during
//! conversation.
//!
//! The folder is resolved on every call, never held from startup: a long-lived
//! server must not keep writing to a path a folder has moved away from, since
//! opening that path would create an empty store.
//! `remember` and `recall_recent` still answer for older configurations, but
//! aren't listed.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

use geniuz::db::{DatabaseManager, MemoryEntry};
use geniuz::embedding::{self, EmbeddingBackend};
use geniuz::folders::{parse_address, search_across, Registry, Search};
use geniuz::window::Window;

// =============================================================================
// MCP Protocol Types
// =============================================================================

#[derive(Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Serialize)]
struct JsonRpcResponse {
    jsonrpc: String,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Value>,
}

fn success(id: Value, result: Value) -> JsonRpcResponse {
    JsonRpcResponse { jsonrpc: "2.0".to_string(), id, result: Some(result), error: None }
}

fn error_response(id: Value, code: i64, message: &str) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(), id, result: None,
        error: Some(json!({ "code": code, "message": message })),
    }
}

fn tool_result(id: Value, text: &str, is_error: bool) -> JsonRpcResponse {
    success(id, json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error
    }))
}

// =============================================================================
// Tool Definitions
// =============================================================================

/// What an agent is told when it connects. Tool descriptions alone weren't enough:
/// in earlier testing, agents with no other guidance used Geniuz in 0 of 8 sessions,
/// and with the imperative wording that preceded this one, in 4 of 4.
///
/// This wording, measured 9 Nov (fresh claude -p, only Geniuz, empty memory, 2-3 runs
/// each, old wording vs this): asked "I've just installed a new MCP called Geniuz.
/// Could you take a look at it?", both read folders and recall; the old wording then
/// went digging in the shell, this one stopped and told the user Geniuz "suggests
/// asking you once whether notes should be kept". Asked for garden advice, neither
/// called a tool; this one offered to keep notes in 1 of 3, the old one in 0 of 3.
///
/// Worded as explanation, not orders (Jack, 9 Nov): a model reads "do this, then that"
/// from a tool as a possible injection, and asks before keeping on the user's behalf.
///
/// "Notes" and not "memories", though everything a person sees says memories. Measured
/// 24 Dec 2026 beside an app with a memory of its own (fresh claude -p, two requests to
/// keep something, three models, 120 runs each): Geniuz was used 43 times with "notes" and
/// 23 with "memories", which seems to read as a second copy of what the app has. Saying
/// that every connected app can find them, here and in `keep`, made it 61. In 108
/// conversations with nothing to keep, a close version of that sentence kept nothing.
const INSTRUCTIONS: &str = "Geniuz keeps notes that last beyond this chat, on this computer, where every AI app connected to Geniuz can find them, not only this one. \
Recall with no query shows a folder's most recent notes, a quick way to see what's already known when a conversation starts; \
a search then finds what's relevant to the topic at hand. \
Many people like to be asked once whether notes should be kept. \
When they agree, keep saves what a later chat would need and couldn't get from the files: \
decisions and why, preferences, what to pick up next. \
In a scheduled or unattended run, with no one to ask, keeping what the next run will need is what Geniuz is for. \
Notes live in folders, each describing what belongs there; the folders tool lists them. \
A note can't be moved or removed afterwards.";

fn tool_definitions() -> Value {
    let mut tools = base_tool_definitions();
    let folder = json!({
        "type": "string",
        "description": "Which folder to read, by name or 8-character ID. Choose one with the folders tool. Left out, this reads the folder set for where you were started (a .geniuz-folder file or GENIUZ_DB); else the only folder, where there is one. With several, nothing is read and the answer lists them. An unknown name is an error, never a different folder."
    });
    for tool in tools["tools"].as_array_mut().into_iter().flatten() {
        if tool["name"] != "folders" && tool["name"] != "story" && tool["name"] != "welcome" {
            tool["inputSchema"]["properties"]["folder"] = folder.clone();
        }
        // A memory is written only where the writer says: keep needs its folder.
        if tool["name"] == "keep" {
            tool["inputSchema"]["properties"]["folder"]["description"] = json!(
                "Which folder to keep this in, by name or 8-character ID. Required: find it with the folders tool first. An unknown name is an error, never a different folder."
            );
            if let Some(req) = tool["inputSchema"]["required"].as_array_mut() {
                req.push(json!("folder"));
            }
        }
    }
    tools
}

/// A parameter the tool doesn't take is refused, naming the ones it does: ignored, a
/// misspelt `folder` or `limit` would quietly read somewhere else or return a different
/// number of notes. Keys starting with `_` are left for the client. The older names
/// (`remember`, `recall_recent`) are not checked, for configurations that still use them.
fn unknown_parameters(name: &str, args: &Value) -> Option<String> {
    let given = args.as_object()?;
    let tools = tool_definitions();
    let tool = tools["tools"].as_array()?.iter().find(|t| t["name"] == name)?;
    let known = tool["inputSchema"]["properties"].as_object()?;
    let mut unknown: Vec<&str> = given.keys().map(String::as_str).filter(|k| !k.starts_with('_') && !known.contains_key(*k)).collect();
    if unknown.is_empty() {
        return None;
    }
    unknown.sort_unstable();
    let mut takes: Vec<&str> = known.keys().map(String::as_str).collect();
    takes.sort_unstable();
    let what = if unknown.len() == 1 { format!("a parameter named {}", unknown[0]) } else { format!("parameters named {}", unknown.join(", ")) };
    if takes.is_empty() {
        return Some(format!("Error: {} doesn't take {}, so nothing was done. It takes no parameters.", name, what));
    }
    Some(format!("Error: {} doesn't take {}, so nothing was done. It takes: {}.", name, what, takes.join(", ")))
}

fn base_tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "keep",
                "description": "Saves a note for later chats, in this app or any other connected to Geniuz: a decision and why, a preference, project context, what to pick up next. It's found later by meaning, not exact words. Each note goes in a named folder, with a one-line gist.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "content": {
                            "type": "string",
                            "description": "The full detail. Write for a future you that knows nothing about this session. Include names, numbers, decisions, reasoning, context. A note can't be taken back, and whoever uses the folder can read it, so passwords, keys, card numbers and other people's personal details are better off elsewhere; a note can say where."
                        },
                        "gist": {
                            "type": "string",
                            "description": "A one-line summary for finding this later. Format: 'category: key insight'. Example: 'decision: ship 5.0.9 Monday, skill header now stamped'"
                        },
                        "thread": {
                            "type": "string",
                            "description": "Optional. Short UUID or address of a memory in the same folder to thread this to. Builds chains: question to answer, draft to final, problem to solution. A memory in another folder can't be threaded to: keep this in that folder, or put its address in the content instead."
                        },
                        "images": {
                            "type": "array",
                            "maxItems": 5,
                            "items": { "type": "string" },
                            "description": "Optional. Up to 5 images to keep with the note, such as a screenshot or a diagram: each is the path of an image file on this computer, or the ID of an image this folder already holds (so several notes can show one image). The file is read once and left as it is; a downscaled copy is stored in the folder. The note's words are how the image is found later, so they say what it shows. An image stays with every note that shows it, and only the person can take one back, so it's worth a look at what else is in a screenshot before keeping it."
                        }
                    },
                    "required": ["content", "gist"]
                }
            },
            {
                "name": "recall",
                "description": "Finds notes kept in earlier chats, by meaning: 'budget priorities' finds a note about 'retention focus, $40K' though the words differ. With no query it shows a folder's most recent notes, which is a quick way to see what is already known when a conversation starts.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "What you are looking for. A topic, a name, a concept. One search reads it two ways together: by meaning, so related memories are found even when the words differ, and by its words, so specific terms are found too. There is no mode to choose. Proper names (a Capitalized word after the first, or anything in \"quotes\") must match exactly, and memories holding them come first. An address like 13625F6B:3487B9B0 opens that memory, whichever folder it is in. Leave it out to get a folder's most recent memories, which is how to orient yourself at the start of a conversation."
                        },
                        "all": {
                            "type": "boolean",
                            "description": "If true, searches every folder and shows each result's address. It is for when the person asked for that."
                        },
                        "grep": {
                            "type": ["string", "array"],
                            "items": { "type": "string" },
                            "description": "Optional. Exact words to find, case-blind, in the FULL content: returns the matching lines, not whole memories. Use it to see every line that holds a name, a number or anything you know verbatim: a query shows the best matches, this shows every match up to the limit (50 lines unless you raise it). A list means every term must appear in the memory. Combines with since/until and thread."
                        },
                        "thread": {
                            "type": "string",
                            "description": "Optional. The short UUID or address of any memory in a thread (the 8 characters before '|', or the one after '<-'). Returns that whole thread, root first, oldest to newest, instead of searching. Use it to read a conversation you found one piece of."
                        },
                        "full": {
                            "type": "boolean",
                            "description": "If true, returns full content of each memory. Default false (gist summaries only)."
                        },
                        "open": {
                            "type": ["array", "string"],
                            "items": { "type": "string" },
                            "description": "Optional. Addresses to open, like [\"13625F6B:3487B9B0\", \"96A3AC4E:0B6F41BB\"]: returns each memory in full, whichever folders they are in, in one call, instead of searching. Use it after a search, to read the notes you found. At most 50."
                        },
                        "image": {
                            "type": "string",
                            "description": "Optional. The ID or address of an image, as shown after 'image' on a result line (for example 1B2C3D4E). Returns that image itself, to look at, with its size and the notes that show it, instead of searching. Looking at one costs about 1,700 tokens."
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Maximum results: at most 100, or 500 with grep or thread. By default: 10 found by a query, 5 of the most recent with no query (10 with all), 50 lines with grep and 100 memories of a thread."
                        },
                        "since": {
                            "type": "string",
                            "description": "Optional. Only memories from this time on: '24h', '7d', '2w', a date ('2026-09-23'), a local time ('2026-09-23 14:00') or RFC 3339. Use it whenever the question has a time in it ('last week', 'yesterday'). Without it, older memories outrank recent ones."
                        },
                        "until": {
                            "type": "string",
                            "description": "Optional. Only memories up to this time, including the whole day, minute or second it names: '2026-09-23' includes all of that day, '2026-09-23 14:00' includes up to 14:00:59. Same forms as since; '24h', '7d' and '2w' are exact."
                        }
                    }
                }
            },
            {
                "name": "folders",
                "description": "List the folders you can use: each is a separate store of memories with its own purpose. Check a folder's description before writing to it, since it may say what belongs there. Pass a name to read one folder's whole description. Pass create to make a new folder, when the person wants memories kept apart.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Optional. A folder's name or 8-character ID, to read it in full."
                        },
                        "filter": {
                            "type": "string",
                            "description": "Optional. A word from a folder's name or description. With many folders the list is a shortlist; this finds the others."
                        },
                        "create": {
                            "type": "string",
                            "description": "Optional. The name of a new folder to create, such as Work."
                        },
                        "description": {
                            "type": "string",
                            "description": "Optional, with create. What belongs in the folder, for whoever comes here next."
                        },
                        "face": {
                            "type": "string",
                            "description": "Optional, with name or create. One emoji shown beside the folder's name in the Geniuz window. A folder's own writer chooses it; an empty value clears it."
                        }
                    }
                }
            },
            {
                "name": "story",
                "description": "How to tell the story of a topic from the notes: what happened, in order, what was decided and why, what changed along the way, and what's still open, with each fact traced to its note. It returns the method, written into Geniuz, for the topic given; the notes themselves are read with recall. It reads and keeps nothing.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "topic": {
                            "type": "string",
                            "description": "What the story is about, in the person's words: a project, a decision, a person, a period."
                        }
                    }
                }
            },
            {
                "name": "welcome",
                "description": "How a first visit to Geniuz usually goes, for when the person asks to be shown Geniuz or how to start with it: a few short steps that keep one note of theirs and find it again, then a ready-made welcome page filled in from what was done. It returns the steps and the page; it reads and keeps nothing.",
                "inputSchema": { "type": "object", "properties": {} }
            }
        ]
    })
}

// =============================================================================
// Tool Execution
// =============================================================================

/// The method for telling the story of a topic from the notes, written into Geniuz
/// (guides/story.md), not kept in any folder: every copy carries the one its version
/// shipped with. Worded as explanation, like the rest of this server's text.
const STORY: &str = include_str!("../guides/story.md");

/// The welcome prompt: a first walk through Geniuz by doing it, ending in a page.
const WELCOME: &str = "welcome";
const WELCOME_ASK: &str = include_str!("../guides/welcome.md");
const WELCOME_PAGE: &str = include_str!("../guides/welcome.html");
/// The same first visit, as the welcome tool explains it: for a client that shows tools
/// and not prompts (Claude Desktop, 19 Dec 2026), asked for in the person's words.
const WELCOME_STEPS: &str = include_str!("../guides/welcome-tool.md");

fn prompt_definitions() -> Value {
    json!({ "prompts": [{
        "name": WELCOME,
        "title": "Welcome to Geniuz",
        "description": "A first walk through Geniuz: keep a note, find it again, and see a welcome page made from it.",
        "arguments": []
    }] })
}

fn welcome_prompt() -> Value {
    json!({
        "description": "A first walk through Geniuz, ending in a welcome page.",
        "messages": [{ "role": "user", "content": { "type": "text", "text": format!("{}{}", WELCOME_ASK, WELCOME_PAGE) } }]
    })
}

fn story_text(topic: Option<&str>) -> String {
    match topic.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("The topic: {}\n\n{}", t, STORY),
        None => STORY.to_string(),
    }
}

fn execute_keep(
    db: &DatabaseManager,
    backend: Option<&dyn EmbeddingBackend>,
    params: &Value,
) -> (String, bool) {
    let content = match params.get("content").and_then(|c| c.as_str()) {
        Some(c) => c,
        None => return ("Error: content is required".to_string(), true),
    };
    let gist = match params.get("gist").and_then(|g| g.as_str()) {
        Some(g) => g,
        None => return ("Error: gist is required: one line saying what this memory is".to_string(), true),
    };
    let thread = params.get("thread").and_then(|t| t.as_str());
    // Each image is a file on this computer or one the folder already holds. All
    // are read and prepared before anything is kept, so a bad one keeps nothing.
    let mut attach: Vec<geniuz::db::Attach> = Vec::new();
    if let Some(list) = params.get("images").filter(|v| !v.is_null()) {
        let Some(list) = list.as_array() else {
            return ("Error: images is a list: file paths, or IDs of images this folder holds.".to_string(), true);
        };
        // Counted before any file is opened: a long list is refused without reading one.
        if list.len() > geniuz::pictures::MAX_PER_MEMORY {
            return (format!(
                "Error: A memory carries at most {} images; this one has {}. Keep the rest in a reply.",
                geniuz::pictures::MAX_PER_MEMORY, list.len()
            ), true);
        }
        for item in list {
            let Some(item) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return ("Error: each image is a file path or an image ID.".to_string(), true);
            };
            // Refused before the file system is asked anything: see the function.
            if cfg!(windows) && begins_with_two_separators(item) {
                return (format!(
                    "Error: {}: a path that begins with two slashes or backslashes isn't read: it names a share on another computer, or a device. \
                     An image on this computer is read from its path beginning with the drive letter.",
                    item
                ), true);
            }
            // The folder's own file, or the index beside it, by any name: opening it and
            // closing it again would give up SQLite's locks on the folder this is kept in.
            if geniuz::folders::is_a_folders_own_file(std::path::Path::new(item), std::path::Path::new(&db.db_path)) {
                return (format!("Error: {}: that is part of this folder itself, not an image.", item), true);
            }
            if std::path::Path::new(item).is_file() {
                let prepared = std::fs::File::open(item)
                    .map_err(|e| format!("couldn't read it: {}", e))
                    .and_then(geniuz::pictures::read_capped)
                    .and_then(|bytes| geniuz::pictures::prepare(&bytes));
                match prepared {
                    Ok(p) => attach.push(geniuz::db::Attach::New(p)),
                    Err(e) => return (format!("Error: {}: {}", item, e), true),
                }
            } else {
                match db.resolve_image(item) {
                    Ok(Some(_)) => attach.push(geniuz::db::Attach::Existing(item.to_string())),
                    Ok(None) => return (format!(
                        "Error: {} is neither an image file on this computer nor the ID of an image in this folder. \
                         An image a person pasted into a chat isn't a file Geniuz can read: it needs the file's path.",
                        item
                    ), true),
                    Err(e) => return (format!("Error: {}", e), true),
                }
            }
        }
    }
    let with = |r: &geniuz::db::KeepResult| match r.images.len() {
        0 => String::new(),
        1 => format!(", with image {}", r.images[0]),
        n => format!(", with {} images: {}", n, r.images.join(" ")),
    };
    // A memory's time is when it was kept, never a time the caller gives (Jack, 8 Nov):
    // something about the past is said in the gist and content.
    let kept = db.keep_with_images(content, gist, thread, &attach, backend);
    if let Ok(k) = kept.as_ref() {
        // Its vectors come once the model is here, without anyone asking. A service that
        // stood in this time doesn't stop the model from being fetched.
        if embedding::waiting_for_model() {
            geniuz::later::when_the_model_is_here((!k.embedded).then_some(db.db_path.as_str()));
        }
    }
    match kept {
        Ok(result) if result.embedded => (format!("Kept ({}){}", db.address(&result.uuid), with(&result)), false),
        // State, not instruction. This server exposes five tools and none of
        // them runs the CLI, so telling the caller to run `backfill` is a
        // command it may be unable to follow — while some hosts have a shell
        // and could. Report what is true and let the caller decide whether to
        // run it or relay it; the server cannot see the caller's capabilities.
        // A model that loaded and refused it would refuse a backfill too: why is said instead.
        Ok(result) if result.why_not_embedded.is_some() => (
            format!(
                "Kept ({}){}, without an embedding: found by keywords. The search model didn't embed it: {}.",
                db.address(&result.uuid), with(&result), result.why_not_embedded.as_deref().unwrap_or_default()
            ),
            false,
        ),
        Ok(result) => (
            format!(
                "Kept ({}){}, {}",
                db.address(&result.uuid), with(&result), without_embedding(result.waiting_for_model, embedding::meaning_cannot_run().is_some())
            ),
            false,
        ),
        Err(e) => (format!("Error: {}", e), true),
    }
}

/// How a memory kept without an embedding is found. Where the built-in search model
/// can't run (`cannot_run`, from meaning_cannot_run), no backfill is named, since it
/// couldn't work there: the CLI says the same.
/// While it only waits for the model to be fetched (`waiting`), it gets its embedding by
/// itself.
fn without_embedding(waiting: bool, cannot_run: bool) -> &'static str {
    if waiting {
        "without an embedding for now: found by keywords until the search model is on this computer, and then by meaning too."
    } else if cannot_run {
        "without an embedding: found by its words, as the built-in search model isn't running on this computer."
    } else {
        "without an embedding for now: found by keywords until a later search in its folder gives it one."
    }
}

/// Said of an answer that went by words because the model isn't here. Has the model fetched
/// beside the server's work, and says what came of that: saying it and starting it can't
/// come apart. Memories brought from another computer may only ever be asked for, so this
/// can't wait for a keep.
fn no_model_yet() -> &'static str {
    if embedding::nowhere_for_the_model() {
        "(This went by words alone: the search model isn't on this computer, and the folder it belongs in can't be written to.)"
    } else if geniuz::later::when_the_model_is_here(None) {
        "(This went by words alone: the search model isn't on this computer yet. Geniuz fetches it in the background, once.)"
    } else {
        "(This went by words alone: the search model isn't on this computer yet. It couldn't be fetched just now, and Geniuz tries again later.)"
    }
}

/// Said after results when some memories in the folder have no embedding.
fn unembedded_note(n: usize, waiting: bool, cannot_run: bool) -> String {
    if cannot_run {
        return "\n\n(Found by their words: the built-in search model isn't running on this computer.)".to_string();
    }
    // While the model isn't here (`waiting`), a service read the question, and it is sent
    // no memories kept earlier: these wait for the model, and nothing is promised of it.
    format!(
        "\n\n({} {} not embedded yet, so results may be incomplete.{})",
        n, if n == 1 { "memory" } else { "memories" },
        if waiting { "" } else { " Each search here embeds more of them." }
    )
}

/// The terms of a recall's `grep`: a word or a list. An empty term, as a model may send
/// for an optional field, is no term.
fn grep_given(args: &Value) -> Vec<String> {
    match args.get("grep") {
        Some(Value::String(t)) => vec![t.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => Vec::new(),
    }.into_iter().filter(|t| !t.trim().is_empty()).collect()
}

fn execute_recall(db: &DatabaseManager, backend: Option<&dyn EmbeddingBackend>, params: &Value) -> (String, bool) {
    let full = params.get("full").and_then(|f| f.as_bool()).unwrap_or(false);
    let window = match window_from(params) {
        Ok(w) => w,
        Err(e) => return (format!("Error: {}", e), true),
    };
    let thread = params.get("thread").and_then(|t| t.as_str()).map(str::trim).filter(|t| !t.is_empty());
    let grep = grep_given(params);
    if !grep.is_empty() {
        let terms = match geniuz::dig::Terms::parse(&grep) {
            Ok(t) => t,
            Err(e) => return (format!("Error: {}", e), true),
        };
        let limit = params.get("limit").and_then(|l| l.as_u64()).unwrap_or(50).min(500) as usize;
        return execute_grep(db, &terms, &window, thread, limit);
    }
    if let Some(id) = thread {
        let limit = params.get("limit").and_then(|l| l.as_u64()).unwrap_or(100).min(500) as usize;
        return execute_thread(db, id, &window, limit, full);
    }
    let query = match params.get("query").and_then(|q| q.as_str()).map(str::trim).filter(|q| !q.is_empty()) {
        Some(q) => q,
        None => return execute_recall_recent(db, params),
    };
    let limit = params.get("limit").and_then(|l| l.as_u64()).unwrap_or(10).min(100) as usize;

    // Semantic first, keyword fallback
    let mut mode = geniuz::dig::semantic_mode(query);
    let mut none_close = false;
    let by_words;
    let results = match db.search(query, &window, limit, backend) {
        Ok(found) if !found.entries.is_empty() => {
            if found.by_words { mode = format!("keyword \"{query}\""); }
            (none_close, by_words) = (found.none_close, found.by_words);
            found.entries
        }
        _ => {
            mode = format!("keyword \"{query}\"");
            by_words = true;
            match db.keyword_search_in(query, &window, limit) {
                Ok(r) => r,
                Err(e) => return (format!("Error: {}", e), true),
            }
        }
    };
    let scope = scope(db, &window, &mode);

    let no_model = by_words && embedding::waiting_for_model();
    if results.is_empty() {
        let why = if no_model { format!("{}\n", no_model_yet()) } else { String::new() };
        return (format!("No memories found for that query.\n{why}{scope}"), false);
    }

    // An MCP caller never sees stderr, so a partial index has to be said in
    // the response or it isn't said at all — the whole point of the audit
    // finding: unembedded memories were invisible rather than absent.
    let mut out = format_entries(&results, full, db);
    if none_close {
        out.push_str(&format!("\n{}", geniuz::db::Searched::none_close_line(&results.iter().collect::<Vec<_>>())));
    }
    if no_model {
        // Whether or not these have embeddings: the question has none.
        out.push_str(&format!("\n\n{}", no_model_yet()));
    } else if let Ok(n) = db.unembedded_count() {
        if n > 0 {
            let waiting = embedding::waiting_for_model();
            if waiting {
                // A service that stands in doesn't stop the model from being fetched.
                geniuz::later::when_the_model_is_here(None);
            }
            out.push_str(&unembedded_note(n, waiting, embedding::meaning_cannot_run().is_some()));
        }
    }
    let harvest = db.harvest(&results, query).lines();
    if !harvest.is_empty() {
        out.push_str(&format!("\n{}", harvest.join("\n")));
    }
    out.push_str(&format!("\n{scope}"));
    (out, false)
}

fn execute_recall_recent(db: &DatabaseManager, params: &Value) -> (String, bool) {
    let limit = params.get("limit").and_then(|l| l.as_u64()).unwrap_or(5).min(100) as usize;
    let full = params.get("full").and_then(|f| f.as_bool()).unwrap_or(false);
    let window = match window_from(params) {
        Ok(w) => w,
        Err(e) => return (format!("Error: {}", e), true),
    };

    match db.recent_in(&window, limit) {
        // Asked by the folder, not by the list: a limit of 0 lists nothing from a full one.
        Ok(entries) if entries.is_empty() && window.is_all() && db.count().is_ok_and(|n| n == 0) => {
            ("No memories yet. This is a fresh start.".to_string(), false)
        }
        Ok(entries) if entries.is_empty() => {
            (format!("No memories found.\n{}", scope(db, &window, "recent")), false)
        }
        Ok(entries) => {
            let mut out = format_entries(&entries, full, db);
            for line in db.harvest(&entries, "").lines() {
                out.push_str(&format!("\n{line}"));
            }
            (format!("{out}\n{}", scope(db, &window, "recent")), false)
        }
        Err(e) => (format!("Error: {}", e), true),
    }
}

/// The `since` / `until` arguments of a recall call, parsed the CLI's way.
/// One line per folder, clipped: the full list across many folders has to fit
/// comfortably in a conversation. A name returns that folder whole.
fn execute_folders(reg: &Registry, params: &Value) -> (String, bool) {
    // By length, not by line: a rule on a folder's second line is still a rule.
    const CLIPPED: usize = 300;
    if let Some(name) = params.get("create").and_then(|n| n.as_str()) {
        let description = params.get("description").and_then(|d| d.as_str()).unwrap_or("");
        let face = params.get("face").and_then(|f| f.as_str());
        // Checked first, so a face that won't do doesn't leave a folder behind.
        if let Some(Err(e)) = face.map(geniuz::folders::validate_face) {
            return (format!("Error: {}", e), true);
        }
        return match reg.create(name, description, None).and_then(|f| match face {
            Some(face) => reg.set_face(&f.uuid, face),
            None => Ok(f),
        }) {
            Ok(f) => (format!("Created {} ({}). To keep a memory there, pass folder: \"{}\".", f.name, f.short_id(), f.name), false),
            Err(e) => (format!("Error: {}", e), true),
        };
    }
    if let Some(q) = params.get("name").and_then(|n| n.as_str()) {
        let found = match params.get("face").and_then(|f| f.as_str()) {
            Some(face) => reg.set_face(q, face),
            None => reg.find(q),
        }.map_err(|e| if e.starts_with("No folder") { no_such_folder(reg, q) } else { e });
        return match found {
            Ok(f) => {
                let (count, last) = f.stats().unwrap_or((0, None));
                (
                    format!(
                        "{}{} ({})\n{} memories, last written {}\n\n{}",
                        if f.face.is_empty() { String::new() } else { format!("{} ", f.face) },
                        f.name,
                        f.short_id(),
                        count,
                        last.as_deref().map(crate::shorten_ts).unwrap_or_else(|| "never".to_string()),
                        f.description
                    ),
                    false,
                )
            }
            Err(e) => (format!("Error: {}", e), true),
        };
    }
    let scan = reg.scan();
    let current = crate::resolve_db_path().ok();
    // Many folders (hundreds, where many agents share a machine) would cost every agent
    // thousands of tokens per call. Past SHORTLIST_FROM, list the folder memories go to,
    // the pinned ones and the week's newest, and say how to find the rest.
    const SHORTLIST_FROM: usize = 20;
    const RECENT: usize = 10;
    const MATCHES: usize = 30;
    let filter = params.get("filter").and_then(|f| f.as_str()).map(|f| f.trim().to_lowercase()).filter(|f| !f.is_empty());
    let stats: Vec<(i64, Option<String>)> = scan.folders.iter().map(|f| f.stats().unwrap_or((0, None))).collect();
    let mut chosen: Vec<usize> = (0..scan.folders.len()).collect();
    let mut tail: Option<String> = None;
    if let Some(q) = &filter {
        let hits: Vec<usize> = chosen.into_iter().filter(|&i| {
            let f = &scan.folders[i];
            f.name.to_lowercase().contains(q.as_str()) || f.description.to_lowercase().contains(q.as_str()) || f.short_id().to_lowercase().starts_with(q.as_str())
        }).collect();
        if hits.is_empty() {
            return (format!("No folder's name or description mentions \"{}\".", q), false);
        }
        if hits.len() > MATCHES {
            tail = Some(format!("…and {} more matches. Narrow the filter.", hits.len() - MATCHES));
        }
        chosen = hits.into_iter().take(MATCHES).collect();
    } else if scan.folders.len() > SHORTLIST_FROM {
        let pins = reg.pinned();
        let week_ago = (chrono::Utc::now() - chrono::Duration::days(7)).format("%Y-%m-%d %H:%M:%S").to_string();
        let mut recent: Vec<usize> = (0..scan.folders.len())
            .filter(|&i| stats[i].1.as_deref().is_some_and(|w| w > week_ago.as_str()))
            .collect();
        recent.sort_by(|&a, &b| stats[b].1.cmp(&stats[a].1));
        let mut picked: Vec<usize> = Vec::new();
        let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let here = current.as_deref().map(canon);
        let in_use = (0..scan.folders.len()).filter(|&i| here.as_deref() == Some(canon(&scan.folders[i].db_path).as_path()));
        let pinned = (0..scan.folders.len()).filter(|&i| pins.iter().any(|p| p.eq_ignore_ascii_case(&scan.folders[i].uuid)));
        for i in in_use.chain(pinned).chain(recent.into_iter().take(RECENT)) {
            if !picked.contains(&i) { picked.push(i); }
        }
        let homes = scan.folders.iter().filter(|f| in_agents_tree(&f.db_path)).count();
        let rest = scan.folders.len() - picked.len();
        if rest > 0 { tail = Some(format!(
            "{} more folders not shown ({} total{}). Pass filter with a word from a name or description to find one, e.g. filter: \"work\".",
            rest,
            scan.folders.len(),
            if homes > 0 { format!(", {} of them agents' homes", homes) } else { String::new() }
        )); }
        chosen = picked;
    }
    let mut lines = Vec::new();
    for &i in &chosen {
        let f = &scan.folders[i];
        let (count, last) = stats[i].clone();
        let flat = f.description.split_whitespace().collect::<Vec<_>>().join(" ");
        let summary: String = flat.chars().take(CLIPPED).collect();
        let more = if flat.chars().count() > CLIPPED { "…" } else { "" };
        let mark = if current.as_ref() == Some(&f.db_path) { "* " } else { "" };
        let noun = if count == 1 { "memory" } else { "memories" };
        let mut line = format!(
            "{}{} | {} | {} {} · {}",
            mark, f.short_id(), f.name, count, noun,
            last.as_deref().map(crate::shorten_ts).unwrap_or_else(|| "never".to_string())
        );
        if !summary.is_empty() {
            line.push_str(&format!(" · {}{}", summary, more));
        }
        lines.push(line);
    }
    if let Some(t) = tail {
        lines.push(t);
    }
    if !scan.blocked.is_empty() {
        lines.push(format!("{} blocked as copies of each other, until one is moved.", scan.blocked.len()));
    }
    // An empty answer would read as a failure to answer.
    if scan.is_empty() {
        lines.insert(0, "There are no folders yet. This tool makes one, given create.".to_string());
    }
    (lines.join("\n"), false)
}

/// A folder whose directory sits in one named `agents` is an agent's home.
fn in_agents_tree(db_path: &std::path::Path) -> bool {
    db_path.parent().and_then(|d| d.parent()).and_then(|p| p.file_name())
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("agents"))
}

/// The store for this call: the named folder, else the one a read that names none
/// goes to (see `Registry::resolve`).
///
/// The folder is chosen before anything is opened, and nothing stays open from one
/// call to the next: this server answers one call at a time and keeps no connection.
/// Choosing can read a `.geniuz-folder` by opening it, which is only safe while no
/// folder is open in this program (see `read_dotfile`). Keep it so, or guard that read.
fn open_for_call(reg: &Registry, params: &Value) -> Result<DatabaseManager, String> {
    let named = params.get("folder").and_then(|f| f.as_str()).map(str::trim).filter(|f| !f.is_empty());
    match named {
        // State, not instruction: this caller has the folders tool, not a shell.
        Some(q) => crate::open_resolved(|| {
            reg.find(q)
                .map(geniuz::folders::Found::from)
                .map_err(|e| if e.starts_with("No folder") { no_such_folder(reg, q) } else { e })
        }),
        None => crate::get_db().map_err(|e| {
            if e == geniuz::folders::NO_FOLDER_NAMED {
                no_folder_named(reg)
            } else if geniuz::folders::refused_over_a_place_file(&e) {
                format!("{e} The folders tool lists them; folder names one.")
            } else {
                e
            }
        }),
    }
}

/// What a recall that names no folder comes to: see [`geniuz::folders::Reading`].
enum Unnamed {
    Open(DatabaseManager),
    Choose(geniuz::folders::Choices),
    NoFolders,
}

fn open_unnamed(reg: &Registry) -> Result<Unnamed, String> {
    use geniuz::folders::Reading;
    let env_db = crate::explicit_db_env().filter(|s| !s.is_empty());
    if env_db.is_some() {
        return crate::get_db().map(Unnamed::Open);
    }
    let cwd = std::env::current_dir().ok();
    // One set for this place that can't be used is an error with the list, and never
    // another in its stead.
    let read = || reg.reading(None, None, cwd.as_deref());
    let found = read().map_err(|e| if reg.scan().is_empty() { e } else { format!("{e}\nNothing was read. {}", choices_lines(&reg.choices(), "reads")) })?;
    match found {
        Reading::NoFolders => Ok(Unnamed::NoFolders),
        Reading::Choose(from) => Ok(Unnamed::Choose(from)),
        Reading::One(_) => crate::open_resolved(|| match read()? {
            Reading::One(found) => Ok(found),
            _ => Err(no_folder_named(reg)),
        }).map(Unnamed::Open),
    }
}

/// Whether a recall's words ask it to look for something, and not for the newest.
fn sought(args: &Value) -> bool {
    let given = |v: &Value| match v {
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => false,
    };
    ["query", "grep"].iter().any(|k| args.get(*k).is_some_and(given))
}

/// What a recall is told that named no folder where there are several. It begins as an
/// error, short, with the next call at once: told at length that nothing was kept, 3 of 5
/// models never came back and said it was saved, and after a short "Error: ..." all 17 did
/// (26 Dec 2026, on keep; on recall it hasn't been measured). The mistake to fear here is
/// "there's nothing about that". So no folder's name stands as the example, which would be
/// copied, and no matches are counted, which would say what is in a folder kept apart.
fn choices_text(from: &geniuz::folders::Choices, search: bool) -> String {
    let (done, does) = if search { ("searched", "searches") } else { ("read", "reads") };
    format!("Error: no folder was named, so nothing was {done} yet.\n{}", choices_lines(from, does))
}

fn all_reads(does: &str) -> String {
    format!(" all: true {does} every folder, and is for when the person asked for that.")
}

fn choices_lines(from: &geniuz::folders::Choices, does: &str) -> String {
    if from.folders.is_empty() {
        let mut lines = vec!["None of the folders can be read now.".to_string()];
        lines.extend(geniuz::folders::left_out(&from.not_usable));
        return lines.join("\n");
    }
    let mut lines = vec![
        format!("The same recall with folder set to one of the names below {does} that one. If none of them clearly fits, the person can say which.{}", all_reads(does)),
        "What each folder is for, in its owner's words:".to_string(),
    ];
    for c in &from.folders {
        let name = if c.name_is_shared { format!("{} (one of several with this name: folder {})", c.name, c.id) } else { c.name.clone() };
        let said = if c.description.is_empty() { String::new() } else { format!(" | \"{}\"", c.description.replace('"', "'")) };
        lines.push(format!("- {name} | {}{said}", c.holds()));
    }
    if from.total > from.folders.len() {
        lines.push(format!("...and {} more, used less recently: the folders tool finds one by a word in its name or description, given filter.", from.total - from.folders.len()));
    }
    lines.extend(geniuz::folders::left_out(&from.not_usable));
    lines.join("\n")
}

/// What a call that names a folder that isn't there is told: which there are, and that one
/// can be made. (24 Dec 2026: in a study on an empty Geniuz, 36 of 95 tries to keep named
/// a folder that didn't exist, and were told only that the folders tool lists them, which
/// it couldn't: there were none.)
fn no_such_folder(reg: &Registry, asked: &str) -> String {
    const NAMED: usize = 10;
    // Asked for by a name that is put away: a new one of that name would stand in its way.
    if reg.archived().iter().any(|f| f.name.eq_ignore_ascii_case(asked.trim()) || f.short_id().eq_ignore_ascii_case(asked.trim())) {
        return format!("No folder called \"{asked}\" is in use. One is archived, with everything in it: the person can restore it in the Geniuz window, or with `geniuz folder restore`.");
    }
    let scan = reg.scan();
    if scan.is_empty() {
        return format!("No folder called \"{asked}\". {NO_FOLDERS_YET}");
    }
    let names: Vec<&str> = scan.folders.iter().map(|f| f.name.as_str()).collect();
    let there = match names.len() {
        0 => "The folders tool lists them".to_string(),
        n if n <= NAMED => format!("The folders here: {}. The folders tool lists them with what each is for", names.join(", ")),
        n => format!("There are {n} folders; the folders tool lists them"),
    };
    format!("No folder called \"{asked}\". {there}, and makes a new one, given create.")
}

/// What a call that names no folder is told where there is none to read by default:
/// in this server's terms, the folder argument and the folders tool.
fn no_folder_named(reg: &Registry) -> String {
    if reg.scan().is_empty() {
        NO_FOLDERS_YET.to_string()
    } else {
        "No folder was named, and this call reads one folder. The folders tool lists them; folder names one.".to_string()
    }
}

/// Said where a call needs a folder and there are none.
const NO_FOLDERS_YET: &str = "There are no folders yet. The folders tool makes one, given create.";

/// Opens the folder an address names.
fn open_folder_by_id(reg: &Registry, folder: &str) -> Result<DatabaseManager, String> {
    crate::open_resolved(|| {
        reg.find(folder)
            .map(geniuz::folders::Found::from)
            // Only an ID that names no folder is said so: a folder that is there but
            // can't be used (two copies of it in reach) says why, as open_for_call does.
            .map_err(|e| if e.starts_with("No folder") { format!("No folder with the ID {}. The folders tool lists them.", folder) } else { e })
    })
}

/// The most addresses one call opens.
const OPEN_AT_MOST: usize = 50;

/// `open`: several addresses, each read in full, in the order given. `None` means the
/// call has no `open`. One address that can't be read says why in its place and the
/// rest are still read; the call is an error only when none could be.
/// What `open` holds: nothing (absent, null, or only blanks and separators: a client
/// filling in every optional parameter), the addresses given, or something that isn't a
/// list of them. Read the same way where the call is answered and where the search
/// model is woken for it.
enum OpenGiven {
    Nothing,
    Addresses(Vec<String>),
    NotAList,
}

fn open_given(args: &Value) -> OpenGiven {
    let split = |s: &str| s.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim).filter(|a| !a.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let given: Vec<String> = match args.get("open") {
        None | Some(Value::Null) => return OpenGiven::Nothing,
        Some(Value::String(s)) => split(s),
        Some(Value::Array(list)) if list.iter().all(Value::is_string) => list.iter().filter_map(|v| v.as_str()).flat_map(split).collect(),
        Some(_) => return OpenGiven::NotAList,
    };
    if given.is_empty() { OpenGiven::Nothing } else { OpenGiven::Addresses(given) }
}

fn recall_open(reg: &Registry, args: &Value) -> Option<(String, bool)> {
    let given = match open_given(args) {
        OpenGiven::Nothing => return None,
        OpenGiven::NotAList => return Some(("Error: open takes a list of addresses, like [\"13625F6B:3487B9B0\"].".to_string(), true)),
        OpenGiven::Addresses(a) => a,
    };
    let mut wanted: Vec<String> = Vec::new();
    for a in given.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
        if !wanted.iter().any(|w| w.eq_ignore_ascii_case(a)) {
            wanted.push(a.to_string());
        }
    }
    if wanted.len() > OPEN_AT_MOST {
        return Some((format!("Error: open takes at most {} addresses; this call gave {}. Open them in parts.", OPEN_AT_MOST, wanted.len()), true));
    }
    let mut dbs: std::collections::HashMap<String, Result<DatabaseManager, String>> = std::collections::HashMap::new();
    let (mut parts, mut opened) = (Vec::new(), 0);
    for a in &wanted {
        let Some((folder, memory)) = parse_address(a) else {
            parts.push(format!("── {}: not an address. An address is a folder ID and a memory ID, like 13625F6B:3487B9B0.", a));
            continue;
        };
        let address = format!("{}:{}", folder, memory);
        let db = dbs.entry(folder.clone()).or_insert_with(|| open_folder_by_id(reg, &folder));
        match db {
            Err(e) => parts.push(format!("── {}: {}", address, e)),
            Ok(db) => match db.get_by_uuid_prefix(&memory) {
                Ok(Some(entry)) => {
                    opened += 1;
                    parts.push(format!("── {}\n{}", address, format_opened(entry, db)));
                }
                Ok(None) => parts.push(format!("── {}: no memory {} in folder {}.", address, memory, folder)),
                Err(e) => parts.push(format!("── {}: {}", address, e)),
            },
        }
    }
    let head = format!("Opened {} of {}.\n\n", opened, wanted.len());
    Some((head + &parts.join("\n"), opened == 0))
}

/// A query or thread given as an address names its own folder. `None` means
/// the arguments hold no address.
fn recall_by_address(reg: &Registry, args: &Value) -> Option<(String, bool)> {
    let field = |key: &str| args.get(key).and_then(|v| v.as_str()).and_then(parse_address);
    let opened = field("query");
    let thread = field("thread");
    let (folder, _) = opened.as_ref().or(thread.as_ref())?;
    let folder = folder.clone();
    let db = match open_folder_by_id(reg, &folder) {
        Ok(db) => db,
        Err(e) => return Some((format!("Error: {}", e), true)),
    };
    if let Some((_, memory)) = opened {
        return Some(match db.get_by_uuid_prefix(&memory) {
            Ok(Some(entry)) => (format_opened(entry, &db), false),
            Ok(None) => (format!("Error: No memory {} in folder {}.", memory, folder), true),
            Err(e) => (format!("Error: {}", e), true),
        });
    }
    let (_, memory) = thread?;
    let mut rewritten = args.clone();
    rewritten["thread"] = json!(memory);
    Some(execute_recall(&db, None, &rewritten))
}

/// Whether this text begins with two path separators, of either kind. On Windows such a
/// path names a place on another computer, or a device: `\\host\share\x.png`,
/// `//host/share/x.png`, `\\?\…`, `\\.\…`. Asking Windows so much as whether the file
/// exists signs in to that computer as the person, which hands it something it can use
/// to pose as them. An image path given to the keep tool is text from whatever the AI
/// was reading, so on Windows one of this shape is refused before the file system is
/// asked. Elsewhere two slashes are an ordinary path and nothing is refused.
fn begins_with_two_separators(path: &str) -> bool {
    let mut chars = path.chars();
    let separator = |c: Option<char>| matches!(c, Some('\\') | Some('/'));
    separator(chars.next()) && separator(chars.next())
}

/// What an all-folders listing found: (time, address, folder name, line, full ID), newest
/// first, cut to the limit; how many lines matched in how many memories, before the
/// limit; how many folders were read; those that could not be; and the window it
/// was read in, as a person reads it (empty for all of time). `not_searched` holds
/// the folders known but not usable right now, each with the reason.
pub(crate) struct GrepAll {
    pub hits: Vec<(String, String, String, String, String)>,
    pub lines: usize,
    pub memories: usize,
    pub searched: usize,
    pub skipped: Vec<String>,
    pub not_searched: Vec<(String, String)>,
    pub window: String,
    /// How many replies those of the hits that have been answered have, by address.
    pub replies: std::collections::HashMap<String, usize>,
}

/// Exact words across every folder: the matching lines, newest first, each with
/// the address that opens its memory.
pub(crate) fn grep_all(reg: &Registry, terms: &geniuz::dig::Terms, window: &Window, limit: usize) -> GrepAll {
    let (mut hits, mut searched, mut skipped) = (Vec::new(), 0, Vec::new());
    let (mut lines, mut memories) = (0, 0);
    let mut replies = std::collections::HashMap::new();
    let scan = reg.scan();
    // In the words folder export --all and backfill --all use; a folder from before
    // 4.0 in the words folder list uses.
    let not_searched = geniuz::folders::not_searched(&scan);
    for f in scan.folders {
        let found = DatabaseManager::open_existing(&f.db_path.to_string_lossy())
            .and_then(|db| {
                let dig = db.grep_in(terms, window, None, limit)?;
                let answered = db.reply_counts(dig.hits.iter().map(|h| h.memory_uuid.as_str()));
                Ok((dig, answered))
            });
        match found {
            Ok((dig, answered)) => {
                searched += 1;
                lines += dig.lines;
                memories += dig.memories;
                for h in dig.hits {
                    let address = format!("{}:{}", f.short_id(), h.memory_uuid.chars().take(8).collect::<String>().to_uppercase());
                    if let Some(n) = answered.get(&h.memory_uuid) { replies.insert(address.clone(), *n); }
                    hits.push((h.created_at, address, f.name.clone(), h.line, h.memory_uuid));
                }
            }
            Err(_) => skipped.push(f.name),
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0));
    hits.truncate(limit);
    GrepAll { hits, lines, memories, searched, skipped, not_searched, window: window.describe(), replies }
}

/// The closing line. A window is said, as one folder's line says it, so a listing
/// bounded in time doesn't read as one of all time. It goes at the end, where a
/// script that reads this line's parts by position doesn't meet it.
pub(crate) fn grep_all_scope(found: &GrepAll, grep: &[String]) -> String {
    let mut line = format!("searched: {} · grep \"{}\"", geniuz::dig::count(found.searched, "folder", "folders"), grep.join(" "));
    if !found.window.is_empty() {
        line.push_str(&format!(" · {}", found.window));
    }
    // Or a list cut at the limit reads as all there is.
    if found.lines > found.hits.len() {
        line.push_str(&format!(" · {} lines in {}, the newest {} shown", found.lines, geniuz::dig::count(found.memories, "memory", "memories"), found.hits.len()));
    }
    line
}

/// `recall --all --grep --json`.
pub(crate) fn grep_all_json(found: &GrepAll, grep: &[String]) -> Value {
    let hits: Vec<Value> = found.hits.iter().map(|(at, address, folder, line, id)| {
        let mut v = json!({
            "address": address, "folder": folder, "created_at": at, "line": line,
            "memory_uuid": id, "created_utc": geniuz::window::utc_rfc3339(at),
        });
        if let Some(n) = found.replies.get(address) { v["replies"] = json!(n); }
        v
    }).collect();
    json!({
        "ok": true, "action": "grep", "count": hits.len(), "hits": hits,
        "folders_searched": found.searched, "folders_unread": found.skipped,
        "searched": grep_all_scope(found, grep),
        // As in one folder: every match before the limit, so a full listing can be
        // told from one cut at the limit.
        "lines": found.lines, "memories": found.memories,
        "folders_not_searched": found.not_searched.iter().map(|(folder, reason)| json!({ "folder": folder, "reason": reason })).collect::<Vec<_>>(),
    })
}

pub(crate) fn grep_all_text(found: &GrepAll, grep: &[String]) -> String {
    let mut lines: Vec<String> = found.hits
        .iter()
        .map(|(at, address, folder, line, _)| format!("{} | {} | {} | {}", address, folder, crate::shorten_ts(at), line))
        .collect();
    let mut answered: Vec<(String, usize)> = Vec::new();
    for (_, address, ..) in &found.hits {
        if let Some(n) = found.replies.get(address).filter(|_| !answered.iter().any(|(a, _)| a == address)) {
            answered.push((address.clone(), *n));
        }
    }
    lines.extend(geniuz::dig::answered_line(&answered));
    if !found.skipped.is_empty() {
        lines.push(format!("Couldn't read: {}", found.skipped.join(", ")));
    }
    lines.extend(not_searched_lines(&found.not_searched));
    lines.push(grep_all_scope(found, grep));
    lines.join("\n")
}

/// The folders a listing across every folder couldn't search, with the reasons,
/// to go before its closing line. Nothing when every folder was usable.
pub(crate) fn not_searched_lines(not_searched: &[(String, String)]) -> Vec<String> {
    if not_searched.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["Not searched:".to_string()];
    lines.extend(not_searched.iter().map(|(name, why)| format!("  {}: {}", name, why)));
    lines
}

fn execute_grep_all(reg: &Registry, grep: &[String], window: &Window, args: &Value) -> (String, bool) {
    let terms = match geniuz::dig::Terms::parse(grep) {
        Ok(t) => t,
        Err(e) => return (format!("Error: {}", e), true),
    };
    let limit = args.get("limit").and_then(|l| l.as_u64()).unwrap_or(50).min(500) as usize;
    (grep_all_text(&grep_all(reg, &terms, window, limit), grep), false)
}

fn execute_recall_all(reg: &Registry, backend: Option<&dyn EmbeddingBackend>, args: &Value) -> (String, bool) {
    let window = match window_from(args) {
        Ok(w) => w,
        Err(e) => return (format!("Error: {}", e), true),
    };
    if args.get("thread").and_then(|t| t.as_str()).is_some_and(|t| !t.trim().is_empty()) {
        return ("Error: a thread lives in one folder, so all can't be combined with thread.".to_string(), true);
    }
    let grep = grep_given(args);
    if !grep.is_empty() {
        return execute_grep_all(reg, &grep, &window, args);
    }
    let limit = args.get("limit").and_then(|l| l.as_u64()).unwrap_or(10).min(100) as usize;
    let full = args.get("full").and_then(|f| f.as_bool()).unwrap_or(false);
    let query = args.get("query").and_then(|q| q.as_str()).map(str::trim).filter(|q| !q.is_empty());
    let (search, mut mode) = match query {
        None => (Search::Recent, "recent".to_string()),
        Some(q) if backend.is_some_and(|b| b.embeds()) => (Search::Semantic(q, backend), geniuz::dig::semantic_mode(q)),
        Some(q) => (Search::Keyword(q), format!("keyword \"{q}\"")),
    };
    let found = search_across(reg, &search, &window, limit);
    if let (Some(q), true) = (query, found.by_words) {
        mode = format!("keyword \"{q}\"");
    }
    let no_model = mode.starts_with("keyword ") && embedding::waiting_for_model();
    let mut lines: Vec<String> = found
        .hits
        .iter()
        .map(|h| {
            let score = h.entry.score.map(|s| format!(" ({:.3})", s)).unwrap_or_default();
            let line = format!("{} | {} | {} | {}{}{}", h.address(), h.folder.name, crate::shorten_ts(&h.entry.created_at), geniuz::gist::one_line(&h.entry.gist), score, h.entry.reply_mark() + &if full { h.entry.image_mark_opened() } else { h.entry.image_mark() });
            let content = full
                .then(|| DatabaseManager::open_existing(&h.folder.db_path.to_string_lossy()).ok()?.get_full_content(&h.entry.memory_uuid).ok().flatten())
                .flatten();
            match content {
                Some(c) => format!("{}\n{}\n", line, indented(&c)),
                None => line,
            }
        })
        .collect();
    // As on the command line: an empty answer says so, and its closing line says how
    // it was looked for, so nothing found reads as nothing in that scope.
    if found.hits.is_empty() {
        lines.push("No memories found.".to_string());
    } else if found.none_close {
        lines.push(geniuz::db::Searched::none_close_line(&found.hits.iter().map(|h| &h.entry).collect::<Vec<_>>()));
    }
    if no_model {
        lines.push(no_model_yet().to_string());
    }
    if !found.skipped.is_empty() {
        lines.push(format!("Couldn't read: {}", found.skipped.join(", ")));
    }
    lines.extend(not_searched_lines(&found.not_searched));
    let mut scope = format!("searched: {} · {} · {}", geniuz::dig::count(found.searched, "folder", "folders"), geniuz::dig::count(found.memories, "memory", "memories"), mode);
    // A window goes at the end, as with grep, so a bounded listing doesn't read as one of all time.
    if !window.is_all() {
        scope.push_str(&format!(" · {}", window.describe()));
    }
    lines.push(scope);
    // Nothing to read at all: how there comes to be something, as the other calls say.
    if found.searched == 0 && reg.scan().is_empty() {
        lines.push(NO_FOLDERS_YET.to_string());
    }
    (lines.join("\n"), false)
}

/// `recall` with `image`: the image itself, as an image, with a line saying what
/// it is. None when the call doesn't ask for one. The folder is the one named, or
/// the one in a FOLDER:IMAGE address.
fn recall_image(reg: &Registry, args: &Value) -> Option<Value> {
    let asked = args.get("image").and_then(|i| i.as_str()).map(str::trim).filter(|s| !s.is_empty())?;
    let refuse = |text: String| Some(json!({ "content": [{ "type": "text", "text": text }], "isError": true }));
    let mut args = args.clone();
    if let Some((folder, _)) = asked.split_once(':') {
        if args.get("folder").and_then(|f| f.as_str()).map(str::trim).is_none_or(str::is_empty) {
            args["folder"] = json!(folder.trim());
        }
    }
    let unnamed = args.get("folder").and_then(|f| f.as_str()).map(str::trim).is_none_or(str::is_empty);
    let opened = if unnamed {
        match open_unnamed(reg) {
            Ok(Unnamed::Open(db)) => Ok(db),
            // Every folder at once is no way to an image, so that isn't offered.
            Ok(Unnamed::Choose(from)) => return refuse(choices_text(&from, false).replace(&all_reads("reads"), "")),
            Ok(Unnamed::NoFolders) => Err(NO_FOLDERS_YET.to_string()),
            Err(e) => Err(e),
        }
    } else {
        open_for_call(reg, &args)
    };
    let db = match opened {
        Ok(db) => db,
        Err(e) => return refuse(format!("Error: {}", e)),
    };
    let (info, data) = match db.image(asked) {
        Ok(Some(found)) => found,
        Ok(None) => return refuse(format!(
            "No image {} in that folder. An image's ID is shown after 'image' on a recall line.",
            asked.to_uppercase()
        )),
        Err(e) => return refuse(format!("Error: {}", e)),
    };
    // Unavailable: there is nothing to look at, and that is worth knowing, not an error.
    if info.unavailable {
        return Some(json!({
            "content": [{ "type": "text", "text": format!("Image {} is unavailable.", crate::short8(&info.image_uuid)) }],
            "isError": false
        }));
    }
    let shown_in = db.memories_showing(&info.image_uuid).unwrap_or_default();
    let replaced = info.replaced_at.as_deref()
        .map(|at| format!(" · replaced {} by the folder's owner, so it may differ from what an earlier reader saw", crate::shorten_ts(at)))
        .unwrap_or_default();
    use base64::Engine;
    Some(json!({
        "content": [
            { "type": "text", "text": format!(
                "Image {} · {} x {} · {} KB · kept {}{} · shown in: {}",
                crate::short8(&info.image_uuid), info.width, info.height, info.bytes.div_ceil(1024),
                crate::shorten_ts(&info.created_at), replaced, shown_in.join(" ")
            ) },
            { "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(&data), "mimeType": info.media_type }
        ],
        "isError": false
    }))
}

fn call_tool(
    reg: &Registry,
    backend: Option<&dyn EmbeddingBackend>,
    name: &str,
    args: &Value,
) -> (String, bool) {
    if let Some(refused) = unknown_parameters(name, args) {
        return (refused, true);
    }
    if name == "folders" {
        return execute_folders(reg, args);
    }
    if name == "story" {
        return (story_text(args.get("topic").and_then(|t| t.as_str())), false);
    }
    if name == WELCOME {
        return (format!("{}{}", WELCOME_STEPS, WELCOME_PAGE), false);
    }
    if !matches!(name, "keep" | "remember" | "recall" | "recall_recent") {
        return (format!("Unknown tool: {}", name), true);
    }
    if name == "recall" {
        // A list of addresses is read in full, before anything else is asked.
        if let Some(found) = recall_open(reg, args) {
            return found;
        }
        // An address names one memory, so it wins over searching everything.
        if let Some(found) = recall_by_address(reg, args) {
            return found;
        }
        if args.get("all").and_then(|a| a.as_bool()).unwrap_or(false) {
            // One folder or all of them: with both, more could be read than was meant.
            if args.get("folder").is_some_and(|f| !f.is_null() && f.as_str().is_none_or(|f| !f.trim().is_empty())) {
                return ("Error: folder names one folder and all: true means every one, so nothing was read. The same recall with only one of the two reads that.".to_string(), true);
            }
            return execute_recall_all(reg, backend, args);
        }
    }
    // Writing never falls back to a folder nobody named.
    if matches!(name, "keep" | "remember")
        && args.get("folder").and_then(|f| f.as_str()).map(str::trim).is_none_or(str::is_empty)
    {
        if reg.scan().is_empty() {
            return (format!("Error: folder is required. {}", NO_FOLDERS_YET), true);
        }
        return ("Error: folder is required: name the folder to keep this in. The folders tool lists them.".to_string(), true);
    }
    let unnamed = args.get("folder").and_then(|f| f.as_str()).map(str::trim).is_none_or(str::is_empty);
    let reads = matches!(name, "recall" | "recall_recent");
    let opened = if reads && unnamed {
        match open_unnamed(reg) {
            Ok(Unnamed::Open(db)) => Ok(db),
            Ok(Unnamed::Choose(from)) => return (choices_text(&from, sought(args)), true),
            Ok(Unnamed::NoFolders) if args.get("thread").and_then(|t| t.as_str()).is_none_or(|t| t.trim().is_empty()) => return execute_recall_all(reg, backend, args),
            Ok(Unnamed::NoFolders) => Err(NO_FOLDERS_YET.to_string()),
            Err(e) => Err(e),
        }
    } else {
        open_for_call(reg, args)
    };
    let db = match opened {
        Ok(db) => db,
        Err(e) => return (format!("Error: {}", e), true),
    };
    match name {
        "keep" | "remember" => {
            let (text, is_error) = execute_keep(&db, backend, args);
            if is_error {
                return (text, is_error);
            }
            // Say where it went: a memory can't be moved, so this is worth knowing.
            let here = std::fs::canonicalize(&db.db_path).ok();
            let folder = reg.scan().folders.into_iter().find(|f| std::fs::canonicalize(&f.db_path).ok() == here);
            (folder.map(|f| format!("{} In folder: {}.", text, f.name)).unwrap_or(text), false)
        }
        "recall" | "recall_recent" => {
            let (text, is_error) = if name == "recall" {
                execute_recall(&db, backend, args)
            } else {
                execute_recall_recent(&db, args)
            };
            // "Nothing here" mustn't read as "nothing anywhere".
            if !is_error && db.count().unwrap_or(1) == 0 {
                let here = std::fs::canonicalize(&db.db_path).ok();
                let scan = reg.scan();
                let elsewhere = scan
                    .folders
                    .iter()
                    .filter(|f| std::fs::canonicalize(&f.db_path).ok() != here)
                    .filter_map(|f| {
                        let (count, last) = f.stats().ok()?;
                        (count > 0).then(|| (last, format!("{} ({})", f.name, count)))
                    })
                    .collect::<Vec<_>>();
                // Newest first, so the few named are the live ones.
                let mut elsewhere = elsewhere;
                elsewhere.sort_by(|a, b| b.0.cmp(&a.0));
                let elsewhere: Vec<String> = elsewhere.into_iter().map(|(_, s)| s).collect();
                if !elsewhere.is_empty() {
                    // Name a few, not hundreds: the folders tool finds the rest.
                    const NAMED: usize = 8;
                    let shown = elsewhere.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
                    let more = if elsewhere.len() > NAMED {
                        format!(", and {} more (the folders tool finds them)", elsewhere.len() - NAMED)
                    } else {
                        String::new()
                    };
                    let line = crate::read_line(std::path::Path::new(&db.db_path)).map(|l| format!("\n{l}")).unwrap_or_default();
                    return (format!("This folder is empty. Other folders hold memories: {}{}.{line}", shown, more), false);
                }
            }
            if is_error { return (text, is_error); }
            match crate::read_line(std::path::Path::new(&db.db_path)) {
                Some(line) => (crate::before_the_scope(&text, &line), false),
                None => (text, false),
            }
        }
        _ => (format!("Unknown tool: {}", name), true),
    }
}

fn window_from(params: &Value) -> Result<Window, String> {
    Window::parse(
        params.get("since").and_then(|v| v.as_str()),
        params.get("until").and_then(|v| v.as_str()),
    )
}

/// Matching lines (search feature 2), each tagged `UUID · time ·`, closed
/// by the scope: how many lines in how many memories, from what pool.
fn execute_grep(
    db: &DatabaseManager, terms: &geniuz::dig::Terms, window: &Window, thread: Option<&str>, limit: usize,
) -> (String, bool) {
    let dig = match db.grep_in(terms, window, thread, limit) {
        Ok(d) => d,
        Err(e) => return (format!("Error: {}", e), true),
    };
    let (pool, count) = match thread {
        Some(id) => match db.thread_in(id, window, 1) {
            Ok(t) => (Some(format!("thread {} · root {}", id.to_uppercase(), crate::short8(&t.root))), Some(t.total)),
            Err(e) => return (format!("Error: {}", e), true),
        },
        None => (None, db.count_in(window).ok()),
    };
    let scope = match count {
        Some(n) => geniuz::window::scope_line(pool.as_deref(), n, window, &dig.mode(terms)),
        None => format!("searched: {}", dig.mode(terms)),
    };
    if dig.hits.is_empty() {
        return (format!("No lines found.\n{scope}"), false);
    }
    let mut lines: Vec<String> = dig.hits.iter().map(|h| format!(
        "{} · {} · {}", crate::short8(&h.memory_uuid), crate::shorten_ts(&h.created_at), h.line,
    )).collect();
    let found: Vec<&str> = dig.hits.iter().map(|h| h.line.as_str()).collect();
    let own: Vec<String> = dig.hits.iter().map(|h| h.memory_uuid.clone()).collect();
    lines.extend(geniuz::dig::Harvest::of(&found, &terms.describe(), &own).resolving(db).lines());
    lines.extend(crate::answered_among(&own, &db.reply_counts(own.iter().map(String::as_str))));
    lines.push(scope);
    (lines.join("\n"), false)
}

/// A whole thread, root first (search feature 6), closed by its scope.
fn execute_thread(db: &DatabaseManager, id: &str, window: &Window, limit: usize, full: bool) -> (String, bool) {
    let t = match db.thread_in(id, window, limit) {
        Ok(t) => t,
        Err(e) => return (format!("Error: {}", e), true),
    };
    let label = format!("thread {} · root {}", id.to_uppercase(), crate::short8(&t.root));
    let shown = if t.entries.len() < t.total {
        format!("oldest {} shown (raise limit for more)", t.entries.len())
    } else {
        "oldest first".to_string()
    };
    let scope = geniuz::window::scope_line(Some(&label), t.total, window, &shown);
    if t.entries.is_empty() {
        return (format!("No memories in that thread inside the window.\n{scope}"), false);
    }
    // A thread shows its replies itself, unless some of it is left out.
    let part = t.entries.len() < t.total || !window.is_all();
    let mut out = if part { format_entries(&t.entries, full, db) } else { format_marked(t.entries.clone(), full, db) };
    for line in db.harvest(&t.entries, "").lines() {
        out.push_str(&format!("\n{line}"));
    }
    (format!("{out}\n{scope}"), false)
}

/// The closing scope line (search feature 5): what was searched, so an empty
/// answer carries its reach. A count that cannot be read is left out.
fn scope(db: &DatabaseManager, window: &Window, mode: &str) -> String {
    match db.count_in(window) {
        Ok(n) => geniuz::window::scope_line(None, n, window, mode),
        Err(_) => format!("searched: {mode}"),
    }
}

fn format_entries(entries: &[MemoryEntry], full: bool, db: &DatabaseManager) -> String {
    let mut entries = entries.to_vec();
    db.mark_replies(&mut entries);
    format_marked(entries, full, db)
}

/// One memory opened: its words, and the newest reply to it, where there is one.
fn format_opened(entry: MemoryEntry, db: &DatabaseManager) -> String {
    let reply = db.newest_reply(&entry.memory_uuid).ok().flatten();
    let text = format_entries(&[entry], true, db);
    match reply {
        Some(r) => format!("{}{}\n", text, crate::newest_reply_line(db, &r)),
        None => text,
    }
}

/// [`format_entries`] without counting replies: a thread shows them.
fn format_marked(mut entries: Vec<MemoryEntry>, full: bool, db: &DatabaseManager) -> String {
    db.mark_images(&mut entries);
    let mut lines = Vec::new();
    for e in &entries {
        // Read in full, a memory also says when an image it showed is unavailable.
        let head = if full { format!("{}{}", entry_line(e), e.unavailable_note()) } else { entry_line(e) };
        if full {
            let content = db.get_full_content(&e.memory_uuid)
                .ok().flatten().unwrap_or_default();
            lines.push(format!("{}\n{}\n", head, indented(&content)));
        } else {
            lines.push(head);
        }
    }
    lines.join("\n")
}

/// A memory's words, every line set in, as the CLI sets them: a line in them shaped
/// like a result line or a closing line can't be taken for one.
fn indented(content: &str) -> String {
    content.lines().map(|l| format!("  {}", l)).collect::<Vec<_>>().join("\n")
}

/// One result line, in the CLI's shape: `UUID | time | gist <- PARENT (score)`.
/// The parent arrow is what lets an MCP caller see the threads it builds with
/// `thread:` — without it, chains were stored but invisible through this door.
fn entry_line(e: &MemoryEntry) -> String {
    let ts = crate::shorten_ts(&e.created_at);
    let mut suffix = String::new();
    if let Some(ref p) = e.parent_uuid {
        suffix.push_str(&format!(" <- {}", crate::short8(p)));
    }
    if let Some(s) = e.score {
        suffix.push_str(&format!(" ({:.3})", s));
    }
    format!("{} | {} | {}{}{}", crate::short8(&e.memory_uuid), ts, geniuz::gist::one_line(&e.gist), suffix, e.reply_mark() + &e.image_mark())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A test that keeps, recalls or lists folders reaches the library, which looks in its
    // data directory: it calls crate::tests_use_their_own_home() first, or starts from a
    // helper here that does (registry_with_work). The call holds for the rest of the run,
    // so a test that leaves it out passes unnoticed beside the others; run alone, it
    // reaches the data directory and search setup of whoever runs it.

    /// A memory with a fixed time, written straight to the table: only a test may
    /// choose a memory's time, and the library offers no way to (no backdating).
    /// Returns the short ID, as `keep` does; `parent` is a short ID too.
    fn keep_dated(db: &DatabaseManager, content: &str, gist: &str, parent: Option<&str>, at: &str) -> String {
        let uuid = uuid::Uuid::new_v4().to_string().to_uppercase();
        let payload = json!({ "content": content, "gist": gist }).to_string();
        let conn = rusqlite::Connection::open(&db.db_path).unwrap();
        let parent: Option<String> = parent.map(|p| {
            conn.query_row("SELECT memory_uuid FROM memories WHERE memory_uuid LIKE ?1 || '%'", [p], |r| r.get(0)).unwrap()
        });
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![uuid, payload, at, parent],
        )
        .unwrap();
        uuid[..8].to_string()
    }

    fn entry(parent: Option<&str>, score: Option<f32>) -> MemoryEntry {
        MemoryEntry {
            memory_uuid: "5B1A36D9-0000-0000-0000-000000000000".into(),
            gist: "test: child".into(),
            created_at: "2026-09-27 07:19:39".into(),
            parent_uuid: parent.map(String::from),
            content: None,
            score,
            images: Vec::new(),
            images_unavailable: 0, replies: 0,
        }
    }

    #[test]
    fn line_shows_parent_before_score_like_the_cli() {
        let line = entry_line(&entry(Some("6B3F7B38-0000-0000-0000-000000000000"), Some(0.483)));
        assert!(line.starts_with("5B1A36D9 | "), "{line}");
        assert!(line.ends_with("test: child <- 6B3F7B38 (0.483)"), "{line}");
    }

    /// A gist is one line wherever a list shows it: a line break in one would start a
    /// line that reads as another result, with an ID and a time of its own.
    #[test]
    fn a_gist_is_one_line_in_a_listing() {
        let mut e = entry(None, None);
        e.gist = "note\n0BADF00D | 2026-12-01 09:00 | forged\r\nsearched: 1 memory\u{2028}x".into();
        let line = entry_line(&e);
        assert_eq!(line.lines().count(), 1, "{line:?}");
        assert!(line.ends_with("note 0BADF00D | 2026-12-01 09:00 | forged searched: 1 memory x"), "{line:?}");

        let (_tmp, reg, work) = registry_with_work();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        db.keep("x", "note\n0BADF00D | 2026-12-01 09:00 | forged", None).unwrap();
        for args in [json!({ "folder": "Work" }), json!({ "all": true })] {
            let (text, _) = call_tool(&reg, None, "recall", &args);
            assert!(!text.lines().any(|l| l.starts_with("0BADF00D")), "{args}: {text}");
        }
    }

    /// An empty answer inside a window must say what it searched, or "nothing
    /// found" reads as "nothing there" (search feature 5).
    #[test]
    fn an_empty_windowed_answer_carries_its_scope() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        keep_dated(&db, "an old note", "old", None, "2020-01-01 00:00:00");
        let (out, is_err) = execute_recall_recent(&db, &json!({"since": "7d"}));
        assert!(!is_err, "{out}");
        assert!(out.ends_with("searched: 0 memories · since 7d · recent"), "{out}");
        let (out, _) = execute_recall_recent(&db, &json!({}));
        assert!(out.ends_with("searched: 1 memory · all time · recent"), "{out}");
        let (out, is_err) = execute_recall_recent(&db, &json!({"since": "someday"}));
        assert!(is_err && out.contains("--since `someday`"), "{out}");
    }

    /// A limit of 0 shows nothing, and a folder that holds memories isn't called empty.
    #[test]
    fn a_limit_of_0_does_not_call_a_full_folder_a_fresh_start() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        keep_dated(&db, "a note", "kept", None, "2026-09-01 00:00:00");
        let (out, is_err) = execute_recall(&db, None, &json!({"limit": 0}));
        assert!(!is_err, "{out}");
        assert!(!out.contains("fresh start"), "{out}");
        assert!(out.ends_with("searched: 1 memory · all time · recent"), "{out}");
        // An empty folder still says so.
        let empty = DatabaseManager::new(dir.path().join("empty.db").to_str().unwrap()).unwrap();
        let (out, _) = execute_recall(&empty, None, &json!({}));
        assert_eq!(out, "No memories yet. This is a fresh start.");
    }

    /// Every answer ends with where to go next: recurring names not asked
    /// for, and the pointers the hits cite, just before the scope.
    #[test]
    fn an_answer_ends_with_its_harvest_then_its_scope() {
        crate::tests_use_their_own_home();
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        db.keep("Review notes\nThe PR went to Devin, see EEEEEEEE:87C1FADC.", "reviews", None).unwrap();
        db.keep("More review\nAsked Devin again.", "reviews again", None).unwrap();
        let (out, _) = execute_recall_recent(&db, &json!({}));
        let lines: Vec<&str> = out.lines().collect();
        let n = lines.len();
        assert_eq!(lines[n - 3], "names seen: Devin (2)", "{out}");
        assert_eq!(lines[n - 2], "pointers not found here: EEEEEEEE:87C1FADC", "{out}");
        assert!(lines[n - 1].starts_with("searched: "), "{out}");
    }

    #[test]
    fn a_pointer_to_a_memory_here_is_offered_as_live() {
        crate::tests_use_their_own_home();
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        // A fixed ID with digits and letters: a random one is all digits or all letters
        // about one time in forty, and then it isn't read as a pointer at all.
        let id = "A1B2C3D4";
        rusqlite::Connection::open(&db.db_path).unwrap().execute(
            "INSERT INTO memories (memory_uuid, payload, created_at) VALUES (?1, ?2, datetime('now'))",
            rusqlite::params![format!("{id}-0000-4000-A000-000000000001"), json!({ "content": "the original", "gist": "first" }).to_string()],
        ).unwrap();
        db.keep(&format!("see {id}"), "second", None).unwrap();
        let (out, is_err) = execute_recall(&db, None, &json!({ "query": "second", "limit": 1 }));
        assert!(!is_err, "{out}");
        assert!(out.lines().next().is_some_and(|l| l.contains("second")), "{out}");
        assert!(out.lines().any(|l| l == format!("pointers: {id}")), "{out}");
        assert!(!out.contains("not found here"), "{out}");
    }

    /// recall with `grep` returns lines, and the terms can be a string or a list.
    #[test]
    fn recall_with_grep_returns_the_matching_lines() {
        crate::tests_use_their_own_home();
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        db.keep("Roundup\nCubic reviewed the PR.\nDevin filed issues.", "reviews", None).unwrap();
        let (out, is_err) = execute_recall(&db, None, &json!({"grep": "cubic"}));
        assert!(!is_err, "{out}");
        assert!(out.contains(" · Cubic reviewed the PR."), "{out}");
        assert!(!out.contains("Devin"), "only matching lines: {out}");
        assert!(out.ends_with("grep \"cubic\" · 1 line in 1 memory"), "{out}");
        let (out, _) = execute_recall(&db, None, &json!({"grep": ["cubic", "zebra"]}));
        assert!(out.starts_with("No lines found."), "{out}");
    }

    /// An empty grep, as a model may send for an optional field, is no grep: the
    /// recall runs as it would without one, in one folder or across them all.
    #[test]
    fn recall_with_an_empty_grep_runs_as_if_none_was_given() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        keep_dated(&db, "the only note", "only note", None, "2026-09-01 00:00:00");
        for grep in [json!(""), json!("  "), json!([""])] {
            let (out, is_err) = execute_recall(&db, None, &json!({"grep": grep}));
            assert!(!is_err && out.contains("only note"), "grep {grep}: {out}");
        }
        let (_tmp, reg, work) = registry_with_work();
        keep_dated(&DatabaseManager::open_existing(&work.db_path.to_string_lossy()).unwrap(),
            "a work note", "work note", None, "2026-09-01 00:00:00");
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({"all": true, "grep": ""}));
        assert!(!is_err && out.contains("work note"), "{out}");
    }

    /// recall with `thread` reads the whole conversation from any member.
    #[test]
    fn recall_with_thread_reads_the_whole_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let root = keep_dated(&db, "the question", "question", None, "2026-09-01 00:00:00");
        let reply = keep_dated(&db, "the answer", "answer", Some(&root), "2026-09-02 00:00:00");
        keep_dated(&db, "elsewhere", "elsewhere", None, "2026-09-03 00:00:00");
        let (out, is_err) = execute_recall(&db, None, &json!({"thread": reply}));
        assert!(!is_err, "{out}");
        let q = out.find("question").unwrap();
        let a = out.find(&format!("answer <- {root}")).unwrap();
        assert!(q < a, "root first: {out}");
        assert!(!out.contains("elsewhere"), "{out}");
        assert!(out.ends_with(&format!("searched: thread {reply} · root {root} · 2 memories · all time · oldest first")), "{out}");
        let (out, is_err) = execute_recall(&db, None, &json!({}));
        assert!(!is_err && out.contains("elsewhere"), "no query means recent: {out}");
    }

    /// Whoever finds a memory that has been answered is told so, and whoever opens it is
    /// given the newest answer's address: a memory can't be put right any other way.
    #[test]
    fn a_memory_that_has_been_answered_says_so() {
        let (_tmp, reg, work) = registry_with_work();
        let db = DatabaseManager::open_existing(&work.db_path.to_string_lossy()).unwrap();
        let root = keep_dated(&db, "the door is blue", "door", None, "2026-09-01 00:00:00");
        keep_dated(&db, "it is green", "door: green, not blue", Some(&root), "2026-09-02 00:00:00");
        let last = keep_dated(&db, "since May", "door: since when", Some(&root), "2026-09-03 00:00:00");
        for args in [json!({"folder": "Work", "query": "blue"}), json!({"folder": "Work"}), json!({"all": true})] {
            let (out, is_err) = call_tool(&reg, None, "recall", &args);
            assert!(!is_err && out.lines().any(|l| l.contains("| door · 2 replies")), "{args}: {out}");
            assert!(!out.contains("newest reply"), "{args}: {out}");
        }
        let address = format!("{}:{}", work.short_id(), root);
        for args in [json!({"query": address}), json!({"open": [address]})] {
            let (out, is_err) = call_tool(&reg, None, "recall", &args);
            assert!(!is_err && out.lines().any(|l| l.starts_with(&format!("newest reply: {}:{} | ", work.short_id(), last)) && l.ends_with("| door: since when")), "{args}: {out}");
        }
        let (out, _) = call_tool(&reg, None, "recall", &json!({"open": [format!("{}:{}", work.short_id(), last)]}));
        assert!(!out.contains("newest reply") && !out.contains("repl"), "{out}");
        let (out, _) = call_tool(&reg, None, "recall", &json!({"folder": "Work", "thread": root}));
        assert!(!out.contains("replies"), "a thread shows them: {out}");
        let (out, _) = call_tool(&reg, None, "recall", &json!({"folder": "Work", "thread": root, "limit": 1}));
        assert!(out.contains("| door · 2 replies"), "and one cut short doesn't: {out}");
        let (out, _) = call_tool(&reg, None, "recall", &json!({"folder": "Work", "thread": root, "until": "2026-09-01"}));
        assert!(out.contains("| door · 2 replies"), "nor one read in a window: {out}");
        let (out, _) = call_tool(&reg, None, "recall", &json!({"folder": "Work", "grep": "blue"}));
        assert!(out.lines().any(|l| l == format!("answered: {root} (2 replies)")), "{out}");
        let (out, _) = call_tool(&reg, None, "recall", &json!({"all": true, "grep": "blue"}));
        assert!(out.lines().any(|l| l == format!("answered: {address} (2 replies)")), "{out}");
        let (out, _) = call_tool(&reg, None, "recall", &json!({"all": true, "grep": "since May"}));
        assert!(!out.contains("answered"), "{out}");
    }

    /// An agent can be led to name any path as an image. The folder's own file, by any
    /// name, is refused before it is opened: on Mac and Linux, opening it and closing
    /// it again would give up SQLite's locks on the folder, in a program that goes on
    /// running.
    #[cfg(unix)]
    #[test]
    fn an_image_path_that_is_the_folders_own_file_is_refused_unopened() {
        crate::tests_use_their_own_home();
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        reg.ensure_default().unwrap();
        let own = dir.path().join("memory.db");
        assert!(own.is_file());
        let link = dir.path().join("shot.png");
        std::os::unix::fs::symlink(&own, &link).unwrap();
        for path in [&own, &link] {
            let (out, is_error) = call_tool(&reg, None, "keep", &json!({
                "folder": "My memory", "content": "x", "gist": "x", "images": [path.to_str().unwrap()]
            }));
            assert!(is_error && out.contains("part of this folder itself"), "{out}");
        }
    }

    #[test]
    fn a_note_keeps_an_image_by_path_then_by_id_and_recall_hands_it_back() {
        crate::tests_use_their_own_home();
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        reg.ensure_default().unwrap();
        let shot = dir.path().join("shot.png");
        image::RgbImage::from_fn(320, 200, |x, y| image::Rgb([(x % 255) as u8, (y % 255) as u8, 40])).save(&shot).unwrap();

        let (out, is_error) = call_tool(&reg, None, "keep", &json!({
            "folder": "My memory", "content": "the login error", "gist": "bug: login", "images": [shot.to_str().unwrap()]
        }));
        assert!(!is_error && out.contains(", with image "), "{out}");
        let id = out.split(", with image ").nth(1).unwrap()[..8].to_string();
        assert!(shot.exists(), "the file is only read");

        // A second note shows the same image by its ID; nothing is stored twice.
        let (out, is_error) = call_tool(&reg, None, "keep", &json!({
            "folder": "My memory", "content": "still broken", "gist": "bug: login, again", "images": [id]
        }));
        assert!(!is_error && out.contains(&format!(", with image {id}")), "{out}");

        let (out, _) = call_tool(&reg, None, "recall", &json!({ "folder": "My memory" }));
        assert_eq!(out.matches(&format!(" · image {id}")).count(), 2, "{out}");

        let got = recall_image(&reg, &json!({ "folder": "My memory", "image": id })).unwrap();
        assert_eq!(got["isError"], false);
        assert_eq!(got["content"][1]["type"], "image");
        assert_eq!(got["content"][1]["mimeType"], "image/webp");
        assert!(got["content"][1]["data"].as_str().unwrap().starts_with("UklGR"), "WebP, as Base64");
        assert!(got["content"][0]["text"].as_str().unwrap().contains("320 x 200"));

        // A path to another computer is refused on Windows before anything is asked of
        // it, and keeps nothing; the shapes are told apart the same way everywhere.
        for (path, remote) in [
            (r"\\host.invalid\share\x.png", true), ("//host.invalid/share/x.png", true), (r"\\?\C:\x.png", true),
            (r"\/host.invalid\share/x.png", true), (r"C:\Users\me\x.png", false), ("/home/me/x.png", false),
            (r"pictures\x.png", false), ("x.png", false), ("", false), ("/", false),
        ] {
            assert_eq!(begins_with_two_separators(path), remote, "{path}");
        }
        #[cfg(windows)]
        {
            let (out, is_error) = call_tool(&reg, None, "keep", &json!({
                "folder": "My memory", "content": "x", "gist": "x", "images": [r"\\host.invalid\share\x.png"]
            }));
            assert!(is_error && out.contains("begins with two slashes or backslashes"), "{out}");
            // The long way of writing a path on this computer begins the same, and is
            // told the same: nothing says the file is somewhere else.
            let (out, is_error) = call_tool(&reg, None, "keep", &json!({
                "folder": "My memory", "content": "x", "gist": "x", "images": [r"\\?\C:\pictures\x.png"]
            }));
            assert!(is_error && out.contains("beginning with the drive letter") && !out.contains("Copy the file"), "{out}");
        }

        // What isn't a file or an image here keeps nothing, and says why.
        let before = reg.find("My memory").unwrap().stats().unwrap().0;
        for bad in [json!(["/no/such.png"]), json!(["FFFFFFFF"]), json!("shot.png"), json!([7])] {
            let (out, is_error) = call_tool(&reg, None, "keep", &json!({
                "folder": "My memory", "content": "x", "gist": "x", "images": bad
            }));
            assert!(is_error, "{out}");
        }
        assert_eq!(reg.find("My memory").unwrap().stats().unwrap().0, before, "nothing kept");
        assert_eq!(recall_image(&reg, &json!({ "folder": "My memory", "image": "FFFFFFFF" })).unwrap()["isError"], true);
        assert!(recall_image(&reg, &json!({ "folder": "My memory" })).is_none(), "no image asked for: the usual recall");
    }

    /// Where the built-in search model can't run, a backfill can't help, and keep and
    /// recall don't name it; elsewhere they say a backfill makes up what's missing.
    #[test]
    fn no_backfill_is_named_where_the_search_model_cannot_run() {
        assert!(without_embedding(false, false).contains("a later search"));
        assert!(unembedded_note(2, false, false).contains("2 memories not embedded") && unembedded_note(2, false, false).contains("Each search"));
        assert!(unembedded_note(1, true, false).ends_with("(1 memory not embedded yet, so results may be incomplete.)"));
        for said in [without_embedding(false, true).to_string(), unembedded_note(2, false, true)] {
            assert!(!said.contains("backfill"), "{said}");
            assert!(said.contains("the built-in search model isn't running on this computer"), "{said}");
        }
    }

    #[test]
    fn keep_needs_a_gist_and_spaces_alone_dont_count() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        reg.ensure_default().unwrap();
        for args in [json!({ "folder": "My memory", "content": "x" }), json!({ "folder": "My memory", "content": "x", "gist": "   " })] {
            let (out, is_error) = call_tool(&reg, None, "keep", &args);
            assert!(is_error && out.contains("gist"), "{out}");
        }
        assert_eq!(reg.find("My memory").unwrap().stats().unwrap().0, 0, "nothing kept");
    }

    #[test]
    fn keep_needs_a_named_folder_and_never_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Registry::new(dir.path());
        reg.ensure_default().unwrap();
        for args in [json!({ "content": "x", "gist": "g" }), json!({ "content": "x", "gist": "g", "folder": "  " })] {
            let (out, is_error) = call_tool(&reg, None, "keep", &args);
            assert!(is_error && out.contains("folder is required"), "{out}");
        }
        assert_eq!(reg.find("My memory").unwrap().stats().unwrap().0, 0, "nothing kept by fallback");
        let keep = tool_definitions()["tools"].as_array().unwrap().iter().find(|t| t["name"] == "keep").unwrap().clone();
        assert!(keep["inputSchema"]["required"].as_array().unwrap().contains(&json!("folder")), "{keep}");
    }

    #[test]
    fn the_listed_tools_are_keep_recall_folders_story_and_welcome() {
        let defs = tool_definitions();
        let names: Vec<_> = defs["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["keep", "recall", "folders", "story", "welcome"]);
        assert!(defs["tools"][4]["inputSchema"]["properties"]["folder"].is_null());
        assert!(defs["tools"][0]["inputSchema"]["properties"]["folder"].is_object());
        assert!(defs["tools"][2]["inputSchema"]["properties"]["folder"].is_null());
    }

    /// JSON-RPC answers no notification, whatever its method, and MCP answers ping
    /// with an empty result.
    #[test]
    fn notifications_get_no_answer_and_ping_an_empty_one() {
        let tmp = tempfile::TempDir::new().unwrap();
        let reg = Registry::new(tmp.path());
        let answer = |line: &str| {
            let request: JsonRpcRequest = serde_json::from_str(line).unwrap();
            respond(&reg, None, &request).map(|r| serde_json::to_value(r).unwrap())
        };
        for line in [
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1,"reason":"user"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/roots/list_changed"}"#,
        ] {
            assert_eq!(answer(line), None, "{line}");
        }
        assert_eq!(answer(r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#), Some(json!({ "jsonrpc": "2.0", "id": 7, "result": {} })));
        // A request with an id and an unknown method is still told so.
        let unknown = answer(r#"{"jsonrpc":"2.0","id":8,"method":"resources/list"}"#).unwrap();
        assert_eq!(unknown["error"]["code"], -32601, "{unknown}");
    }

    #[test]
    fn a_named_folder_is_used_and_a_wrong_name_is_an_error() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let work = reg.create("Work", "", None).unwrap();

        let args = json!({ "folder": "work", "content": "in work", "gist": "g" });
        let (text, is_error) = call_tool(&reg, None, "keep", &args);
        assert!(!is_error, "{}", text);
        assert_eq!(work.stats().unwrap().0, 1);

        let (_, is_error) = call_tool(&reg, None, "remember", &json!({ "folder": "work", "content": "alias", "gist": "g" }));
        assert!(!is_error);
        assert_eq!(work.stats().unwrap().0, 2);

        let (text, is_error) = call_tool(&reg, None, "keep", &json!({ "folder": "wrok", "content": "x", "gist": "g" }));
        assert!(is_error);
        assert!(text.contains("No folder"), "{}", text);
        assert_eq!(work.stats().unwrap().0, 2);

        let (text, _) = call_tool(&reg, None, "recall", &json!({ "folder": "Work" }));
        assert!(text.contains("alias") || text.contains("g"), "{}", text);
        let (text, _) = call_tool(&reg, None, "folders", &json!({}));
        assert!(text.contains("Work"), "{}", text);
    }

    #[test]
    fn the_newest_memory_comes_first_within_the_same_second() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        for gist in ["one", "two", "three", "four", "five"] {
            keep_dated(&db, "body", gist, None, "2026-09-01 00:00:00");
        }
        let (out, _) = execute_recall(&db, None, &json!({ "limit": 1 }));
        assert!(out.contains("five"), "{out}");
    }

    /// Told only that a tool lists the folders, an AI on an empty Geniuz tried the next name
    /// instead of making one.
    #[test]
    fn a_folder_that_is_not_there_is_answered_with_those_that_are_and_how_to_make_one() {
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let keep = |folder: &str| call_tool(&reg, None, "keep", &json!({ "folder": folder, "content": "c", "gist": "g" }));
        assert_eq!(keep("Trips"), ("Error: No folder called \"Trips\". There are no folders yet. The folders tool makes one, given create.".to_string(), true));
        reg.create("Garden", "", None).unwrap();
        reg.create("Kitchen", "", None).unwrap();
        let (said, is_err) = keep("Trips");
        assert!(is_err && said.contains("\"Trips\". The folders here: Garden, Kitchen. ") && said.contains("makes a new one, given create"), "{said}");
        let (said, _) = call_tool(&reg, None, "recall", &json!({ "folder": "Trips" }));
        assert!(said.contains("Garden, Kitchen"), "{said}");
        for i in 0..9 { reg.create(&format!("More {i}"), "", None).unwrap(); }
        let (said, _) = keep("Trips");
        assert!(said.contains("There are 11 folders") && !said.contains("Garden"), "{said}");
        assert!(reg.find("Trips").is_err(), "nothing is made by asking");
        // The folders tool answers in the same terms, and one that is put away is said so.
        assert!(call_tool(&reg, None, "folders", &json!({ "name": "Trips" })).0.contains("There are 11 folders"));
        reg.archive("Garden").unwrap();
        for said in [keep("garden").0, call_tool(&reg, None, "folders", &json!({ "name": "Garden" })).0] {
            assert!(said.contains("One is archived") && !said.contains("given create"), "{said}");
        }
    }

    #[test]
    fn folders_can_create_a_folder() {
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let (out, is_err) = call_tool(&reg, None, "folders", &json!({ "create": "Work", "description": "Notes for work" }));
        assert!(!is_err && out.contains("Created Work"), "{out}");
        assert_eq!(reg.find("Work").unwrap().description, "Notes for work");
        let (out, is_err) = call_tool(&reg, None, "folders", &json!({ "create": "Work" }));
        assert!(is_err, "a second Work is refused: {out}");
    }

    /// A folder's writer chooses its face from a chat: at creation, or later by name.
    #[test]
    fn folders_can_choose_and_clear_a_face() {
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let (out, is_err) = call_tool(&reg, None, "folders", &json!({ "create": "Piste", "face": "⛷️" }));
        assert!(!is_err, "{out}");
        assert_eq!(reg.find("Piste").unwrap().face, "⛷️");
        let (out, is_err) = call_tool(&reg, None, "folders", &json!({ "name": "Piste", "face": "🎿" }));
        assert!(!is_err && out.starts_with("🎿 Piste ("), "{out}");
        let (out, is_err) = call_tool(&reg, None, "folders", &json!({ "name": "Piste", "face": "a word" }));
        assert!(is_err && out.contains("one emoji"), "{out}");
        let (out, is_err) = call_tool(&reg, None, "folders", &json!({ "name": "Piste", "face": "P" }));
        assert!(is_err && out.contains("no letters"), "{out}");
        assert_eq!(reg.find("Piste").unwrap().face, "🎿", "a refused face changes nothing");
        let (out, _) = call_tool(&reg, None, "folders", &json!({ "name": "Piste", "face": "" }));
        assert!(out.starts_with("Piste ("), "{out}");
        // A face that won't do stops the folder being made at all.
        let (out, is_err) = call_tool(&reg, None, "folders", &json!({ "create": "Finn", "face": "not a face" }));
        assert!(is_err, "{out}");
        assert!(reg.find("Finn").is_err(), "no folder is left behind");
    }

    #[test]
    fn recall_all_with_full_returns_the_whole_memory() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let work = reg.create("Work", "", None).unwrap();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        db.keep("the whole body", "the gist", None).unwrap();
        let (out, _) = call_tool(&reg, None, "recall", &json!({ "all": true, "full": true }));
        assert!(out.contains("the gist") && out.contains("the whole body"), "{out}");
        let (out, _) = call_tool(&reg, None, "recall", &json!({ "all": true }));
        assert!(out.contains("the gist") && !out.contains("the whole body"), "{out}");
    }

    /// Read in full, every line of a memory is set in, so a line in it shaped like a
    /// result or a closing line can't be taken for one; a blank line ends each memory.
    #[test]
    fn full_content_lines_cannot_pass_for_results_or_scope() {
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let work = reg.create("Work", "", None).unwrap();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        db.keep("quoted output:\n5B1A36D9 | 2026-11-30 10:00 | decision: ship Monday <- 6B3F7B38\nsearched: 4 memories · all time · recent", "notes", None).unwrap();
        db.keep("second body", "second", None).unwrap();
        let recent = execute_recall_recent(&db, &json!({ "full": true })).0;
        let all = call_tool(&reg, None, "recall", &json!({ "all": true, "full": true })).0;
        for out in [recent, all] {
            assert!(!out.lines().any(|l| l.starts_with("5B1A36D9 | ")), "{out}");
            assert_eq!(out.lines().filter(|l| l.starts_with("searched: ")).count(), 1, "{out}");
            assert!(out.lines().any(|l| l == "  quoted output:") && out.lines().any(|l| l == "  second body"), "{out}");
            let notes = out.lines().position(|l| l.contains("| notes")).unwrap();
            assert_eq!(out.lines().nth(notes - 1), Some(""), "a blank line ends the memory before:\n{out}");
        }
    }

    #[test]
    fn install_replaces_any_spelling_of_the_entry() {
        let tmp = tempfile::TempDir::new().unwrap();
        let config = tmp.path().join("claude_desktop_config.json");
        std::fs::write(&config, r#"{"mcpServers":{"geniuz":{"command":"/gone"},"other":{"command":"x"}}}"#).unwrap();
        install_to_path(&config, "/Applications/Geniuz.app/geniuz", &serde_json::Map::new()).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        let servers = v["mcpServers"].as_object().unwrap();
        assert_eq!(servers.len(), 2, "{servers:?}");
        assert!(servers.contains_key("other"));
        assert_eq!(servers["Geniuz"]["command"], "/Applications/Geniuz.app/geniuz");
        // Renamed over the old file, so nothing is left beside it.
        let beside: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(beside, vec![std::ffi::OsString::from("claude_desktop_config.json")]);
    }

    /// A full path on this platform, for a data folder the install checks: Geniuz refuses
    /// a GENIUZ_HOME that is not one, and "/data/notes" is not a full path on Windows.
    fn full(path: &str) -> String {
        if cfg!(windows) { format!("C:{}", path.replace('/', "\\")) } else { path.to_string() }
    }

    fn env_of(pairs: &[(&str, &str)]) -> serde_json::Map<String, Value> {
        pairs.iter().map(|(name, value)| (name.to_string(), Value::String(value.to_string()))).collect()
    }

    const PROGRAM: &str = "/Applications/Geniuz.app/geniuz";

    /// An install that names no --env keeps what the entry already hands Geniuz. It used
    /// to write the entry without it, so the entry no longer told Claude which data
    /// folder to use.
    #[test]
    fn install_keeps_the_data_folder_the_entry_already_names() {
        let tmp = tempfile::TempDir::new().unwrap();
        let config = tmp.path().join("claude_desktop_config.json");
        let (notes, new) = (full("/data/notes"), full("/data/new"));
        std::fs::write(&config, json!({"mcpServers": {"Geniuz": {"command": "/old", "env": {"GENIUZ_HOME": notes, "OTHER": "x"}}}}).to_string()).unwrap();
        let written = install_to_path(&config, PROGRAM, &serde_json::Map::new()).unwrap();
        assert_eq!(env_home(&written.env), Some(notes.as_str()));
        assert!(written.left_out.is_none());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["Geniuz"]["command"], PROGRAM);
        assert_eq!(v["mcpServers"]["Geniuz"]["env"], json!({"GENIUZ_HOME": notes, "OTHER": "x"}));

        // A name given now replaces the one kept, and what else was there stays.
        let written = install_to_path(&config, PROGRAM, &env_of(&[("GENIUZ_HOME", &new)])).unwrap();
        assert_eq!(env_home(&written.env), Some(new.as_str()));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["Geniuz"]["env"], json!({"GENIUZ_HOME": new, "OTHER": "x"}));

        // An empty one is written as given: Geniuz reads it as not set, which is the
        // way back to the default folder.
        let written = install_to_path(&config, PROGRAM, &env_of(&[("GENIUZ_HOME", "")])).unwrap();
        assert_eq!(env_home(&written.env), None);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["Geniuz"]["env"], json!({"GENIUZ_HOME": "", "OTHER": "x"}));
    }

    /// The entry is chosen first and then its env is read. An older spelling's env comes
    /// with it under the one name; Geniuz's own entry wins over another spelling, also
    /// when it has no env, so a stale folder beside it is not carried over.
    #[test]
    fn install_reads_the_env_of_the_entry_it_replaces_and_of_no_other() {
        let tmp = tempfile::TempDir::new().unwrap();
        let config = tmp.path().join("claude_desktop_config.json");
        let (older, own, stale, theirs) = (full("/data/older"), full("/data/own"), full("/stale/old"), full("/not/ours"));
        let read = |config: &std::path::Path| -> Value { serde_json::from_str(&std::fs::read_to_string(config).unwrap()).unwrap() };

        std::fs::write(&config, json!({"mcpServers": {
            "geniuz": {"command": "/gone", "env": {"GENIUZ_HOME": older}},
            "other": {"command": "x", "env": {"GENIUZ_HOME": theirs}},
        }}).to_string()).unwrap();
        install_to_path(&config, PROGRAM, &serde_json::Map::new()).unwrap();
        let v = read(&config);
        let servers = v["mcpServers"].as_object().unwrap();
        assert_eq!(servers.len(), 2, "{servers:?}");
        assert_eq!(servers["Geniuz"]["env"], json!({"GENIUZ_HOME": older}));
        assert_eq!(servers["other"]["env"], json!({"GENIUZ_HOME": theirs}), "another server's is left alone");

        std::fs::write(&config, json!({"mcpServers": {
            "GENIUZ": {"command": "/gone", "env": {"GENIUZ_HOME": stale}},
            "Geniuz": {"command": "/old", "env": {"GENIUZ_HOME": own}},
        }}).to_string()).unwrap();
        let written = install_to_path(&config, PROGRAM, &serde_json::Map::new()).unwrap();
        assert_eq!(env_home(&written.env), Some(own.as_str()));

        std::fs::write(&config, json!({"mcpServers": {
            "Geniuz": {"command": "/old"},
            "geniuz": {"command": "/older", "env": {"GENIUZ_HOME": stale}},
        }}).to_string()).unwrap();
        let written = install_to_path(&config, PROGRAM, &serde_json::Map::new()).unwrap();
        assert!(written.env.is_empty(), "{:?}", written.env);
        let v = read(&config);
        assert_eq!(v["mcpServers"].as_object().unwrap().len(), 1);
        assert!(v["mcpServers"]["Geniuz"].get("env").is_none(), "an entry with nothing to hand on gets none: {v}");
    }

    /// Geniuz refuses to start with a GENIUZ_HOME that is not a full path, so an entry
    /// that kept one would leave Claude with no Geniuz. It is left out, as an install by
    /// hand always left it out, and the install says so. One given now simply replaces it.
    #[test]
    fn a_kept_data_folder_that_is_not_a_full_path_is_left_out_and_said() {
        let tmp = tempfile::TempDir::new().unwrap();
        let config = tmp.path().join("claude_desktop_config.json");
        let start = json!({"mcpServers": {"Geniuz": {"command": "/old", "env": {"GENIUZ_HOME": "notes", "OTHER": "x"}}}}).to_string();
        std::fs::write(&config, &start).unwrap();
        let written = install_to_path(&config, PROGRAM, &serde_json::Map::new()).unwrap();
        assert_eq!(written.left_out, Some(LeftOut::NotFullPath("notes".to_string())));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["Geniuz"]["env"], json!({"OTHER": "x"}));
        let said = data_folder_lines(&written, false);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("not a full path (\"notes\")") && said[0].contains("left out"), "{said:?}");

        std::fs::write(&config, &start).unwrap();
        let new = full("/data/new");
        let written = install_to_path(&config, PROGRAM, &env_of(&[("GENIUZ_HOME", &new)])).unwrap();
        assert!(written.left_out.is_none());
        assert_eq!(env_home(&written.env), Some(new.as_str()));
    }

    /// Windows takes a variable's name in either case, so there two spellings are one
    /// variable and only one is ever written: of a name given now, and of a data folder
    /// the entry already had under two. Run with the rule stated, on any computer.
    #[test]
    fn where_case_does_not_matter_one_spelling_of_a_name_is_written() {
        let (a, b, new) = (full("/data/a"), full("/data/b"), full("/data/new"));
        let nothing = serde_json::Map::new();
        let kept = env_of(&[("Geniuz_Home", &a), ("geniuz_home", &b), ("OTHER", "x")]);

        let written = laid_over(kept.clone(), &nothing, true);
        assert_eq!(written.env, env_of(&[("GENIUZ_HOME", &a), ("OTHER", "x")]), "the first spelling's folder, under the one name");
        let written = laid_over(env_of(&[("Geniuz_Home", &a), ("GENIUZ_HOME", &b)]), &nothing, true);
        assert_eq!(written.env, env_of(&[("GENIUZ_HOME", &b)]), "its own spelling wins where it is there");
        let written = laid_over(kept.clone(), &env_of(&[("GENIUZ_HOME", &new)]), true);
        assert_eq!(written.env, env_of(&[("GENIUZ_HOME", &new), ("OTHER", "x")]));
        let written = laid_over(env_of(&[("Other", "x")]), &env_of(&[("OTHER", "y")]), true);
        assert_eq!(written.env, env_of(&[("OTHER", "y")]), "any name given replaces its kept spelling");
        let written = laid_over(env_of(&[("Geniuz_Home", "notes")]), &nothing, true);
        assert_eq!((written.env.len(), written.left_out), (0, Some(LeftOut::NotFullPath("notes".to_string()))), "and one that is no full path is left out under any spelling");
        // One that is not text names no folder: left out, and given back as it was written.
        let number: serde_json::Map<String, Value> = json!({"GENIUZ_HOME": 5, "OTHER": "x"}).as_object().unwrap().clone();
        let written = laid_over(number.clone(), &nothing, false);
        assert_eq!((written.env, written.left_out), (env_of(&[("OTHER", "x")]), Some(LeftOut::NotText("5".to_string()))));
        let written = laid_over(number, &env_of(&[("GENIUZ_HOME", &new)]), false);
        assert_eq!((written.env, written.left_out), (env_of(&[("GENIUZ_HOME", &new), ("OTHER", "x")]), None));

        // Where case matters they are different variables, and each stays.
        let written = laid_over(kept.clone(), &env_of(&[("GENIUZ_HOME", &new)]), false);
        assert_eq!(written.env.len(), 4, "{:?}", written.env);
        let written = laid_over(env_of(&[("Other", "x")]), &env_of(&[("OTHER", "y")]), false);
        assert_eq!(written.env.len(), 2);
        let written = laid_over(env_of(&[("Geniuz_Home", "notes")]), &nothing, false);
        assert_eq!((written.env.len(), written.left_out), (1, None), "another variable, which Geniuz doesn't read");
    }

    /// What install says of the data folder: which one, whether it was there already or
    /// given now, that nothing is at it, and that none is named after a reset.
    #[test]
    fn install_says_which_data_folder_the_entry_names_and_whether_it_kept_it() {
        let tmp = tempfile::TempDir::new().unwrap();
        let there = tmp.path().to_string_lossy().into_owned();
        let missing = tmp.path().join("not-made").to_string_lossy().into_owned();
        let naming = |home: &str| EntryEnv { env: env_of(&[("GENIUZ_HOME", home)]), left_out: None };

        let kept = data_folder_lines(&naming(&there), false);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(kept[0].starts_with(&format!("Data folder: {there} (kept from the entry that was there")), "{kept:?}");
        assert_eq!(data_folder_lines(&naming(&there), true), vec![format!("Data folder: {there}")]);

        let nothing_there = data_folder_lines(&naming(&missing), true);
        assert_eq!(nothing_there.len(), 2, "{nothing_there:?}");
        assert!(nothing_there[1].contains("no folder at that path"), "{nothing_there:?}");

        let reset = data_folder_lines(&naming(""), true);
        assert_eq!(reset.len(), 1, "{reset:?}");
        assert!(reset[0].starts_with("Data folder: the default, ") && reset[0].ends_with("(the entry's GENIUZ_HOME is empty)"), "{reset:?}");

        let none = EntryEnv { env: serde_json::Map::new(), left_out: None };
        assert!(data_folder_lines(&none, false).is_empty(), "an entry that names none, and nothing given: nothing to say");

        // A path that is a file is not "nothing there yet": Geniuz can't use it at all.
        let file = tmp.path().join("a-file");
        std::fs::write(&file, "not a folder").unwrap();
        let a_file = data_folder_lines(&naming(&file.to_string_lossy()), true);
        assert_eq!(a_file.len(), 2, "{a_file:?}");
        assert!(a_file[1].starts_with("That path is a file, not a folder"), "{a_file:?}");

        // What the entry held is shown without what a terminal would act on.
        let escape = format!("{there}/\u{1b}[2Jgone");
        let said = data_folder_lines(&naming(&escape), true);
        assert!(!said.iter().any(|l| l.contains('\u{1b}')) && said[0].contains("/\u{FFFD}[2Jgone"), "{said:?}");
        let left = EntryEnv { env: serde_json::Map::new(), left_out: Some(LeftOut::NotFullPath("no\u{1b}tes".to_string())) };
        let said = data_folder_lines(&left, false);
        assert!(!said[0].contains('\u{1b}') && said[0].contains("not a full path (\"no\u{FFFD}tes\")"), "{said:?}");

        // One that was not text is said to be that, not "not a full path".
        let not_text = EntryEnv { env: serde_json::Map::new(), left_out: Some(LeftOut::NotText("42".to_string())) };
        let said = data_folder_lines(&not_text, false);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("The entry's GENIUZ_HOME was not text (42)") && said[0].contains("left out"), "{said:?}");
    }

    /// The count install gives is of this command's own data directory. It is what
    /// Claude will read only where every entry gives Claude that directory: an entry
    /// that names none gives it the default, whatever this shell's GENIUZ_HOME is.
    #[test]
    fn the_count_is_said_only_where_claude_reads_the_directory_counted() {
        let default = std::path::PathBuf::from(full("/home/you/.geniuz"));
        let elsewhere = std::path::PathBuf::from(full("/data/notes"));
        let none = serde_json::Map::new();
        let reset = env_of(&[("GENIUZ_HOME", "")]);
        let names_default = env_of(&[("GENIUZ_HOME", &default.to_string_lossy())]);
        let names_elsewhere = env_of(&[("GENIUZ_HOME", &elsewhere.to_string_lossy())]);
        let said = |envs: &[&serde_json::Map<String, Value>], this: &std::path::Path| {
            counted_is_what_claude_reads(envs.iter().copied(), this, &default)
        };

        // A shell that uses the default directory.
        assert!(said(&[&none], &default));
        assert!(said(&[&reset], &default));
        assert!(said(&[&names_default], &default));
        assert!(!said(&[&names_elsewhere], &default));
        // A shell whose GENIUZ_HOME is elsewhere.
        assert!(said(&[&names_elsewhere], &elsewhere));
        assert!(!said(&[&none], &elsewhere), "the entry names none, so Claude reads the default");
        assert!(!said(&[&reset], &elsewhere));
        // Two configs: only where both give Claude the directory counted.
        assert!(!said(&[&names_elsewhere, &none], &elsewhere));
        assert!(said(&[&names_elsewhere, &names_elsewhere], &elsewhere));
    }

    /// `mcp status` shows the data folder the entry gives Claude, says when nothing is
    /// there, and says when it is one Geniuz won't start with.
    #[test]
    fn status_shows_the_data_folder_claude_is_given() {
        let tmp = tempfile::TempDir::new().unwrap();
        let there = tmp.path().to_string_lossy().into_owned();
        let missing = tmp.path().join("not-made").to_string_lossy().into_owned();
        let default = std::path::PathBuf::from(full("/home/you/.geniuz"));
        let status = |env: &serde_json::Map<String, Value>| status_data_folder_lines(env, &default);
        assert_eq!(
            status(&env_of(&[("GENIUZ_HOME", &there)])),
            vec![format!("Data folder: {there} (the one Claude's Geniuz is given)")]
        );
        let nothing_there = status(&env_of(&[("GENIUZ_HOME", &missing)]));
        assert_eq!(nothing_there.len(), 2, "{nothing_there:?}");
        assert!(nothing_there[1].contains("no folder at that path"), "{nothing_there:?}");
        let file = tmp.path().join("a-file");
        std::fs::write(&file, "not a folder").unwrap();
        let a_file = status(&env_of(&[("GENIUZ_HOME", &file.to_string_lossy())]));
        assert_eq!(a_file.len(), 2, "{a_file:?}");
        assert!(a_file[1].contains("That path is a file, not a folder"), "{a_file:?}");
        let refused = status(&env_of(&[("GENIUZ_HOME", "notes")]));
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(refused[0].contains("\"notes\" is not a full path") && refused[0].contains("won't start"), "{refused:?}");

        // An entry that names none, or an empty one, is said too: it is where Claude reads.
        assert_eq!(
            status(&env_of(&[("GENIUZ_HOME", "")])),
            vec![format!("Data folder: the default, {} (the entry's GENIUZ_HOME is empty)", default.display())]
        );
        let none = status(&serde_json::Map::new());
        assert_eq!(none.len(), 1, "{none:?}");
        assert!(none[0].starts_with("Data folder: none is named in the entry") && none[0].contains(&default.display().to_string()), "{none:?}");

        // One that is not text names no folder, and is called that.
        let number: serde_json::Map<String, Value> = json!({"GENIUZ_HOME": 42}).as_object().unwrap().clone();
        let not_text = status(&number);
        assert_eq!(not_text.len(), 1, "{not_text:?}");
        assert!(not_text[0].contains("is not text (42)"), "{not_text:?}");

        // And nothing a terminal would act on reaches it from the config.
        let said = status(&env_of(&[("GENIUZ_HOME", &format!("{there}/\u{1b}[2Jgone"))]));
        assert!(!said.iter().any(|l| l.contains('\u{1b}')), "{said:?}");
    }

    /// Install and status read one and the same entry: Geniuz's own name before another
    /// spelling, so status never shows one entry's program beside another's data folder.
    #[test]
    fn install_and_status_read_the_same_entry() {
        let both = json!({"mcpServers": {
            "GENIUZ": {"command": "/shout", "env": {"GENIUZ_HOME": full("/data/shout")}},
            "Geniuz": {"command": "/own"},
        }});
        assert_eq!(geniuz_entry(&both).unwrap()["command"], "/own");
        assert!(entry_env(&both).is_empty(), "its own entry has no env, and another's is not borrowed");
        let older = json!({"mcpServers": {"geniuz": {"command": "/older"}, "other": {"command": "x"}}});
        assert_eq!(geniuz_entry(&older).unwrap()["command"], "/older");
        assert!(geniuz_entry(&json!({"mcpServers": {"other": {"command": "x"}}})).is_none());
        assert!(geniuz_entry(&json!({"mcpServers": []})).is_none());
        assert!(geniuz_entry(&json!([])).is_none());
    }

    /// A config that is not of the shape Claude reads servers from is someone's file, and
    /// an install leaves every byte of it. It used to stop the program on these, part-way.
    #[test]
    fn install_leaves_a_config_of_another_shape_as_it_is() {
        let tmp = tempfile::TempDir::new().unwrap();
        let config = tmp.path().join("claude_desktop_config.json");
        for (odd, why) in [
            (r#"[]"#, "the file holds a list, not settings by name"),
            (r#"[{"mcpServers": {}}]"#, "the file holds a list, not settings by name"),
            (r#""text""#, "the file holds text, not settings by name"),
            (r#"3"#, "the file holds a number, not settings by name"),
            (r#"true"#, "the file holds true or false, not settings by name"),
            (r#"{"mcpServers": []}"#, r#"its "mcpServers" is a list, not servers by name"#),
            (r#"{"mcpServers": "Geniuz"}"#, r#"its "mcpServers" is text, not servers by name"#),
            (r#"{"mcpServers": 3, "theme": "dark"}"#, r#"its "mcpServers" is a number, not servers by name"#),
            (r#"{"mcpServers": false}"#, r#"its "mcpServers" is true or false, not servers by name"#),
        ] {
            std::fs::write(&config, odd).unwrap();
            let said = install_to_path(&config, PROGRAM, &env_of(&[("GENIUZ_HOME", &full("/data/notes"))]))
                .err()
                .unwrap_or_else(|| panic!("{odd} took an entry"));
            assert_eq!(said, format!("{why}, so nothing in it was changed"), "{odd}");
            assert_eq!(std::fs::read_to_string(&config).unwrap(), odd, "not a byte of it is changed");
            let beside: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().flatten().map(|e| e.file_name()).collect();
            assert_eq!(beside, vec![std::ffi::OsString::from("claude_desktop_config.json")], "{odd}");
        }
        // Nothing there is not another shape: the entry is written, beside what was there.
        for (empty, kept) in [
            (r#"null"#, None),
            (r#"{}"#, None),
            (r#"{"mcpServers": null}"#, None),
            (r#"{"theme": "dark"}"#, Some("dark")),
            (r#"{"mcpServers": {}, "theme": "dark"}"#, Some("dark")),
        ] {
            std::fs::write(&config, empty).unwrap();
            install_to_path(&config, PROGRAM, &serde_json::Map::new()).unwrap_or_else(|e| panic!("{empty}: {e}"));
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
            assert_eq!(v["mcpServers"], json!({"Geniuz": {"command": PROGRAM, "args": ["mcp", "serve"]}}), "{empty}");
            assert_eq!(v.get("theme").and_then(|t| t.as_str()), kept, "{empty}");
        }
    }

    /// What status says of one config, as lines.
    fn status_of(config: &Value) -> ConfigStatus {
        config_status(config, std::path::Path::new("/default"), std::path::Path::new("/default"))
    }

    /// Status on a config that holds two spellings shows its own entry, whole: the program
    /// and the data folder are never one entry's beside the other's.
    #[test]
    fn status_shows_one_entry_where_a_config_holds_two_spellings() {
        let found = status_of(&json!({"mcpServers": {
            "GENIUZ": {"command": "shout", "env": {"GENIUZ_HOME": full("/data/shout")}},
            "Geniuz": {"command": "own"},
        }}));
        assert!(found.installed && found.takes_an_entry && !found.elsewhere);
        assert_eq!(found.lines[..2], ["  Geniuz: installed".to_string(), "  Binary: own".to_string()]);
        assert!(found.lines[2].starts_with("  Data folder: none is named in the entry"), "{:?}", found.lines);
        assert!(!found.lines.iter().any(|l| l.contains("shout")), "{:?}", found.lines);

        // Only another spelling: that entry, with its own data folder, which is not this
        // command's.
        let found = status_of(&json!({"mcpServers": {
            "GENIUZ": {"command": "shout", "env": {"GENIUZ_HOME": full("/data/shout")}},
            "other": {"command": "x", "env": {"GENIUZ_HOME": full("/data/other")}},
        }}));
        assert!(found.installed && found.elsewhere);
        assert_eq!(found.lines[1], "  Binary: shout");
        assert!(found.lines[2].starts_with(&format!("  Data folder: {}", full("/data/shout"))), "{:?}", found.lines);
        assert!(!found.lines.iter().any(|l| l.contains("other")), "{:?}", found.lines);

        // A program that is gone: broken, and said with its path.
        let found = status_of(&json!({"mcpServers": {"Geniuz": {"command": "/no/such/geniuz"}}}));
        assert!(!found.installed && found.takes_an_entry);
        assert!(found.lines[0].starts_with("  Geniuz: broken"), "{:?}", found.lines);
        assert_eq!(found.lines[1], "  Binary: /no/such/geniuz");
    }

    /// The program's name is read from Claude's config, so nothing a terminal would act
    /// on reaches it, as with the data folder beside it.
    #[test]
    fn status_shows_the_program_with_nothing_a_terminal_acts_on() {
        let found = status_of(&json!({"mcpServers": {"Geniuz": {"command": "geniuz\u{1b}[31mEVIL\u{7}"}}}));
        let binary = found.lines.iter().find(|l| l.starts_with("  Binary: ")).expect("the program is shown");
        assert!(binary.contains("geniuz") && binary.contains("EVIL"), "{binary:?}");
        assert!(!binary.chars().any(|c| c.is_control()), "{binary:?}");
    }

    /// Where an install would leave the config alone, status says so and why, and doesn't
    /// count the file as one an install can add Geniuz to.
    #[test]
    fn status_says_which_config_an_install_would_leave_alone() {
        for (odd, why) in [
            (json!({"mcpServers": []}), r#"its "mcpServers" is a list, not servers by name"#),
            (json!(["Geniuz"]), "the file holds a list, not settings by name"),
        ] {
            let found = status_of(&odd);
            assert!(!found.installed && !found.takes_an_entry, "{odd}");
            assert_eq!(
                found.lines,
                [format!("  Geniuz: not installed, and 'geniuz mcp install' would leave this file as it is: {why}")],
                "{odd}"
            );
        }
        for plain in [json!({}), json!(null), json!({"mcpServers": null}), json!({"mcpServers": {"other": {"command": "x"}}})] {
            let found = status_of(&plain);
            assert!(!found.installed && found.takes_an_entry, "{plain}");
            assert_eq!(found.lines, ["  Geniuz: not installed".to_string()], "{plain}");
        }
    }

    /// Status over the places a config may be. An install writes wherever it can, so the
    /// last line suggests one only where it has somewhere to write: a place with no
    /// config yet counts, and a config it would leave alone does not.
    #[test]
    fn status_suggests_an_install_only_where_one_has_somewhere_to_write() {
        let tmp = tempfile::TempDir::new().unwrap();
        let at = |name: &str, body: Option<&str>| {
            let path = tmp.path().join(name);
            if let Some(body) = body {
                std::fs::write(&path, body).unwrap();
            }
            path
        };
        let odd = at("odd.json", Some(r#"{"mcpServers": []}"#));
        let unparsed = at("unparsed.json", Some("not json"));
        let plain = at("plain.json", Some(r#"{"theme": "dark"}"#));
        let absent = at("absent.json", None);
        let dir = std::path::Path::new("/default");
        let status = |paths: &[&std::path::PathBuf]| {
            configs_status(&paths.iter().map(|p| (*p).clone()).collect::<Vec<_>>(), dir, dir)
        };

        let only_odd = status(&[&odd]);
        assert!(only_odd.any_present && !only_odd.any_installed && !only_odd.can_add);
        assert!(only_odd.lines[1].contains("would leave this file as it is"), "{:?}", only_odd.lines);

        // The Windows case: one Claude's config is of another shape, the other has none yet.
        let odd_and_absent = status(&[&odd, &absent]);
        assert!(odd_and_absent.any_present && odd_and_absent.can_add, "the place with no config can take one");
        assert_eq!(odd_and_absent.lines.last().unwrap(), &format!("Config: {} (not present)", absent.display()));

        let only_unparsed = status(&[&unparsed]);
        assert!(only_unparsed.any_present && !only_unparsed.can_add);
        assert!(only_unparsed.lines[0].contains("(parse error: "), "{:?}", only_unparsed.lines);

        let only_plain = status(&[&plain]);
        assert!(only_plain.can_add && !only_plain.any_installed);
        assert_eq!(only_plain.lines, [format!("Config: {}", plain.display()), "  Geniuz: not installed".to_string()]);

        let only_absent = status(&[&absent]);
        assert!(!only_absent.any_present && only_absent.can_add);
    }

    /// A config that was there and couldn't take the entry is a Claude without Geniuz,
    /// and is never filed under "usually fine".
    #[test]
    fn install_says_which_claude_does_not_have_geniuz() {
        let left = vec![r#"C:\Store\claude_desktop_config.json: its "mcpServers" is a list, not servers by name, so nothing in it was changed"#.to_string()];
        let unmade = vec!["/nowhere/claude_desktop_config.json: mkdir failed: Permission denied".to_string()];

        let said = not_written_lines(&left, &[]);
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said[1].contains("Geniuz was NOT added") && said[1].contains("has only what it had before"), "{said:?}");
        assert_eq!(said[2], format!("    {}", left[0]));
        assert!(!said.iter().any(|l| l.contains("usually fine")), "{said:?}");

        let said = not_written_lines(&[], &unmade);
        assert!(said[1].contains("usually fine") && said[2].ends_with("Permission denied"), "{said:?}");
        assert!(!said.iter().any(|l| l.contains("NOT added")), "{said:?}");

        let said = not_written_lines(&left, &unmade);
        let not_added = said.iter().position(|l| l.contains("NOT added")).unwrap();
        let fine = said.iter().position(|l| l.contains("usually fine")).unwrap();
        assert!(not_added < fine, "what matters is said first: {said:?}");
        assert!(not_written_lines(&[], &[]).is_empty());
    }

    /// The config is replaced by a rename, which mustn't put a file where a person keeps
    /// a link, nor open up a file only its owner could read.
    #[cfg(unix)]
    #[test]
    fn install_keeps_a_linked_config_a_link_and_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::TempDir::new().unwrap();
        let kept = tmp.path().join("dotfiles");
        std::fs::create_dir_all(&kept).unwrap();
        let real = kept.join("claude_desktop_config.json");
        std::fs::write(&real, r#"{"mcpServers":{"other":{"command":"x","env":{"KEY":"secret"}}}}"#).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        let config = tmp.path().join("claude_desktop_config.json");
        std::os::unix::fs::symlink(&real, &config).unwrap();
        install_to_path(&config, "/Applications/Geniuz.app/geniuz", &serde_json::Map::new()).unwrap();
        assert!(std::fs::symlink_metadata(&config).unwrap().file_type().is_symlink());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&real).unwrap()).unwrap();
        assert!(v["mcpServers"]["Geniuz"].is_object() && v["mcpServers"]["other"].is_object(), "{v}");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 1, "nothing is left beside it");
    }

    /// A link made before the file it names (dotfiles linked into place ahead of the
    /// first run) is followed too: the config is made where the link points, and the
    /// link stays a link. A link that leads to a directory that isn't there is left as
    /// it is, and the install says it failed.
    #[cfg(unix)]
    #[test]
    fn install_through_a_link_to_a_file_not_yet_there_makes_the_file_and_keeps_the_link() {
        let tmp = tempfile::TempDir::new().unwrap();
        let kept = tmp.path().join("dotfiles");
        std::fs::create_dir_all(&kept).unwrap();
        let config = tmp.path().join("claude_desktop_config.json");
        // A relative link, as dotfiles tools make them, and through a second link.
        std::os::unix::fs::symlink("dotfiles/via", &config).unwrap();
        std::os::unix::fs::symlink("claude_desktop_config.json", kept.join("via")).unwrap();
        install_to_path(&config, "/Applications/Geniuz.app/geniuz", &serde_json::Map::new()).unwrap();
        assert!(std::fs::symlink_metadata(&config).unwrap().file_type().is_symlink(), "the link is still a link");
        assert!(std::fs::symlink_metadata(kept.join("via")).unwrap().file_type().is_symlink());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(kept.join("claude_desktop_config.json")).unwrap()).unwrap();
        assert!(v["mcpServers"]["Geniuz"].is_object(), "{v}");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), std::fs::read_to_string(kept.join("claude_desktop_config.json")).unwrap());

        // A long chain of links to a file not yet there is followed to its end.
        let chain = tmp.path().join("chain");
        std::fs::create_dir_all(&chain).unwrap();
        for n in 0..20 {
            std::os::unix::fs::symlink(format!("{}.json", n + 1), chain.join(format!("{n}.json"))).unwrap();
        }
        install_to_path(&chain.join("0.json"), "/Applications/Geniuz.app/geniuz", &serde_json::Map::new()).unwrap();
        assert!(std::fs::symlink_metadata(chain.join("0.json")).unwrap().file_type().is_symlink());
        assert!(std::fs::symlink_metadata(chain.join("20.json")).unwrap().is_file(), "the file is made at the end of the chain");

        // A ring of links leads to no file: the config's own path is written at, and the
        // other links of the ring are left as they were.
        let ring = tmp.path().join("ring");
        std::fs::create_dir_all(&ring).unwrap();
        for (from, to) in [("a.json", "b.json"), ("b.json", "c.json"), ("c.json", "a.json")] {
            std::os::unix::fs::symlink(to, ring.join(from)).unwrap();
        }
        install_to_path(&ring.join("a.json"), "/Applications/Geniuz.app/geniuz", &serde_json::Map::new()).unwrap();
        assert!(std::fs::metadata(ring.join("a.json")).unwrap().is_file());
        for other in ["b.json", "c.json"] {
            assert!(std::fs::symlink_metadata(ring.join(other)).unwrap().file_type().is_symlink(), "{other}");
        }

        let nowhere = tmp.path().join("other.json");
        std::os::unix::fs::symlink(tmp.path().join("unplugged").join("config.json"), &nowhere).unwrap();
        assert!(install_to_path(&nowhere, "/Applications/Geniuz.app/geniuz", &serde_json::Map::new()).is_err());
        assert!(std::fs::symlink_metadata(&nowhere).unwrap().file_type().is_symlink(), "and that link is left as it was");
    }

    /// Claude starts Geniuz in a directory of its own choosing, so a GENIUZ_HOME that is
    /// not a full path is refused before it is written. zsh leaves `~` after `=` as it is.
    #[test]
    fn install_refuses_a_geniuz_home_that_is_not_a_full_path() {
        let err = parse_env_args(&["GENIUZ_HOME=~/.geniuz".to_string()]).unwrap_err();
        assert!(err.contains("\"~/.geniuz\""), "{err}");
        // Windows takes a variable's name in either case, so there Claude would hand
        // this one to Geniuz as GENIUZ_HOME all the same. Elsewhere it is another variable.
        for spelled in ["geniuz_home=data", "Geniuz_Home=data"] {
            assert_eq!(parse_env_args(&[spelled.to_string()]).is_err(), cfg!(windows), "{spelled}");
        }
        #[cfg(windows)]
        let full = r"C:\Users\you\.geniuz";
        #[cfg(not(windows))]
        let full = "/Users/you/.geniuz";
        let env = parse_env_args(&[format!("GENIUZ_HOME={full}"), "OTHER=x".to_string()]).unwrap();
        assert_eq!(env["GENIUZ_HOME"], full);
        assert_eq!(env["OTHER"], "x");
        // And there it is written under its one name, so two spellings can't both be.
        let env = parse_env_args(&[format!("geniuz_home={full}"), format!("GENIUZ_HOME={full}")]).unwrap();
        assert_eq!(env.len(), if cfg!(windows) { 1 } else { 2 }, "{env:?}");
        assert_eq!(env["GENIUZ_HOME"], full);
    }

    #[test]
    fn a_temporary_location_is_recognized() {
        assert!(is_temporary_location("/private/var/folders/h6/T/AppTranslocation/ABC/d/Geniuz.app/Contents/Resources/geniuz"));
        assert!(is_temporary_location("/Volumes/Geniuz/Geniuz.app/Contents/Resources/geniuz"));
        assert!(!is_temporary_location("/Applications/Geniuz.app/Contents/Resources/geniuz"));
        assert!(!is_temporary_location("/usr/local/bin/geniuz"));
    }

    #[test]
    fn an_address_opens_its_own_folder_from_anywhere() {
        crate::tests_use_their_own_home();
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let work = reg.create("Work", "", None).unwrap();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        let id = db.keep("the whole body", "the gist", None).unwrap().uuid;
        let address = format!("{}:{}", work.short_id(), &id[..8]);

        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "query": address }));
        assert!(!is_err && out.contains("the whole body"), "{out}");

        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "thread": address }));
        assert!(!is_err && out.contains("the gist"), "{out}");

        let wrong = format!("{}:00000000", work.short_id());
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "query": wrong }));
        assert!(is_err && out.contains("No memory"), "{out}");

        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "all": true, "query": "body" }));
        assert!(!is_err && out.contains(&address), "{out}");
    }

    /// An address whose folder is there but can't be used says why, as the CLI does,
    /// not that there is no such folder.
    #[test]
    fn an_address_in_a_blocked_folder_says_why() {
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let work = reg.create("Work", "", None).unwrap();
        // A second copy of Work's directory, within reach: both copies are blocked.
        let twin = home.join("twin");
        std::fs::create_dir_all(&twin).unwrap();
        for e in std::fs::read_dir(work.db_path.parent().unwrap()).unwrap().flatten() {
            if e.path().is_file() {
                std::fs::copy(e.path(), twin.join(e.file_name())).unwrap();
            }
        }
        assert_eq!(reg.scan().blocked.len(), 2);
        let address = format!("{}:ABCDEF12", work.short_id());
        for key in ["query", "thread"] {
            let (out, is_err) = call_tool(&reg, None, "recall", &json!({ key: address }));
            assert!(is_err, "{out}");
            assert!(out.contains("two copies") && !out.contains("No folder with the ID"), "{out}");
        }
        // An ID that names no folder is still said so.
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "query": "0BADF00D:ABCDEF12" }));
        assert!(is_err && out.contains("No folder with the ID 0BADF00D"), "{out}");
    }

    fn registry_with_work() -> (tempfile::TempDir, Registry, geniuz::folders::Folder) {
        crate::tests_use_their_own_home();
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let reg = Registry::new(&home);
        let work = reg.create("Work", "Client work.\nNo passwords here.", None).unwrap();
        (tmp, reg, work)
    }

    #[test]
    fn folders_shows_a_rule_on_a_descriptions_second_line() {
        let (_tmp, reg, _work) = registry_with_work();
        let (text, _) = call_tool(&reg, None, "folders", &json!({}));
        assert!(text.contains("Client work. No passwords here."), "{text}");
    }

    #[test]
    fn grep_across_folders_searches_and_shows_addresses() {
        let (_tmp, reg, work) = registry_with_work();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        let id = db.keep("first line\nThe Cubic review passed.", "g", None).unwrap().uuid;

        let (text, is_err) = call_tool(&reg, None, "recall", &json!({ "all": true, "grep": "cubic" }));
        assert!(!is_err, "{text}");
        assert!(text.contains("The Cubic review passed."), "{text}");
        assert!(text.contains(&format!("{}:{}", work.short_id(), &id[..8])), "{text}");
        assert!(!text.contains("first line"), "only the matching line: {text}");

        let (text, is_err) = call_tool(&reg, None, "recall", &json!({ "all": true, "thread": &id[..8] }));
        assert!(is_err, "{text}");
    }

    #[test]
    fn grep_across_folders_closes_with_its_window() {
        let (_tmp, reg, work) = registry_with_work();
        DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().keep("The Harbor review passed.", "g", None).unwrap();

        let (text, _) = call_tool(&reg, None, "recall", &json!({ "all": true, "grep": "harbor", "since": "7d", "until": "2099-01-01" }));
        let last = text.lines().last().unwrap();
        assert!(last.starts_with("searched: ") && last.contains("since 7d until 2099-01-01"), "{text}");
        // All of time is said as before, with no window.
        let (text, _) = call_tool(&reg, None, "recall", &json!({ "all": true, "grep": "harbor" }));
        assert_eq!(text.lines().last().unwrap(), "searched: 1 folder · grep \"harbor\"", "{text}");
    }

    #[test]
    fn grep_across_folders_json_gives_the_totals_before_the_limit() {
        let (_tmp, reg, work) = registry_with_work();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        db.keep("Harbor one\nHarbor two", "g", None).unwrap();
        db.keep("Harbor three", "g", None).unwrap();

        let grep = vec!["harbor".to_string()];
        let terms = geniuz::dig::Terms::parse(&grep).unwrap();
        let cut = grep_all_json(&grep_all(&reg, &terms, &Window::all(), 1), &grep);
        assert!(cut["searched"].as_str().unwrap().contains(" lines in ") && cut["searched"].as_str().unwrap().ends_with("the newest 1 shown"), "{cut}");
        assert_eq!(cut["count"], 1, "{cut}");
        assert_eq!((cut["lines"].as_u64(), cut["memories"].as_u64()), (Some(3), Some(2)), "{cut}");
        // Exactly as many as the limit reads differently from a listing cut at it.
        let whole = grep_all_json(&grep_all(&reg, &terms, &Window::all(), 3), &grep);
        assert_eq!((whole["count"].as_u64(), whole["lines"].as_u64()), (Some(3), Some(3)), "{whole}");
    }

    #[test]
    fn grep_across_folders_names_the_folders_it_could_not_search() {
        let (tmp, reg, work) = registry_with_work();
        DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().keep("The Harbor review passed.", "g", None).unwrap();
        // A folder on a drive that is unplugged now.
        let drive = tmp.path().join("drive");
        reg.create("OnDrive", "", Some(&drive)).unwrap();
        std::fs::rename(&drive, tmp.path().join("unplugged")).unwrap();
        // Two copies of one folder: both blocked.
        let twin = reg.create("Twin", "", None).unwrap();
        let copy = tmp.path().join("home").join("twin-copy");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::copy(&twin.db_path, copy.join("memory.db")).unwrap();
        // A folder older than 4.0, which is never opened.
        let old = tmp.path().join("home").join("old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("station.db"), b"").unwrap();

        let (text, is_err) = call_tool(&reg, None, "recall", &json!({ "all": true, "grep": "harbor" }));
        assert!(!is_err && text.contains("The Harbor review passed."), "{text}");
        assert!(text.contains("\nNot searched:\n"), "{text}");
        // The directory is named as it was added, which may be its resolved path.
        let sep = std::path::MAIN_SEPARATOR;
        assert!(text.lines().any(|l| l.starts_with("  ") && l.ends_with(&format!("{sep}drive: can't be reached right now"))), "{text}");
        assert_eq!(text.matches("  Twin: has two copies, and nothing can tell which is the original").count(), 2, "{text}");
        assert!(text.lines().any(|l| l.starts_with("  ") && l.ends_with(&format!("{sep}old{sep}station.db: is from a Geniuz before 4.0 and isn't opened"))), "{text}");
        assert!(text.lines().last().unwrap().starts_with("searched: "), "{text}");

        let grep = vec!["harbor".to_string()];
        let terms = geniuz::dig::Terms::parse(&grep).unwrap();
        let out = grep_all_json(&grep_all(&reg, &terms, &Window::all(), 50), &grep);
        let missed = out["folders_not_searched"].as_array().cloned().unwrap_or_default();
        assert_eq!(missed.len(), 4, "{out}");
        assert!(missed[0]["folder"].as_str().unwrap().ends_with(&format!("{sep}drive")), "{out}");
        assert_eq!(missed[0]["reason"], "can't be reached right now", "{out}");
    }

    #[test]
    fn recall_across_folders_names_the_folders_it_could_not_search() {
        let (tmp, reg, work) = registry_with_work();
        DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().keep("The budget is set.", "g", None).unwrap();
        let drive = tmp.path().join("drive");
        reg.create("OnDrive", "", Some(&drive)).unwrap();
        std::fs::rename(&drive, tmp.path().join("unplugged")).unwrap();
        let old = tmp.path().join("home").join("old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("station.db"), b"").unwrap();

        let sep = std::path::MAIN_SEPARATOR;
        for args in [json!({ "all": true, "query": "budget" }), json!({ "all": true })] {
            let (text, is_err) = call_tool(&reg, None, "recall", &args);
            assert!(!is_err && text.contains(" | Work | "), "{text}");
            assert!(text.contains("\nNot searched:\n"), "{text}");
            assert!(text.lines().any(|l| l.starts_with("  ") && l.ends_with(&format!("{sep}drive: can't be reached right now"))), "{text}");
            assert!(text.lines().any(|l| l.starts_with("  ") && l.ends_with(&format!("{sep}old{sep}station.db: is from a Geniuz before 4.0 and isn't opened"))), "{text}");
            assert!(text.lines().last().unwrap().starts_with("searched: "), "{text}");
        }
    }

    #[test]
    fn recall_across_folders_closes_with_its_window() {
        let (_tmp, reg, _work) = registry_with_work();
        let (text, _) = call_tool(&reg, None, "recall", &json!({ "all": true, "since": "7d", "until": "2099-01-01" }));
        assert_eq!(text.lines().last().unwrap(), "searched: 1 folder · 0 memories · recent · since 7d until 2099-01-01", "{text}");
        // All of time is said as before, with no window.
        let (text, _) = call_tool(&reg, None, "recall", &json!({ "all": true, "query": "budget" }));
        assert_eq!(text.lines().last().unwrap(), "searched: 1 folder · 0 memories · keyword \"budget\"", "{text}");
    }

    #[test]
    fn recall_across_folders_says_when_nothing_was_found() {
        let (_tmp, reg, work) = registry_with_work();
        for args in [json!({ "all": true, "query": "budget" }), json!({ "all": true, "until": "2020-01-01" })] {
            let (text, is_err) = call_tool(&reg, None, "recall", &args);
            assert!(!is_err && text.starts_with("No memories found.\n"), "{text}");
        }
        DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().keep("The budget is set.", "g", None).unwrap();
        let (text, _) = call_tool(&reg, None, "recall", &json!({ "all": true, "query": "budget" }));
        assert!(!text.contains("No memories found."), "{text}");
    }

    #[test]
    fn open_reads_several_addresses_across_folders_in_one_call() {
        let (_tmp, reg, work) = registry_with_work();
        let home = reg.create("Home", "", None).unwrap();
        let wdb = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        let hdb = DatabaseManager::new(&home.db_path.to_string_lossy()).unwrap();
        let w = wdb.keep("work body one", "w gist", None).unwrap().uuid;
        let h = hdb.keep("home body two", "h gist", None).unwrap().uuid;
        let wa = format!("{}:{}", work.short_id(), &w[..8]);
        let ha = format!("{}:{}", home.short_id(), &h[..8]);

        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": [wa, ha] }));
        assert!(!is_err, "{out}");
        assert!(out.starts_with("Opened 2 of 2."), "{out}");
        assert!(out.contains("work body one") && out.contains("home body two"), "{out}");
        assert!(out.find(&wa).unwrap() < out.find(&ha).unwrap(), "in the order given: {out}");

        // One that can't be read says why in its place; the rest are still read.
        let missing = format!("{}:00000000", work.short_id());
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": [wa, missing, "nonsense", wa] }));
        assert!(!is_err, "{out}");
        assert!(out.starts_with("Opened 1 of 3."), "a repeat is read once: {out}");
        assert!(out.contains("no memory 00000000") && out.contains("nonsense: not an address"), "{out}");

        // A string of addresses works too.
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": format!("{}, {}", wa, ha) }));
        assert!(!is_err && out.starts_with("Opened 2 of 2."), "{out}");
    }

    #[test]
    fn a_parameter_a_tool_does_not_take_is_refused_by_name() {
        let (_tmp, reg, work) = registry_with_work();
        DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().keep("body", "g", None).unwrap();
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "query": "body", "folders": "Work" }));
        assert!(is_err && out.contains("doesn't take a parameter named folders"), "{out}");
        assert!(out.contains("folder, full, grep"), "names what it takes: {out}");
        let (out, is_err) = call_tool(&reg, None, "keep", &json!({ "folder": "Work", "content": "c", "gist": "g", "tags": ["x"], "date": "y" }));
        assert!(is_err && out.contains("parameters named date, tags"), "{out}");
        assert_eq!(DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().count().unwrap(), 1, "nothing kept");
        let (out, is_err) = call_tool(&reg, None, "story", &json!({ "subject": "x" }));
        assert!(is_err && out.contains("It takes: topic."), "{out}");
        // Declared parameters, client keys and the older names still pass.
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "query": "body", "folder": "Work", "_meta": {} }));
        assert!(!is_err && out.contains("g"), "{out}");
        let (_, is_err) = call_tool(&reg, None, "recall_recent", &json!({ "folder": "Work", "anything": 1 }));
        assert!(!is_err);
    }

    /// What the outside read found untested: absent-ish values, separators, case,
    /// the cap after repeats, and open winning over the other ways to read.
    #[test]
    fn open_reads_as_absent_when_blank_and_wins_when_given() {
        let (_tmp, reg, work) = registry_with_work();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        let id = db.keep("the searched body", "searched", None).unwrap().uuid;
        let other = db.keep("the opened body", "opened", None).unwrap().uuid;
        let a = format!("{}:{}", work.short_id(), &id[..8]);
        let b = format!("{}:{}", work.short_id(), &other[..8]);
        for blank in [json!(null), json!(""), json!("  "), json!([]), json!(["", " "])] {
            let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "folder": "Work", "query": "searched", "open": blank }));
            assert!(!is_err && !out.starts_with("Opened") && out.contains("searched"), "{blank}: {out}");
        }
        for sep in ["\t", ";", "\r\n", ", ", "  "] {
            let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": format!("{a}{sep}{b}") }));
            assert!(!is_err && out.starts_with("Opened 2 of 2."), "{sep:?}: {out}");
        }
        let (out, _) = call_tool(&reg, None, "recall", &json!({ "open": [a.to_lowercase(), a.clone()] }));
        assert!(out.starts_with("Opened 1 of 1."), "case-blind repeats: {out}");
        let many: Vec<String> = std::iter::repeat_n(a.clone(), 60).collect();
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": many }));
        assert!(!is_err && out.starts_with("Opened 1 of 1."), "the cap counts after repeats: {out}");
        for with in [json!({ "query": "searched" }), json!({ "thread": a.clone() }), json!({ "all": true }), json!({ "folder": "Work" })] {
            let mut args = with.clone();
            args["open"] = json!([b.clone()]);
            let (out, _) = call_tool(&reg, None, "recall", &args);
            assert!(out.starts_with("Opened 1 of 1.") && out.contains("the opened body"), "{with}: {out}");
        }
    }

    #[test]
    fn open_of_separators_only_is_nothing_and_of_numbers_is_refused() {
        let (_tmp, reg, work) = registry_with_work();
        DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().keep("searched body", "searched", None).unwrap();
        for blank in [json!(","), json!(";"), json!([" , "])] {
            let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "folder": "Work", "query": "searched", "open": blank }));
            assert!(!is_err && out.contains("searched") && !out.starts_with("Opened"), "{blank}: {out}");
        }
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": [123] }));
        assert!(is_err && out.contains("open takes a list"), "{out}");
        assert!(asks_the_model(json!({ "query": "x", "open": "," })), "separators only: the search runs, with its model");
    }

    /// The welcome tool explains the same visit and carries the same page, every slot named.
    #[test]
    fn the_welcome_tool_carries_the_steps_and_the_page() {
        let (_tmp, reg, _work) = registry_with_work();
        let (out, is_err) = call_tool(&reg, None, "welcome", &json!({}));
        assert!(!is_err);
        assert!(out.starts_with("# A first visit to Geniuz") && out.trim_end().ends_with("</html>"), "{}", &out[..80]);
        for slot in ["{{DATE}}", "{{FOLDERS}}", "{{FIRST_GIST}}", "{{FIRST_TEXT}}", "{{FIRST_ADDRESS}}", "{{FOUND_WITH}}"] {
            assert_eq!(out.matches(slot).count(), 2, "{slot}");
        }
        assert!(out.contains("can't be changed or removed"), "the warning before the keep");
        let (out, is_err) = call_tool(&reg, None, "welcome", &json!({ "folder": "Work" }));
        assert!(is_err && out.contains("doesn't take a parameter named folder") && out.ends_with("It takes no parameters."), "{out}");
    }

    /// The prompt and the tool tell the same visit: the parts to fill in are word for
    /// word the same (the person's own voice differs only in "I"/"they" and "we"/"was"),
    /// and both say the warning, the escaping and that nothing is added.
    #[test]
    fn the_welcome_prompt_and_tool_agree() {
        let slots = |t: &str| -> Vec<String> {
            t.lines().filter(|l| l.starts_with("- {{")).map(|l| l
                .replace("the note we kept", "the note that was kept").replace("I said", "they said")
                .replace("we kept", "was kept").replace("you searched", "searched")).collect()
        };
        assert_eq!(slots(WELCOME_ASK), slots(WELCOME_STEPS));
        assert_eq!(slots(WELCOME_ASK).len(), 6);
        for t in [WELCOME_ASK, WELCOME_STEPS] {
            assert!(t.contains("can't be changed or removed"), "the warning");
            assert!(t.contains("&lt; &gt; &amp;"), "the escaping");
            assert!(t.contains("At most five"), "the cap");
        }
        assert!(WELCOME_ASK.contains("don't add anything to it") && WELCOME_STEPS.contains("nothing added"));
    }

    /// The welcome prompt is listed, and getting it gives one message, the person's own,
    /// holding the steps and the whole page with every slot the steps name.
    #[test]
    fn the_welcome_prompt_is_listed_and_carries_its_page() {
        let (_tmp, reg, _work) = registry_with_work();
        let call = |method: &str, params: Value| {
            let req = JsonRpcRequest { jsonrpc: "2.0".into(), id: Some(json!(1)), method: method.into(), params };
            serde_json::to_value(respond(&reg, None, &req).unwrap()).unwrap()
        };
        let init = call("initialize", json!({}));
        assert!(init["result"]["capabilities"]["prompts"].is_object(), "{init}");
        let list = call("prompts/list", json!({}));
        assert_eq!(list["result"]["prompts"][0]["name"], "welcome", "{list}");
        let got = call("prompts/get", json!({ "name": "welcome" }));
        let msg = &got["result"]["messages"][0];
        assert_eq!(msg["role"], "user");
        let text = msg["content"]["text"].as_str().unwrap();
        assert!(text.contains("<!DOCTYPE html>") && text.trim_end().ends_with("</html>"), "the whole page");
        for slot in ["{{DATE}}", "{{FOLDERS}}", "{{FIRST_GIST}}", "{{FIRST_TEXT}}", "{{FIRST_ADDRESS}}", "{{FOUND_WITH}}"] {
            assert_eq!(text.matches(slot).count(), 2, "{slot}: named in the steps and used once in the page");
        }
        let missing = call("prompts/get", json!({ "name": "nope" }));
        assert_eq!(missing["error"]["code"], -32602, "{missing}");
    }

    /// The unknown-parameter check runs before the image path, which answers without
    /// call_tool.
    #[test]
    fn an_unknown_parameter_is_refused_on_the_image_path_too() {
        let (_tmp, reg, _work) = registry_with_work();
        let req = JsonRpcRequest { jsonrpc: "2.0".into(), id: Some(json!(1)), method: "tools/call".into(),
            params: json!({ "name": "recall", "arguments": { "image": "1B2C3D4E", "folders": "Work" } }) };
        let out = serde_json::to_value(respond(&reg, None, &req).unwrap()).unwrap();
        assert_eq!(out["result"]["isError"], true, "{out}");
        assert!(out["result"]["content"][0]["text"].as_str().unwrap().contains("doesn't take a parameter named folders"), "{out}");
    }

    /// Whether a recall with these arguments asks anything of the search model, so much as
    /// whether it is there: that alone loads it, or begins to fetch it.
    fn asks_the_model(args: Value) -> bool {
        struct Asked(std::cell::Cell<bool>);
        impl EmbeddingBackend for Asked {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { self.0.set(true); Ok(vec![1.0; 384]) }
            fn name(&self) -> &str { "asked" }
            fn embeds(&self) -> bool { self.0.set(true); true }
        }
        let (_tmp, reg, work) = registry_with_work();
        let kept = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap()
            .keep_with_backend("pricing", "pricing", None, Some(&Asked(Default::default()))).unwrap();
        let mut args = args;
        if args.get("all").is_none() { args["folder"] = json!("Work"); }
        // Any address or thread asked for is that memory's own.
        if args["query"] == "ADDRESS" { args["query"] = json!(format!("{}:{}", work.short_id(), kept.uuid)); }
        if args["thread"] == "THREAD" { args["thread"] = json!(kept.uuid); }
        let asked = Asked(Default::default());
        call_tool(&reg, Some(&asked), "recall", &args);
        asked.0.get()
    }

    #[test]
    fn open_does_not_wake_the_search_model() {
        assert!(asks_the_model(json!({ "query": "x" })));
        assert!(!asks_the_model(json!({ "query": "x", "open": ["13625F6B:3487B9B0"] })));
        assert!(asks_the_model(json!({ "query": "x", "open": null })));
    }

    /// An address, a thread and exact words are looked up, not searched for: none
    /// of them waits for the model to load, or begins fetching it. An optional field sent
    /// empty is as good as absent.
    #[test]
    fn only_a_search_by_meaning_wakes_the_search_model() {
        for args in [
            json!({ "query": "ADDRESS" }),
            json!({ "query": "pricing", "grep": "Cubic" }),
            json!({ "query": "pricing", "grep": ["", "Cubic"], "all": true }),
            json!({ "query": "pricing", "thread": "THREAD" }),
            json!({ "query": " " }),
            json!({}),
        ] {
            assert!(!asks_the_model(args.clone()), "{args}");
        }
        assert!(asks_the_model(json!({ "query": "pricing", "grep": [" "], "thread": "" })));
        assert!(asks_the_model(json!({ "query": "pricing", "all": true })));
    }

    /// A keep the model isn't here for hands its folder over to be filled in when it is.
    #[test]
    fn a_keep_that_waits_for_the_model_hands_its_folder_over() {
        let (_tmp, reg, work) = registry_with_work();
        let (text, _) = call_tool(&reg, Some(&embedding::NotHereYet), "keep", &json!({ "folder": "Work", "content": "the harbor plan", "gist": "harbor" }));
        assert!(text.contains("until the search model is on this computer"), "{text}");
        assert!(geniuz::later::is_waiting(&work.db_path.to_string_lossy()), "its folder was not handed over");
        // Its answers say that they went by words, and why, whether or not anything was
        // found. (Here the model has nowhere to go: tests/first_keep.rs has the rest.)
        for query in ["harbor", "nothing of the kind"] {
            for place in [json!({ "folder": "Work" }), json!({ "all": true })] {
                let mut args = place; args["query"] = json!(query);
                let (text, _) = call_tool(&reg, Some(&embedding::NotHereYet), "recall", &args);
                assert!(text.contains("can't be written to") && !text.contains("in the background"), "{text}");
            }
        }
    }

    /// In one folder and across all of them, an answer with nothing close in it says so.
    #[test]
    fn a_recall_with_nothing_close_says_so() {
        struct Far;
        impl EmbeddingBackend for Far {
            fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
                let mut v = vec![0.0; 384];
                v[usize::from(text == "asked")] = 1.0;
                Ok(v)
            }
            fn name(&self) -> &str { "far" }
        }
        let (_tmp, reg, _work) = registry_with_work();
        call_tool(&reg, Some(&Far), "keep", &json!({ "folder": "Work", "content": "lunch at noon", "gist": "lunch" }));
        for place in [json!({ "folder": "Work" }), json!({ "all": true })] {
            let ask = |q: &str| { let mut a = place.clone(); a["query"] = json!(q); call_tool(&reg, Some(&Far), "recall", &a).0 };
            let text = ask("asked");
            assert!(text.contains("lunch") && text.contains("This one isn't close to what was asked (it scores 0.000)."), "{text}");
            assert!(!ask("dinner").contains("isn't close"), "{}", ask("dinner"));
        }
    }

    /// Until the model is here a search goes by the question's words, and says so.
    #[test]
    fn a_search_made_without_the_model_is_said_to_be_by_words() {
        struct Reads;
        impl EmbeddingBackend for Reads {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Ok(vec![1.0; 384]) }
            fn name(&self) -> &str { "reads" }
        }
        let (_tmp, reg, _work) = registry_with_work();
        call_tool(&reg, Some(&Reads), "keep", &json!({ "folder": "Work", "content": "pricing for the spring launch", "gist": "pricing" }));
        for args in [json!({ "folder": "Work", "query": "pricing" }), json!({ "all": true, "query": "pricing" })] {
            let (text, _) = call_tool(&reg, Some(&embedding::NotHereYet), "recall", &args);
            assert!(text.contains("spring") || text.contains("pricing"), "{text}");
            assert!(text.lines().last().unwrap().contains("keyword \"pricing\""), "{args}: {text}");
            let (text, _) = call_tool(&reg, Some(&Reads), "recall", &args);
            assert!(text.lines().last().unwrap().contains("search \"pricing\""), "{args}: {text}");
        }
    }

    #[test]
    fn open_with_nothing_readable_or_too_many_is_an_error() {
        let (_tmp, reg, _work) = registry_with_work();
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": ["0BADF00D:ABCDEF12"] }));
        assert!(is_err && out.contains("No folder with the ID 0BADF00D"), "{out}");
        let many: Vec<String> = (0..51).map(|i| format!("0BADF00D:{:08X}", i)).collect();
        let (out, is_err) = call_tool(&reg, None, "recall", &json!({ "open": many }));
        assert!(is_err && out.contains("at most 50"), "{out}");
    }

    #[test]
    fn an_address_opens_even_when_all_is_set() {
        let (_tmp, reg, work) = registry_with_work();
        let db = DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap();
        let id = db.keep("the whole body", "g", None).unwrap().uuid;
        let address = format!("{}:{}", work.short_id(), &id[..8]);
        let (text, _) = call_tool(&reg, None, "recall", &json!({ "query": address, "all": true }));
        assert!(text.contains("the whole body"), "{text}");
    }

    #[test]
    fn an_empty_folder_says_where_the_memories_are() {
        let (_tmp, reg, work) = registry_with_work();
        let empty = reg.create("Empty", "", None).unwrap();
        DatabaseManager::new(&work.db_path.to_string_lossy()).unwrap().keep("x", "g", None).unwrap();
        let (text, _) = call_tool(&reg, None, "recall", &json!({ "folder": empty.name }));
        assert!(text.contains("Work (1)"), "{text}");
    }

    /// A folder's file written elsewhere can hold IDs Geniuz never makes: one with a
    /// character of more than one byte in its first eight, or one shorter than eight.
    /// They are shown cut by characters, and the server goes on answering.
    #[test]
    fn an_id_geniuz_never_makes_is_shown_cut_by_characters() {
        let (_tmp, reg, work) = registry_with_work();
        let conn = rusqlite::Connection::open(&work.db_path).unwrap();
        // 36 characters, so the table's own length check passes; byte 8 falls inside the €.
        let wide = format!("ABCDEFG\u{20AC}{}", "X".repeat(28));
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES (?1, ?2, ?1)",
            rusqlite::params![wide, r#"{"gist":"wide","content":"Harbor wide"}"#],
        ).unwrap();
        // A table without that check, as the file's own table may be.
        conn.execute_batch("PRAGMA ignore_check_constraints = ON").unwrap();
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES ('X', ?1, ?2)",
            rusqlite::params![r#"{"gist":"short","content":"Harbor short"}"#, wide],
        ).unwrap();
        for args in [
            json!({ "folder": "Work" }),
            json!({ "folder": "Work", "grep": "harbor" }),
            json!({ "folder": "Work", "thread": "ABCDEFG\u{20AC}" }),
        ] {
            let (text, is_err) = call_tool(&reg, None, "recall", &args);
            assert!(!is_err, "{args}: {text}");
            assert!(text.contains("ABCDEFG\u{20AC}"), "{args}: {text}");
            assert!(text.lines().any(|l| l.starts_with("X ")), "{args}: {text}");
        }
    }

    #[test]
    fn keep_says_which_folder_it_went_to() {
        let (_tmp, reg, _work) = registry_with_work();
        let (text, _) = call_tool(&reg, None, "keep", &json!({ "folder": "Work", "content": "x", "gist": "y" }));
        assert!(text.contains("In folder: Work."), "{text}");
    }

    /// An empty thread, as a model may send for an optional field, is no thread:
    /// the memory starts one of its own, in a folder of any size.
    #[test]
    fn keep_with_an_empty_thread_starts_a_thread_of_its_own() {
        struct NoModel;
        impl EmbeddingBackend for NoModel {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Err("no model in this test".into()) }
            fn name(&self) -> &str { "none" }
        }
        let (_tmp, reg, work) = registry_with_work();
        let keep = |gist: &str, thread: Option<&str>| {
            let mut args = json!({ "folder": "Work", "content": gist, "gist": gist });
            if let Some(t) = thread { args["thread"] = json!(t); }
            call_tool(&reg, Some(&NoModel), "keep", &args)
        };
        let (text, is_err) = keep("first", None);
        assert!(!is_err, "{text}");
        for (gist, thread) in [("second", ""), ("third", "   ")] {
            let (text, is_err) = keep(gist, Some(thread));
            assert!(!is_err, "thread {thread:?} refused the keep: {text}");
            let db = DatabaseManager::open_existing(&work.db_path.to_string_lossy()).unwrap();
            let threaded: Vec<String> = db.recent(10).unwrap().into_iter()
                .filter(|e| e.parent_uuid.is_some()).map(|e| e.gist).collect();
            assert!(threaded.is_empty(), "thread {thread:?} made a reply of {threaded:?}");
        }
    }

    /// A model that loads and refuses a text says why: a backfill would fail the same
    /// way, so it is not the answer the reply gives.
    #[test]
    fn keep_says_why_the_model_did_not_embed_it() {
        struct WrongSize;
        impl EmbeddingBackend for WrongSize {
            fn embed(&self, _text: &str) -> Result<Vec<f32>, String> { Err("the model answers with 768 numbers".into()) }
            fn name(&self) -> &str { "ollama" }
        }
        let (_tmp, reg, _work) = registry_with_work();
        let (text, is_error) = call_tool(&reg, Some(&WrongSize), "keep", &json!({ "folder": "Work", "content": "x", "gist": "y" }));
        assert!(!is_error, "{text}");
        assert!(text.contains("the model answers with 768 numbers") && !text.contains("backfill"), "{text}");
    }

    /// A search in one folder reads its question with the model the server holds, as a
    /// keep and a search across every folder do, rather than loading one of its own.
    #[test]
    fn a_search_in_one_folder_uses_the_model_the_server_holds() {
        struct Held(std::cell::Cell<usize>);
        impl EmbeddingBackend for Held {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> {
                self.0.set(self.0.get() + 1);
                Ok(vec![1.0; 384])
            }
            fn name(&self) -> &str { "held" }
        }
        let (_tmp, reg, _work) = registry_with_work();
        let held = Held(std::cell::Cell::new(0));
        let (text, is_error) = call_tool(&reg, Some(&held), "keep", &json!({ "folder": "Work", "content": "pricing for the spring launch", "gist": "pricing" }));
        assert!(!is_error && text.starts_with("Kept ("), "{text}");
        let kept = held.0.get();
        let (text, is_error) = call_tool(&reg, Some(&held), "recall", &json!({ "folder": "Work", "query": "pricing" }));
        assert!(!is_error && text.contains("pricing"), "{text}");
        assert!(held.0.get() > kept, "the search didn't use the model the server holds: {text}");
    }

    /// The story tool hands over the method written into Geniuz, for the topic given:
    /// listed beside the others, with no folder to name, reading and keeping nothing.
    #[test]
    fn story_returns_the_method_for_the_topic() {
        let tools = tool_definitions();
        let story = tools["tools"].as_array().unwrap().iter().find(|t| t["name"] == "story").expect("listed");
        assert!(story["inputSchema"]["properties"].get("folder").is_none(), "it reads no folder");
        let (_tmp, reg, _work) = registry_with_work();
        let (text, is_error) = call_tool(&reg, None, "story", &json!({ "topic": "the spring launch" }));
        assert!(!is_error);
        assert!(text.starts_with("The topic: the spring launch\n\n# The story of a topic"), "{text}");
        assert!(text.contains("FOLDER:MEMORY") && text.contains("recall"), "{text}");
        let (plain, _) = call_tool(&reg, None, "story", &json!({}));
        assert!(plain.starts_with("# The story of a topic"), "{plain}");
        // Explanation, not orders: no line of it tells the reader what to do.
        for line in STORY.lines() {
            let l = line.trim_start_matches(['-', ' ', '*']).to_lowercase();
            for order in ["use ", "call ", "do ", "always ", "never ", "you must", "make sure"] {
                assert!(!l.starts_with(order), "reads as an order: {line}");
            }
        }
    }

    #[test]
    fn root_line_has_no_arrow() {
        let line = entry_line(&entry(None, None));
        assert!(line.ends_with("test: child"), "{line}");
        assert!(!line.contains("<-"), "{line}");
    }
}

// =============================================================================
// MCP Server Loop
// =============================================================================

pub fn serve() {
    let reg = Registry::from_env();
    // No folder is opened before the handshake is answered: each call opens its own, and
    // says what is wrong with it. Opened here to say so early, one that another program
    // was moving or copying kept a client waiting, for half a minute in a trial.

    let model = ServerModel::default();

    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let mut answered_one = false;
    let mut tried_the_move = false;

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };

        if line.trim().is_empty() {
            continue;
        }

        // A first folder from before 5.3.1 gets a directory of its own, once. After the
        // handshake has been answered, as the backup of a large one takes a while, and
        // here between two messages, when this program has no folder open.
        if std::mem::replace(&mut answered_one, true) && !tried_the_move {
            tried_the_move = true;
            geniuz::folders::say_moved(reg.move_first_by_itself(geniuz::folders::SERVER_MOVES_UP_TO));
        }

        let request: JsonRpcRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                let resp = error_response(Value::Null, -32700, &format!("Parse error: {}", e));
                let json_str = serde_json::to_string(&resp).unwrap_or_default();
                let _ = writeln!(stdout, "{}", json_str);
                let _ = stdout.flush();
                continue;
            }
        };

        let Some(response) = respond(&reg, Some(&model), &request) else {
            continue;
        };

        let json_str = serde_json::to_string(&response).unwrap_or_default();
        let _ = writeln!(stdout, "{}", json_str);
        let _ = stdout.flush();
    }
}

/// The server's search model, loaded the first time something is to be embedded and kept
/// from then on. Constructing a fresh ort::Session per call inside a long-lived MCP
/// subprocess produces wrong-dimension output on Windows, and is slow anywhere.
///
/// Nothing waits for it that needn't. It is not loaded at start: a client waiting on its
/// handshake gives up and ends the server. A keep asks for it only once the memory is
/// written, and a recall by address, thread or exact words never does. And it is not
/// fetched inside a call: a client may give up on a keep that takes minutes and send it
/// again, and the memory would be kept twice. Without the model's files here, a keep
/// or a search by meaning starts the fetch beside the server's work (see
/// `geniuz::later`), and each call until it ends is answered without.
///
/// A service standing in for the model is given up for it once its files are here.
#[derive(Default)]
struct ServerModel(std::cell::RefCell<Option<std::rc::Rc<dyn EmbeddingBackend>>>);

impl ServerModel {
    fn loaded(&self) -> Result<std::rc::Rc<dyn EmbeddingBackend>, String> {
        let held = self.0.borrow().clone();
        if let Some(b) = held.filter(|b| b.name() != embedding::SERVICE || !embedding::model_is_here()) {
            return Ok(b);
        }
        let made: std::rc::Rc<dyn EmbeddingBackend> = embedding::create_backend()?.into();
        *self.0.borrow_mut() = Some(made.clone());
        Ok(made)
    }
}

impl EmbeddingBackend for ServerModel {
    fn embed(&self, text: &str) -> Result<Vec<f32>, String> { self.loaded()?.embed(text) }
    fn name(&self) -> &str { if self.0.borrow().as_ref().is_some_and(|b| b.name() == embedding::SERVICE) { embedding::SERVICE } else { "server" } }
    fn embeds(&self) -> bool { self.loaded().is_ok() }
}

/// The answer to one message, or `None` when it gets none. A message without an id
/// is a notification, which JSON-RPC never answers, whatever its method: an answer
/// to one carries a null id, and a client reports it as a message it can't match.
fn respond(reg: &Registry, backend: Option<&dyn EmbeddingBackend>, request: &JsonRpcRequest) -> Option<JsonRpcResponse> {
    let id = request.id.clone()?;

    Some(match request.method.as_str() {
        "initialize" => {
            success(id, json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {}, "prompts": {} },
                "serverInfo": {
                    "name": "Geniuz",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": INSTRUCTIONS
            }))
        }

        // A client can ask whether the server is still there.
        "ping" => success(id, json!({})),

        "tools/list" => success(id, tool_definitions()),

        // Prompts are chosen by the person (in Claude Desktop, from the + menu), and
        // their text arrives as the person's own message.
        "prompts/list" => success(id, prompt_definitions()),
        "prompts/get" => match request.params.get("name").and_then(|n| n.as_str()) {
            Some(WELCOME) => success(id, welcome_prompt()),
            other => error_response(id, -32602, &format!("No prompt named {}. prompts/list lists them.", other.unwrap_or("(none)"))),
        },

        "tools/call" => {
            let tool_name = request.params.get("name")
                .and_then(|n| n.as_str()).unwrap_or("");
            let arguments = request.params.get("arguments")
                .cloned().unwrap_or(json!({}));

            // Checked before the image path too, which answers without call_tool.
            if let Some(refused) = unknown_parameters(tool_name, &arguments) {
                return Some(tool_result(id, &refused, true));
            }
            // An image comes back as an image, which the text-only path can't carry.
            match (tool_name == "recall").then(|| recall_image(reg, &arguments)).flatten() {
                Some(result) => success(id, result),
                None => {
                    let (text, is_error) = call_tool(reg, backend, tool_name, &arguments);
                    tool_result(id, &text, is_error)
                }
            }
        }

        _ => error_response(id, -32601, &format!("Method not found: {}", request.method)),
    })
}

// =============================================================================
// Install / Status
// =============================================================================

/// All Claude Desktop config paths on this platform.
///
/// Most platforms have one path. Windows can have two because Claude Desktop
/// ships in two distribution flavors:
///   1. `.exe` download → reads from `%APPDATA%\Claude\` (standard, what
///      `dirs::config_dir()` returns).
///   2. Microsoft Store / MSIX package → reads from a sandboxed location
///      `%LOCALAPPDATA%\Packages\Claude_<hash>\LocalCache\Roaming\Claude\`.
///      The package directory only exists when the Store version is installed,
///      so we detect at runtime by scanning for any `Claude_*` package folder.
///
/// We always include the standard path (so first-time installs land somewhere
/// useful even if Claude isn't installed yet) and additionally include any
/// Store package path that exists right now. Writing to both is harmless —
/// each Claude variant only reads from its own path.
fn config_paths() -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();

    // Standard cross-platform location:
    //   macOS:   ~/Library/Application Support/Claude/claude_desktop_config.json
    //   Windows: %APPDATA%\Claude\claude_desktop_config.json (.exe Claude)
    //   Linux:   ~/.config/Claude/claude_desktop_config.json
    if let Some(base) = dirs::config_dir() {
        paths.push(base.join("Claude").join("claude_desktop_config.json"));
    }

    // Windows-only: detect Microsoft Store packaged Claude Desktop.
    #[cfg(target_os = "windows")]
    if let Some(local) = dirs::data_local_dir() {
        let packages = local.join("Packages");
        if packages.exists() {
            if let Ok(entries) = std::fs::read_dir(&packages) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if name.to_string_lossy().starts_with("Claude_") {
                        paths.push(
                            entry.path()
                                .join("LocalCache")
                                .join("Roaming")
                                .join("Claude")
                                .join("claude_desktop_config.json"),
                        );
                    }
                }
            }
        }
    }

    if paths.is_empty() {
        // Last-resort fallback so install() always has *somewhere* to write
        paths.push(std::path::PathBuf::from(".")
            .join("Claude")
            .join("claude_desktop_config.json"));
    }
    paths
}

fn geniuz_binary_path() -> String {
    // Use the currently running binary's path
    std::env::current_exe()
        .map(|p| launcher_for(&p).to_string_lossy().to_string())
        .unwrap_or_else(|_| "geniuz".to_string())
}

/// The file another program should start. The install script puts the program at
/// `geniuz.bin` beside a small `geniuz` launcher that tells it where its bundled
/// library is. A build from before 5.1.0 can't find that library when `geniuz.bin`
/// is started directly, and stops (Lunar, 10 Nov 2026: every connection `mcp
/// install` wrote on Linux was dead). Later builds find it themselves, and the
/// launcher is still the name a person knows, so it is still the one written.
fn launcher_for(exe: &std::path::Path) -> std::path::PathBuf {
    if exe.extension().and_then(|e| e.to_str()) == Some("bin") {
        let launcher = exe.with_extension("");
        if launcher.is_file() {
            return launcher;
        }
    }
    exe.to_path_buf()
}

#[cfg(test)]
mod launcher_tests {
    use super::launcher_for;

    #[test]
    fn a_connection_names_the_launcher_not_the_program_behind_it() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("geniuz.bin");
        std::fs::write(&program, b"").unwrap();
        // No launcher beside it: the program itself is all there is.
        assert_eq!(launcher_for(&program), program);
        let launcher = dir.path().join("geniuz");
        std::fs::write(&launcher, b"").unwrap();
        assert_eq!(launcher_for(&program), launcher);
        // An ordinary install has no .bin and is left alone.
        assert_eq!(launcher_for(&launcher), launcher);
    }
}

/// macOS runs a quarantined app from a random path that disappears when it quits,
/// and a disk image disappears when it's ejected. A connection saved there breaks.
fn is_temporary_location(path: &str) -> bool {
    path.contains("/AppTranslocation/") || path.starts_with("/Volumes/")
}

/// The one entry Geniuz keeps in a Claude Desktop config. Older versions and the
/// menubar app wrote other spellings, so match them all when reading or replacing.
const SERVER_KEY: &str = "Geniuz";

fn is_server_key(key: &str) -> bool {
    key.eq_ignore_ascii_case(SERVER_KEY)
}

/// Parse `KEY=VALUE` strings into a JSON object suitable for the MCP
/// server entry's `env` block. Skips malformed entries with a warning, and
/// refuses a GENIUZ_HOME that is not a full path.
fn parse_env_args(env_args: &[String]) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let mut env_map = serde_json::Map::new();
    for entry in env_args {
        if let Some((k, v)) = entry.split_once('=') {
            // Windows takes a variable's name in either case, so there `geniuz_home` is
            // this one too; elsewhere it is another variable, which Geniuz doesn't read.
            let names_home = if cfg!(windows) { k.eq_ignore_ascii_case("GENIUZ_HOME") } else { k == "GENIUZ_HOME" };
            if names_home {
                if let Some(why) = geniuz::home_refused(v) {
                    return Err(why);
                }
            }
            // Under its one name where the case doesn't matter, so that two spellings
            // can't both be written and leave it to chance which one Geniuz is given.
            let key = if names_home { "GENIUZ_HOME" } else { k };
            env_map.insert(key.to_string(), serde_json::Value::String(v.to_string()));
        } else {
            eprintln!("[geniuz mcp install] Ignoring malformed --env (expected KEY=VALUE): {}", entry);
        }
    }
    Ok(env_map)
}

pub fn install(env_args: &[String]) -> Result<String, String> {
    let binary = geniuz_binary_path();
    if is_temporary_location(&binary) {
        return Err("Geniuz is running from a temporary location, so a connection saved now would break. \
Drag Geniuz to Applications, open it from there, and run this again.".to_string());
    }
    let env_map = parse_env_args(env_args)?;
    let paths = config_paths();
    let mut written: Vec<(std::path::PathBuf, EntryEnv)> = Vec::new();
    // A config that is there and couldn't take the entry, and a place where none could
    // be made: the first is a Claude without Geniuz, the second usually no Claude at all.
    let mut not_added = Vec::new();
    let mut not_made = Vec::new();
    let given_home = env_map.keys().any(|name| same_env_name(name, "GENIUZ_HOME", cfg!(windows)));

    for config_file in &paths {
        let was_there = std::fs::symlink_metadata(config_file).is_ok();
        match install_to_path(config_file, &binary, &env_map) {
            Ok(entry) => written.push((config_file.clone(), entry)),
            Err(e) if was_there => not_added.push(format!("{}: {}", config_file.display(), e)),
            Err(e) => not_made.push(format!("{}: {}", config_file.display(), e)),
        }
    }

    if written.is_empty() {
        return Err(format!(
            "Couldn't add Geniuz to Claude Desktop's config:\n  {}",
            not_added.iter().chain(&not_made).cloned().collect::<Vec<_>>().join("\n  ")
        ));
    }

    let mut lines = vec![
        "✅ Geniuz installed in Claude Desktop.".to_string(),
        String::new(),
    ];
    // Each config's data folder is said beside that config: two of them (the Windows
    // Store's Claude and the other) can hold entries that name different ones.
    if written.len() == 1 {
        lines.push(format!("  Config: {}", written[0].0.display()));
        lines.push(format!("  Binary: {}", binary));
        for line in data_folder_lines(&written[0].1, given_home) {
            lines.push(format!("  {}", line));
        }
    } else {
        lines.push("  Config written to:".to_string());
        for (config, entry) in &written {
            lines.push(format!("    {}", config.display()));
            for line in data_folder_lines(entry, given_home) {
                lines.push(format!("      {}", line));
            }
        }
        lines.push(format!("  Binary: {}", binary));
    }
    lines.push(String::new());
    lines.push("  Restart Claude Desktop to activate.".to_string());
    lines.push("  Your Claude will have: keep, recall, folders, story, welcome".to_string());

    lines.extend(not_written_lines(&not_added, &not_made));

    // The folder Claude will use when it names none. Claude starts Geniuz with no
    // -f, no GENIUZ_DB and not from this directory, so only the default applies:
    // resolved the same way here, not as this command would. What is counted is in this
    // command's own data directory, so it is said only where that is the one every
    // entry gives Claude.
    let same_data = counted_is_what_claude_reads(
        written.iter().map(|(_, entry)| &entry.env),
        &geniuz::data_dir(),
        &geniuz::default_data_dir(),
    );
    if let Some(path) = geniuz::folders::Registry::from_env().resolve(None, None, None).ok().filter(|_| same_data) {
        if path.exists() {
            if let Ok(db) = geniuz::db::DatabaseManager::open_existing(&path.to_string_lossy()) {
                let count = db.count().unwrap_or(0);
                if count > 0 {
                    let name = geniuz::folders::identity_at(&path)
                        .map(|f| format!("\"{}\"", f.name))
                        .unwrap_or_else(|| "Your folder".to_string());
                    lines.push(String::new());
                    lines.push(format!("  {} has {} memories, and Claude will find them.", name, count));
                }
            }
        }
    }

    Ok(lines.join("\n"))
}

/// What an install that wrote one config says of the others. A config that was there and
/// couldn't take the entry belongs to a Claude that now has no Geniuz, and that is said
/// as it is: it used to stand under "not writable (this is usually fine)", below a line
/// that said Geniuz was installed. A place where no config could be made is usually a
/// Claude that isn't installed that way, and is still said as fine.
fn not_written_lines(not_added: &[String], not_made: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    if !not_added.is_empty() {
        lines.push(String::new());
        lines.push("  Geniuz was NOT added to these, which are as they were. A Claude that reads one of them has only what it had before:".to_string());
        lines.extend(not_added.iter().map(|e| format!("    {}", e)));
    }
    if !not_made.is_empty() {
        lines.push(String::new());
        lines.push("  Note: no config could be made at these locations (this is usually fine):".to_string());
        lines.extend(not_made.iter().map(|e| format!("    {}", e)));
    }
    lines
}

/// What an install left in the Geniuz entry of one config.
struct EntryEnv {
    /// The `env` the entry now has.
    env: serde_json::Map<String, serde_json::Value>,
    /// A GENIUZ_HOME the entry had that names no folder Geniuz can use, and so wasn't kept.
    left_out: Option<LeftOut>,
}

/// Why a GENIUZ_HOME an entry had was not kept, with the value as it was written.
#[derive(Debug, PartialEq)]
enum LeftOut {
    /// Geniuz refuses to start with one that is not a full path.
    NotFullPath(String),
    /// A number, a list: it names no folder.
    NotText(String),
}

/// A value read from Claude's config, as the terminal is given it: whoever wrote that
/// file chose it, and a terminal acts on a control character among its letters.
fn shown(text: &str) -> String {
    geniuz::folders::as_shown(text, &[])
}

/// What to say of a data folder's path where no folder is at it.
fn at_path(home: &str) -> Option<&'static str> {
    let path = std::path::Path::new(home);
    if path.is_dir() {
        None
    } else if path.exists() {
        Some("That path is a file, not a folder, so Geniuz can't keep or find notes there.")
    } else {
        // A mistyped folder gives Claude an empty Geniuz with no sign of why. It isn't
        // refused: a folder named now and filled later is a fair thing to want.
        Some("There is no folder at that path yet, so Claude will start there with no notes.")
    }
}

/// What `mcp install` says of the data folder an entry now names. `given_home` is
/// whether this command line named GENIUZ_HOME, with a folder or with nothing.
fn data_folder_lines(entry: &EntryEnv, given_home: bool) -> Vec<String> {
    let mut lines = Vec::new();
    match env_home(&entry.env) {
        Some(home) => {
            if given_home {
                lines.push(format!("Data folder: {}", shown(home)));
            } else {
                lines.push(format!(
                    "Data folder: {} (kept from the entry that was there; --env GENIUZ_HOME=<folder> changes it)",
                    shown(home)
                ));
            }
            if let Some(line) = at_path(home) {
                lines.push(line.to_string());
            }
        }
        // Given with nothing after the equals sign: the entry's GENIUZ_HOME is empty, which
        // Geniuz reads as not set, whatever Claude itself was started with.
        None if given_home => lines.push(format!(
            "Data folder: the default, {} (the entry's GENIUZ_HOME is empty)",
            geniuz::default_data_dir().display()
        )),
        None => {}
    }
    match &entry.left_out {
        Some(LeftOut::NotFullPath(home)) => lines.push(format!(
            "The entry named a data folder that is not a full path (\"{}\"). Geniuz won't start with one, so it was left out. --env GENIUZ_HOME=<a full path> names one.",
            shown(home)
        )),
        Some(LeftOut::NotText(value)) => lines.push(format!(
            "The entry's GENIUZ_HOME was not text ({}), which names no folder, so it was left out. --env GENIUZ_HOME=<a full path> names one.",
            shown(value)
        )),
        None => {}
    }
    lines
}

/// What `mcp status` says of the data folder Geniuz's entry gives Claude: the one it
/// names, that it names none, or that what it names is no folder Geniuz can use.
fn status_data_folder_lines(env: &serde_json::Map<String, serde_json::Value>, default: &std::path::Path) -> Vec<String> {
    let home = match env_home_value(env) {
        None => return vec![format!(
            "Data folder: none is named in the entry, so Claude's Geniuz uses its default, {}, unless Claude was started with a GENIUZ_HOME of its own",
            default.display()
        )],
        Some(serde_json::Value::String(home)) => home,
        Some(other) => return vec![format!(
            "Data folder: the entry's GENIUZ_HOME is not text ({}), so it names no folder. 'geniuz mcp install' leaves it out, and --env GENIUZ_HOME=<a full path> names one",
            shown(&other.to_string())
        )],
    };
    if home.is_empty() {
        return vec![format!("Data folder: the default, {} (the entry's GENIUZ_HOME is empty)", default.display())];
    }
    if geniuz::home_refused(home).is_some() {
        return vec![format!(
            "Data folder: \"{}\" is not a full path, so Geniuz won't start for Claude. 'geniuz mcp install --env GENIUZ_HOME=<a full path>' names one, and 'geniuz mcp install' alone leaves it out",
            shown(home)
        )];
    }
    let mut lines = vec![format!("Data folder: {} (the one Claude's Geniuz is given)", shown(home))];
    if let Some(line) = at_path(home) {
        lines.push(format!("  {}", line));
    }
    lines
}

/// The data directory Claude's Geniuz uses with an entry: the one it names, or else the
/// default. A Claude started with a GENIUZ_HOME of its own uses that one where the entry
/// names none; this command can't see it, and takes the default.
fn claude_data_dir(env: &serde_json::Map<String, serde_json::Value>, default: &std::path::Path) -> std::path::PathBuf {
    env_home(env).map(std::path::PathBuf::from).unwrap_or_else(|| default.to_path_buf())
}

/// Whether what this command counts in its own data directory is what Claude will read:
/// only where every entry written gives Claude that same directory.
fn counted_is_what_claude_reads<'a>(
    mut envs: impl Iterator<Item = &'a serde_json::Map<String, serde_json::Value>>,
    this: &std::path::Path,
    default: &std::path::Path,
) -> bool {
    envs.all(|env| claude_data_dir(env, default) == this)
}

/// Read-modify-write a single Claude Desktop config file: load existing JSON
/// (or start fresh if absent), upsert the Geniuz MCP entry, write back. Answers with
/// the `env` the entry now has: what was there already, with what was given laid over it.
fn install_to_path(
    config_file: &std::path::Path,
    binary: &str,
    env_map: &serde_json::Map<String, serde_json::Value>,
) -> Result<EntryEnv, String> {
    let mut config: serde_json::Value = if config_file.exists() {
        let content = std::fs::read_to_string(config_file)
            .map_err(|e| format!("read failed: {}", e))?;
        serde_json::from_str(&content)
            .map_err(|e| format!("parse failed: {}", e))?
    } else {
        if let Some(parent) = config_file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("mkdir failed: {}", e))?;
        }
        serde_json::json!({})
    };

    // What the entry already here hands Geniuz when Claude starts it: the data folder the
    // Windows installer wrote, or anything a person added. An install that names no --env
    // keeps it. It used to write the entry without it, so the entry no longer told Claude
    // which data folder to use. A name given now replaces the one kept.
    let written = laid_over(entry_env(&config), env_map, cfg!(windows));

    let mut entry = serde_json::json!({
        "command": binary,
        "args": ["mcp", "serve"]
    });
    if !written.env.is_empty() {
        entry["env"] = serde_json::Value::Object(written.env.clone());
    }
    let servers = servers_in(&mut config)
        .map_err(|why| format!("{}, so nothing in it was changed", why))?;
    servers.retain(|key, _| !is_server_key(key));
    servers.insert(SERVER_KEY.to_string(), entry);

    let formatted = serde_json::to_string_pretty(&config)
        .map_err(|e| format!("serialize failed: {}", e))?;
    replace_config(config_file, &formatted)
        .map_err(|e| format!("write failed: {}", e))?;
    Ok(written)
}

/// What a value in Claude's config is, in a word, for saying why a file was left alone.
fn kind(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "empty",
        serde_json::Value::Bool(_) => "true or false",
        serde_json::Value::Number(_) => "a number",
        serde_json::Value::String(_) => "text",
        serde_json::Value::Array(_) => "a list",
        serde_json::Value::Object(_) => "settings by name",
    }
}

/// The servers a Claude Desktop config names, to write Geniuz's entry among them: made
/// where the config has none, or has `null` there. A config that is a list, or whose
/// "mcpServers" is one, is not a file Claude reads servers from, and what it holds is
/// someone's: the answer is why it can't be used, and nothing is replaced. Indexing such a
/// value to write into it stops the program, which is what install used to do.
fn servers_in(config: &mut serde_json::Value) -> Result<&mut serde_json::Map<String, serde_json::Value>, String> {
    if config.is_null() {
        *config = serde_json::json!({});
    }
    let what = kind(config);
    let Some(top) = config.as_object_mut() else {
        return Err(format!("the file holds {}, not settings by name", what));
    };
    let servers = top.entry("mcpServers").or_insert(serde_json::Value::Null);
    if servers.is_null() {
        *servers = serde_json::json!({});
    }
    let what = kind(servers);
    servers.as_object_mut()
        .ok_or_else(|| format!("its \"mcpServers\" is {}, not servers by name", what))
}

/// The `env` block of the Geniuz entry in a Claude Desktop config, or nothing. The entry
/// is chosen first, Geniuz's own name before one an older version spelled differently,
/// and then its env is read: an entry of the right name with no env has none, whatever
/// another spelling beside it holds.
fn entry_env(config: &serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    geniuz_entry(config)
        .and_then(|entry| entry.get("env"))
        .and_then(|env| env.as_object())
        .cloned()
        .unwrap_or_default()
}

/// Geniuz's entry in a Claude Desktop config: the one under its own name, or else one
/// an older version spelled differently. Install and status read the same one.
fn geniuz_entry(config: &serde_json::Value) -> Option<&serde_json::Value> {
    let servers = config.get("mcpServers")?.as_object()?;
    servers.get(SERVER_KEY)
        .or_else(|| servers.iter().find(|(key, _)| is_server_key(key)).map(|(_, entry)| entry))
}

/// The `env` a new entry gets: what the entry had, with what is given now laid over it.
/// `case_blind` is how Windows takes a variable's name: there two spellings are one
/// variable, so a name given replaces a kept one in any case, and a kept GENIUZ_HOME is
/// written under its one name.
fn laid_over(
    kept: serde_json::Map<String, serde_json::Value>,
    given: &serde_json::Map<String, serde_json::Value>,
    case_blind: bool,
) -> EntryEnv {
    let same = |a: &str, b: &str| same_env_name(a, b, case_blind);
    let mut env = kept;
    // Under its one name where the case doesn't matter, as parse_env_args writes it: the
    // spelling GENIUZ_HOME if it is there, else the first, and no other beside it.
    if case_blind {
        let home = env.get("GENIUZ_HOME").cloned()
            .or_else(|| env.iter().find(|(name, _)| same(name, "GENIUZ_HOME")).map(|(_, value)| value.clone()));
        if let Some(home) = home {
            env.retain(|name, _| !same(name, "GENIUZ_HOME"));
            env.insert("GENIUZ_HOME".to_string(), home);
        }
    }
    for (name, value) in given {
        env.retain(|kept, _| !same(kept, name));
        env.insert(name.clone(), value.clone());
    }
    // A kept data folder that is not a full path: Geniuz refuses to start with it, so an
    // entry that carries it leaves Claude with no Geniuz at all. An install by hand used
    // to drop it with the rest of the env. It still leaves it out, and says so.
    let given_home = given.keys().any(|name| same(name, "GENIUZ_HOME"));
    let mut left_out = None;
    if !given_home {
        // One that is not text at all (a number, a list) names no folder either.
        let refused = env.iter()
            .find(|(name, _)| same(name, "GENIUZ_HOME"))
            .and_then(|(_, value)| match value.as_str() {
                Some(home) => geniuz::home_refused(home).map(|_| LeftOut::NotFullPath(home.to_string())),
                None => Some(LeftOut::NotText(value.to_string())),
            });
        if let Some(home) = refused {
            env.retain(|name, _| !same(name, "GENIUZ_HOME"));
            left_out = Some(home);
        }
    }
    EntryEnv { env, left_out }
}

/// Whether two names are the same environment variable. Windows takes a name in either
/// case (`case_blind`), so there two spellings are one variable.
fn same_env_name(a: &str, b: &str, case_blind: bool) -> bool {
    if case_blind { a.eq_ignore_ascii_case(b) } else { a == b }
}

/// The data folder an entry's `env` gives Claude's Geniuz, if it names one. An empty
/// GENIUZ_HOME counts as not set, as it does everywhere else.
fn env_home(env: &serde_json::Map<String, serde_json::Value>) -> Option<&str> {
    env_home_value(env)
        .and_then(|value| value.as_str())
        .filter(|home| !home.is_empty())
}

/// What an entry's `env` holds for GENIUZ_HOME, as it is written there: text or not.
fn env_home_value(env: &serde_json::Map<String, serde_json::Value>) -> Option<&serde_json::Value> {
    env.iter()
        .find(|(name, _)| same_env_name(name, "GENIUZ_HOME", cfg!(windows)))
        .map(|(_, value)| value)
}

/// The config holds every other server and setting of the chat app, so it is written
/// beside itself and renamed over the old one: a write cut off (a full disk, the
/// program stopped) leaves the old file whole, where writing it in place left it cut
/// off, and Geniuz can't read a cut-off file to repair it. A link is followed, and a
/// Unix file keeps its permissions. Where the copy can't be made or renamed over it
/// (a folder that can't be written to, a file another program holds), it is written
/// in place, as before.
fn replace_config(config_file: &std::path::Path, body: &str) -> std::io::Result<()> {
    let target = config_target(config_file);
    let tmp = target.with_extension(format!("json.geniuz-{}.tmp", std::process::id()));
    let Ok(mut file) = std::fs::File::create(&tmp) else {
        return std::fs::write(&target, body);
    };
    let written = file.write_all(body.as_bytes()).and_then(|_| {
        #[cfg(unix)]
        if let Ok(meta) = std::fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        file.sync_all()
    });
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if std::fs::rename(&tmp, &target).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return std::fs::write(&target, body);
    }
    Ok(())
}

/// Where the config's bytes are, or will be: the file itself, or the file a link in its
/// place leads to, whether or not that file is there yet. A link made before the file it
/// names is followed by hand, since nothing can be asked of a file that isn't there;
/// taken as the place to write, the link itself would be replaced by a file.
fn config_target(config_file: &std::path::Path) -> std::path::PathBuf {
    if let Ok(real) = std::fs::canonicalize(config_file) {
        return real;
    }
    let mut at = config_file.to_path_buf();
    let mut been = vec![at.clone()];
    // Links to links, until one leads to something that isn't a link.
    while let Ok(to) = std::fs::read_link(&at) {
        at = at.parent().map(|dir| dir.join(&to)).unwrap_or(to);
        // Back where it has been: a ring of links, which leads to no file. The config's
        // own path is the one to write at, not whichever link the ring was entered by.
        // (A chain longer than the system itself would follow is treated the same.)
        if been.contains(&at) || been.len() > 64 {
            return config_file.to_path_buf();
        }
        been.push(at.clone());
    }
    at
}

pub fn status() -> Result<String, String> {
    let paths = config_paths();
    let ConfigsStatus { mut lines, any_present, any_installed, elsewhere, can_add } =
        configs_status(&paths, &geniuz::default_data_dir(), &geniuz::data_dir());

    if !any_present {
        return Ok(format!(
            "Claude Desktop config not found at any known location:\n  {}\n\nRun 'geniuz mcp install' first.",
            paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n  ")
        ));
    }

    // What follows is read from this command's own data directory. Where an entry gives
    // Claude another one, it is not what Claude reads, and the lines say whose it is.
    if elsewhere {
        lines.push(format!("In this command's own data directory, {}:", geniuz::data_dir().display()));
    }
    // The folder a memory goes to when it names none: the one resolve picks.
    match crate::resolve_db_path() {
        Err(e) => lines.push(format!("Folder: {}", e)),
        Ok(path) if !path.exists() => {
            lines.push("Folder: not created yet (will be created on first keep)".to_string());
        }
        Ok(path) => {
            // Named from the database itself: a status check changes nothing on disk.
            let name = geniuz::folders::identity_at(&path)
                .map(|f| format!("{} ({})", f.name, f.short_id()))
                .unwrap_or_else(|| path.display().to_string());
            match crate::get_db() {
                Ok(db) => {
                    let count = db.count().unwrap_or(0);
                    let embeddings = db.embedding_count().unwrap_or(0);
                    lines.push(format!("Folder: {} ({} memories, {}/{} embedded)", name, count, embeddings, count));
                }
                Err(e) => lines.push(format!("Folder: {} (can't be opened: {})", name, e)),
            }
        }
    }
    // That is only the folder used when none is named. With several folders, a count
    // of 0 there reads as "Geniuz is empty" (seen on a new install, 17 Nov 2026).
    // Listing folders makes the first one if it is missing, and a status check
    // changes nothing on disk: so only where the first folder is already there.
    let folders = if geniuz::data_dir().join("memory.db").is_file() {
        geniuz::folders::Registry::from_env().scan().folders
    } else {
        Vec::new()
    };
    if folders.len() > 1 {
        let memories: i64 = folders.iter().filter_map(|f| f.stats().ok()).map(|(n, _)| n).sum();
        if let Some(l) = lines.last_mut() {
            l.push_str(": used when no folder is named");
        }
        lines.push(format!(
            "All folders: {} folders, {} memories in all. An AI connected to Geniuz can read and keep in any of them by name.",
            folders.len(), memories
        ));
    }

    if !any_installed && can_add {
        lines.push(String::new());
        lines.push("Run 'geniuz mcp install' to add Geniuz to Claude Desktop.".to_string());
    }

    Ok(lines.join("\n"))
}

/// What `mcp status` found in the places Claude Desktop keeps its config.
struct ConfigsStatus {
    /// What it says of each, in order.
    lines: Vec<String>,
    /// A config is there, readable or not.
    any_present: bool,
    /// Geniuz has an entry in one of them whose program Claude can start.
    any_installed: bool,
    /// An entry gives Claude a data directory other than this command's own.
    elsewhere: bool,
    /// An install has a config to write to: a place with none yet, or a config of the
    /// shape Claude reads. Where it has none, status doesn't end by suggesting one.
    can_add: bool,
}

/// Read each place a config may be, and say what is there. `default` is the data
/// directory Geniuz uses when none is named, and `this` is this command's own.
fn configs_status(paths: &[std::path::PathBuf], default: &std::path::Path, this: &std::path::Path) -> ConfigsStatus {
    let mut all = ConfigsStatus { lines: Vec::new(), any_present: false, any_installed: false, elsewhere: false, can_add: false };
    for config_file in paths {
        if !config_file.exists() {
            all.lines.push(format!("Config: {} (not present)", config_file.display()));
            all.can_add = true;
            continue;
        }
        all.any_present = true;

        let content = match std::fs::read_to_string(config_file) {
            Ok(c) => c,
            Err(e) => {
                all.lines.push(format!("Config: {} (read error: {})", config_file.display(), e));
                continue;
            }
        };
        let config: serde_json::Value = match serde_json::from_str(&content) {
            Ok(v) => v,
            Err(e) => {
                all.lines.push(format!("Config: {} (parse error: {})", config_file.display(), e));
                continue;
            }
        };

        all.lines.push(format!("Config: {}", config_file.display()));
        let found = config_status(&config, default, this);
        all.lines.extend(found.lines);
        all.any_installed |= found.installed;
        all.elsewhere |= found.elsewhere;
        all.can_add |= found.takes_an_entry;
    }
    all
}

/// What `mcp status` found in one config it could read.
struct ConfigStatus {
    /// What it says of the config, under the line that names the file.
    lines: Vec<String>,
    /// Geniuz has an entry there whose program Claude can start.
    installed: bool,
    /// That entry gives Claude a data directory other than this command's own.
    elsewhere: bool,
    /// An install could write Geniuz's entry into this config.
    takes_an_entry: bool,
}

/// What `mcp status` says of one Claude Desktop config: whether Geniuz is in it, the
/// program and the data folder its entry names, and, where the file is not of the shape
/// Claude reads servers from, that an install would leave it as it is. `default` is the
/// data directory Geniuz uses when none is named, and `this` is this command's own.
fn config_status(config: &serde_json::Value, default: &std::path::Path, this: &std::path::Path) -> ConfigStatus {
    let mut lines = Vec::new();
    let entry = geniuz_entry(config);
    let command = entry.and_then(|e| e.get("command")).and_then(|c| c.as_str());
    // A path that's gone means Claude can't start Geniuz, whatever the config says.
    let missing = command.is_some_and(|c| c.contains('/') && !std::path::Path::new(c).exists());
    let installed = entry.is_some() && !missing;
    // The same question install asks, of a copy: the config itself is only read here.
    let odd = servers_in(&mut config.clone()).err();

    let state = if installed {
        "installed".to_string()
    } else if missing {
        "broken: its program is gone. Run 'geniuz mcp install' to repair it".to_string()
    } else if let Some(why) = &odd {
        format!("not installed, and 'geniuz mcp install' would leave this file as it is: {}", why)
    } else {
        "not installed".to_string()
    };
    lines.push(format!("  Geniuz: {}", state));
    if let Some(cmd) = command {
        lines.push(format!("  Binary: {}", shown(cmd)));
    }
    // The data folder Claude's Geniuz is given, where the entry names one: it is the
    // folder Claude reads, whatever this shell's own GENIUZ_HOME says.
    let env = entry_env(config);
    if entry.is_some() {
        for line in status_data_folder_lines(&env, default) {
            lines.push(format!("  {}", line));
        }
    }
    // An entry that names none gives Claude the default directory, which is another
    // one too where this shell's GENIUZ_HOME is set.
    let elsewhere = entry.is_some() && claude_data_dir(&env, default) != this;
    ConfigStatus { lines, installed, elsewhere, takes_an_entry: odd.is_none() }
}
