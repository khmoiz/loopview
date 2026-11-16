//! Screens. Each page is one topic; widgets come from ratatui.
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Bar, BarChart, BarGroup, Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Tabs,
    Wrap,
};
use ratatui::Frame;
use serde_json::Value;

use crate::app::{App, Page};
use crate::data::{threshold, CardState, Flow, FlowCard, Group, Log, Metrics, State};
use crate::theme::Theme;

const NO_METRICS: &str = "No data. Run python3 -m loop metrics.";
const NO_AREAS: &str = "No data. Run python3 -m loop import.";
const KEYS: &str =
    "Tab page · Enter open · Bksp back · s sort · f filter · r reload · ? keys · q quit";
const FLOW_KEYS: &str = "Tab page · g group · Up/Down scroll · r reload · ? keys · q quit";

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
        .padding("", "")
        .divider(" ");
    f.render_widget(tabs_w, tabs);
    match app.page {
        Page::Flow => flow(f, body, app, t),
        Page::Health => health(f, body, app, t),
        Page::Cards => cards(f, body, app, t),
        Page::Roles => roles(f, body, app, t),
        Page::Failures => failures(f, body, app, t),
        Page::Tokens => tokens(f, body, app, t),
        Page::Resumes => resumes(f, body, app, t),
        Page::Applications => applications(f, body, app, t),
        Page::Models => models(f, body, app, t),
    }
    let keys = if app.page == Page::Flow { FLOW_KEYS } else { KEYS };
    let foot_text = match &app.status {
        Some(s) => format!("{s} · {keys}"),
        None => keys.to_string(),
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

// ---- Flow: the loop as one wire of boxes per group (P3-FLOW-VIEW, P3-FLOW-FIX) ----

/// The boxes on the wire, in order. The names are the stages in loop/flow.py.
const WIRE: [&str; 9] = [
    "orchestrator",
    "release",
    "worker",
    "receipt",
    "reviewer",
    "verdict",
    "refresh",
    "ack",
    "done",
];
/// Narrowest wire box in columns, border included. One space of padding sits inside each border,
/// so "orchestrator" fits on one line.
const WIRE_MIN_BOX: usize = 16;
/// Narrowest side box in columns, border included.
const SIDE_MIN_BOX: usize = 18;
/// Columns from a border to its text: the border and one space.
const PAD: usize = 2;
/// Rows above the lanes: the summary and the reload error (blank when there is none).
const FLOW_HEAD: usize = 2;

/// A box with its text fitted to its width. `h` is its full height in rows, borders included.
#[derive(Clone, Debug, PartialEq)]
struct PlacedBox {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    head: Vec<String>,
    lines: Vec<String>,
    lit: bool,
    /// A wire box has a stem: a junction on its top border, under the wire.
    stem: bool,
}

/// One wire: its boxes, its cells in order from the orchestrator (x, y, glyph), the path index of
/// each lit box's junction (the pulse rests on these, and the wire is lit up to the last one), and
/// its height in rows.
#[derive(Clone, Debug, PartialEq)]
struct Wire {
    boxes: Vec<PlacedBox>,
    path: Vec<(usize, usize, char)>,
    marks: Vec<usize>,
    height: usize,
}

/// Rows and boxes per row for `n` boxes, each at least `min` columns wide, in `width` columns. The
/// boxes share one row when they fit. Otherwise they take the fewest rows, spread evenly.
fn shape(width: usize, n: usize, min: usize) -> (usize, usize) {
    let fits = |w: usize| (w + 1) / (min + 1);
    if fits(width) >= n {
        return (1, n);
    }
    // A wire that wraps keeps one column free on each side for its return path.
    let per_row = fits(width.saturating_sub(2)).max(1);
    let rows = n.div_ceil(per_row);
    (rows, n.div_ceil(rows))
}

/// Left edges of `n` boxes laid across `avail` columns from `offset`, and their one shared width.
/// The spare columns go into the gaps, so the last box ends at the right edge.
fn slots(avail: usize, n: usize, offset: usize) -> (Vec<usize>, usize) {
    let w = (avail + 1 - n) / n;
    let spare = avail + 1 - n - n * w;
    let mut x = offset;
    let mut xs = Vec::with_capacity(n);
    for j in 0..n {
        xs.push(x);
        x += w;
        if j + 1 < n {
            x += 1 + spare / (n - 1) + usize::from(j < spare % (n - 1));
        }
    }
    (xs, w)
}

/// Cuts `s` to `n` columns. A cut text ends with an ellipsis.
fn fit(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    if n == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(n - 1).collect();
    out.push('…');
    out
}

/// Breaks text into lines of at most `width` columns, at spaces only. A word wider than a line is
/// cut with an ellipsis, so a hyphenated name is never split across lines.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let word = fit(word, width);
        if cur.is_empty() {
            cur = word;
        } else if cur.chars().count() + 1 + word.chars().count() <= width {
            cur.push(' ');
            cur.push_str(&word);
        } else {
            out.push(std::mem::replace(&mut cur, word));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn age_text(minutes: Option<f64>) -> String {
    match minutes {
        None => "no data".to_string(),
        Some(m) if m < 1.0 => "<1m".to_string(),
        Some(m) if m < 60.0 => format!("{}m", m.round() as u64),
        Some(m) if m < 2880.0 => format!("{}h", (m / 60.0).round() as u64),
        Some(m) => format!("{}d", (m / 1440.0).round() as u64),
    }
}

fn count_text(n: usize) -> String {
    match n {
        0 => "no cards".to_string(),
        1 => "1 card".to_string(),
        n => format!("{n} cards"),
    }
}

/// "2026-11-16T09:58:00-05:00" becomes "2026-11-16 09:58". Missing times read "no data".
fn short_time(s: Option<&str>) -> String {
    match s {
        Some(s) if !s.is_empty() => s.chars().take(16).collect::<String>().replace('T', " "),
        _ => "no data".to_string(),
    }
}

/// The side boxes' time, without the year: "11-16 09:58".
fn short_clock(s: Option<&str>) -> String {
    let t = short_time(s);
    if t.len() == 16 {
        t[5..].to_string()
    } else {
        t
    }
}

/// Two lines for one card in a box `inner` columns wide: "P3-F7 worker-haiku" and
/// "claude-haiku-5-5 · 4m". The model is cut to fit, so the age always shows.
fn card_lines(c: &FlowCard, inner: usize) -> Vec<String> {
    let code = c.title.split_whitespace().next().unwrap_or(c.card.as_str());
    let profile = c.profile.as_deref().unwrap_or("no data");
    let model = c.served_model.as_deref().unwrap_or("no data");
    let tail = format!(" · {}", age_text(c.minutes_in_stage));
    let keep = inner.saturating_sub(tail.chars().count());
    vec![
        fit(&format!("{code} {profile}"), inner),
        format!("{}{tail}", fit(model, keep)),
    ]
}

fn or_none(lines: Vec<String>, none: &str) -> Vec<String> {
    if lines.is_empty() {
        vec![none.to_string()]
    } else {
        lines
    }
}

/// Rows of a stage box with `n` cards: the name, the count, two lines per card, the borders.
fn stage_height(n: usize) -> usize {
    4 + 2 * n
}

/// A stage box with its cards. Its height is set by the caller.
fn stage_box(x: usize, w: usize, name: &str, cards: &[&FlowCard]) -> PlacedBox {
    let inner = w.saturating_sub(PAD * 2).max(1);
    PlacedBox {
        x,
        y: 0,
        w,
        h: 0,
        head: vec![fit(name, inner), count_text(cards.len())],
        lines: cards.iter().flat_map(|c| card_lines(c, inner)).collect(),
        lit: !cards.is_empty(),
        stem: true,
    }
}

fn box_height(b: &PlacedBox) -> usize {
    b.head.len() + b.lines.len() + 2
}

/// Lays out one wire at `width` columns. Every box is `h` rows high, so the boxes line up across lanes.
///
/// The wire runs along the top of each row of boxes, at the junction over each box. A row that is not
/// the last turns down the right-hand column, runs back left in the gap and drops into the next row.
/// The last row ends at its last box. `marks` holds the junction of each lit box, in order; the wire is
/// lit from the orchestrator up to the last mark.
fn wire_layout(width: usize, stages: &[Vec<&FlowCard>], h: usize) -> Wire {
    let n = WIRE.len();
    let (rows, per_row) = shape(width, n, WIRE_MIN_BOX);
    let (avail, offset) = if rows > 1 { (width - 2, 1) } else { (width, 0) };
    let (xs, w) = slots(avail, per_row, offset);
    let last = width - 1;
    let mut out = Wire {
        boxes: Vec::new(),
        path: Vec::new(),
        marks: Vec::new(),
        height: 0,
    };
    let mut junction = vec![0usize; n];
    let mut y = 0;
    for r in 0..rows {
        let first = r * per_row;
        let m = per_row.min(n - first);
        let boxes: Vec<PlacedBox> = (0..m)
            .map(|j| {
                let i = first + j;
                let mut b = stage_box(xs[j], w, WIRE[i], &stages[i]);
                b.y = y + 1;
                b.h = h;
                b
            })
            .collect();
        let centres: Vec<usize> = boxes.iter().map(|b| b.x + b.w / 2).collect();
        let start = if r == 0 { centres[0] } else { 0 };
        let end = if r + 1 < rows { last } else { centres[m - 1] };
        for x in start..=end {
            let mut ch = '─';
            if let Some(j) = centres.iter().position(|&c| c == x) {
                ch = '┯';
                junction[first + j] = out.path.len();
            }
            if x == 0 && r > 0 {
                ch = '└';
            }
            if x == last && r + 1 < rows {
                ch = '┐';
            }
            out.path.push((x, y, ch));
        }
        let block = 1 + h;
        if r + 1 < rows {
            let gap = y + block;
            for vy in y + 1..gap {
                out.path.push((last, vy, '│'));
            }
            out.path.push((last, gap, '┘'));
            for x in (1..last).rev() {
                out.path.push((x, gap, '─'));
            }
            out.path.push((0, gap, '┌'));
        }
        out.boxes.extend(boxes);
        out.height = y + block;
        y += block + 1;
    }
    out.marks = (0..n)
        .filter(|&i| !stages[i].is_empty())
        .map(|i| junction[i])
        .collect();
    out
}

/// Side boxes (engine, watch, advisor, owner): not on the wire, no lit state. They list the cards of
/// the group shown (all when `group` is None). Returns the boxes and their total height in rows.
fn side_layout(width: usize, flow: &Flow, group: Option<&str>) -> (Vec<PlacedBox>, usize) {
    let (_, per_row) = shape(width, 4, SIDE_MIN_BOX);
    let (xs, w) = slots(width, per_row, 0);
    let inner = w - PAD * 2;
    let mine = |c: &FlowCard| group.map_or(true, |g| c.group == g);
    // The cards of one box: the ids the file names, then the cards staged there. An id with no card
    // in the file is still listed, so the box keeps its work.
    let box_cards = |stage: &str, ids: &[String]| -> (usize, Vec<String>) {
        let staged = flow.cards.iter().filter(|c| c.stage == stage).map(|c| c.card.clone());
        let mut seen: Vec<String> = Vec::new();
        let mut count = 0;
        let mut lines = Vec::new();
        for id in ids.iter().cloned().chain(staged) {
            if seen.contains(&id) {
                continue;
            }
            match flow.cards.iter().find(|c| c.card == id) {
                Some(c) if mine(c) => {
                    count += 1;
                    lines.extend(card_lines(c, inner));
                }
                Some(_) => {}
                None => {
                    count += 1;
                    lines.push(fit(&id, inner));
                }
            }
            seen.push(id);
        }
        (count, lines)
    };
    let (advisor_n, advisor) = box_cards("advisor", &flow.advisor);
    let (owner_n, owner) = box_cards("owner", &flow.owner);
    let events = |l: &Log| {
        let lines: Vec<String> = l.last_events.iter().flat_map(|e| wrap(e, inner)).collect();
        or_none(lines, "no events")
    };
    let specs = [
        (
            "engine",
            format!("last cycle {}", short_clock(flow.engine.last_run.as_deref())),
            events(&flow.engine),
        ),
        (
            "watch",
            format!("last run {}", short_clock(flow.watch.last_run.as_deref())),
            events(&flow.watch),
        ),
        (
            "advisor (Fable runs)",
            count_text(advisor_n),
            or_none(advisor, "no cards"),
        ),
        (
            "owner (waiting for you)",
            count_text(owner_n),
            or_none(owner, "no cards"),
        ),
    ];
    let mut out = Vec::new();
    let mut y = 0;
    for chunk in specs.chunks(per_row) {
        let mut row: Vec<PlacedBox> = chunk
            .iter()
            .enumerate()
            .map(|(j, (title, sub, body))| {
                let mut head = wrap(title, inner);
                head.extend(wrap(sub, inner));
                PlacedBox {
                    x: xs[j],
                    y,
                    w,
                    h: 0,
                    head,
                    lines: body.clone(),
                    lit: false,
                    stem: false,
                }
            })
            .collect();
        let h = row.iter().map(box_height).max().unwrap_or(2);
        for b in &mut row {
            b.h = h;
        }
        out.extend(row);
        y += h + 1;
    }
    (out, y.saturating_sub(1))
}

/// Draws into the Flow page. `top` is the first logical row shown (scrolling).
struct Canvas<'a> {
    buf: &'a mut Buffer,
    area: Rect,
    top: usize,
}

impl Canvas<'_> {
    fn put(&mut self, x: usize, y: usize, s: &str, style: Style) {
        if y < self.top || x >= self.area.width as usize {
            return;
        }
        let row = y - self.top;
        if row >= self.area.height as usize {
            return;
        }
        let width = self.area.width as usize - x;
        let _ = self.buf.set_stringn(
            self.area.x + x as u16,
            self.area.y + row as u16,
            s,
            width,
            style,
        );
    }
}

