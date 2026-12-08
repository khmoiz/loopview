//! Screen state and key handling. Pure: no terminal and no file access except `reload`.
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::actions::{self, Decision, Job, Load, Pending};
use crate::data::{self, Card, CardState, Flow, FlowCard, Metrics, Queue};
use crate::pins;
use crate::session_source;

/// Number of tabs. Keys 1 to 9 and 0 jump to them; S jumps to Sessions, shown only with transcript data.
pub const PAGES: usize = 11;

/// Seconds the footer shows "reloaded HH:MM:SS" after a reload.
pub const RELOAD_SHOWN_SECS: i64 = 3;

/// Ends the footer hint for a key with no action. The hint reads `<key>: no action here; ? lists keys`.
const UNKNOWN_KEY_TAIL: &str = "; ? lists keys";

/// The name of a key in the footer hint. None for keys with no name (modifiers, media keys, F keys).
fn key_label(code: KeyCode) -> Option<String> {
    Some(match code {
        KeyCode::Char(' ') => "space".to_string(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Left => "left".to_string(),
        KeyCode::Right => "right".to_string(),
        KeyCode::Home => "home".to_string(),
        KeyCode::End => "end".to_string(),
        KeyCode::PageUp => "pgup".to_string(),
        KeyCode::PageDown => "pgdn".to_string(),
        KeyCode::Delete => "del".to_string(),
        KeyCode::Insert => "ins".to_string(),
        _ => return None,
    })
}

/// Epoch seconds now.
fn wall_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Flow,
    Health,
    Cards,
    Roles,
    Failures,
    Tokens,
    Resumes,
    Applications,
    Models,
    Queue,
    Sessions,
}

impl Page {
    pub const ALL: [Page; PAGES] = [
        Page::Flow,
        Page::Health,
        Page::Cards,
        Page::Roles,
        Page::Failures,
        Page::Tokens,
        Page::Resumes,
        Page::Applications,
        Page::Models,
        Page::Queue,
        Page::Sessions,
    ];

