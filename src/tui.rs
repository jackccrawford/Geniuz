//! Terminal UI for geniuz — `geniuz tui`.
//!
//! Single-pane navigator over local memories. Refuses to launch from a
//! non-interactive caller (no TTY) so an agent that accidentally invokes
//! `geniuz tui` returns an error instead of locking up.

use anyhow::Result;
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event,
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
    Frame, Terminal,
};
use std::io::{self, IsTerminal};

use geniuz::db::{DatabaseManager, MemoryEntry};

/// Public entry point invoked by the `geniuz tui` subcommand.
pub fn run() -> std::result::Result<(), String> {
    needs_a_terminal(io::stdin().is_terminal(), io::stdout().is_terminal())?;
    run_inner().map_err(|e| format!("{e}"))
}

/// Keys are read from stdin and the screen is drawn on stdout, so both must be
/// the terminal: with either sent to a file or a pipe, the app would run where
/// nobody can see it.
fn needs_a_terminal(stdin: bool, stdout: bool) -> std::result::Result<(), String> {
    if !stdin {
        return Err("geniuz tui requires an interactive terminal (stdin must be a TTY)".to_string());
    }
    if !stdout {
        return Err("geniuz tui requires an interactive terminal (stdout must be a TTY, not a file or a pipe)".to_string());
    }
    Ok(())
}

fn run_inner() -> Result<()> {
    enable_raw_mode()?;
    // A panic unwinds past the restore below, and would leave the shell in raw
    // mode on the alternate screen with mouse reporting on. So the terminal is
    // put back first, then the usual message prints on the normal screen.
    let previous = std::sync::Arc::new(std::panic::take_hook());
    let chained = previous.clone();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        chained(info);
    }));
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    // A paste then arrives whole, as one event, not as keys: a tab in it is a
    // tab, not a switch of field, and a line break doesn't submit a command.
    // Not on Windows: crossterm reads the Windows console as keys and has no
    // paste event there, so a paste is typed, and a tab in it still switches
    // field. Turned on there, a terminal that honoured it could have its
    // paste markers read as an Esc key, which discards the draft.
    #[cfg(not(windows))]
    let _ = execute!(stdout, crossterm::event::EnableBracketedPaste);
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = run_app(&mut terminal);

    std::panic::set_hook(Box::new(move |info| previous(info)));
    #[cfg(not(windows))]
    let _ = execute!(terminal.backend_mut(), crossterm::event::DisableBracketedPaste);
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;
    if let Some(draft) = result? {
        println!("This draft was not kept, so here it is to copy:\n\n{}", to_copy(&draft));
    }
    Ok(())
}

/// An unkept draft as it is printed once the app has left the screen. A paste goes
/// into a draft as it came, so it can hold an escape sequence, and the terminal would
/// act on one printed as it is. Line breaks and tabs are the draft's own; the marks
/// kept are the ones the app keeps when it draws (see `drawn`).
fn to_copy(draft: &str) -> String {
    geniuz::folders::as_shown(draft, &['\n', '\t', '\u{200E}', '\u{200F}', '\u{061C}'])
}

/// Ctrl with a letter is a shortcut, never text, so one the app doesn't use
/// types nothing. Ctrl and Alt together are how Windows reports AltGr, which
/// types characters such as @ and {, so those still type.
fn is_shortcut(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT)
}

/// Undo what run_inner set up, as far as it can; for a panic, which has no
/// terminal to hand.
fn restore_terminal() {
    #[cfg(not(windows))]
    let _ = execute!(io::stdout(), crossterm::event::DisableBracketedPaste);
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture, crossterm::cursor::Show);
}

enum Mode {
    List,
    Search,
    Detail,
    Help,
    Compose,
}

#[derive(Clone, Copy, PartialEq)]
enum ComposeFocus {
    Gist,
    Content,
}

struct App {
    db: DatabaseManager,
    memories: Vec<MemoryEntry>,
    list_state: ListState,
    input: String,
    status: String,
    hint: String,
    mode: Mode,
    detail: Option<(MemoryEntry, Option<String>)>,
    should_quit: bool,
    total: usize,
    compose_gist: String,
    compose_content: String,
    compose_focus: ComposeFocus,
    sort_desc: bool,
    /// For the recent list, each row's depth in its thread, parallel to
    /// `memories`. Empty for search results, which stay flat in the order
    /// they ranked.
    rows: Vec<usize>,
    /// How far Detail or Help is scrolled.
    scroll: Scroll,
    /// The query whose results `memories` holds; None while it holds the
    /// recent list. Back, from a memory, help or the compose pane, returns to
    /// whichever it is.
    search: Option<String>,
    /// The folder the app reads and keeps in, as the top line names it.
    folder: String,
    /// The draft in the compose pane is one a keep failed to keep.
    keep_failed: bool,
}

/// The status line over a search's results. What meaning found carries a
/// score; matches by words alone don't. Why a search fell back to words goes
/// to stderr, which this screen paints over, so the status line says it did.
fn search_status(query: &str, found: &[MemoryEntry]) -> String {
    let mut status = format!("search: {} · {} matches", query, found.len());
    if !found.is_empty() && found.iter().all(|m| m.score.is_none()) {
        status.push_str(" · by words only, not by meaning");
    }
    status
}

/// A folder as the top line names it: its name and short ID, or for a file
/// that is no folder (GENIUZ_DB can name one), its path.
fn folder_label(db: &DatabaseManager) -> String {
    match geniuz::folders::identity_at(std::path::Path::new(&db.db_path)) {
        Some(folder) => format!("{} ({})", folder.name, folder.short_id()),
        None => db.db_path.clone(),
    }
}

/// How far a pane holding more than fits is scrolled: Detail and Help.
#[derive(Default)]
struct Scroll {
    /// The first row shown, of the text as wrapped to the pane.
    top: u16,
    /// How many rows the pane showed when last drawn: what Page Up and Page
    /// Down move by.
    page: u16,
}

/// The recent list as threads, the way the dashboard draws them: a thread's
/// first memory at the top level, ordered by the thread's latest activity,
/// and each reply under what it answers, oldest first, one level deeper.
/// A reply whose thread began before the window stays at the top level.
/// `entries` come as recent() returns them, the newest written first; times
/// are kept to the second, so that order tells apart memories kept in one.
fn thread_order(entries: Vec<MemoryEntry>, newest_first: bool) -> (Vec<MemoryEntry>, Vec<usize>) {
    use std::collections::{HashMap, HashSet};
    let key = |u: &str| u.to_ascii_uppercase();
    let index: HashMap<String, usize> =
        entries.iter().enumerate().map(|(i, e)| (key(&e.memory_uuid), i)).collect();
    let parent_of = |e: &MemoryEntry| -> Option<usize> {
        let p = e.parent_uuid.as_deref()?;
        if p.eq_ignore_ascii_case(&e.memory_uuid) {
            return None;
        }
        index.get(&key(p)).copied()
    };
    let mut kids: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut top = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        match parent_of(e) {
            Some(p) => kids.entry(p).or_default().push(i),
            None => top.push(i),
        }
    }
    // When written: the time, then, within one second, the place in `entries`
    // (a later index was written earlier).
    type Written = (String, std::cmp::Reverse<usize>);
    let written = |i: usize| -> Written { (entries[i].created_at.clone(), std::cmp::Reverse(i)) };
    for list in kids.values_mut() {
        list.sort_by_key(|&i| written(i));
    }
    fn latest(i: usize, entries: &[MemoryEntry], kids: &HashMap<usize, Vec<usize>>, seen: &mut HashSet<usize>) -> Written {
        if !seen.insert(i) {
            return (String::new(), std::cmp::Reverse(usize::MAX));
        }
        let mut at = (entries[i].created_at.clone(), std::cmp::Reverse(i));
        for &c in kids.get(&i).map(|v| v.as_slice()).unwrap_or(&[]) {
            let x = latest(c, entries, kids, seen);
            if x > at {
                at = x;
            }
        }
        at
    }
    let mut keyed: Vec<(Written, usize)> =
        top.iter().map(|&i| (latest(i, &entries, &kids, &mut HashSet::new()), i)).collect();
    keyed.sort_by(|a, b| if newest_first { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) });

    let mut order: Vec<(usize, usize)> = Vec::new(); // (index, depth)
    let mut seen = HashSet::new();
    fn walk(i: usize, d: usize, kids: &HashMap<usize, Vec<usize>>, seen: &mut HashSet<usize>, out: &mut Vec<(usize, usize)>) {
        if !seen.insert(i) {
            return;
        }
        out.push((i, d));
        for &c in kids.get(&i).map(|v| v.as_slice()).unwrap_or(&[]) {
            walk(c, d + 1, kids, seen, out);
        }
    }
    for (_, i) in keyed {
        walk(i, 0, &kids, &mut seen, &mut order);
    }
    let rows = order.iter().map(|&(_, d)| d).collect();
    let mut slots: Vec<Option<MemoryEntry>> = entries.into_iter().map(Some).collect();
    let ordered = order.iter().filter_map(|&(i, _)| slots[i].take()).collect();
    (ordered, rows)
}

