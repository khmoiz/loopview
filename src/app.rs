//! Screen state and key handling. Pure: no terminal and no file access except `reload`.
use std::cell::Cell;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use crate::data::{self, Card, CardState, Flow, FlowCard, Metrics, Queue};

/// Number of tabs. Keys 1 to 9 and 0 jump to them.
pub const PAGES: usize = 10;

/// Seconds the footer shows "reloaded HH:MM:SS" after a reload.
pub const RELOAD_SHOWN_SECS: i64 = 3;

/// The clock of a UTC epoch: the fallback when no generated time is known.
const UTC_BASE: &str = "1970-01-01T00:00:00+00:00";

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
    ];

    pub fn index(self) -> usize {
        Page::ALL.iter().position(|p| *p == self).unwrap_or(0)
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
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Worst,
    Id,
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
}

pub struct App {
    pub metrics: Metrics,
    pub path: PathBuf,
    pub board: String,
    pub page: Page,
    /// The screen clock (epoch seconds), set by `set_clock` each frame. The data age in the header counts from it.
    pub now: i64,
    pub show_help: bool,
    pub quit: bool,
    pub sort: Sort,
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
    sel: [usize; PAGES],
    history: Vec<(Page, usize)>,
}

impl App {
    pub fn new(metrics: Metrics, path: PathBuf, board: String, now: i64) -> App {
        App {
            seen_metrics: data::mtime(&path),
            seen_flow: None,
            reloaded_at: None,
            metrics,
            path,
            flow_path: data::flow_file(&board),
            board,
            page: Page::Flow,
            now,
            show_help: false,
            quit: false,
            sort: Sort::Worst,
            filter_idx: 0,
            text: String::new(),
            status: None,
            flow: None,
            flow_error: None,
            queue_path: data::queue_file(),
            queue: None,
            queue_error: None,
            log_path: data::log_file(),
            reloads: 0,
            seen_queue: None,
            group_idx: 0,
            flow_sel: 0,
            flow_done: false,
            flow_top: Cell::new(0),
            tick: 0,
            sel: [0; PAGES],
            history: Vec::new(),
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

    /// Reads the metrics file. A failed read keeps the last good metrics and logs the error (not shown on the screen).
    fn read_metrics(&mut self) -> bool {
        self.seen_metrics = data::mtime(&self.path);
        match data::load(&self.path) {
            Ok(m) => {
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
        if let Ok(d) = SystemTime::now().duration_since(UNIX_EPOCH) {
            self.now = i64::try_from(d.as_secs()).unwrap_or(self.now);
        }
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

    /// The footer's "reloaded HH:MM:SS", in the clock of the flow file (or UTC when there is none).
    fn mark_reloaded(&mut self) {
        let base = self.flow.as_ref().map_or(self.metrics.generated.as_str(), |f| f.generated.as_str());
        let clock = data::clock_at(base, self.now)
            .or_else(|| data::clock_at(UTC_BASE, self.now))
            .unwrap_or_default();
        self.status = Some(format!("reloaded {clock}"));
        self.reloaded_at = Some(self.now);
    }

    /// Re-reads the metrics and flow files whose modification time changed since their last read.
    /// True when one was read. The screen then shows the reload time.
    pub fn refresh_changed(&mut self) -> bool {
        let metrics_changed = data::mtime(&self.path) != self.seen_metrics;
        let flow_changed = data::mtime(&self.flow_path) != self.seen_flow;
        let queue_changed = data::mtime(&self.queue_path) != self.seen_queue;
        if !metrics_changed && !flow_changed && !queue_changed {
            return false;
        }
        self.reloads += 1;
        let metrics_ok = !metrics_changed || self.read_metrics();
        if flow_changed {
            self.reload_flow();
        }
        if queue_changed {
            self.reload_queue();
        }
        if metrics_ok {
            self.mark_reloaded();
        }
        true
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
        let mut names: Vec<String> = self
            .metrics
            .executors
            .iter()
            .chain(self.metrics.reviewers.iter())
            .map(|a| a.name.clone())
            .collect();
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
        terms.is_empty()
            || terms
                .iter()
                .any(|t| fields.iter().any(|f| f.to_lowercase().contains(t.as_str())))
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
        let mut v: Vec<&Card> = self
            .metrics
            .cards
            .iter()
            .filter(|c| f.matches(c) && self.card_text(c))
            .collect();
        match self.sort {
            Sort::Worst => {
                v.sort_by(|a, b| (a.state().rank(), &a.id).cmp(&(b.state().rank(), &b.id)))
            }
            Sort::Id => v.sort_by(|a, b| a.id.cmp(&b.id)),
        }
        v
    }

    /// Rows that Enter can open on the current page, in display order.
    pub fn selectable(&self) -> Vec<Target> {
        match self.page {
            Page::Cards => self
                .visible_cards()
                .iter()
                .map(|c| Target::Card(c.id.clone()))
                .collect(),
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
                .filter(|c| c.escalations > 0 || (c.done && !c.acked))
                .map(|c| Target::Card(c.id.clone()))
                .collect(),
            Page::Tokens => self
                .metrics
                .top_rows("top_cards")
                .into_iter()
                .map(|(id, _, _)| Target::Card(id))
                .chain(
                    self.metrics
                        .top_rows("top_jobs")
                        .into_iter()
                        .map(|(id, _, _)| Target::Job(id)),
                )
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The selected row on this page, kept inside the list.
    pub fn selected(&self) -> usize {
        self.sel[self.page.index()].min(self.selectable().len().saturating_sub(1))
    }

    /// The `r` key: re-reads both files whether or not they changed.
    pub fn reload(&mut self) {
        self.reloads += 1;
        let metrics_ok = self.read_metrics();
        self.reload_flow();
        self.reload_queue();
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
            .filter(|c| lane.as_deref().map_or(true, |g| c.group == g))
            .filter(|c| self.flow_done || c.state != "done")
            .filter(|c| self.flow_text(c))
            .count()
    }

    fn go(&mut self, page: Page) {
        self.history.push((self.page, self.selected()));
        self.page = page;
        self.sel[page.index()] = 0;
    }

    fn open_card(&mut self, id: &str) {
        self.filter_idx = 0;
        self.go(Page::Cards);
        let pos = self
            .visible_cards()
            .iter()
            .position(|c| c.id == id)
            .unwrap_or(0);
        self.sel[Page::Cards.index()] = pos;
    }

    fn open_actor(&mut self, name: &str) {
        self.go(Page::Cards);
        let opts = self.filter_options();
        self.filter_idx = opts
            .iter()
            .position(|f| *f == Filter::Actor(name.to_string()))
            .unwrap_or(0);
    }

    fn step(&mut self, delta: i32) {
        let len = self.selectable().len();
        if len == 0 {
            return;
        }
        let cur = self.selected() as i32;
        self.sel[self.page.index()] = (cur + delta).clamp(0, len as i32 - 1) as usize;
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc if self.show_help => self.show_help = false,
            KeyCode::Esc if !self.text.is_empty() => self.text.clear(),
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('?') => self.show_help = !self.show_help,
            _ if self.show_help => {}
            KeyCode::Tab => self.set_page(Page::ALL[(self.page.index() + 1) % PAGES]),
            KeyCode::BackTab => self.set_page(Page::ALL[(self.page.index() + PAGES - 1) % PAGES]),
            KeyCode::Char(c @ '1'..='9') => {
                let i = c as usize - '1' as usize;
                self.set_page(Page::ALL[i]);
            }
            KeyCode::Char('0') => self.set_page(Page::Queue),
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
                self.sort = if self.sort == Sort::Worst {
                    Sort::Id
                } else {
                    Sort::Worst
                };
                self.sel[Page::Cards.index()] = 0;
                self.status = Some(format!(
                    "sort: {}",
                    if self.sort == Sort::Worst {
                        "worst state"
                    } else {
                        "card id"
                    }
                ));
            }
            KeyCode::Char('f') if self.page == Page::Cards => {
                self.filter_idx = (self.filter_idx + 1) % self.filter_options().len();
                self.sel[Page::Cards.index()] = 0;
            }
            KeyCode::Up | KeyCode::Char('k') => self.step(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step(1),
            KeyCode::Enter => match self.selectable().get(self.selected()).cloned() {
                Some(Target::Card(id)) => self.open_card(&id),
                Some(Target::Actor(name)) => self.open_actor(&name),
                Some(Target::Job(_)) => self.go(Page::Resumes),
                None => {}
            },
            KeyCode::Backspace if !self.text.is_empty() => self.text.clear(),
            KeyCode::Backspace => {
                if let Some((page, sel)) = self.history.pop() {
                    self.page = page;
                    self.sel[page.index()] = sel;
                }
            }
            _ => {}
        }
    }

    fn set_page(&mut self, page: Page) {
        self.page = page;
    }
}