    pub fn index(self) -> usize {
        Page::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    /// The job-hunter pages: shown only with `--jobhunter`.
    pub fn is_job_page(self) -> bool {
        matches!(self, Page::Resumes | Page::Applications)
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Flow => "1 Flow",
            Page::Health => "2 Health",
            Page::Cards => "3 Cards",
            Page::Roles => "4 Roles",
            Page::Failures => "5 Fails",
            Page::Tokens => "6 Tokens",
            Page::Resumes => "7 CVs",
            Page::Applications => "8 Apps",
            Page::Models => "9 Models",
            Page::Queue => "0 Queue",
            Page::Sessions => "S Sessions",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Worst,
    Id,
}

/// Sessions list order. `s` cycles it on the Sessions page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionSort {
    Newest,
    Peak,
    Errors,
    Turns,
}

impl SessionSort {
    pub fn next(self) -> Self {
        match self {
            Self::Newest => Self::Peak,
            Self::Peak => Self::Errors,
            Self::Errors => Self::Turns,
            Self::Turns => Self::Newest,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Newest => "newest",
            Self::Peak => "peak prompt",
            Self::Errors => "tool errors",
            Self::Turns => "turns",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    State(CardState),
    Actor(String),
}

impl Filter {
    pub fn label(&self) -> String {
        match self {
            Filter::All => "all".to_string(),
            Filter::State(s) => s.word().to_string(),
            Filter::Actor(a) => format!("role {a}"),
        }
    }

    fn matches(&self, c: &Card) -> bool {
        match self {
            Filter::All => true,
            Filter::State(s) => c.state() == *s,
            Filter::Actor(a) => c.executor.as_deref() == Some(a) || c.reviewers.contains(a),
        }
    }
}

/// What Enter opens on the current page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Card(String),
    Actor(String),
    Job(String),
    Session(String),
    /// A request row in the open session; Enter does nothing on it.
    Request(usize),
}

pub struct App {
    pub metrics: Metrics,
    pub path: PathBuf,
    pub board: String,
    pub page: Page,
    /// The screen clock (epoch seconds), set by `set_clock` each frame. The data age in the header counts from it.
    pub now: i64,
    pub show_help: bool,
    /// Cards: the Selected card pane is drawn. `i` hides and shows it, so the list gets the body.
    pub cards_detail: bool,
    pub quit: bool,
    pub sort: Sort,
    pub session_sort: SessionSort,
    pub filter_idx: usize,
    /// Text filter from `--filter`: whitespace-separated terms, a row matches when any term matches.
    /// Empty means no text filter. Backspace and Esc clear it.
    pub text: String,
    pub status: Option<String>,
    /// When the footer's "reloaded HH:MM:SS" was set. `set_clock` clears it after RELOAD_SHOWN_SECS.
    pub reloaded_at: Option<i64>,
    /// The loop flow file (runs/loop/flow/<board>.json), its last good read, and the last read error.
    pub flow_path: PathBuf,
    pub flow: Option<Flow>,
    pub flow_error: Option<String>,
    /// The queue file (runs/loop/live/queue.json), its last read, and the last read error.
    pub queue_path: PathBuf,
    pub queue: Option<Queue>,
    pub queue_error: Option<String>,
    /// Where reload errors are appended, one line each (data::log_file by default).
    pub log_path: PathBuf,
    seen_queue: Option<SystemTime>,
    /// The session sources (Claude Code, Codex, Hermes). None for demo and for a metrics file alone.
    pub session_source: Option<session_source::Source>,
    /// The stamp of the sources at their last read. A new stamp means `refresh_changed` reads them again.
    pub seen_sources: u64,
    /// Epoch seconds of the last session read: start, `r`, or a source change. The header shows its clock.
    pub sessions_read: Option<i64>,
    /// Modification time of each file at its last read, so `refresh_changed` sees a new write.
    seen_metrics: Option<SystemTime>,
    seen_flow: Option<SystemTime>,
    /// Index into `group_options()`. 0 shows every group.
    pub group_idx: usize,
    /// Flow page: the selected card (index in the table order), whether the done list is shown, and
    /// the first table line on screen. The top is set by the renderer, which only reads the app.
    pub flow_sel: usize,
    pub flow_done: bool,
    pub flow_top: Cell<usize>,
    /// Counts idle ticks. The pulse on the Flow wire moves one cell per tick.
    pub tick: u64,
    /// Counts the reloads that re-read data. The main loop clears the terminal after one: the diff
    /// renderer would otherwise keep its stale buffer.
    pub reloads: u64,
    /// The actions config: Off without a file, Loaded when it parses, Invalid with the message to show.
    pub actions: Load,
    /// The action waiting for the confirm overlay, if any. While set, every key goes to it.
    pub pending: Option<Pending>,
    /// Card id to the last action and its result (e.g. `nudge exit 0`). Cleared on the next reload.
    pub runs: BTreeMap<String, String>,
    /// The action running on a background thread, if any. Its result lands in `runs` when it ends.
    pub job: Option<Job>,
    /// Where action runs are logged (actions::log_path by default).
    pub actions_log: PathBuf,
    sel: [usize; PAGES],
    /// Each entry: the page left, its selected row, the jump state on that page, and the Cards filter. Backspace and Esc restore all four.
    history: Vec<(Page, usize, Option<Page>, usize)>,
    /// The page the last jump opened. Esc goes back only while the user is still on it. A Tab, a page key or Backspace ends it.
    jump: Option<Page>,
    /// The session whose requests the Sessions page shows; None shows the session list.
    pub session: Option<String>,
    /// Local UTC offset in seconds for every human-facing time. 0 is UTC; main sets the real one.
    pub utc_offset: i64,
    /// `--jobhunter`: shows the job-hunter pages (CVs, Apps) and the job fields. Off by default.
    pub jobhunter: bool,
    /// The local zone's short name (`EST`), shown once next to the header time. `UTC` until main sets it.
    pub zone: String,
    /// Pinned session ids. They sort first in the Sessions list. Demo keeps them in memory only.
    pub pins: BTreeSet<String>,
    /// Where the pins are saved (`pins::path` by default). None for demo: nothing is written.
    pub pins_path: Option<PathBuf>,
    /// The pins file exists but cannot be used. `p` then changes nothing and never overwrites the file.
    pub pins_unreadable: bool,
}

impl App {
    pub fn new(metrics: Metrics, path: PathBuf, board: String, now: i64) -> App {
        // Demo shows invented data: it reads no pins file and writes none.
        let (pins, pins_path, pin_warning, pins_unreadable) = if board == "demo" {
            (BTreeSet::new(), None, None, false)
        } else {
            let file = pins::path();
            let loaded = pins::load(&file);
            (loaded.ids, Some(file), loaded.warning, loaded.unreadable)
        };
        App {
            pins,
            pins_path,
            pins_unreadable,
            status: pin_warning,
            seen_metrics: data::mtime(&path),
            seen_flow: None,
            session_source: None,
            seen_sources: 0,
            sessions_read: (!metrics.sessions.is_empty()).then_some(now),
            reloaded_at: None,
            metrics,
            path,
            flow_path: data::flow_file(&board),
            board,
            page: Page::Flow,
            now,
            show_help: false,
            cards_detail: true,
            quit: false,
            sort: Sort::Worst,
            session_sort: SessionSort::Newest,
            filter_idx: 0,
            text: String::new(),
            flow: None,
            flow_error: None,
            queue_path: data::queue_file(),
            queue: None,
            queue_error: None,
            log_path: data::log_file(),
            reloads: 0,
            actions: Load::Off,
            pending: None,
            runs: BTreeMap::new(),
            job: None,
            actions_log: actions::log_path(),
            seen_queue: None,
            group_idx: 0,
            flow_sel: 0,
            flow_done: false,
            flow_top: Cell::new(0),
            tick: 0,
            sel: [0; PAGES],
            history: Vec::new(),
            jump: None,
            session: None,
            utc_offset: 0,
            jobhunter: false,
            zone: "UTC".to_string(),
        }
    }