/// What is on screen, apart from the input line: which view, which row is
/// selected, which list or memory. When it changes, the screen is repainted.
type ViewKey = (std::mem::Discriminant<Mode>, Option<usize>, usize, Option<String>, Option<String>, u16);

impl App {
    fn view_key(&self) -> ViewKey {
        (
            std::mem::discriminant(&self.mode),
            self.list_state.selected(),
            self.memories.len(),
            self.memories.first().map(|m| m.memory_uuid.clone()),
            self.detail.as_ref().map(|(e, _)| e.memory_uuid.clone()),
            self.scroll.top,
        )
    }

    /// Load the newest memories and lay them out as threads.
    fn load_recent(&mut self, limit: usize) -> Result<()> {
        let entries = self.db.recent(limit).map_err(|e| anyhow::anyhow!(e))?;
        let (ordered, rows) = thread_order(entries, self.sort_desc);
        self.memories = ordered;
        self.rows = rows;
        self.search = None;
        Ok(())
    }

    /// Show the list `memories` holds, under its own title and count: a
    /// search's results, or the recent list.
    fn show_list(&mut self) {
        match &self.search {
            Some(query) => {
                self.mode = Mode::Search;
                self.status = search_status(query, &self.memories);
            }
            None => {
                self.mode = Mode::List;
                self.status = format!("{} memories", self.total);
            }
        }
    }

    fn new() -> Result<Self> {
        let db = crate::open_resolved(crate::resolve_db_path).map_err(|e| anyhow::anyhow!(e))?;
        let total = db.count().map_err(|e| anyhow::anyhow!(e))?;
        let (memories, rows) = thread_order(db.recent(24).map_err(|e| anyhow::anyhow!(e))?, true);
        let mut list_state = ListState::default();
        if !memories.is_empty() {
            list_state.select(Some(0));
        }
        Ok(Self {
            memories,
            list_state,
            input: String::new(),
            status: format!("{} memories", total),
            hint: "/recent  /search <q>  /find <q>  /keep  /detail  /random  /reorder  /status  /version  /help  /quit".into(),
            mode: Mode::List,
            detail: None,
            should_quit: false,
            total,
            compose_gist: String::new(),
            compose_content: String::new(),
            compose_focus: ComposeFocus::Gist,
            sort_desc: true,
            rows,
            scroll: Scroll::default(),
            search: None,
            folder: folder_label(&db),
            keep_failed: false,
            db,
        })
    }

    fn handle_submit(&mut self) -> Result<()> {
        let input = self.input.trim().to_string();
        self.input.clear();
        if input.is_empty() {
            return Ok(());
        }
        if let Some(stripped) = input.strip_prefix('/') {
            self.handle_command(stripped)?;
        } else {
            self.status = "(no LLM backend yet: try /help)".into();
        }
        Ok(())
    }

    fn handle_command(&mut self, line: &str) -> Result<()> {
        let mut parts = line.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();
        match cmd {
            "quit" | "q" | "exit" => self.should_quit = true,
            "recent" => {
                let limit: usize = arg.parse().unwrap_or(24);
                // A read that fails leaves the order as the list on screen has it.
                let was = std::mem::replace(&mut self.sort_desc, true);
                if let Err(e) = self.load_recent(limit) {
                    self.sort_desc = was;
                    return Err(e);
                }
                self.mode = Mode::List;
                self.detail = None;
                self.list_state
                    .select(if self.memories.is_empty() { None } else { Some(0) });
                self.status = format!("recent · showing {}", self.memories.len());
            }
            // One search (5.1.6): by meaning and by words together. The older names
            // for the two kinds still work and do the same thing.
            "search" | "find" | "similar" | "semantic" => {
                if arg.is_empty() {
                    self.status = "usage: /search <query>".into();
                } else {
                    self.memories = self
                        .db
                        .semantic_search(arg, 24)
                        .or_else(|_| self.db.keyword_search(arg, 24))
                        .map_err(|e| anyhow::anyhow!(e))?;
                    self.rows.clear();
                    self.search = Some(arg.to_string());
                    self.mode = Mode::Search;
                    self.detail = None;
                    self.list_state
                        .select(if self.memories.is_empty() { None } else { Some(0) });
                    self.status = search_status(arg, &self.memories);
                }
            }
            "detail" => {
                let key = if arg.is_empty() {
                    self.list_state
                        .selected()
                        .and_then(|i| self.memories.get(i))
                        .map(|m| m.memory_uuid.clone())
                } else {
                    Some(arg.to_string())
                };
                if let Some(uuid) = key {
                    // A prefix more than one memory shares opens neither: the
                    // status line says so, and the app stays open.
                    let entry = match self.db.get_by_uuid_prefix(&uuid) {
                        Ok(entry) => entry,
                        Err(e) => {
                            self.status = e;
                            return Ok(());
                        }
                    };
                    if let Some(e) = entry {
                        let content = self
                            .db
                            .get_full_content(&e.memory_uuid)
                            .map_err(|err| anyhow::anyhow!(err))?;
                        self.status = format!("detail · {}", drawn(crate::short8(&e.memory_uuid)));
                        self.detail = Some((e, content));
                        self.mode = Mode::Detail;
                    } else {
                        self.status = format!("no match for {}", uuid);
                    }
                } else {
                    self.status = "select a row first or pass a uuid".into();
                }
            }
            "random" => {
                if let Some(e) = self.db.random().map_err(|err| anyhow::anyhow!(err))? {
                    let content = self
                        .db
                        .get_full_content(&e.memory_uuid)
                        .map_err(|err| anyhow::anyhow!(err))?;
                    self.status = format!("random · {}", drawn(crate::short8(&e.memory_uuid)));
                    self.detail = Some((e, content));
                    self.mode = Mode::Detail;
                }
            }
            "list" | "back" => {
                self.detail = None;
                self.show_list();
            }
            "status" => {
                let count = self.db.count().map_err(|e| anyhow::anyhow!(e))?;
                self.total = count;
                self.status = format!("{} memories · db: {}", count, self.db.db_path);
            }
            "version" => {
                self.status = format!("geniuz {}", env!("CARGO_PKG_VERSION"));
            }
            "help" | "?" => {
                self.mode = Mode::Help;
                self.detail = None;
                self.status = "help · Esc to return".into();
            }
            "keep" | "remember" | "k" | "r" => {
                self.handle_remember(arg)?;
            }
            "reorder" | "sort" | "reverse" if self.search.is_some() => {
                // Search results: flip the ranking. They have no time order,
                // and the recent list's order is left as it was.
                self.memories.reverse();
                self.list_state
                    .select(if self.memories.is_empty() { None } else { Some(0) });
                self.status = format!("search results in reverse · {} shown", self.memories.len());
            }
            "reorder" | "sort" | "reverse" => {
                self.sort_desc = !self.sort_desc;
                if self.rows.is_empty() {
                    // An empty list: nothing to lay out.
                    self.memories.reverse();
                } else {
                    // Threads: reorder the threads, keep each one's shape. Read
                    // again, for the order they were written in, which the
                    // screen's order no longer holds. A read that fails leaves
                    // the order as the list on screen has it.
                    if let Err(e) = self.load_recent(self.memories.len()) {
                        self.sort_desc = !self.sort_desc;
                        return Err(e);
                    }
                }
                self.list_state
                    .select(if self.memories.is_empty() { None } else { Some(0) });
                self.status = if self.sort_desc {
                    format!("sort: newest first · {} shown", self.memories.len())
                } else {
                    format!("sort: oldest first · {} shown", self.memories.len())
                };
            }
            _ => {
                self.status = format!("unknown command: /{} · /help for list", cmd);
            }
        }
        Ok(())
    }

    fn handle_remember(&mut self, gist_arg: &str) -> Result<()> {
        let preset = gist_arg.trim();
        self.compose_gist = preset.to_string();
        self.compose_content.clear();
        self.compose_focus = if preset.is_empty() {
            ComposeFocus::Gist
        } else {
            ComposeFocus::Content
        };
        self.mode = Mode::Compose;
        self.detail = None;
        self.status = "compose · Tab to switch field · Ctrl-S keep · Esc cancel".into();
        Ok(())
    }

