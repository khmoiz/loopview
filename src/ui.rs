//! Screens. Each page is one topic; widgets come from ratatui.
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Bar, BarChart, BarGroup, Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Tabs,
    Wrap,
};
use ratatui::Frame;
use serde_json::Value;

use crate::app::{App, Page};
use crate::data::{threshold, CardState, Group, Metrics, State};
use crate::theme::Theme;

const NO_METRICS: &str = "No data. Run python3 -m loop metrics.";
const NO_AREAS: &str = "No data. Run python3 -m loop import.";
const KEYS: &str =
    "Tab page · Enter open · Bksp back · s sort · f filter · r reload · ? keys · q quit";

pub fn draw(f: &mut Frame, app: &App, t: &Theme) {
    let [head, tabs, body, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(f.area());
    f.render_widget(Paragraph::new(header(app, t)), head);
    let titles: Vec<&str> = Page::ALL.iter().map(|p| p.title()).collect();
    let tabs_w = Tabs::new(titles)
        .select(app.page.index())
        .highlight_style(t.tab())
        .style(t.dim())
        .divider(" ");
    f.render_widget(tabs_w, tabs);
    match app.page {
        Page::Health => health(f, body, app, t),
        Page::Cards => cards(f, body, app, t),
        Page::Roles => roles(f, body, app, t),
        Page::Failures => failures(f, body, app, t),
        Page::Tokens => tokens(f, body, app, t),
        Page::Resumes => resumes(f, body, app, t),
        Page::Applications => applications(f, body, app, t),
    }
    let foot_text = match &app.status {
        Some(s) => format!("{s} · {KEYS}"),
        None => KEYS.to_string(),
    };
    f.render_widget(Paragraph::new(Span::styled(foot_text, t.dim())), foot);
    if app.show_help {
        help(f, f.area(), t);
    }
}

fn header(app: &App, t: &Theme) -> Line<'static> {
    let g = &app.metrics.generated;
    let date = if g.len() >= 16 {
        g[..16].replace('T', " ")
    } else {
        "no data".to_string()
    };
    Line::from(vec![
        Span::styled("loopview", t.text()),
        Span::styled(" · ", t.dim()),
        Span::styled(app.board.clone(), t.text()),
        Span::styled(" · ", t.dim()),
        Span::styled(scope_label(app.metrics.scope.as_deref()), t.text()),
        Span::styled(" · metrics ", t.dim()),
        Span::styled(date, t.text()),
        Span::styled(" · ", t.dim()),
        state_span(app.metrics.overall, t),
    ])
}

fn scope_label(scope: Option<&str>) -> &'static str {
    match scope {
        Some("live") => "live",
        Some("all") => "all time",
        _ => "no data",
    }
}

fn state_span(s: State, t: &Theme) -> Span<'static> {
    Span::styled(format!("{} {}", s.symbol(), s.word()), t.state(s))
}

fn no_data(f: &mut Frame, area: Rect, msg: &str, t: &Theme) {
    f.render_widget(Paragraph::new(Span::styled(msg.to_string(), t.dim())), area);
}

/// A section: a rule with a title, then the body. Returns the body area.
fn section(f: &mut Frame, area: Rect, title: &str, t: &Theme) -> Rect {
    let block = Block::default()
        .borders(Borders::TOP)
        .border_style(t.line())
        .title(Line::styled(format!(" {title} "), t.dim()));
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

fn table(
    f: &mut Frame,
    area: Rect,
    header: &[&str],
    rows: Vec<Row<'static>>,
    widths: Vec<Constraint>,
    selected: Option<usize>,
    t: &Theme,
) {
    let head = Row::new(
        header
            .iter()
            .map(|h| Cell::from(h.to_string()))
            .collect::<Vec<_>>(),
    )
    .style(t.dim());
    let tbl = Table::new(rows, widths)
        .header(head)
        .style(t.text())
        .row_highlight_style(t.selected());
    let mut state = TableState::default().with_selected(selected);
    f.render_stateful_widget(tbl, area, &mut state);
}

fn row(cells: Vec<String>) -> Row<'static> {
    Row::new(cells.into_iter().map(Cell::from).collect::<Vec<_>>())
}