    /// All groups on the Flow page: None is every group, then one entry per group.
    pub fn group_options(&self) -> Vec<Option<String>> {
        let mut out = vec![None];
        if let Some(f) = &self.flow {
            out.extend(f.groups().into_iter().map(Some));
        }
        out
    }

    /// The group the Flow page shows. None is every group.
    pub fn group(&self) -> Option<String> {
        let opts = self.group_options();
        opts[self.group_idx % opts.len()].clone()
    }

    /// The tabs shown. A page with no data in the loaded inputs is hidden (Sessions, CVs, Apps).
    pub fn pages(&self) -> Vec<Page> {
        Page::ALL.into_iter().filter(|p| self.has_data(*p)).collect()
    }

    /// True when the loaded inputs hold data for the page. Core pages always show their own empty state.
    pub fn has_data(&self, page: Page) -> bool {
        let some =
            |name: &str| self.metrics.area(name).and_then(serde_json::Value::as_object).is_some_and(|o| !o.is_empty());
        match page {
            Page::Sessions => !self.metrics.sessions.is_empty(),
            Page::Resumes => self.jobhunter && some("resume"),
            Page::Applications => {
                self.jobhunter && ["fill", "apply", "account", "mail", "captcha"].iter().any(|n| some(n))
            }
            _ => true,
        }
    }

    /// Reads the metrics file. A failed read keeps the last good metrics and logs the error (not shown on the screen).
    /// An empty path is ingest-only (`--claude-code` alone): there is no file to read.
    fn read_metrics(&mut self) -> bool {
        if self.path.as_os_str().is_empty() {
            return false;
        }
        self.seen_metrics = data::mtime(&self.path);
        match data::load(&self.path) {
            Ok(mut m) => {
                m.sessions = std::mem::take(&mut self.metrics.sessions);
                m.rate_limits = std::mem::take(&mut self.metrics.rate_limits);
                self.metrics = m;
                true
            }
            Err(e) => {
                self.log_error(&e);
                false
            }
        }
    }

    /// Appends a reload error to the log file. The screen keeps the last good data.
    fn log_error(&self, msg: &str) {
        data::append_log(&self.log_path, self.now, msg);
    }

    /// Reads the flow file. A failed read keeps the last good flow and records the error.
    pub fn reload_flow(&mut self) {
        self.seen_flow = data::mtime(&self.flow_path);
        match data::load_flow(&self.flow_path) {
            Ok(f) => {
                self.flow = Some(f);
                self.flow_error = None;
            }
            Err(e) => {
                self.log_error(&e);
                self.flow_error = Some(e);
            }
        }
    }

    /// Reads the queue file. A failed read drops the old queue, so the page never shows stale counts.
    pub fn reload_queue(&mut self) {
        self.seen_queue = data::mtime(&self.queue_path);
        match data::load_queue(&self.queue_path) {
            Ok(q) => {
                self.queue = Some(q);
                self.queue_error = None;
            }
            Err(e) => {
                self.log_error(&e);
                self.queue = None;
                self.queue_error = Some(e);
            }
        }
    }

    /// The footer's "reloaded HH:MM:SS", in the local clock like every other human time.
    fn mark_reloaded(&mut self) {
        let clock = crate::claude::hms(Some(self.now), self.utc_offset);
        self.status = Some(format!("reloaded {clock}"));
        self.reloaded_at = Some(self.now);
    }

    /// Reads metrics, flow and queue files whose modification time changed since their last read.
    /// True when one was read. The screen then shows the reload time.
    pub fn refresh_changed(&mut self) -> bool {
        let metrics_changed = data::mtime(&self.path) != self.seen_metrics;
        let flow_changed = data::mtime(&self.flow_path) != self.seen_flow;
        let queue_changed = data::mtime(&self.queue_path) != self.seen_queue;
        let sessions_changed = self.session_source.as_ref().is_some_and(|s| (s.stamp)() != self.seen_sources);
        // Every check stamps the checked time, so an idle source does not look stale. The change is not needed for it.
        if self.session_source.is_some() {
            self.sessions_read = Some(wall_now());
        }
        if !metrics_changed && !flow_changed && !queue_changed && !sessions_changed {
            return false;
        }
        self.reloads += 1;
        if metrics_changed || flow_changed || queue_changed {
            self.runs.clear();
        }
        let metrics_ok = !metrics_changed || self.read_metrics();
        if flow_changed {
            self.reload_flow();
        }
        if queue_changed {
            self.reload_queue();
        }
        if sessions_changed {
            self.reload_sessions();
        }
        self.settle_page();
        if metrics_ok {
            self.mark_reloaded();
        }
        true
    }