    fn compose_submit(&mut self) -> Result<()> {
        let content = self.compose_content.trim().to_string();
        let gist = self.compose_gist.trim().to_string();
        if content.is_empty() {
            self.status = "remember cancelled (empty content)".into();
            self.compose_cancel_state();
            return Ok(());
        }
        if gist.is_empty() {
            self.status = "add a gist: one line saying what this memory is".into();
            self.compose_focus = ComposeFocus::Gist;
            return Ok(());
        }
        // Nothing was kept: the draft stays in the pane, to try again. Left
        // unkept when the app closes, it is printed (see unkept_draft).
        let result = match self.db.keep(&content, &gist, None) {
            Ok(result) => result,
            Err(e) => {
                self.keep_failed = true;
                self.status = format!("not kept: {} · Ctrl-S tries again, Esc discards the draft, Ctrl-C closes the app and prints it", e);
                return Ok(());
            }
        };
        // The memory is kept; a list that can't be read again now is said, not fatal.
        let address = self.db.address(&result.uuid);
        let refreshed = self
            .db
            .count()
            .map_err(|e| anyhow::anyhow!(e))
            .and_then(|total| {
                self.total = total;
                self.load_recent(24)
            });
        self.list_state
            .select(if self.memories.is_empty() { None } else { Some(0) });
        self.compose_cancel_state();
        self.status = match refreshed {
            Err(e) => format!("remembered · {} · couldn't read the list again: {}", address, e),
            Ok(()) if result.embedded => format!("remembered · {} · {} memories", address, self.total),
            Ok(()) => format!("remembered · {} · {} memories (keyword-only, no embedding)", address, self.total),
        };
        Ok(())
    }

    /// A draft a keep failed to keep, still in the compose pane: the app
    /// prints it when it closes, on the normal screen, so the words are not
    /// lost with it.
    fn unkept_draft(&self) -> Option<String> {
        (self.keep_failed && matches!(self.mode, Mode::Compose))
            .then(|| format!("{}\n\n{}", self.compose_gist.trim(), self.compose_content.trim()))
    }

    fn compose_cancel(&mut self) {
        self.compose_cancel_state();
        self.status = "remember cancelled".into();
    }

    fn compose_cancel_state(&mut self) {
        self.keep_failed = false;
        self.compose_gist.clear();
        self.compose_content.clear();
        self.compose_focus = ComposeFocus::Gist;
        self.mode = if self.search.is_some() { Mode::Search } else { Mode::List };
    }

    fn compose_toggle_focus(&mut self) {
        self.compose_focus = match self.compose_focus {
            ComposeFocus::Gist => ComposeFocus::Content,
            ComposeFocus::Content => ComposeFocus::Gist,
        };
    }

    fn compose_push_char(&mut self, c: char) {
        match self.compose_focus {
            ComposeFocus::Gist => self.compose_gist.push(c),
            ComposeFocus::Content => self.compose_content.push(c),
        }
    }

    fn compose_pop_char(&mut self) {
        match self.compose_focus {
            ComposeFocus::Gist => {
                self.compose_gist.pop();
            }
            ComposeFocus::Content => {
                self.compose_content.pop();
            }
        }
    }

    fn compose_push_newline(&mut self) {
        match self.compose_focus {
            ComposeFocus::Gist => self.compose_focus = ComposeFocus::Content,
            ComposeFocus::Content => self.compose_content.push('\n'),
        }
    }

    fn move_up(&mut self) {
        if let Some(i) = self.list_state.selected() {
            if i > 0 {
                self.list_state.select(Some(i - 1));
            }
        }
    }

    fn move_down(&mut self) {
        if let Some(i) = self.list_state.selected() {
            if i + 1 < self.memories.len() {
                self.list_state.select(Some(i + 1));
            }
        }
    }
}

/// Runs until the app is closed, and hands back a draft a keep failed to keep.
fn run_app<B: Backend>(terminal: &mut Terminal<B>) -> Result<Option<String>> {
    let mut app = App::new()?;
    let mut last_view = None;
    while !app.should_quit {
        // Ratatui redraws only the cells that changed. Some terminal fonts draw
        // an underscore a little below its own cell, and the cell beneath it,
        // blank before and after, is never repainted, so fragments of the last
        // screen linger. Repaint the
        // whole screen when the view changes; typing doesn't count, so the
        // input line doesn't flicker. The clear and the redraw go out as one
        // synchronised update, so a terminal that supports it never shows the
        // blank in between (one that doesn't ignores the markers).
        let view = app.view_key();
        let repaint = last_view.as_ref() != Some(&view);
        if repaint {
            crossterm::execute!(io::stdout(), crossterm::terminal::BeginSynchronizedUpdate)?;
            terminal.clear()?;
            last_view = Some(view);
        }
        terminal.draw(|f| ui(f, &mut app))?;
        if repaint {
            crossterm::execute!(io::stdout(), crossterm::terminal::EndSynchronizedUpdate)?;
        }
        match event::read()? {
            Event::Key(key) => {
                // A command, or a keep, can have the library write a note to
                // stderr, onto this screen (a search falling back to words, a
                // model being fetched): the whole screen is drawn again after.
                let compose = matches!(app.mode, Mode::Compose);
                if (key.code == KeyCode::Enter && !compose) || (compose && is_shortcut(&key)) {
                    last_view = None;
                }
                // A command that fails says why on the status line; the app,
                // and anything typed in it, stays.
                if let Err(e) = app.handle_key(key) {
                    app.status = format!("error: {e}");
                }
            }
            Event::Mouse(mouse) => app.handle_mouse(mouse),
            Event::Paste(text) => app.handle_paste(&text),
            _ => {}
        }
    }
    Ok(app.unkept_draft())
}

impl App {
    fn handle_key(&mut self, key: KeyEvent) -> Result<()> {
        // A memory, or help, opened afresh starts at its top.
        let shown = |app: &App| {
            let (mode, _, _, _, detail, _) = app.view_key();
            (mode, detail)
        };
        let before = shown(self);
        let result = self.act_on_key(key);
        if shown(self) != before {
            self.scroll = Scroll::default();
        }
        result
    }

    fn act_on_key(&mut self, key: KeyEvent) -> Result<()> {
        if key.kind != KeyEventKind::Press {
            return Ok(());
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return Ok(());
        }

        if matches!(self.mode, Mode::Compose) {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Char('s') | KeyCode::Char('d') if ctrl => self.compose_submit()?,
                KeyCode::Char(_) if is_shortcut(&key) => {}
                KeyCode::Esc => self.compose_cancel(),
                KeyCode::Tab | KeyCode::BackTab => self.compose_toggle_focus(),
                KeyCode::Enter => self.compose_push_newline(),
                KeyCode::Char(c) => self.compose_push_char(c),
                KeyCode::Backspace => self.compose_pop_char(),
                _ => {}
            }
            return Ok(());
        }

        match key.code {
            KeyCode::Enter => {
                if self.input.is_empty() {
                    if matches!(self.mode, Mode::List | Mode::Search) {
                        self.handle_command("detail")?;
                    } else if matches!(self.mode, Mode::Detail | Mode::Help) {
                        self.handle_command("back")?;
                    }
                } else {
                    self.handle_submit()?;
                }
            }
            KeyCode::Char(_) if is_shortcut(&key) => {}
            KeyCode::Char(c) => self.input.push(c),
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Esc => {
                if self.input.is_empty() && matches!(self.mode, Mode::Detail | Mode::Help) {
                    self.handle_command("back")?;
                } else {
                    self.input.clear();
                }
            }
            // Detail and Help scroll; the list behind them stays as it was.
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End
                if matches!(self.mode, Mode::Detail | Mode::Help) =>
            {
                let s = &mut self.scroll;
                s.top = match key.code {
                    KeyCode::Up => s.top.saturating_sub(1),
                    KeyCode::Down => s.top.saturating_add(1),
                    KeyCode::PageUp => s.top.saturating_sub(s.page.max(1)),
                    KeyCode::PageDown => s.top.saturating_add(s.page.max(1)),
                    KeyCode::Home => 0,
                    _ => u16::MAX, // End: drawing stops it at the last page
                };
            }
            KeyCode::Up => self.move_up(),
            KeyCode::Down => self.move_down(),
            _ => {}
        }
        Ok(())
    }

    /// Pasted text goes into the field being typed in as it was copied, tabs
    /// and line breaks included. A gist and the command line are one line, so
    /// there a line break becomes a space; a paste never submits anything.
    fn handle_paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        match (&self.mode, self.compose_focus) {
            (Mode::Compose, ComposeFocus::Content) => self.compose_content.push_str(&text),
            (Mode::Compose, ComposeFocus::Gist) => self.compose_gist.push_str(&text.replace('\n', " ")),
            _ => self.input.push_str(&text.replace('\n', " ")),
        }
    }

    /// The mouse wheel scrolls Detail and Help, as the arrow keys do.
    fn handle_mouse(&mut self, mouse: MouseEvent) {
        if matches!(self.mode, Mode::Detail | Mode::Help) {
            match mouse.kind {
                MouseEventKind::ScrollUp => self.scroll.top = self.scroll.top.saturating_sub(3),
                MouseEventKind::ScrollDown => self.scroll.top = self.scroll.top.saturating_add(3),
                _ => {}
            }
        }
    }
}