fn pct(v: Option<f64>) -> String {
    v.map_or("no data".to_string(), |x| format!("{:.1}%", x * 100.0))
}

fn mean(v: Option<f64>) -> String {
    v.map_or("no data".to_string(), |x| format!("{x:.1}"))
}

fn count(n: Option<u64>) -> String {
    match n {
        None => "unknown".to_string(),
        Some(n) if n >= 1_000_000 => format!("{:.2} M", n as f64 / 1e6),
        Some(n) if n >= 1_000 => format!("{:.1} k", n as f64 / 1e3),
        Some(n) => n.to_string(),
    }
}

fn tokens_mean(v: Option<f64>) -> String {
    v.map_or("no data".to_string(), |x| count(Some(x.round() as u64)))
}

/// Cost is unknown unless the file holds an actual cost. Unknown is never shown as 0.
fn cost(v: Option<f64>) -> String {
    v.map_or("unknown".to_string(), |x| format!("$ {x:.2}"))
}

fn num(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_u64)
        .map_or("no data".to_string(), |n| n.to_string())
}

fn value_text(v: Option<f64>) -> String {
    v.map_or("no data".to_string(), |x| format!("{x}"))
}

/// Cuts text to `max` columns. A cut text ends with an ellipsis.
fn clip(s: &str, max: usize) -> String {
    if max == 0 {
        String::new()
    } else if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>())
    }
}

/// The model shown for a profile: the newest seen, else the configured one. A seen model that differs keeps both.
fn model_shown(seen: Option<&str>, configured: Option<&str>) -> String {
    match (seen, configured) {
        (Some(s), Some(c)) if s != c => format!("{} (cfg: {})", auto_text(s), auto_text(c)),
        (Some(s), _) => auto_text(s),
        (None, Some(c)) => auto_text(c),
        (None, None) => "no data".to_string(),
    }
}

fn auto_text(model: &str) -> String {
    if model == "auto" {
        "auto (set per chat)".to_string()
    } else {
        model.to_string()
    }
}

/// "name · role · model" in at most `max` columns. The model is cut first; the name stays whole unless it alone does not fit.
pub fn profile_label(metrics: &Metrics, name: &str, max: usize) -> String {
    let (role, model) = match metrics.profiles.get(name) {
        Some(p) => (
            p.role.clone().unwrap_or_else(|| "no data".to_string()),
            model_shown(p.seen.as_deref(), p.configured.as_deref()),
        ),
        None => ("no data".to_string(), "no data".to_string()),
    };
    let full = format!("{name} · {role} · {model}");
    if full.chars().count() <= max {
        return full;
    }
    let fixed = name.chars().count() + role.chars().count() + 6; // two " · " separators
    if max > fixed {
        format!("{name} · {role} · {}", clip(&model, max - fixed))
    } else {
        clip(&format!("{name} · {role}"), max)
    }
}

fn health(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let [head, body, age] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    let overall = Line::from(vec![
        Span::styled("Overall  ", t.dim()),
        state_span(app.metrics.overall, t),
    ]);
    f.render_widget(Paragraph::new(vec![overall, Line::default()]), head);
    if app.metrics.metrics.is_empty() {
        no_data(f, body, NO_METRICS, t);
    } else {
        let rows = app
            .metrics
            .ranked_metrics()
            .into_iter()
            .map(|m| {
                Row::new(vec![
                    Cell::from(m.name.clone()),
                    Cell::from(value_text(m.value)),
                    Cell::from(threshold(&m.name)),
                    Cell::from(Line::from(state_span(m.state, t))),
                ])
            })
            .collect();
        table(
            f,
            body,
            &["Metric", "Value", "Threshold", "State"],
            rows,
            vec![
                Constraint::Length(20),
                Constraint::Length(9),
                Constraint::Min(30),
                Constraint::Length(12),
            ],
            None,
            t,
        );
    }
    let line = match app.metrics.age_hours(app.now) {
        Some(h) if h > 24 => Line::styled(
            format!("Data age: {h} h, older than 24 h. Fix: run python3 -m loop metrics"),
            t.state(State::Amber),
        ),
        Some(h) => Line::styled(format!("Data age: {h} h"), t.dim()),
        None => Line::styled("Data age: no data".to_string(), t.dim()),
    };
    f.render_widget(Paragraph::new(line), age);
}

