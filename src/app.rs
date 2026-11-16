//! Screen state and key handling. Pure: no terminal and no file access except `reload`.
use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use crate::data::{self, Card, CardState, Metrics};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Health,
    Cards,
    Roles,
    Failures,
    Tokens,
    Resumes,
    Applications,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::Health,
        Page::Cards,
        Page::Roles,
        Page::Failures,
        Page::Tokens,
        Page::Resumes,
        Page::Applications,
    ];

    pub fn index(self) -> usize {
        Page::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Health => "1 Health",
            Page::Cards => "2 Cards",
            Page::Roles => "3 Roles",
            Page::Failures => "4 Failures",
            Page::Tokens => "5 Tokens",
            Page::Resumes => "6 Resumes",
            Page::Applications => "7 Apps",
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
    pub now: i64,
    pub show_help: bool,
    pub quit: bool,
    pub sort: Sort,
    pub filter_idx: usize,
    pub status: Option<String>,
    sel: [usize; 7],
    history: Vec<(Page, usize)>,
}

impl App {
    pub fn new(metrics: Metrics, path: PathBuf, board: String, now: i64) -> App {
        App {
            metrics,
            path,
            board,
            page: Page::Health,
            now,
            show_help: false,
            quit: false,
            sort: Sort::Worst,
            filter_idx: 0,
            status: None,
            sel: [0; 7],
            history: Vec::new(),
        }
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

    pub fn visible_cards(&self) -> Vec<&Card> {
        let f = self.filter();
        let mut v: Vec<&Card> = self.metrics.cards.iter().filter(|c| f.matches(c)).collect();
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

    pub fn reload(&mut self) {
        match data::load(&self.path) {
            Ok(m) => {
                self.metrics = m;
                self.status = Some("reloaded".to_string());
            }
            Err(e) => self.status = Some(e),
        }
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
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('?') => self.show_help = !self.show_help,
            _ if self.show_help => {}
            KeyCode::Tab => self.set_page(Page::ALL[(self.page.index() + 1) % 7]),
            KeyCode::BackTab => self.set_page(Page::ALL[(self.page.index() + 6) % 7]),
            KeyCode::Char(c @ '1'..='7') => {
                let i = c as usize - '1' as usize;
                self.set_page(Page::ALL[i]);
            }
            KeyCode::Char('r') => self.reload(),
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