    /// Reads the session sources again (the `r` key and a source change). The selected session stays selected
    /// when it is still listed. A failed read is not possible: the readers keep the last good state per file.
    pub fn reload_sessions(&mut self) {
        if self.session_source.is_none() {
            return;
        }
        let si = Page::Sessions.index();
        let kept =
            if self.session.is_none() { self.visible_sessions().get(self.sel[si]).map(|s| s.id.clone()) } else { None };
        let Some(src) = self.session_source.as_mut() else { return };
        self.seen_sources = (src.stamp)();
        let (sessions, rates) = (src.read)();
        self.metrics.sessions = sessions;
        self.metrics.rate_limits = rates;
        self.sessions_read = Some(wall_now());
        if let Some(id) = kept {
            if let Some(i) = self.visible_sessions().iter().position(|s| s.id == id) {
                self.sel[si] = i;
            }
        }
    }

    /// Sets the screen clock and clears the footer's reload time once it is RELOAD_SHOWN_SECS old.
    pub fn set_clock(&mut self, now: i64) {
        self.now = now;
        if self.reloaded_at.is_some_and(|at| now - at >= RELOAD_SHOWN_SECS) {
            self.reloaded_at = None;
            if self.status.as_deref().is_some_and(|s| s.starts_with("reloaded ")) {
                self.status = None;
            }
        }
    }

    pub fn tick(&mut self) {
        self.tick = self.tick.wrapping_add(1);
    }

    /// All filters in the order `f` cycles through them.
    pub fn filter_options(&self) -> Vec<Filter> {
        let mut out = vec![
            Filter::All,
            Filter::State(CardState::Red),
            Filter::State(CardState::Amber),
            Filter::State(CardState::Green),
            Filter::State(CardState::Open),
        ];
        let mut names: Vec<String> =
            self.metrics.executors.iter().chain(self.metrics.reviewers.iter()).map(|a| a.name.clone()).collect();
        names.sort();
        names.dedup();
        out.extend(names.into_iter().map(Filter::Actor));
        out
    }

    pub fn filter(&self) -> Filter {
        let opts = self.filter_options();
        opts[self.filter_idx % opts.len()].clone()
    }

    /// True when no text filter is set, or any of its terms is part of one of `fields` (case-insensitive).
    fn text_hit(&self, fields: &[&str]) -> bool {
        let terms: Vec<String> = self.text.split_whitespace().map(str::to_lowercase).collect();
        terms.is_empty() || terms.iter().any(|t| fields.iter().any(|f| f.to_lowercase().contains(t.as_str())))
    }

    fn card_text(&self, c: &Card) -> bool {
        let mut fields = vec![
            c.id.as_str(),
            c.code.as_deref().unwrap_or(""),
            c.title.as_deref().unwrap_or(""),
            c.executor.as_deref().unwrap_or(""),
        ];
        fields.extend(c.reviewers.iter().map(String::as_str));
        self.text_hit(&fields)
    }

    /// Flow rows the text filter keeps: card id, code, title, profile and model.
    pub fn flow_text(&self, c: &FlowCard) -> bool {
        self.text_hit(&[
            c.card.as_str(),
            c.code.as_str(),
            c.title.as_str(),
            c.profile.as_deref().unwrap_or(""),
            c.served_model.as_deref().unwrap_or(""),
        ])
    }

    pub fn visible_cards(&self) -> Vec<&Card> {
        let f = self.filter();
        let mut v: Vec<&Card> = self.metrics.cards.iter().filter(|c| f.matches(c) && self.card_text(c)).collect();
        match self.sort {
            Sort::Worst => v.sort_by(|a, b| (a.state().rank(), &a.id).cmp(&(b.state().rank(), &b.id))),
            Sort::Id => v.sort_by(|a, b| a.id.cmp(&b.id)),
        }
        v
    }