fn cards(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.cards.is_empty() {
        return no_data(f, area, NO_METRICS, t);
    }
    let visible = app.visible_cards();
    let (list, detail) = if area.width >= 120 {
        let [l, d] = Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
            .areas(area);
        (l, d)
    } else {
        let [l, d] = Layout::vertical([Constraint::Min(4), Constraint::Length(13)]).areas(area);
        (l, d)
    };
    let sort = match app.sort {
        crate::app::Sort::Worst => "worst state",
        crate::app::Sort::Id => "card id",
    };
    let list_body = section(
        f,
        list,
        &format!("Cards · sort {sort} · filter {}", app.filter().label()),
        t,
    );
    // The name gets what the other four columns (47 columns with gaps) leave.
    let name_w = (list_body.width as usize).saturating_sub(47).max(12);
    let rows = visible
        .iter()
        .map(|c| {
            let s = c.state();
            Row::new(vec![
                Cell::from(Line::from(Span::styled(
                    card_state_text(s),
                    t.card_state(s),
                ))),
                Cell::from(clip(&app.metrics.name(&c.id), name_w)),
                Cell::from(c.tries.to_string()),
                Cell::from(
                    c.first_pass
                        .clone()
                        .unwrap_or_else(|| "no data".to_string()),
                ),
                Cell::from(c.final_action()),
            ])
        })
        .collect();
    let sel = if visible.is_empty() {
        None
    } else {
        Some(app.selected())
    };
    table(
        f,
        list_body,
        &["State", "Card", "Tries", "First pass", "Final action"],
        rows,
        vec![
            Constraint::Length(10),
            Constraint::Length(name_w as u16),
            Constraint::Length(6),
            Constraint::Length(11),
            Constraint::Min(16),
        ],
        sel,
        t,
    );
    let detail_body = section(f, detail, "Selected card", t);
    match visible.get(app.selected()) {
        None => no_data(
            f,
            detail_body,
            "No card matches the filter. Press f to change it.",
            t,
        ),
        Some(c) => {
            let label_w = (detail_body.width as usize).saturating_sub(8).max(12);
            let worker = c
                .executor
                .as_deref()
                .map_or("no data".to_string(), |n| profile_label(&app.metrics, n, label_w));
            let mut names = c.reviewers.clone();
            names.sort();
            names.dedup();
            let review = if names.is_empty() {
                "no data".to_string()
            } else {
                names
                    .iter()
                    .map(|n| profile_label(&app.metrics, n, label_w))
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            let trail = c.trail().join(" → ");
            let lines = vec![
                Line::from(vec![Span::styled("Code    ", t.dim()), Span::styled(c.code.clone().unwrap_or_else(|| "no data".into()), t.text())]),
                Line::from(vec![Span::styled("Title   ", t.dim()), Span::styled(c.title.clone().unwrap_or_else(|| "no data".into()), t.text())]),
                Line::from(vec![Span::styled("Card    ", t.dim()), Span::styled(c.id.clone(), t.text())]),
                Line::from(vec![
                    Span::styled("State   ", t.dim()),
                    Span::styled(card_state_text(c.state()), t.card_state(c.state())),
                ]),
                Line::from(vec![Span::styled("Worker  ", t.dim()), Span::styled(worker, t.text())]),
                Line::from(vec![Span::styled("Review  ", t.dim()), Span::styled(review, t.text())]),
                Line::from(vec![Span::styled("Trail   ", t.dim()), Span::styled(trail, t.text())]),
                Line::from(vec![
                    Span::styled("Tokens  ", t.dim()),
                    Span::styled(
                        format!("in {}, out {}", count(c.tokens_in), count(c.tokens_out)),
                        t.text(),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Cost    ", t.dim()),
                    Span::styled(cost(c.cost_usd), t.text()),
                ]),
                Line::from(Span::styled(
                    "Rejection cause: no data (the metrics file does not carry it yet)",
                    t.dim(),
                )),
                Line::from(Span::styled(
                    "Trail is rebuilt from counts and verdict order. Receipts and refreshes are not dated.",
                    t.dim(),
                )),
            ];
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), detail_body);
        }
    }
}