/// The heavy form of a wire glyph, for lit cells. Under NO_COLOR the shape still says what is lit.
fn heavy(ch: char) -> char {
    match ch {
        '─' => '━',
        '│' => '┃',
        '┯' => '┳',
        '┐' => '┓',
        '┘' => '┛',
        '┌' => '┏',
        '└' => '┗',
        other => other,
    }
}

fn draw_box(c: &mut Canvas, b: &PlacedBox, y0: usize, t: &Theme) {
    let (tl, tr, bl, br, hz, vt, jn) = if b.lit {
        ('╔', '╗', '╚', '╝', '═', '║', '╩')
    } else {
        ('┌', '┐', '└', '┘', '─', '│', '┴')
    };
    let top = y0 + b.y;
    let bottom = top + b.h - 1;
    let edge = if b.lit { t.tab() } else { t.line() };
    let rule: String = std::iter::repeat(hz).take(b.w - 2).collect();
    let fill = " ".repeat(b.w - 2);
    c.put(b.x, top, &format!("{tl}{rule}{tr}"), edge);
    for yy in top + 1..bottom {
        c.put(b.x, yy, &format!("{vt}{fill}{vt}"), edge);
    }
    c.put(b.x, bottom, &format!("{bl}{rule}{br}"), edge);
    if b.stem {
        c.put(b.x + b.w / 2, top, &jn.to_string(), edge);
    }
    let head = if b.lit {
        t.text().add_modifier(Modifier::BOLD)
    } else {
        t.dim()
    };
    let body = if b.lit { t.text() } else { t.dim() };
    for (k, line) in b.head.iter().chain(b.lines.iter()).enumerate() {
        if top + 1 + k >= bottom {
            break;
        }
        let style = if k < b.head.len() { head } else { body };
        c.put(b.x + PAD, top + 1 + k, line, style);
    }
}