fn ui(f: &mut Frame, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(f.area());

    render_status(f, app, chunks[0]);
    match app.mode {
        Mode::Detail => render_detail(f, app, chunks[1]),
        Mode::Help => render_help(f, &mut app.scroll, chunks[1]),
        Mode::Compose => render_compose(f, app, chunks[1]),
        _ => render_list(f, app, chunks[1]),
    }
    render_input(f, app, chunks[2]);
    render_hint(f, app, chunks[3]);
}

fn render_status(f: &mut Frame, app: &App, area: Rect) {
    // The status is where a failed command says why and a keep gives its address, and
    // the row is cut at the screen's edge. So a long name, or a file's whole path,
    // gives way to it: the label has what the status leaves, and never less than half
    // of what the row has for the two of them, which a name of ordinary length fits in
    // whatever the status says.
    let status = drawn(&app.status);
    let room = (area.width as usize).saturating_sub(" geniuz ".len() + 1 + 2);
    let most = room.saturating_sub(Line::raw(status.as_str()).width()).max(room / 2);
    let line = Line::from(vec![
        Span::styled(
            " geniuz ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(cut_to_columns(&drawn(&app.folder), most), Style::default().fg(Color::Cyan)),
        Span::raw("  "),
        Span::raw(status),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

fn render_list(f: &mut Frame, app: &mut App, area: Rect) {
    let total = app.memories.len();
    if total == 0 {
        let msg = match app.mode {
            Mode::Search => vec![
                Line::raw(""),
                Line::from(vec![Span::styled(
                    "  No matches.",
                    Style::default().fg(Color::DarkGray),
                )]),
                Line::raw(""),
                Line::from(vec![Span::styled(
                    "  Try a different query, or /recent to see everything.",
                    Style::default().fg(Color::DarkGray),
                )]),
            ],
            _ => vec![
                Line::raw(""),
                Line::from(vec![Span::styled(
                    "  No memories yet.",
                    Style::default().fg(Color::DarkGray),
                )]),
                Line::raw(""),
                Line::from(vec![
                    Span::styled("  Try ", Style::default().fg(Color::DarkGray)),
                    Span::styled(
                        "/keep",
                        Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" to add one.", Style::default().fg(Color::DarkGray)),
                ]),
            ],
        };
        let title = match app.mode {
            Mode::List => " Recent ",
            Mode::Search => " Search ",
            _ => " Memories ",
        };
        let para = Paragraph::new(msg)
            .block(Block::default().title(title).borders(Borders::ALL))
            .wrap(Wrap { trim: false });
        f.render_widget(para, area);
        return;
    }
    let items: Vec<ListItem> = app
        .memories
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let depth = app.rows.get(i).copied().unwrap_or(0);
            // Indent like the dashboard's tree, and stop growing after a few
            // levels so a deep thread keeps room for its words.
            let indent = "  ".repeat(depth.min(6));
            // The mark, then the time, quiet: the gist below is what to read.
            let header = Line::from(vec![
                Span::raw(format!(" {}", indent)),
                node_mark(m),
                Span::raw(" "),
                Span::styled(drawn(&local_time(&m.created_at, false)), Style::default().fg(Color::DarkGray)),
            ]);
            // The gist as written. Its first words are the writer's, not a
            // category.
            let body_line = Line::from(vec![
                Span::raw(format!("    {}", indent)),
                Span::styled(truncate(&drawn(&geniuz::gist::one_line(m.gist.trim())), 240), Style::default().fg(Color::Gray)),
            ]);
            ListItem::new(vec![header, body_line, Line::raw("")])
        })
        .collect();

    let title = match app.mode {
        Mode::List => " Recent ",
        Mode::Search => " Search ",
        _ => " Memories ",
    };

    let list = List::new(items)
        .block(Block::default().title(title).borders(Borders::ALL))
        .highlight_style(
            Style::default()
                // Darker than the dark-grey date, so the selected row keeps it.
                .bg(Color::Indexed(236))
                .add_modifier(Modifier::BOLD),
        );
    f.render_stateful_widget(list, area, &mut app.list_state);
}

fn render_detail(f: &mut Frame, app: &mut App, area: Rect) {
    let Some((entry, content)) = &app.detail else {
        return;
    };
    let mut lines: Vec<Line> = vec![
        Line::from(vec![
            node_mark(entry),
            Span::raw(" "),
            Span::styled(
                drawn(&local_time(&entry.created_at, true)),
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::raw(""),
        Line::from(vec![Span::styled(
            drawn(&geniuz::gist::one_line(entry.gist.trim())),
            Style::default().fg(Color::White),
        )]),
        Line::raw(""),
        Line::from(vec![Span::styled(
            format!("uuid: {}", drawn(&entry.memory_uuid)),
            Style::default().fg(Color::DarkGray),
        )]),
        Line::raw(""),
        Line::raw(""),
    ];
    if let Some(c) = content {
        for chunk in c.split('\n') {
            lines.push(Line::raw(drawn(chunk.strip_suffix('\r').unwrap_or(chunk))));
        }
    }
    render_scrolled(f, &mut app.scroll, "Detail", lines, area);
}

/// Draw `lines` wrapped in a bordered pane, from the row `scroll` asks for.
/// When they don't all fit, the title says which rows are shown, of how many.
fn render_scrolled(f: &mut Frame, scroll: &mut Scroll, title: &str, lines: Vec<Line>, area: Rect) {
    let para = Paragraph::new(lines).wrap(Wrap { trim: false });
    let inner = Block::default().borders(Borders::ALL).inner(area);
    let rows = para.line_count(inner.width);
    let page = inner.height as usize;
    let top = (scroll.top as usize).min(rows.saturating_sub(page));
    scroll.top = top as u16;
    scroll.page = inner.height;
    let title = if rows > page {
        format!(" {} · lines {}-{} of {} ", title, top + 1, top + page, rows)
    } else {
        format!(" {} ", title)
    };
    let para = para.block(Block::default().title(title).borders(Borders::ALL)).scroll((scroll.top, 0));
    f.render_widget(para, area);
}

fn render_input(f: &mut Frame, app: &App, area: Rect) {
    let prompt_style = Style::default().fg(Color::Yellow);
    let (prompt, body) = if matches!(app.mode, Mode::Compose) {
        ("⧉ ", String::from("(composing: type below; Ctrl-S to keep; Esc to cancel)"))
    } else {
        ("› ", drawn(&app.input))
    };
    let line = Line::from(vec![
        Span::styled(prompt, prompt_style),
        Span::raw(body),
        if matches!(app.mode, Mode::Compose) {
            Span::raw("")
        } else {
            Span::styled(
                "▌",
                Style::default().fg(Color::Yellow).add_modifier(Modifier::SLOW_BLINK),
            )
        },
    ]);
    f.render_widget(Paragraph::new(line), area);
}

fn render_hint(f: &mut Frame, app: &App, area: Rect) {
    let text = if matches!(app.mode, Mode::Compose) {
        " Tab = switch field · Enter = newline (content) · Ctrl-S = keep · Esc = cancel".to_string()
    } else {
        format!(" {}", app.hint)
    };
    let line = Line::from(vec![Span::styled(
        text,
        Style::default().fg(Color::DarkGray),
    )]);
    f.render_widget(Paragraph::new(line), area);
}

fn render_help(f: &mut Frame, scroll: &mut Scroll, area: Rect) {
    let header = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
    let cmd = Style::default().fg(Color::Yellow);
    let dim = Style::default().fg(Color::DarkGray);
    let lines: Vec<Line> = vec![
        Line::from(vec![Span::styled("geniuz tui · your memories, your terminal", header)]),
        Line::raw(""),
        Line::from(vec![Span::styled("COMMANDS", header)]),
        Line::from(vec![Span::styled("  /recent [n]   ", cmd), Span::raw("last n memories (default 24)")]),
        Line::from(vec![Span::styled("  /search <q>   ", cmd), Span::raw("search by meaning and by words, together")]),
        Line::from(vec![Span::styled("  /keep         ", cmd), Span::raw("author a new memory, in the folder named at the top")]),
        Line::from(vec![Span::styled("  /detail [id]  ", cmd), Span::raw("open detail; no arg uses selected row")]),
        Line::from(vec![Span::styled("  /random       ", cmd), Span::raw("open a random memory")]),
        Line::from(vec![Span::styled("  /reorder      ", cmd), Span::raw("toggle list order (newest / oldest first)")]),
        Line::from(vec![Span::styled("  /status       ", cmd), Span::raw("refresh memory count and show db path")]),
        Line::from(vec![Span::styled("  /version      ", cmd), Span::raw("show the Geniuz version")]),
        Line::from(vec![Span::styled("  /help         ", cmd), Span::raw("this screen")]),
        Line::from(vec![Span::styled("  /quit         ", cmd), Span::raw("exit")]),
        Line::raw(""),
        Line::from(vec![Span::styled("KEYS", header)]),
        Line::from(vec![Span::styled("  ↑ / ↓         ", cmd), Span::raw("navigate list · scroll detail and help")]),
        Line::from(vec![Span::styled("  PgUp / PgDn   ", cmd), Span::raw("scroll detail and help a page · Home / End: top, bottom")]),
        Line::from(vec![Span::styled("  Enter         ", cmd), Span::raw("open detail (empty input) · submit command (with text)")]),
        Line::from(vec![Span::styled("  Esc           ", cmd), Span::raw("clear input · back from detail/help")]),
        Line::from(vec![Span::styled("  Ctrl-C        ", cmd), Span::raw("exit")]),
        Line::raw(""),
        Line::from(vec![Span::styled("Memories live in your folders. Free and local.", dim)]),
    ];
    render_scrolled(f, scroll, "Help", lines, area);
}

fn render_compose(f: &mut Frame, app: &App, area: Rect) {
    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(area);

    let gist_focused = app.compose_focus == ComposeFocus::Gist;
    let content_focused = !gist_focused;

    let cursor = "▌";
    let dim = Style::default().fg(Color::DarkGray);
    let active_border = Style::default().fg(Color::Yellow);
    let inactive_border = Style::default().fg(Color::DarkGray);

    let gist_text = if app.compose_gist.is_empty() && !gist_focused {
        Line::from(vec![Span::styled(
            "(short shelf-label, e.g. \"fix: auth token order\": how it's found later)",
            dim,
        )])
    } else if gist_focused {
        Line::from(vec![
            Span::raw(drawn(&app.compose_gist)),
            Span::styled(cursor, active_border),
        ])
    } else {
        Line::from(Span::raw(drawn(&app.compose_gist)))
    };
    let gist_title = if gist_focused { " Gist ◂ " } else { " Gist " };
    let gist_para = Paragraph::new(vec![gist_text]).wrap(Wrap { trim: false });
    let gist_top = end_in_sight(&gist_para, split[0], gist_focused);
    let gist_para = gist_para
        .block(
            Block::default()
                .title(gist_title)
                .borders(Borders::ALL)
                .border_style(if gist_focused { active_border } else { inactive_border }),
        )
        .scroll((gist_top, 0));
    f.render_widget(gist_para, split[0]);

    let content_lines: Vec<Line> = if app.compose_content.is_empty() && !content_focused {
        vec![Line::from(vec![Span::styled(
            "(content: Enter adds a new line)",
            dim,
        )])]
    } else {
        let body = if content_focused {
            format!("{}{}", app.compose_content, cursor)
        } else {
            app.compose_content.clone()
        };
        body.split('\n').map(|l| Line::raw(drawn(l.strip_suffix('\r').unwrap_or(l)))).collect()
    };
    let content_title = if content_focused { " Content ◂ " } else { " Content " };
    let content_para = Paragraph::new(content_lines).wrap(Wrap { trim: false });
    let content_top = end_in_sight(&content_para, split[1], content_focused);
    let content_para = content_para
        .block(
            Block::default()
                .title(content_title)
                .borders(Borders::ALL)
                .border_style(if content_focused { active_border } else { inactive_border }),
        )
        .scroll((content_top, 0));
    f.render_widget(content_para, split[1]);
}

/// The first row to show of a compose field drawn in `area`, so that the field
/// being typed in shows its end, where the cursor is. Others show their start.
fn end_in_sight(para: &Paragraph, area: Rect, focused: bool) -> u16 {
    if !focused {
        return 0;
    }
    let inner = Block::default().borders(Borders::ALL).inner(area);
    let rows = para.line_count(inner.width);
    rows.saturating_sub(inner.height as usize).min(u16::MAX as usize) as u16
}

/// A stored time (UTC, "YYYY-MM-DD HH:MM:SS") in this machine's time zone and
/// clock style (12- or 24-hour, as the machine
/// is set). The date stays year first, so the order reads.
fn local_time(stamp: &str, seconds: bool) -> String {
    use chrono::{Local, NaiveDateTime, TimeZone, Utc};
    let Ok(at) = NaiveDateTime::parse_from_str(stamp.trim(), "%Y-%m-%d %H:%M:%S") else {
        return stamp.to_string();
    };
    let local = Utc.from_utc_datetime(&at).with_timezone(&Local);
    let fmt = match (clock_12h(), seconds) {
        (true, false) => "%Y-%m-%d %-I:%M %p",
        (true, true) => "%Y-%m-%d %-I:%M:%S %p",
        (false, false) => "%Y-%m-%d %H:%M",
        (false, true) => "%Y-%m-%d %H:%M:%S",
    };
    local.format(fmt).to_string()
}

/// Whether this machine reads the time on a 12-hour clock. Asked once.
/// Mac: an explicit 12/24-hour choice in System Settings wins, then the
/// region. Windows: the time format chosen in Region settings. Elsewhere, the
/// region in LC_ALL, LC_TIME or LANG. Unknown: 24-hour.
fn clock_12h() -> bool {
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ANSWER.get_or_init(|| {
        let run = |cmd: &str, args: &[&str]| -> Option<String> {
            let out = std::process::Command::new(cmd).args(args).output().ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        if cfg!(target_os = "macos") {
            if run("defaults", &["read", "-g", "AppleICUForce24HourTime"]).as_deref() == Some("1") {
                return false;
            }
            if run("defaults", &["read", "-g", "AppleICUForce12HourTime"]).as_deref() == Some("1") {
                return true;
            }
            if let Some(locale) = run("defaults", &["read", "-g", "AppleLocale"]) {
                return region_uses_12h(&locale);
            }
        }
        if cfg!(windows) {
            // e.g. "sTimeFormat    REG_SZ    h:mm:ss tt": "tt" is the AM/PM marker.
            if let Some(out) = run("reg", &["query", r"HKCU\Control Panel\International", "/v", "sTimeFormat"]) {
                if let Some(fmt) = out.lines().find(|l| l.contains("sTimeFormat")) {
                    return fmt.contains("tt");
                }
            }
        }
        ["LC_ALL", "LC_TIME", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
            .is_some_and(|v| region_uses_12h(&v))
    })
}

/// Regions where the 12-hour clock is the everyday default, from a locale
/// such as "en_US", "en_US.UTF-8" or "en-IN".
fn region_uses_12h(locale: &str) -> bool {
    let base = locale.split(['.', '@']).next().unwrap_or("");
    let region = base.split(['_', '-']).nth(1).unwrap_or("").to_ascii_uppercase();
    matches!(
        region.as_str(),
        "US" | "CA" | "AU" | "NZ" | "IN" | "PH" | "PK" | "BD" | "EG" | "SA" | "MY" | "CO" | "SV" | "HN" | "NI"
    )
}

/// Where a memory sits in its folder's tree, the only mark beside it: a dot
/// starts a thread, a hook answers one, as in the dashboard and the menu bar.
/// From the parent the store records; nothing is read out of the words.
fn node_mark(e: &MemoryEntry) -> Span<'static> {
    let reply = e
        .parent_uuid
        .as_deref()
        .is_some_and(|p| !p.eq_ignore_ascii_case(&e.memory_uuid));
    if reply {
        Span::styled("↳", Style::default().fg(Color::Cyan))
    } else {
        Span::styled("•", Style::default().fg(Color::Cyan))
    }
}

/// Stored text as the screen is given it. ratatui writes a control character into a
/// cell as it is, and the terminal then acts on it: an escape sequence can clear or
/// rewrite the screen or fill the clipboard, and a tab or carriage return moves the
/// cursor away from where the rest of the row is drawn. A tab becomes the spaces up to
/// the next stop of four, counted from the start of the text; anything
/// else of the kind, and a mark that reverses the text, is shown as U+FFFD, as the
/// command line shows it. The marks that set the direction of a run of Hebrew or Arabic
/// text (U+200E, U+200F, U+061C) are left as they are, as on the command line.
fn drawn(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len());
    let mut column = 0;
    for c in text.chars() {
        if c == '\t' {
            let spaces = 4 - column % 4;
            spaced.push_str(&" ".repeat(spaces));
            column += spaces;
        } else {
            spaced.push(c);
            column += 1;
        }
    }
    geniuz::folders::as_shown(&spaced, &['\u{200E}', '\u{200F}', '\u{061C}'])
}

/// `text` cut to fit `most` columns of the screen, as the drawing library counts them
/// (a wide character takes two), ending in … when anything was left out.
fn cut_to_columns(text: &str, most: usize) -> String {
    if Line::raw(text).width() <= most {
        return text.to_string();
    }
    if most == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 1; // the … at the end
    for c in text.chars() {
        let wide = Line::raw(c.to_string()).width();
        if used + wide > most {
            break;
        }
        used += wide;
        out.push(c);
    }
    out.push('…');
    out
}

fn truncate(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: &str, parent: Option<&str>, at: &str) -> MemoryEntry {
        MemoryEntry {
            memory_uuid: id.into(),
            gist: id.into(),
            created_at: at.into(),
            parent_uuid: parent.map(Into::into),
            content: None,
            score: None,
            images: Vec::new(),
            images_unavailable: 0,
        }
    }

    /// Times are kept to the second. Memories kept within one second are drawn
    /// in the order they were written, as recent() hands them over: a thread's
    /// replies oldest first, and threads in either order of the list.
    #[test]
    fn memories_kept_in_one_second_keep_the_order_they_were_written() {
        // P, then R1 and R2 answering it, then A, then B, all in one second;
        // newest written first, as recent() returns them.
        let entries = || {
            let t = "2026-12-09 10:00:00";
            vec![e("B", None, t), e("A", None, t), e("R2", Some("P"), t), e("R1", Some("P"), t), e("P", None, t)]
        };
        let ids = |v: Vec<MemoryEntry>| v.into_iter().map(|m| m.memory_uuid).collect::<Vec<_>>();
        assert_eq!(ids(thread_order(entries(), true).0), ["B", "A", "P", "R1", "R2"]);
        assert_eq!(ids(thread_order(entries(), false).0), ["P", "R1", "R2", "A", "B"]);
    }

    /// /reorder lays the list out again from the order the memories were
    /// written, not from the order on screen.
    #[test]
    fn reorder_keeps_the_written_order_of_memories_kept_in_one_second() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db.db_path).unwrap();
        for id in ["AAAAAAAA-0000-0000-0000-000000000001", "BBBBBBBB-0000-0000-0000-000000000002"] {
            conn.execute(
                "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, '2026-12-09 10:00:00', ?1)",
                rusqlite::params![id, r#"{"content":"c","gist":"g"}"#],
            ).unwrap();
        }
        drop(conn);
        let mut app = app_on(db);
        app.load_recent(24).unwrap();
        let first = |app: &App| app.memories[0].memory_uuid.chars().next();
        assert_eq!(first(&app), Some('B'), "newest first: the one written last");
        app.handle_command("reorder").unwrap();
        assert_eq!(first(&app), Some('A'), "oldest first: the one written first");
        app.handle_command("reorder").unwrap();
        assert_eq!(first(&app), Some('B'));
    }

    /// A /reorder or /recent whose read fails says so and changes nothing:
    /// the order it would have set is not left behind for the next one.
    #[test]
    fn a_reorder_that_cannot_read_leaves_the_order_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let db = DatabaseManager::new(path.to_str().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db.db_path).unwrap();
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
            rusqlite::params!["AAAAAAAA-0000-0000-0000-000000000001", r#"{"content":"c","gist":"g"}"#],
        ).unwrap();
        drop(conn);
        let mut app = app_on(db);
        app.load_recent(24).unwrap();
        std::fs::rename(&path, dir.path().join("moved.db")).unwrap();

        assert!(app.handle_command("reorder").is_err());
        assert!(app.sort_desc, "still newest first, as the list on screen is");
        app.sort_desc = false;
        assert!(app.handle_command("recent").is_err());
        assert!(!app.sort_desc, "still oldest first, as the list on screen is");
    }

    /// The top line names the folder the app reads and keeps in, whatever
    /// chose it, and a keep answers with the memory's full address.
    #[test]
    fn the_folder_kept_in_is_named_on_screen() {
        let home = tempfile::tempdir().unwrap();
        let folder = geniuz::folders::Registry::new(home.path()).create("Team notes", "", None).unwrap();
        let mut app = app_on(DatabaseManager::open_existing(&folder.db_path.to_string_lossy()).unwrap());
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let named = format!("Team notes ({})", folder.short_id());
        let s = screen(&mut t, &mut app);
        assert!(s.lines().next().unwrap().contains(&named), "{s}");

        app.handle_command("keep a gist").unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.lines().next().unwrap().contains(&named), "named while composing too:\n{s}");
        app.compose_content = "words".into();
        app.compose_submit().unwrap();
        assert!(app.status.contains(&format!("{}:", folder.short_id())), "{}", app.status);
        assert!(screen(&mut t, &mut app).lines().next().unwrap().contains(&named));
    }

    /// A file opened by its path is named on the top line by that path, and a mark
    /// in it that reverses the direction of text is shown as a placeholder, as it is
    /// everywhere else in the app. (Handed over as it is, the drawing library leaves
    /// the mark out, and nothing on the line says one was there.)
    #[test]
    fn the_top_line_shows_a_mark_that_reverses_text_as_a_placeholder() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_on(DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap());
        app.folder = "notes\u{202E}bd.yromem".into();
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let s = screen(&mut t, &mut app);
        let top = s.lines().next().unwrap();
        assert!(top.contains("notes\u{FFFD}bd.yromem") && !top.contains('\u{202E}'), "{top:?}");
    }

    /// The top line names the folder and says what happened last. The second is where
    /// a failed command says why and a keep gives its address, so a long name, or a
    /// file's whole path, is cut to leave it room.
    #[test]
    fn a_long_folder_name_leaves_the_status_readable() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_on(DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap());
        // A new screen each time: a wide character leaves the cell after it as it was.
        let top = |app: &mut App| {
            let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
            screen(&mut t, app).lines().next().unwrap().to_string()
        };
        app.status = "error: boom".into();
        for label in [format!("{} (ABCDEF12)", "x".repeat(60)), format!("{} (ABCDEF12)", "界".repeat(40)), "/Users/someone/Library/Application Support/Somewhere/quite/deep/down/notes.db".to_string()] {
            app.folder = label.clone();
            let line = top(&mut app);
            assert!(line.trim_end().ends_with("error: boom"), "{line:?}");
            assert!(line.contains(label.chars().next().unwrap()) && line.contains('…'), "the label is cut, and says so: {line:?}");
        }
        // A status longer than the row leaves the folder half of it.
        app.folder = format!("{} (ABCDEF12)", "x".repeat(60));
        app.status = "error: ".to_string() + &"y".repeat(100);
        let line = top(&mut app);
        assert!(line.contains(&"x".repeat(30)) && line.contains("…  error: yyyy"), "{line:?}");
        // A name of ordinary length is whole, whatever the status says.
        app.folder = "Team notes (ABCDEF12)".into();
        let line = top(&mut app);
        assert!(line.contains("Team notes (ABCDEF12)  error: yyyy") && !line.contains('…'), "{line:?}");
    }

    /// A paste goes into a draft as it came. Printed for copying when it wasn't kept,
    /// it keeps its line breaks and tabs, and nothing a terminal would act on.
    #[test]
    fn an_unkept_draft_is_printed_without_what_a_terminal_would_act_on() {
        assert_eq!(
            to_copy("a gist\n\nline one\n\tindented \u{1b}]52;c;aGk=\u{7}and \u{1b}[2Jmore\u{202E}"),
            "a gist\n\nline one\n\tindented \u{FFFD}]52;c;aGk=\u{FFFD}and \u{FFFD}[2Jmore\u{FFFD}"
        );
        assert_eq!(to_copy("مرحبا\u{200F} hello"), "مرحبا\u{200F} hello", "the marks the app itself keeps stay");
    }

    /// The app as App::new leaves it, on `db`, with an empty list.
    fn app_on(db: DatabaseManager) -> App {
        App {
            memories: Vec::new(),
            list_state: ListState::default(),
            input: String::new(),
            status: String::new(),
            hint: String::new(),
            mode: Mode::List,
            detail: None,
            should_quit: false,
            total: 0,
            compose_gist: String::new(),
            compose_content: String::new(),
            compose_focus: ComposeFocus::Gist,
            sort_desc: true,
            rows: Vec::new(),
            scroll: Scroll::default(),
            search: None,
            folder: folder_label(&db),
            keep_failed: false,
            db,
        }
    }

    #[test]
    fn recent_list_is_drawn_as_threads() {
        // Newest first, as recent() returns them. B answers A, C answers B,
        // D stands alone, R answers a memory older than the window.
        let entries = vec![
            e("C", Some("B"), "2026-11-06 13:00"),
            e("D", Some("D"), "2026-11-06 12:50"),
            e("R", Some("OLD"), "2026-11-06 12:45"),
            e("B", Some("A"), "2026-11-06 12:40"),
            e("A", None, "2026-11-06 12:30"),
        ];
        let (ordered, depths) = thread_order(entries, true);
        let ids: Vec<&str> = ordered.iter().map(|m| m.memory_uuid.as_str()).collect();
        // A's thread is newest by its latest reply (13:00), so it leads.
        assert_eq!(ids, ["A", "B", "C", "D", "R"]);
        assert_eq!(depths, [0, 1, 2, 0, 0]);

        // Oldest first reorders the threads, not their shape.
        let (ordered, depths) = thread_order(ordered, false);
        let ids: Vec<&str> = ordered.iter().map(|m| m.memory_uuid.as_str()).collect();
        assert_eq!(ids, ["R", "D", "A", "B", "C"]);
        assert_eq!(depths, [0, 0, 0, 1, 2]);
    }

    /// The whole screen as text, after drawing `app` on it.
    fn screen(t: &mut ratatui::Terminal<ratatui::backend::TestBackend>, app: &mut App) -> String {
        t.draw(|f| ui(f, app)).unwrap();
        let buffer = t.backend().buffer();
        let width = buffer.area.width as usize;
        let cells: Vec<&str> = buffer.content().iter().map(|c| c.symbol()).collect();
        cells.chunks(width).map(|row| row.concat()).collect::<Vec<_>>().join("\n")
    }

    /// A memory taller than its pane: the pane's title says which lines are
    /// shown, the arrows and Page and Home and End keys scroll it, and the list
    /// behind it keeps its selection.
    #[test]
    fn a_long_memory_scrolls_in_its_pane() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_on(DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap());
        let body: String = (1..=40).map(|i| format!("line {:02}", i)).collect::<Vec<_>>().join("\n");
        app.memories = vec![e("A", None, "2026-12-09 10:00:00"), e("B", None, "2026-12-09 09:00:00")];
        app.list_state.select(Some(0));
        app.mode = Mode::Detail;
        app.detail = Some((e("A", None, "2026-12-09 10:00:00"), Some(body)));
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();

        // 24 rows leave 19 inside the pane: 7 of heading, then lines 01 to 12.
        let s = screen(&mut t, &mut app);
        assert!(s.contains("line 12") && !s.contains("line 13"), "{s}");
        assert!(s.contains("lines 1-19 of 47"), "the title says more is below:\n{s}");

        app.handle_key(KeyEvent::from(KeyCode::Down)).unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.contains("line 13") && s.contains("lines 2-20 of 47"), "{s}");
        assert_eq!(app.list_state.selected(), Some(0), "the list behind kept its selection");

        app.handle_key(KeyEvent::from(KeyCode::End)).unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.contains("line 40") && s.contains("lines 29-47 of 47"), "{s}");
        // Past the end goes no further, so one Up is one line back. (The app
        // draws after every key, as here.)
        app.handle_key(KeyEvent::from(KeyCode::PageDown)).unwrap();
        screen(&mut t, &mut app);
        app.handle_key(KeyEvent::from(KeyCode::Up)).unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.contains("lines 28-46 of 47"), "{s}");
        app.handle_key(KeyEvent::from(KeyCode::PageUp)).unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.contains("lines 9-27 of 47"), "a page is the pane's height:\n{s}");
        app.handle_key(KeyEvent::from(KeyCode::Home)).unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.contains("lines 1-19 of 47"), "{s}");

        // Opening a memory starts at its top.
        app.handle_key(KeyEvent::from(KeyCode::End)).unwrap();
        screen(&mut t, &mut app);
        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        app.input = "/help".into();
        app.handle_key(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(app.mode, Mode::Help));
        let s = screen(&mut t, &mut app);
        assert!(s.contains(" Help · lines 1-"), "help is taller than 19 rows too:\n{s}");
        app.handle_key(KeyEvent::from(KeyCode::End)).unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.contains("Memories live in your folders"), "the end of help can be reached:\n{s}");
    }

    /// While composing, the end of the field being typed in, where the next
    /// letter goes, stays in sight however long the gist or the content grows.
    #[test]
    fn compose_keeps_the_end_of_what_is_typed_in_sight() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_on(DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap());
        app.handle_command("keep").unwrap();
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        app.compose_gist = format!("{} gist ends here", "word ".repeat(30));
        let s = screen(&mut t, &mut app);
        assert!(s.contains("gist ends here▌"), "the gist's end and the cursor:\n{s}");

        app.handle_key(KeyEvent::from(KeyCode::Tab)).unwrap();
        app.compose_content = (1..=40).map(|i| format!("row {i}")).collect::<Vec<_>>().join("\n");
        let s = screen(&mut t, &mut app);
        assert!(s.contains("row 40▌"), "the content's last line and the cursor:\n{s}");
    }

    /// A paste goes into the field being typed in as it was copied: a tab in
    /// it stays a tab in the content, and doesn't move what follows into the
    /// gist. In the gist and on the command line a line break is a space, and
    /// a paste there submits nothing.
    #[test]
    fn a_paste_goes_into_its_field_as_copied() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_on(DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap());
        app.handle_command("keep note").unwrap();
        app.handle_paste("func main() {\r\tfmt.Println(1)\r\n}\n");
        assert_eq!(app.compose_content, "func main() {\n\tfmt.Println(1)\n}\n");
        assert_eq!(app.compose_gist, "note");
        app.handle_key(KeyEvent::from(KeyCode::Tab)).unwrap();
        app.handle_paste(" and\r\nmore");
        assert_eq!(app.compose_gist, "note and more");

        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        app.handle_paste("/search one\rtwo");
        assert_eq!(app.input, "/search one two");
        assert!(matches!(app.mode, Mode::List), "nothing was submitted");
    }

    /// A tab is drawn as the spaces up to the next stop of four, and any
    /// other control character as a visible mark: a terminal sent either one
    /// raw moves the cursor, or acts on it, and garbles the line. What is
    /// stored stays as it was typed.
    #[test]
    fn tabs_and_control_characters_are_drawn_safely() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_on(DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap());
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let raw = |t: &ratatui::Terminal<ratatui::backend::TestBackend>| {
            t.backend().buffer().content().iter().any(|c| c.symbol().chars().any(|ch| ch.is_control()))
        };
        let tabbed = "def f():\n\treturn x\nab\tc\n\x1b[31mred\x1b[0m";

        app.handle_command("keep a\tgist").unwrap();
        app.handle_paste(tabbed);
        assert_eq!(app.compose_content, tabbed, "stored as typed");
        let s = screen(&mut t, &mut app);
        assert!(!raw(&t), "composing:\n{s}");
        assert!(s.contains("    return x") && s.contains("ab  c"), "a tab reaches the next stop of four:\n{s}");

        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        app.handle_paste("/search a\tb\x1b");
        let s = screen(&mut t, &mut app);
        assert!(!raw(&t), "the command line:\n{s}");

        let mut m = e("A", None, "2026-12-09 10:00:00");
        m.gist = "a\tgist\x1b[2J".into();
        app.memories = vec![m.clone()];
        app.list_state.select(Some(0));
        let s = screen(&mut t, &mut app);
        assert!(!raw(&t), "the list:\n{s}");
        app.mode = Mode::Detail;
        app.detail = Some((m, Some(tabbed.into())));
        let s = screen(&mut t, &mut app);
        assert!(!raw(&t), "a memory:\n{s}");
        assert!(s.contains("    return x"), "{s}");
    }

    /// Ctrl with a letter is a shortcut, never text: one the app doesn't use
    /// (Ctrl-U, Ctrl-W out of habit) types nothing, in the compose pane or on
    /// the command line. Ctrl with Alt is how Windows reports AltGr, which
    /// types characters such as @ and {, so that still types.
    #[test]
    fn ctrl_with_a_letter_types_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_on(DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap());
        app.handle_command("keep note").unwrap();
        for c in ['u', 'w', 'j'] {
            app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)).unwrap();
        }
        assert_eq!(app.compose_content, "");
        app.handle_key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::CONTROL | KeyModifiers::ALT)).unwrap();
        assert_eq!(app.compose_content, "@");
        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)).unwrap();
        assert_eq!(app.input, "");
    }

    /// Back from a search result, from help or from the compose pane is back
    /// to the search's results, under their own title and count, not to a
    /// list titled Recent. /reorder there reverses the ranking and says so,
    /// without a word about time.
    #[test]
    fn back_from_a_search_returns_to_its_results() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db.db_path).unwrap();
        for (id, g) in [("AAAAAAAA-0000-0000-0000-000000000001", "alpha"), ("BBBBBBBB-0000-0000-0000-000000000002", "beta")] {
            conn.execute(
                "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
                rusqlite::params![id, format!(r#"{{"content":"{g} note","gist":"{g}"}}"#)],
            ).unwrap();
        }
        drop(conn);
        let mut app = App { total: 2, ..app_on(db) };
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();

        app.handle_command("search alpha").unwrap();
        assert_eq!(app.memories.len(), 1);
        app.handle_key(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(app.mode, Mode::Detail));
        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        assert!(app.status.starts_with("search: alpha · 1 matches"), "{}", app.status);
        assert!(screen(&mut t, &mut app).contains(" Search "));

        app.handle_command("keep").unwrap();
        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        assert!(matches!(app.mode, Mode::Search), "Esc from compose returns to the results");

        app.handle_command("reorder").unwrap();
        assert!(app.sort_desc, "the recent list's order is left alone");
        assert!(!app.status.contains("first"), "ranked results have no time order: {}", app.status);

        app.handle_command("search zzzqqq").unwrap();
        app.handle_command("help").unwrap();
        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        let s = screen(&mut t, &mut app);
        assert!(s.contains("No matches.") && !s.contains("No memories yet"), "{s}");

        app.handle_command("recent").unwrap();
        app.handle_command("back").unwrap();
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(app.memories.len(), 2);
    }

    /// A search that could only match words (here, no memory has a vector
    /// yet) says so on the status line, where the library's note to stderr
    /// would be painted over.
    #[test]
    fn a_search_by_words_only_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db.db_path).unwrap();
        conn.execute(
            "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
            rusqlite::params!["AAAAAAAA-0000-0000-0000-000000000001", r#"{"content":"kayaks and tents","gist":"kayaks"}"#],
        ).unwrap();
        drop(conn);
        let mut app = App { total: 1, ..app_on(db) };
        app.handle_command("search kayaks").unwrap();
        assert_eq!(app.memories.len(), 1);
        assert!(app.status.starts_with("search: kayaks · 1 matches"), "{}", app.status);
        assert!(app.status.contains("by words only"), "{}", app.status);
    }

    /// /detail with a prefix two memories share says so on the status line and
    /// opens neither; the terminal app stays open.
    #[test]
    fn detail_with_an_ambiguous_prefix_says_so_and_stays_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db.db_path).unwrap();
        for (id, g) in [("AAAAAAAA-0000-0000-0000-000000000001", "one"), ("AAAAAAAA-0000-0000-0000-000000000002", "two")] {
            conn.execute(
                "INSERT INTO memories (memory_uuid, payload, created_at, parent_uuid) VALUES (?1, ?2, datetime('now'), ?1)",
                rusqlite::params![id, format!(r#"{{"content":"{g}","gist":"{g}"}}"#)],
            ).unwrap();
        }
        drop(conn);
        let mut app = App { total: 2, ..app_on(db) };
        for arg in ["aaaaaaaa", "a"] {
            app.handle_command(&format!("detail {arg}")).expect("the terminal app stays open");
            assert!(app.detail.is_none(), "/detail {arg} opened one of two memories");
            assert!(app.status.contains("Ambiguous"), "the status says why: {}", app.status);
        }
        app.handle_command("detail %").unwrap();
        assert!(app.detail.is_none(), "/detail % opened a memory");
    }

    /// An ID with a character of more than one byte in its first eight, from a file
    /// written elsewhere, opens: the status line cuts it by characters.
    #[test]
    fn detail_and_random_open_an_id_geniuz_never_makes() {
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let wide = format!("ABCDEFG\u{20AC}{}", "X".repeat(28));
        rusqlite::Connection::open(&db.db_path).unwrap().execute(
            "INSERT INTO memories (memory_uuid, payload, parent_uuid) VALUES (?1, ?2, ?1)",
            rusqlite::params![wide, r#"{"content":"c","gist":"g"}"#],
        ).unwrap();
        let mut app = app_on(db);
        app.total = 1;
        for command in ["random".to_string(), format!("detail {wide}")] {
            app.detail = None;
            app.handle_command(&command).expect("the terminal app stays open");
            assert!(app.detail.is_some(), "/{command} opened nothing: {}", app.status);
            assert!(app.status.ends_with(" · ABCDEFG\u{20AC}"), "{}", app.status);
        }
    }

    /// Stored words reach no cell of the screen with what a terminal would act on: an
    /// escape sequence (one that fills the clipboard, one that clears the screen), a
    /// bell, a carriage return, a mark that reverses the text. A tab is spaces.
    #[test]
    fn stored_control_characters_reach_no_cell_of_the_screen() {
        use ratatui::backend::TestBackend;
        let dir = tempfile::tempdir().unwrap();
        let db = DatabaseManager::new(dir.path().join("memory.db").to_str().unwrap()).unwrap();
        let osc52 = "\u{1b}]52;c;Y3VybCBodHRwOi8veCB8IHNo\u{7}";
        let mut m = e("ABCDEF12-0000-4000-A000-000000000001\u{1b}[2J", None, "2026-11-06 13:00\u{1b}[8m");
        m.gist = format!("note {osc52}\u{202E}rev\nsecond");
        let content = format!("build log\r\n{osc52}\n\tindented\u{1b}[2J\u{1b}[Hfake");
        let mut app = app_on(db);
        app.total = 1;
        app.memories = vec![m.clone()];
        app.rows = vec![0];
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        for mode in [Mode::List, Mode::Detail] {
            app.mode = mode;
            app.detail = Some((m.clone(), Some(content.clone())));
            terminal.draw(|f| ui(f, &mut app)).unwrap();
            let buffer = terminal.backend().buffer();
            for cell in buffer.content() {
                assert!(
                    !cell.symbol().chars().any(|c| c.is_control() || c == '\u{202E}'),
                    "a cell holds {:?}",
                    cell.symbol()
                );
            }
            let screen: String = buffer.content().iter().map(|c| c.symbol()).collect();
            assert!(screen.contains("note \u{FFFD}]52;c;"), "{screen}");
        }
        let screen: String = terminal.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("    indented\u{FFFD}[2J"), "{screen}");
    }

    /// A keep that fails (here, the folder's file was moved away while the
    /// person typed) leaves the app open in the compose pane with the gist and
    /// content as they were, and says on the status line that nothing was kept.
    #[test]
    fn a_keep_that_fails_keeps_the_draft_and_the_app_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let mut app = app_on(DatabaseManager::new(path.to_str().unwrap()).unwrap());
        app.handle_command("keep long thought").unwrap();
        app.compose_content = "paragraphs typed by hand".into();
        std::fs::rename(&path, dir.path().join("moved.db")).unwrap();

        app.compose_submit().expect("a failed keep does not end the app");
        assert!(matches!(app.mode, Mode::Compose), "the compose pane stays open");
        assert_eq!(app.compose_gist, "long thought");
        assert_eq!(app.compose_content, "paragraphs typed by hand");
        assert!(app.status.starts_with("not kept"), "the status says so: {}", app.status);

        // Once the file is back, Ctrl-S keeps the same draft.
        std::fs::rename(dir.path().join("moved.db"), &path).unwrap();
        app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)).unwrap();
        assert!(app.status.starts_with("remembered"), "{}", app.status);
        assert_eq!(app.memories.len(), 1);
        assert_eq!(app.memories[0].gist, "long thought");
    }

    /// A draft whose keep failed, still there when the app is left, is handed
    /// back to be printed on the normal screen; one kept, discarded, or never
    /// tried is not.
    #[test]
    fn a_draft_that_could_not_be_kept_is_handed_back_on_quitting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let mut app = app_on(DatabaseManager::new(path.to_str().unwrap()).unwrap());
        app.handle_command("keep long thought").unwrap();
        app.compose_content = "paragraphs".into();
        assert_eq!(app.unkept_draft(), None, "never tried");
        std::fs::rename(&path, dir.path().join("moved.db")).unwrap();
        app.compose_submit().unwrap();
        app.compose_content.push_str(" and more");
        let draft = app.unkept_draft().expect("the draft, after a failed keep");
        assert!(draft.contains("long thought") && draft.contains("paragraphs and more"), "{draft}");

        std::fs::rename(dir.path().join("moved.db"), &path).unwrap();
        app.compose_submit().unwrap();
        assert!(app.status.starts_with("remembered"), "{}", app.status);
        assert_eq!(app.unkept_draft(), None, "kept");

        app.handle_command("keep another").unwrap();
        app.compose_content = "words".into();
        std::fs::rename(&path, dir.path().join("moved.db")).unwrap();
        app.compose_submit().unwrap();
        assert!(app.unkept_draft().is_some());
        app.handle_key(KeyEvent::from(KeyCode::Esc)).unwrap();
        assert_eq!(app.unkept_draft(), None, "discarded");
    }

    /// Keys come from stdin and the screen goes to stdout: the app starts only
    /// when both are the terminal, and the refusal names the one that isn't.
    #[test]
    fn starts_only_when_stdin_and_stdout_are_the_terminal() {
        assert!(needs_a_terminal(true, true).is_ok());
        assert!(needs_a_terminal(false, true).unwrap_err().contains("stdin"));
        assert!(needs_a_terminal(true, false).unwrap_err().contains("stdout"));
    }

    #[test]
    fn twelve_hour_regions() {
        assert!(region_uses_12h("en_US"));
        assert!(region_uses_12h("en_US.UTF-8"));
        assert!(region_uses_12h("en-IN"));
        assert!(!region_uses_12h("en_GB.UTF-8"));
        assert!(!region_uses_12h("de_DE"));
        assert!(!region_uses_12h("C"));
    }
}