    /// Rows that Enter can open on the current page, in display order.
    pub fn selectable(&self) -> Vec<Target> {
        match self.page {
            Page::Cards => self.visible_cards().iter().map(|c| Target::Card(c.id.clone())).collect(),
            Page::Roles => self
                .metrics
                .executors
                .iter()
                .chain(self.metrics.reviewers.iter())
                .map(|a| Target::Actor(a.name.clone()))
                .collect(),
            Page::Failures => self
                .metrics
                .cards
                .iter()
                .filter(|c| c.escalations > 0 || c.done_without_ack == Some(true))
                .map(|c| Target::Card(c.id.clone()))
                .collect(),
            Page::Tokens => self
                .metrics
                .top_rows("top_cards")
                .into_iter()
                .map(|(id, _, _)| Target::Card(id))
                .chain(self.top_jobs().into_iter().map(|(id, _, _)| Target::Job(id)))
                .collect(),
            Page::Sessions => match self.open_session() {
                Some(s) => (0..s.requests.len()).map(Target::Request).collect(),
                None => self.visible_sessions().iter().map(|s| Target::Session(s.id.clone())).collect(),
            },
            _ => Vec::new(),
        }
    }

    /// The session list in the order `s` picked. Ties keep the newest-first read order.
    pub fn visible_sessions(&self) -> Vec<&crate::claude::Session> {
        let mut v: Vec<&crate::claude::Session> = self.metrics.sessions.iter().collect();
        match self.session_sort {
            SessionSort::Newest => v.sort_by_key(|s| std::cmp::Reverse(s.last_record)),
            SessionSort::Peak => v.sort_by_key(|s| std::cmp::Reverse(s.peak_prompt_tokens)),
            SessionSort::Errors => v.sort_by_key(|s| std::cmp::Reverse(s.tool_errors)),
            SessionSort::Turns => v.sort_by_key(|s| std::cmp::Reverse(s.turns)),
        }
        // Pinned sessions first. The sort is stable, so each group keeps the order chosen above.
        v.sort_by_key(|s| !self.is_pinned(&s.id));
        // Children follow their parent, so the list reads as a tree; the sort holds inside each level.
        crate::claude::nest(&v).into_iter().map(|(s, _)| s).collect()
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pins.contains(id)
    }

    /// Pins or unpins the selected session, then saves the pins. The selection stays on the same session.
    fn toggle_pin(&mut self) {
        // A pins file that cannot be read is left as it is: nothing changes and nothing is written.
        if self.pins_unreadable {
            self.status = Some("pins file unreadable; fix or delete it".to_string());
            return;
        }
        let si = Page::Sessions.index();
        let Some(id) = self.visible_sessions().get(self.sel[si]).map(|s| s.id.clone()) else { return };
        let pinned = if self.pins.remove(&id) {
            false
        } else {
            self.pins.insert(id.clone());
            true
        };
        // Every press sets the footer to its own result, so an older message never stays.
        self.status = Some(match self.pins_path.clone() {
            Some(file) => match pins::save(&file, &self.pins) {
                Ok(()) if pinned => format!("pinned {id}"),
                Ok(()) => format!("unpinned {id}"),
                Err(e) => format!("pins: cannot save: {e}"),
            },
            None if pinned => format!("pinned {id}"),
            None => format!("unpinned {id}"),
        });
        if let Some(i) = self.visible_sessions().iter().position(|s| s.id == id) {
            self.sel[si] = i;
        }
    }

    /// The session the detail view shows, if one is open and still loaded.
    pub fn open_session(&self) -> Option<&crate::claude::Session> {
        let id = self.session.as_deref()?;
        self.metrics.sessions.iter().find(|s| s.id == id)
    }

    /// The selected row on this page, kept inside the list.
    pub fn selected(&self) -> usize {
        self.sel[self.page.index()].min(self.selectable().len().saturating_sub(1))
    }

    /// The `r` key: reads metrics, flow, queue and session files whether or not they changed.
    pub fn reload(&mut self) {
        self.reloads += 1;
        self.runs.clear();
        let metrics_ok = self.read_metrics();
        self.reload_flow();
        self.reload_queue();
        self.reload_sessions();
        self.settle_page();
        if metrics_ok {
            self.mark_reloaded();
        }
    }

    /// Flow rows the selection can reach: the open cards of the lane, plus the done cards when the
    /// done list is shown. Same rows and order as the Flow page draws.
    pub fn flow_rows(&self) -> usize {
        let Some(f) = &self.flow else {
            return 0;
        };
        let lane = self.group();
        f.cards
            .iter()
            .filter(|c| lane.as_deref().is_none_or(|g| c.group == g))
            .filter(|c| self.flow_done || c.state != "done")
            .filter(|c| self.flow_text(c))
            .count()
    }