fn card_state_text(s: CardState) -> String {
    match s {
        CardState::Green => "● green".to_string(),
        CardState::Amber => "▲ amber".to_string(),
        CardState::Red => "✕ red".to_string(),
        CardState::Open => "· open".to_string(),
    }
}

fn roles(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.executors.is_empty() && app.metrics.reviewers.is_empty() {
        return no_data(f, area, NO_METRICS, t);
    }
    // Stacked, not side by side: a profile label needs the full width at 80 columns.
    let [ex, rv, orch, bottom] = Layout::vertical([
        Constraint::Length(app.metrics.executors.len().max(1) as u16 + 2),
        Constraint::Length(app.metrics.reviewers.len().max(1) as u16 + 2),
        Constraint::Length(2),
        Constraint::Min(0),
    ])
    .areas(area);
    let n_ex = app.metrics.executors.len();
    let sel = app.selected();
    let ex_body = section(f, ex, "Executors (Enter opens their cards)", t);
    // The name gets what the three numeric columns and their gaps (30 + 3) leave.
    let ex_name_w = (ex_body.width as usize).saturating_sub(33).max(12);
    let ex_rows = app
        .metrics
        .executors
        .iter()
        .map(|a| {
            row(vec![
                profile_label(&app.metrics, &a.name, ex_name_w),
                num_opt(a.cards),
                pct(a.first_pass),
                mean(a.mean_tries),
            ])
        })
        .collect();
    table(
        f,
        ex_body,
        &["Profile", "Cards", "First pass", "Mean tries"],
        ex_rows,
        vec![
            Constraint::Min(12),
            Constraint::Length(7),
            Constraint::Length(12),
            Constraint::Length(11),
        ],
        (sel < n_ex).then_some(sel),
        t,
    );
    let rv_body = section(f, rv, "Reviewers", t);
    // The name gets what the three numeric columns and their gaps (28 + 3) leave.
    let rv_name_w = (rv_body.width as usize).saturating_sub(31).max(12);
    let rv_rows = app
        .metrics
        .reviewers
        .iter()
        .map(|a| {
            row(vec![
                profile_label(&app.metrics, &a.name, rv_name_w),
                num_opt(a.verdicts),
                pct(a.reject_rate),
                num_opt(a.cards_reviewed),
            ])
        })
        .collect();
    table(
        f,
        rv_body,
        &["Profile", "Verdicts", "Reject rate", "Cards"],
        rv_rows,
        vec![
            Constraint::Min(12),
            Constraint::Length(9),
            Constraint::Length(12),
            Constraint::Length(7),
        ],
        (sel >= n_ex).then(|| sel - n_ex),
        t,
    );
    let orch_body = section(f, orch, "Orchestrator (the chat model)", t);
    let orch_text = profile_label(&app.metrics, "default", orch_body.width as usize);
    f.render_widget(Paragraph::new(Line::styled(orch_text, t.text())), orch_body);
    let model_body = section(f, bottom, "Models (tokens per run)", t);
    let models = app.metrics.context_groups("per_model");
    if models.is_empty() {
        no_data(f, model_body, NO_METRICS, t);
    } else {
        table(
            f,
            model_body,
            &["Model", "Runs", "Tokens in", "Tokens out", "Cost"],
            group_rows(&models),
            group_widths(),
            None,
            t,
        );
    }
}

fn num_opt(v: Option<u64>) -> String {
    v.map_or("no data".to_string(), |n| n.to_string())
}