/// Draws one wire: its boxes, its cells (lit up to the last lit box), and the pulse on a lit box.
fn draw_wire(c: &mut Canvas, wire: &Wire, y0: usize, tick: u64, t: &Theme) {
    for b in &wire.boxes {
        draw_box(c, b, y0, t);
    }
    let lit_end = wire.marks.last().map_or(0, |&e| e + 1);
    for (i, &(x, y, ch)) in wire.path.iter().enumerate() {
        let (ch, style) = if i < lit_end {
            (heavy(ch), t.tab())
        } else {
            (ch, t.line())
        };
        c.put(x, y0 + y, &ch.to_string(), style);
    }
    // The charge rests on one lit box's junction per tick, in wire order.
    if !wire.marks.is_empty() {
        let at = wire.marks[(tick % wire.marks.len() as u64) as usize];
        let (x, y, _) = wire.path[at];
        c.put(x, y0 + y, "●", t.text().add_modifier(Modifier::BOLD));
    }
}

fn note(f: &mut Frame, area: Rect, msg: &str, t: &Theme) {
    f.render_widget(
        Paragraph::new(Span::styled(msg.to_string(), t.dim())).wrap(Wrap { trim: true }),
        area,
    );
}

fn flow(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let Some(flow) = app.flow.as_ref() else {
        let msg = app
            .flow_error
            .clone()
            .unwrap_or_else(|| format!("No data. Run python3 -m loop flow --board {}.", app.board));
        return note(f, area, &msg, t);
    };
    if area.width < 20 {
        return note(f, area, "Widen the terminal to at least 20 columns.", t);
    }
    let group = app.group();
    let groups = match &group {
        Some(g) => vec![g.clone()],
        None => flow.groups(),
    };
    let w = area.width as usize;
    // One lane per group: its name, its card count, and its cards by wire stage.
    let mut lanes: Vec<(&str, usize, Vec<Vec<&FlowCard>>)> = Vec::new();
    for g in &groups {
        let stages: Vec<Vec<&FlowCard>> = WIRE
            .iter()
            .map(|s| flow.cards.iter().filter(|c| c.group == *g && c.stage == *s).collect())
            .collect();
        lanes.push((g, flow.cards.iter().filter(|c| c.group == *g).count(), stages));
    }
    // Every box in every lane has one height, so the boxes line up across lanes.
    let box_h = lanes
        .iter()
        .filter(|l| l.1 > 0)
        .flat_map(|l| l.2.iter().map(|s| stage_height(s.len())))
        .max()
        .unwrap_or(stage_height(0));
    let mut labels: Vec<(usize, String)> = Vec::new();
    let mut wires: Vec<(usize, Wire)> = Vec::new();
    let mut lanes_total = 0;
    if lanes.is_empty() {
        labels.push((0, "No open cards. Nothing is on the wire.".to_string()));
    }
    for (g, total, stages) in &lanes {
        if *total == 0 {
            labels.push((lanes_total, format!("{g} · no open cards")));
            lanes_total += 2; // the one line, and a blank row under it
            continue;
        }
        if group.is_none() {
            labels.push((lanes_total, format!("{g} · {}", count_text(*total))));
            lanes_total += 1;
        }
        let wire = wire_layout(w, stages, box_h);
        let height = wire.height;
        wires.push((lanes_total, wire));
        lanes_total += height + 1;
    }
    // The side boxes sit at the foot of the page and are always in view. The lanes scroll above them.
    let (side, side_h) = side_layout(w, flow, group.as_deref());
    let body = area.height as usize;
    let side_top = body.saturating_sub(side_h);
    let lanes_h = side_top.saturating_sub(FLOW_HEAD + 1);
    let top = app.scroll.min(lanes_total.saturating_sub(lanes_h));
    let head = format!(
        "Flow of {} · {} · group {} · updated {}",
        flow.board,
        count_text(flow.cards.len()),
        group.as_deref().unwrap_or("all"),
        short_time(Some(&flow.generated)),
    );
    let at = |dy: usize, h: usize| Rect::new(area.x, area.y + dy as u16, area.width, h as u16);
    {
        let mut c = Canvas {
            buf: f.buffer_mut(),
            area: at(0, FLOW_HEAD),
            top: 0,
        };
        c.put(0, 0, &head, t.text());
        if app.flow_error.is_some() {
            c.put(0, 1, "Last reload failed. Showing the last good read.", t.state(State::Amber));
        }
    }
    {
        let mut c = Canvas {
            buf: f.buffer_mut(),
            area: at(FLOW_HEAD, lanes_h),
            top,
        };
        for (ly, text) in &labels {
            c.put(0, *ly, text, t.text());
        }
        for (wy, wire) in &wires {
            draw_wire(&mut c, wire, *wy, app.tick, t);
        }
    }
    {
        let mut c = Canvas {
            buf: f.buffer_mut(),
            area: at(side_top, body - side_top),
            top: 0,
        };
        for b in &side {
            draw_box(&mut c, b, 0, t);
        }
    }
}