    /// The Flow row the selection is on, in the order the Flow page draws (same lane, text and done list).
    pub fn selected_flow_card(&self) -> Option<&FlowCard> {
        let flow = self.flow.as_ref()?;
        let lane = self.group();
        let cards: Vec<&FlowCard> = flow
            .cards
            .iter()
            .filter(|c| lane.as_deref().is_none_or(|g| c.group == g))
            .filter(|c| self.flow_text(c))
            .collect();
        let order = crate::ui::flow_order(&cards, self.flow_done);
        order.get(self.flow_sel.min(order.len().saturating_sub(1))).copied()
    }

    /// The action a key names. Only n, N, R and X are actions; the config decides which ones exist.
    fn action_key(key: char) -> Option<&'static str> {
        match key {
            'n' => Some("nudge"),
            'N' => Some("nudge_full"),
            'R' => Some("retry"),
            'X' => Some("stop"),
            _ => None,
        }
    }

    /// The key-hint text for the configured actions, e.g. ` · n nudge · R retry`. Empty without a config.
    pub fn action_hints(&self) -> String {
        let Load::Loaded(config) = &self.actions else {
            return String::new();
        };
        let mut out = String::new();
        for key in ['n', 'N', 'R', 'X'] {
            if let Some(name) = Self::action_key(key) {
                if config.actions.contains_key(name) {
                    out += &format!(" · {key} {}", name.replace('_', " "));
                }
            }
        }
        out
    }

    /// Help-screen lines for the configured actions, e.g. `n  nudge (Flow and Cards, confirm first)`.
    pub fn action_help(&self) -> Vec<String> {
        let Load::Loaded(config) = &self.actions else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for key in ['n', 'N', 'R', 'X'] {
            if let Some(name) = Self::action_key(key) {
                if config.actions.contains_key(name) {
                    out.push(format!("{key:<19}{} (Flow, Cards; confirm first)", name.replace('_', " ")));
                }
            }
        }
        out
    }

    /// Card id, card code and Flow state of the card an action would act on. None on other pages.
    fn action_target(&self) -> Option<(String, String, String)> {
        match self.page {
            Page::Flow => self.selected_flow_card().map(|c| (c.card.clone(), c.code.clone(), c.state.clone())),
            Page::Cards => {
                let cards = self.visible_cards();
                let c = cards.get(self.selected())?;
                let state = self
                    .flow
                    .as_ref()
                    .and_then(|f| f.cards.iter().find(|fc| fc.card == c.id))
                    .map(|fc| fc.state.clone())
                    .unwrap_or_default();
                Some((c.id.clone(), c.code.clone().unwrap_or_else(|| c.id.clone()), state))
            }
            _ => None,
        }
    }

    /// An action key on the Flow or Cards page: opens the confirm overlay if the config has the action
    /// and the card is in a state it allows. Otherwise says why in the footer.
    fn start_action(&mut self, key: char) {
        let Some(name) = Self::action_key(key) else {
            return;
        };
        let Load::Loaded(config) = &self.actions else {
            return;
        };
        let Some(action) = config.actions.get(name) else {
            return;
        };
        let Some((card, code, state)) = self.action_target() else {
            self.status = Some(format!("{name}: no card selected"));
            return;
        };
        if state.is_empty() {
            self.status = Some(format!("{name}: card has no flow state"));
            return;
        }
        if !action.allows(&state) {
            self.status = Some(format!("{name}: not allowed on a {state} card"));
            return;
        }
        if self.job.is_some() {
            self.status = Some("an action is already running".to_string());
            return;
        }
        self.pending = Some(Pending::new(name, action, &card, &code, &self.board));
    }

    /// Routes one key to the confirm overlay. Enter runs (typed confirm: once the code matches); any other key cancels.
    fn press_pending(&mut self, key: KeyEvent) {
        let k = match key.code {
            KeyCode::Enter => actions::Key::Enter,
            KeyCode::Backspace => actions::Key::Backspace,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => actions::Key::Other,
            KeyCode::Char(c) => actions::Key::Char(c),
            _ => actions::Key::Other,
        };
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        match pending.press(k) {
            Decision::Wait => {}
            Decision::Cancel => {
                self.pending = None;
                self.status = Some("action cancelled".to_string());
            }
            Decision::Run => {
                let Some(pending) = self.pending.take() else {
                    return;
                };
                let running = format!("running {}…", pending.name);
                self.status = Some(running.clone());
                self.runs.insert(pending.card.clone(), running);
                self.job = Some(Job::start(pending, self.actions_log.clone(), self.now));
            }
        }
    }

    /// Takes the result of a finished action, if one is ready. Called on every loop turn; never blocks.
    pub fn poll_action(&mut self) {
        let Some(job) = self.job.as_ref() else {
            return;
        };
        let Ok(outcome) = job.rx.try_recv() else {
            return;
        };
        let Some(job) = self.job.take() else {
            return;
        };
        let label = format!("{} {}", job.name, actions::outcome_label(&outcome));
        self.status = Some(label.clone());
        self.runs.insert(job.card.clone(), label);
    }