fn group_rows(groups: &[Group]) -> Vec<Row<'static>> {
    groups
        .iter()
        .map(|g| {
            row(vec![
                g.name.clone(),
                g.count.to_string(),
                tokens_mean(g.tokens_in_mean),
                tokens_mean(g.tokens_out_mean),
                cost(g.cost_usd),
            ])
        })
        .collect()
}

fn group_widths() -> Vec<Constraint> {
    vec![
        Constraint::Min(18),
        Constraint::Length(7),
        Constraint::Length(12),
        Constraint::Length(12),
        Constraint::Length(10),
    ]
}

/// "invalid of entries (rate)" from system.schema_faults, an object: {entries, invalid, rate} (metrics.py).
fn schema_faults(s: &Value) -> String {
    match s.get("schema_faults").filter(|v| v.is_object()) {
        Some(o) => format!(
            "{} of {} ({})",
            num(o, "invalid"),
            num(o, "entries"),
            value_text(o.get("rate").and_then(Value::as_f64))
        ),
        None => "no data".to_string(),
    }
}

fn failures(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.cards.is_empty() && app.metrics.system.is_null() {
        return no_data(f, area, NO_METRICS, t);
    }
    let [top, bottom] =
        Layout::vertical([Constraint::Percentage(45), Constraint::Min(0)]).areas(area);
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(top);
    let causes_body = section(f, left, "Rejection causes", t);
    let bars: Vec<Bar> = app
        .metrics
        .causes
        .iter()
        .filter_map(|(name, v)| v.map(|n| Bar::default().value(n).label(Line::from(*name))))
        .collect();
    if bars.is_empty() {
        no_data(
            f,
            causes_body,
            "No data. Causes are not in the metrics file.",
            t,
        );
    } else {
        let chart = BarChart::default()
            .data(BarGroup::default().bars(&bars))
            .bar_width(10)
            .bar_gap(3)
            .bar_style(t.dim())
            .value_style(t.text());
        f.render_widget(chart, causes_body);
    }
    let audit_body = section(f, right, "Faults and audit", t);
    let s = &app.metrics.system;
    let escalated = app
        .metrics
        .cards
        .iter()
        .filter(|c| c.escalations > 0)
        .count();
    let no_ack = app
        .metrics
        .cards
        .iter()
        .filter(|c| c.done && !c.acked)
        .count();
    let spec = app
        .metrics
        .causes
        .iter()
        .find(|(n, _)| *n == "spec")
        .and_then(|(_, v)| *v);
    let mut lines = vec![
        Line::from(format!("Schema faults   {}", schema_faults(s))),
        Line::from(format!(
            "Runtime faults  {}",
            value_text(s.get("runtime_faults").and_then(Value::as_f64))
        )),
        Line::from(format!(
            "Spec causes     {}",
            spec.map_or("no data".to_string(), |v| v.to_string())
        )),
        Line::from(format!(
            "Unhooked actions {}",
            app.metrics
                .sys_u64("unhooked_actions")
                .map_or("no data".to_string(), |v| v.to_string())
        )),
        Line::from(format!("Done without ack {no_ack}")),
        Line::from(format!("Escalated cards  {escalated}")),
    ];
    lines.extend(
        app.metrics
            .notes
            .iter()
            .map(|n| Line::styled(format!("Note: {n}"), t.dim())),
    );
    f.render_widget(Paragraph::new(lines).style(t.text()), audit_body);
    let find_body = section(f, bottom, "Findings (Enter opens the card)", t);
    // The worker gets what the State, Card and Finding columns and their gaps (42 + 3) leave.
    let worker_w = (find_body.width as usize).saturating_sub(45).max(12);
    let findings: Vec<&crate::data::Card> = app
        .metrics
        .cards
        .iter()
        .filter(|c| c.escalations > 0 || (c.done && !c.acked))
        .collect();
    if findings.is_empty() {
        return no_data(f, find_body, "No findings.", t);
    }
    let rows = findings
        .iter()
        .map(|c| {
            let finding = if c.escalations > 0 {
                format!("escalated {} time(s)", c.escalations)
            } else {
                "done without ack".to_string()
            };
            let s = c.state();
            Row::new(vec![
                Cell::from(Line::from(Span::styled(
                    card_state_text(s),
                    t.card_state(s),
                ))),
                Cell::from(c.id.clone()),
                Cell::from(finding),
                Cell::from(
                    c.executor
                        .as_deref()
                        .map_or("no data".to_string(), |n| profile_label(&app.metrics, n, worker_w)),
                ),
            ])
        })
        .collect();
    table(
        f,
        find_body,
        &["State", "Card", "Finding", "Worker"],
        rows,
        vec![
            Constraint::Length(10),
            Constraint::Length(12),
            Constraint::Length(20),
            Constraint::Min(12),
        ],
        Some(app.selected()),
        t,
    );
}