// ---- Models: one row per served model ------------------------------------------

fn models(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.models.is_empty() {
        return note(
            f,
            area,
            "No data. Run python3 -m loop metrics (it writes the models section).",
            t,
        );
    }
    let body = section(f, area, "Models served (one row per model that ran; Flags names a fallback)", t);
    let rows = app
        .metrics
        .models
        .iter()
        .map(|m| {
            row(vec![
                m.name.clone(),
                num_opt(m.runs),
                num_opt(m.cards),
                count(m.tokens_in),
                count(m.tokens_out),
                if m.flags.is_empty() {
                    "none".to_string()
                } else {
                    m.flags.join(", ")
                },
            ])
        })
        .collect();
    table(
        f,
        body,
        &["Model", "Runs", "Cards", "Tokens in", "Tokens out", "Flags"],
        rows,
        vec![
            Constraint::Min(18),
            Constraint::Length(6),
            Constraint::Length(6),
            Constraint::Length(11),
            Constraint::Length(11),
            Constraint::Min(20),
        ],
        None,
        t,
    );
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

#[cfg(test)]
mod flow_tests {
    use super::*;

    fn card(stage: &str, code: &str, minutes: f64) -> FlowCard {
        FlowCard {
            card: code.to_string(),
            title: format!("{code} [dev] invented"),
            group: "LOOP".to_string(),
            status: "running".to_string(),
            stage: stage.to_string(),
            action: "execute".to_string(),
            reason: String::new(),
            profile: Some("worker-haiku".to_string()),
            served_model: Some("claude-haiku-5-5".to_string()),
            minutes_in_stage: Some(minutes),
        }
    }

    /// The stage lists in WIRE order, for cards that the test owns.
    fn stages_of(cards: &[FlowCard]) -> Vec<Vec<&FlowCard>> {
        WIRE.iter()
            .map(|s| cards.iter().filter(|c| c.stage == *s).collect())
            .collect()
    }

    #[test]
    fn fit_cuts_with_an_ellipsis_and_wrap_breaks_only_at_spaces() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("ab", 4), "ab");
        assert_eq!(wrap("last run 2026-11-16 09:58", 15), vec!["last run", "2026-11-16", "09:58"]);
        // A hyphenated name longer than the line is cut, never split at its hyphen.
        assert_eq!(wrap("worker-haiku ok", 8), vec!["worker-…", "ok"]);
        assert_eq!(wrap("", 8), Vec::<String>::new());
    }

    #[test]
    fn a_card_keeps_its_age_and_the_model_is_cut_to_fit() {
        let c = card("worker", "P3-F7", 4.0);
        assert_eq!(card_lines(&c, 21), vec!["P3-F7 worker-haiku", "claude-haiku-5-5 · 4m"]);
        assert_eq!(card_lines(&c, 14), vec!["P3-F7 worker-…", "claude-h… · 4m"]);
    }

    #[test]
    fn shape_puts_nine_boxes_in_two_rows_at_130_three_at_80_and_one_at_160() {
        assert_eq!(shape(130, 9, WIRE_MIN_BOX), (2, 5));
        assert_eq!(shape(80, 9, WIRE_MIN_BOX), (3, 3));
        assert_eq!(shape(160, 9, WIRE_MIN_BOX), (1, 9));
    }

    #[test]
    fn every_wire_box_has_one_width_and_one_height_and_its_name_fits() {
        let stages = stages_of(&[]);
        for width in [130, 80] {
            let wire = wire_layout(width, &stages, stage_height(0));
            let w = wire.boxes[0].w;
            for (k, b) in wire.boxes.iter().enumerate() {
                assert_eq!(b.w, w, "box {k} at width {width}");
                assert_eq!(b.h, stage_height(0), "box {k} at width {width}");
                assert_eq!(b.head[0], WIRE[k]);
                assert!(b.x >= 1 && b.x + b.w <= width - 1, "box {k} at {}+{}", b.x, b.w);
            }
            assert!(w - PAD * 2 >= "orchestrator".len(), "width {w}");
        }
    }

    #[test]
    fn the_boxes_widen_to_the_right_edge_of_a_wrapped_row() {
        let wire = wire_layout(130, &stages_of(&[]), stage_height(0));
        let reviewer = &wire.boxes[4];
        assert_eq!(reviewer.x + reviewer.w - 1, 128, "one column of wire room at the right");
    }

    #[test]
    fn every_box_has_its_junction_on_the_wire_row_above_it() {
        for width in [130, 80] {
            let wire = wire_layout(width, &stages_of(&[]), stage_height(0));
            for b in &wire.boxes {
                let centre = b.x + b.w / 2;
                assert!(
                    wire.path.iter().any(|&(x, y, _)| x == centre && y + 1 == b.y),
                    "no junction for {} at width {width}",
                    b.head[0]
                );
            }
        }
    }

    #[test]
    fn the_lit_wire_ends_at_the_furthest_lit_box() {
        let cards = [card("reviewer", "LOOP-9", 12.0)];
        let wire = wire_layout(130, &stages_of(&cards), stage_height(1));
        let reviewer = &wire.boxes[4];
        assert!(reviewer.lit);
        assert_eq!(wire.marks.len(), 1);
        let (x, y, _) = wire.path[wire.marks[0]];
        assert_eq!((x, y), (reviewer.x + reviewer.w / 2, reviewer.y - 1));
        // Cells after the junction exist, but none of them is lit.
        assert!(wire.path.len() > wire.marks[0] + 1);
    }

    #[test]
    fn the_wire_of_a_wrapped_layout_ends_at_done_not_past_it() {
        for width in [130, 80] {
            let wire = wire_layout(width, &stages_of(&[]), stage_height(0));
            let done = &wire.boxes[8];
            let (x, y, _) = *wire.path.last().unwrap();
            assert_eq!((x, y), (done.x + done.w / 2, done.y - 1), "width {width}");
        }
    }

    #[test]
    fn the_pulse_rests_on_lit_box_junctions_in_wire_order() {
        let cards = [card("worker", "P3-F7", 4.0), card("reviewer", "LOOP-9", 12.0)];
        let wire = wire_layout(130, &stages_of(&cards), stage_height(1));
        assert_eq!(wire.marks.len(), 2);
        let lit: Vec<(usize, usize)> = wire
            .boxes
            .iter()
            .filter(|b| b.lit)
            .map(|b| (b.x + b.w / 2, b.y - 1))
            .collect();
        let pulses: Vec<(usize, usize)> = wire.marks.iter().map(|&m| (wire.path[m].0, wire.path[m].1)).collect();
        assert_eq!(pulses, lit);
    }

    #[test]
    fn no_lit_box_means_no_pulse_and_no_lit_wire() {
        let wire = wire_layout(130, &stages_of(&[]), stage_height(0));
        assert!(wire.marks.is_empty());
    }

    #[test]
    fn stage_boxes_share_the_height_the_lanes_set() {
        // Two cards in one box make it taller; every other box in the wire takes the same height.
        let cards = [card("worker", "P3-F7", 4.0), card("worker", "P3-F8", 4.0)];
        let wire = wire_layout(130, &stages_of(&cards), stage_height(2));
        assert!(wire.boxes.iter().all(|b| b.h == stage_height(2)));
        assert_eq!(wire.boxes[2].head[1], "2 cards");
    }
}