    fn go(&mut self, page: Page) {
        if !self.can_show(page) {
            return;
        }
        self.history.push((self.page, self.selected(), self.jump, self.filter_idx));
        self.jump = Some(page);
        self.session = None;
        self.page = page;
        self.sel[page.index()] = 0;
    }

    /// Every page change goes through here or `set_page`. A hidden page is not opened: the footer names it.
    fn can_show(&mut self, page: Page) -> bool {
        if self.has_data(page) {
            return true;
        }
        // Job-hunter keys do nothing without --jobhunter: no status line names the hidden page.
        if page.is_job_page() && !self.jobhunter {
            return false;
        }
        self.status = Some(format!("{}: no data{UNKNOWN_KEY_TAIL}", page.title()));
        false
    }

    /// The top jobs by tokens. Empty without `--jobhunter`: no job rows or job targets are shown.
    pub fn top_jobs(&self) -> Vec<(String, Option<u64>, Option<u64>)> {
        if self.jobhunter {
            self.metrics.top_rows("top_jobs")
        } else {
            Vec::new()
        }
    }

    /// After a reload, a page that lost its data moves to Flow.
    fn settle_page(&mut self) {
        if !self.has_data(self.page) {
            self.page = Page::Flow;
            self.session = None;
            self.jump = None;
        }
    }

    fn open_card(&mut self, id: &str) {
        // Go first: the history keeps the filter of the page left, so Esc brings it back.
        self.go(Page::Cards);
        self.filter_idx = 0;
        // The text filter must not hide the card the user asked for.
        if !self.visible_cards().iter().any(|c| c.id == id) {
            self.text.clear();
        }
        // No fallback row: a card that is still absent must not select another one.
        if let Some(pos) = self.visible_cards().iter().position(|c| c.id == id) {
            self.sel[Page::Cards.index()] = pos;
        }
    }

    fn open_actor(&mut self, name: &str) {
        self.go(Page::Cards);
        let opts = self.filter_options();
        self.filter_idx = opts.iter().position(|f| *f == Filter::Actor(name.to_string())).unwrap_or(0);
    }

    fn step(&mut self, delta: i32) {
        let len = self.selectable().len();
        if len == 0 {
            return;
        }
        let cur = self.selected() as i32;
        self.sel[self.page.index()] = (cur + delta).clamp(0, len as i32 - 1) as usize;
    }