fn tokens(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.context.is_none() {
        return no_data(f, area, NO_METRICS, t);
    }
    let [top, mid, bottom] = Layout::vertical([
        Constraint::Percentage(40),
        Constraint::Min(0),
        Constraint::Length(6),
    ])
    .areas(area);
    let [cards_a, _gap, jobs_a] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(top);
    let top_cards = app.metrics.top_rows("top_cards");
    let top_jobs = app.metrics.top_rows("top_jobs");
    let sel = app.selected();
    let n = top_cards.len();
    // Two 10-column numbers and two gaps leave the rest of the row for the name.
    let to_rows = |rows: &[(String, Option<u64>, Option<u64>)], area: Rect| -> Vec<Row<'static>> {
        let name_w = (area.width as usize).saturating_sub(22);
        rows.iter()
            .map(|(id, i, o)| {
                row(vec![
                    clip(&app.metrics.name(id), name_w),
                    count(*i),
                    count(*o),
                ])
            })
            .collect()
    };
    let widths = || {
        vec![
            Constraint::Min(14),
            Constraint::Length(10),
            Constraint::Length(10),
        ]
    };
    let cards_body = section(f, cards_a, "Top 10 cards by tokens (Enter opens Cards)", t);
    table(
        f,
        cards_body,
        &["Card", "In", "Out"],
        to_rows(&top_cards, cards_body),
        widths(),
        (sel < n).then_some(sel),
        t,
    );
    let jobs_body = section(f, jobs_a, "Top 10 jobs by tokens (Enter opens Resumes)", t);
    let [jobs_table, jobs_detail] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(jobs_body);
    table(
        f,
        jobs_table,
        &["Job", "In", "Out"],
        to_rows(&top_jobs, jobs_table),
        widths(),
        (sel >= n).then(|| sel - n),
        t,
    );
    let detail = match sel.checked_sub(n).and_then(|i| top_jobs.get(i)) {
        Some((id, _, _)) => {
            let name = app.metrics.name(id);
            let line = if name == *id {
                format!("Job {id}")
            } else {
                format!("Job {id} · {name}")
            };
            Line::styled(clip(&line, jobs_body.width as usize), t.text())
        }
        None => Line::default(),
    };
    f.render_widget(Paragraph::new(detail), jobs_detail);
    let mut groups = Vec::new();
    for (kind, key) in [
        ("role", "per_role"),
        ("model", "per_model"),
        ("step", "per_step"),
    ] {
        for g in app.metrics.context_groups(key) {
            // The usage items with no span carry role "not_in_span"; name them plainly.
            let label = match (kind, g.name.as_str()) {
                ("role", "not_in_span") => "other (no span)".to_string(),
                _ => format!("{kind}: {}", g.name),
            };
            groups.push(row(vec![
                label,
                g.count.to_string(),
                tokens_mean(g.tokens_in_mean),
                tokens_mean(g.tokens_out_mean),
                cost(g.cost_usd),
            ]));
        }
    }
    let mid_body = section(f, mid, "Mean tokens per run: role, model, job step", t);
    table(
        f,
        mid_body,
        &["Group", "Runs", "Tokens in", "Tokens out", "Cost"],
        groups,
        vec![
            Constraint::Min(18),
            Constraint::Length(7),
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Length(10),
        ],
        None,
        t,
    );
    let spark_body = section(f, bottom, "Mean tokens in per try", t);
    let tries = app.metrics.per_try();
    if tries.is_empty() {
        no_data(f, spark_body, "No data.", t);
    } else {
        // One bar per try, spread over the whole pane (a sparkline would keep one column per try).
        let bar_w = (spark_body.width / tries.len() as u16)
            .saturating_sub(1)
            .max(1);
        let bars: Vec<Bar> = tries
            .iter()
            .map(|(k, v)| {
                Bar::default()
                    .value(v.round() as u64)
                    .label(Line::from(format!("try {k}")))
            })
            .collect();
        let chart = BarChart::default()
            .data(BarGroup::default().bars(&bars))
            .bar_width(bar_w)
            .bar_gap(1)
            .bar_style(t.dim())
            .value_style(t.text());
        f.render_widget(chart, spark_body);
    }
}

fn resumes(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let [top, bottom] =
        Layout::vertical([Constraint::Percentage(45), Constraint::Min(0)]).areas(area);
    let body = section(f, top, "Pass rate and review rounds per writer model", t);
    match app.metrics.area("resume").and_then(Value::as_object) {
        None => no_data(f, body, NO_AREAS, t),
        Some(models) => {
            let rows = models
                .iter()
                .map(|(m, v)| {
                    row(vec![
                        m.clone(),
                        pct(v.get("pass_rate").and_then(Value::as_f64)),
                        num(v, "records"),
                        mean(v.get("review_rounds_mean").and_then(Value::as_f64)),
                    ])
                })
                .collect();
            table(
                f,
                body,
                &["Writer model", "Pass rate", "Records", "Review rounds"],
                rows,
                vec![
                    Constraint::Min(18),
                    Constraint::Length(11),
                    Constraint::Length(9),
                    Constraint::Length(14),
                ],
                None,
                t,
            );
        }
    }
    let job_body = section(f, bottom, "Tokens per job", t);
    match app.metrics.context_total("per_job") {
        None => no_data(f, job_body, NO_METRICS, t),
        Some(g) => {
            let [sum, table_a] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(job_body);
            f.render_widget(
                Paragraph::new(Line::styled(
                    format!(
                        "Jobs {}. Mean tokens in {}, out {}.",
                        g.count,
                        tokens_mean(g.tokens_in_mean),
                        tokens_mean(g.tokens_out_mean)
                    ),
                    t.text(),
                )),
                sum,
            );
            let rows = app
                .metrics
                .top_rows("top_jobs")
                .iter()
                .map(|(id, i, o)| {
                    let name_w = (table_a.width as usize).saturating_sub(22);
                    row(vec![
                        clip(&app.metrics.name(id), name_w),
                        count(*i),
                        count(*o),
                    ])
                })
                .collect();
            table(
                f,
                table_a,
                &["Job", "In", "Out"],
                rows,
                vec![
                    Constraint::Min(24),
                    Constraint::Length(10),
                    Constraint::Length(10),
                ],
                None,
                t,
            );
        }
    }
}