    /// The key that ends the splash. It is consumed: only a quit key reaches the app (q, Ctrl-C, or Esc when nothing is open).
    pub fn splash_key(&mut self, key: KeyEvent) {
        let quits = match key.code {
            KeyCode::Char('q') => true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => true,
            KeyCode::Esc => !self.show_help && self.text.is_empty(),
            _ => false,
        };
        if quits {
            self.quit = true;
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        // The no-session note lasts until the next key press. The footer keys come back with it.
        if self.status.as_deref() == Some("no session for this card") {
            self.status = None;
        }
        // The unknown-key hint lasts until the next key press, like the note above.
        if self.status.as_deref().is_some_and(|s| s.ends_with(UNKNOWN_KEY_TAIL)) {
            self.status = None;
        }
        if self.pending.is_some() {
            self.press_pending(key);
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::Esc if self.show_help => self.show_help = false,
            KeyCode::Esc if !self.text.is_empty() => self.text.clear(),
            // Esc goes back while a detail is open or the user is on the page a jump opened. A Tab leaves the jump behind.
            KeyCode::Esc if self.esc_goes_back() => self.go_back(),
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('?') => self.show_help = !self.show_help,
            _ if self.show_help => {}
            KeyCode::Tab | KeyCode::BackTab => {
                let pages = self.pages();
                let i = pages.iter().position(|p| *p == self.page).unwrap_or(0);
                let step = if key.code == KeyCode::Tab { 1 } else { pages.len() - 1 };
                self.set_page(pages[(i + step) % pages.len()]);
            }
            KeyCode::Char(c @ '1'..='9') => self.set_page(Page::ALL[c as usize - '1' as usize]),
            KeyCode::Char('0') => self.set_page(Page::Queue),
            KeyCode::Char('S') => self.set_page(Page::Sessions),
            KeyCode::Char(c @ ('n' | 'N' | 'R' | 'X')) if matches!(self.page, Page::Flow | Page::Cards) => {
                self.start_action(c);
            }
            KeyCode::Char('r') => self.reload(),
            KeyCode::Char('g') if self.page == Page::Flow => {
                self.group_idx = (self.group_idx + 1) % self.group_options().len();
            }
            KeyCode::Up | KeyCode::Char('k') if self.page == Page::Flow => {
                self.flow_sel = self.flow_sel.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') if self.page == Page::Flow => {
                self.flow_sel = (self.flow_sel + 1).min(self.flow_rows().saturating_sub(1));
            }
            KeyCode::Char('d') if self.page == Page::Flow => self.flow_done = !self.flow_done,
            KeyCode::Char('s') if self.page == Page::Cards => {
                self.sort = if self.sort == Sort::Worst { Sort::Id } else { Sort::Worst };
                self.sel[Page::Cards.index()] = 0;
                self.status =
                    Some(format!("sort: {}", if self.sort == Sort::Worst { "worst state" } else { "card id" }));
            }
            KeyCode::Char('s') if self.page == Page::Sessions && self.session.is_none() => {
                // The sort shows in the Sessions title, not the footer: a footer status cut at 80 columns hid it.
                // Keep the same session selected: find its row in the new order.
                let si = Page::Sessions.index();
                let kept = self.visible_sessions().get(self.sel[si]).map(|s| s.id.clone());
                self.session_sort = self.session_sort.next();
                if let Some(i) = kept.and_then(|id| self.visible_sessions().iter().position(|s| s.id == id)) {
                    self.sel[si] = i;
                }
            }
            KeyCode::Char('p') if self.page == Page::Sessions && self.session.is_none() => self.toggle_pin(),
            KeyCode::Char('i') if self.page == Page::Cards => self.cards_detail = !self.cards_detail,
            KeyCode::Char('f') if self.page == Page::Cards => {
                self.filter_idx = (self.filter_idx + 1) % self.filter_options().len();
                self.sel[Page::Cards.index()] = 0;
            }
            KeyCode::Up | KeyCode::Char('k') => self.step(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step(1),
            KeyCode::Enter => match self.selectable().get(self.selected()).cloned() {
                // Cards already shows the selected card. Enter opens its session, if one is linked; else it does nothing.
                Some(Target::Card(id)) if self.page == Page::Cards => {
                    if let Some(sid) = self.card_session(&id) {
                        self.go(Page::Sessions);
                        self.session = Some(sid);
                    } else {
                        self.status = Some("no session for this card".to_string());
                    }
                }
                Some(Target::Card(id)) => self.open_card(&id),
                Some(Target::Actor(name)) => self.open_actor(&name),
                Some(Target::Job(_)) => self.go(Page::Resumes),
                Some(Target::Session(id)) => {
                    self.go(Page::Sessions);
                    self.session = Some(id);
                }
                Some(Target::Request(_)) | None => {}
            },
            KeyCode::Backspace if !self.text.is_empty() => self.text.clear(),
            KeyCode::Backspace => self.go_back(),
            _ => self.unknown_key(key),
        }
    }

    /// Shows a short footer hint for a key that does nothing here. Ctrl and Alt chords and keys without a name get none.
    fn unknown_key(&mut self, key: KeyEvent) {
        if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
            return;
        }
        if let Some(label) = key_label(key.code) {
            self.status = Some(format!("{label}: no action here{UNKNOWN_KEY_TAIL}"));
        }
    }

    /// Sets the selected row of the current page (tests only).
    #[cfg(test)]
    pub fn sel_for_test(&mut self, i: usize) {
        self.sel[self.page.index()] = i;
    }

    /// The id of the newest session linked to a card (its folder or branch names the card id), if any.
    pub fn card_session(&self, card: &str) -> Option<String> {
        let ids = crate::cardlink::known_ids(self);
        self.metrics
            .sessions
            .iter()
            .find(|s| crate::cardlink::card_of(s, &ids).as_deref() == Some(card))
            .map(|s| s.id.clone())
    }

    /// The Cards row Enter can open: the selected card has a linked session.
    pub fn card_opens(&self) -> bool {
        match self.selectable().get(self.selected()) {
            Some(Target::Card(id)) => self.card_session(id).is_some(),
            _ => false,
        }
    }

    /// True when Esc goes back: a session detail is open, or the user is still on the page the last jump opened.
    /// Esc quits otherwise.
    pub fn esc_goes_back(&self) -> bool {
        self.session.is_some() || self.jump == Some(self.page)
    }

    /// Closes the open session detail, then returns to the page before the last jump (Backspace and Esc).
    /// The jump state of that page comes back too, so Esc walks back through nested jumps.
    fn go_back(&mut self) {
        self.session = None;
        self.jump = None;
        if let Some((page, sel, jump, filter_idx)) = self.history.pop() {
            self.page = page;
            self.sel[page.index()] = sel;
            self.jump = jump;
            self.filter_idx = filter_idx;
        }
    }

    fn set_page(&mut self, page: Page) {
        if !self.can_show(page) {
            return;
        }
        self.page = page;
        self.session = None;
        self.jump = None;
    }
}