fn applications(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let [top, mid, bottom] = Layout::vertical([
        Constraint::Percentage(40),
        Constraint::Length(5),
        Constraint::Min(0),
    ])
    .areas(area);
    let [fill_a, apply_a] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(top);
    let fill_body = section(f, fill_a, "Fill errors per platform", t);
    match app.metrics.area("fill").and_then(Value::as_object) {
        None => no_data(f, fill_body, NO_AREAS, t),
        Some(m) => {
            let rows = m
                .iter()
                .map(|(p, v)| {
                    row(vec![
                        p.clone(),
                        num(v, "records"),
                        num(v, "errors"),
                        pct(v.get("error_rate").and_then(Value::as_f64)),
                    ])
                })
                .collect();
            table(
                f,
                fill_body,
                &["Platform", "Records", "Errors", "Error rate"],
                rows,
                vec![
                    Constraint::Min(14),
                    Constraint::Length(9),
                    Constraint::Length(8),
                    Constraint::Length(11),
                ],
                None,
                t,
            );
        }
    }
    let apply_body = section(f, apply_a, "Application status per platform", t);
    match app.metrics.area("apply").and_then(Value::as_object) {
        None => no_data(f, apply_body, NO_AREAS, t),
        Some(m) => {
            let rows = m
                .iter()
                .map(|(p, v)| {
                    row(vec![
                        p.clone(),
                        num(v, "applied"),
                        num(v, "blocked"),
                        num(v, "pending"),
                        num(v, "step"),
                    ])
                })
                .collect();
            table(
                f,
                apply_body,
                &["Platform", "Applied", "Blocked", "Pending", "Steps"],
                rows,
                vec![
                    Constraint::Min(14),
                    Constraint::Length(9),
                    Constraint::Length(9),
                    Constraint::Length(9),
                    Constraint::Length(7),
                ],
                None,
                t,
            );
        }
    }
    let mid_body = section(f, mid, "Accounts and mail", t);
    let account = app.metrics.area("account");
    let mail = app.metrics.area("mail");
    let line = |label: &str, v: Option<&Value>, key: &str| -> Line<'static> {
        match v {
            None => Line::styled(format!("{label}: {NO_AREAS}"), t.dim()),
            Some(v) => {
                let parts: Vec<String> = v
                    .get(key)
                    .and_then(Value::as_object)
                    .map(|m| {
                        m.iter()
                            .map(|(k, n)| format!("{k} {}", n.as_u64().unwrap_or(0)))
                            .collect()
                    })
                    .unwrap_or_default();
                Line::styled(
                    format!(
                        "{label}: {} (records {})",
                        parts.join(", "),
                        num(v, "records")
                    ),
                    t.text(),
                )
            }
        }
    };
    f.render_widget(
        Paragraph::new(vec![
            line("Accounts", account, "by_status"),
            line("Mail", mail, "by_class"),
        ]),
        mid_body,
    );
    let cap_body = section(f, bottom, "Captcha solve rate per widget", t);
    match app.metrics.area("captcha").and_then(Value::as_object) {
        None => no_data(f, cap_body, NO_AREAS, t),
        Some(m) => {
            let rows = m
                .iter()
                .map(|(w, v)| {
                    row(vec![
                        w.clone(),
                        num(v, "outcomes"),
                        num(v, "solved"),
                        pct(v.get("solve_rate").and_then(Value::as_f64)),
                    ])
                })
                .collect();
            table(
                f,
                cap_body,
                &["Widget", "Outcomes", "Solved", "Solve rate"],
                rows,
                vec![
                    Constraint::Min(24),
                    Constraint::Length(10),
                    Constraint::Length(9),
                    Constraint::Length(11),
                ],
                None,
                t,
            );
        }
    }
}

fn help(f: &mut Frame, area: Rect, t: &Theme) {
    let lines = [
        "Tab / Shift-Tab    next or previous page",
        "1 to 7             jump to a page",
        "Up / Down, j / k   move the selection",
        "Enter              open the selected row",
        "Backspace          back to the previous page",
        "s (Cards)          sort: worst state or card id",
        "f (Cards)          cycle the filter",
        "r                  reload the metrics file",
        "? or Esc           close this help",
        "q or Esc           quit",
    ];
    let w = 56.min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let rect = Rect::new(
        area.x + (area.width.saturating_sub(w)) / 2,
        area.y + (area.height.saturating_sub(h)) / 2,
        w,
        h,
    );
    f.render_widget(Clear, rect);
    let body: Vec<Line> = lines
        .iter()
        .map(|l| Line::styled(l.to_string(), t.text()))
        .collect();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(t.line())
        .title(Line::styled(" Keys ", t.dim()))
        .style(Style::default());
    f.render_widget(Paragraph::new(body).block(block), rect);
}
