//! Screens. Each page is one topic; widgets come from ratatui.
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Bar, BarChart, BarGroup, Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Tabs,
    Wrap,
};
use ratatui::Frame;
use serde_json::Value;

use crate::app::{App, Page};
use crate::data::{self, threshold, CardState, Flow, FlowCard, Group, Log, Metrics, State};
use crate::theme::{
    nearest_256, Theme, FLOW_AMBER as AMBER_C, FLOW_DIM as DIM_C, FLOW_LINE as LINE_C,
    FLOW_RUN as RUN_C, FLOW_SEL as SEL_C, FLOW_STUCK as STUCK_C, FLOW_TEXT as TEXT_C,
};

const NO_METRICS: &str = "No data. Run python3 -m loop metrics.";
const NO_AREAS: &str = "No data. Run python3 -m loop import.";
const KEYS: &str =
    "Tab page · Enter open · Bksp back · s sort · f filter · r reload · ? keys · q quit";
// Only keys that work on the Flow page. Enter and / are not built yet (see the card's deviations).
const FLOW_KEYS: &str = "Tab page · ↑↓ select · g lane · d done list · r reload · ? keys · q quit";

pub fn draw(f: &mut Frame, app: &App, t: &Theme) {
    let [head, tabs, body, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let mut title = header(app, t);
    if !app.text.is_empty() {
        title.spans.push(Span::styled(" · ", t.dim()));
        title.spans.push(Span::styled(
            format!("filter: {} (Backspace clears)", app.text),
            t.text(),
        ));
    }
    f.render_widget(Paragraph::new(title), head);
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
    if let (Page::Flow, Some(flow)) = (app.page, app.flow.as_ref()) {
        return flow_header(flow, app, t);
    }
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

/// The Flow page's title line: `loopview · jobhunter · live · flow 15:33:42`. A file older than
/// 10 minutes shows `▲ stale 14m` in place of `live`.
fn flow_header(flow: &Flow, app: &App, t: &Theme) -> Line<'static> {
    let state = match data::parse_iso(&flow.generated).map(|g| (app.now - g) / 60) {
        Some(m) if m > 10 => Span::styled(format!("▲ stale {m}m"), paint(t, AMBER_C)),
        _ => Span::styled("live", t.text()),
    };
    let clock = flow.generated.get(11..19).unwrap_or("?").to_string();
    Line::from(vec![
        Span::styled("loopview", t.text()),
        Span::styled(" · ", t.dim()),
        Span::styled(app.board.clone(), t.text()),
        Span::styled(" · ", t.dim()),
        state,
        Span::styled(" · flow ", t.dim()),
        Span::styled(clock, t.text()),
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
    // The name gets what the other four columns (59 columns with gaps) leave.
    let name_w = (list_body.width as usize).saturating_sub(59).max(12);
    let rows = visible
        .iter()
        .map(|c| {
            let s = c.state();
            Row::new(vec![
                Cell::from(Line::from(Span::styled(
                    card_state_text(s),
                    t.card_state(s),
                ))),
                Cell::from(match (c.heavy, name_w) {
                    (Some(true), w) => format!("⚠ {}", clip(&app.metrics.name(&c.id), w.saturating_sub(2))),
                    (_, w) => clip(&app.metrics.name(&c.id), w),
                }),
                Cell::from(c.tries.to_string()),
                Cell::from(c.first_pass_text()),
                Cell::from(c.final_action()),
            ])
        })
        .collect();
    let sel = if visible.is_empty() {
        None
    } else {
        Some(app.selected())
    };
    let [table_area, legend_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(list_body);
    table(
        f,
        table_area,
        &["State", "Card", "Tries", "First pass", "Final action"],
        rows,
        vec![
            Constraint::Length(10),
            Constraint::Length(name_w as u16),
            Constraint::Length(6),
            Constraint::Length(23),
            Constraint::Min(16),
        ],
        sel,
        t,
    );
    f.render_widget(
        Paragraph::new(Line::styled(
            "First pass counts verdicts. Tries count receipts.",
            t.dim(),
        )),
        legend_area,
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
        Line::from(format!(
            "Done without ack {}",
            value_text(app.metrics.done_without_ack())
        )),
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
        .filter(|c| c.escalations > 0 || c.done_without_ack == Some(true))
        .collect();
    if findings.is_empty() {
        let msg = match app.metrics.done_without_ack() {
            Some(n) if n > 0.0 => {
                format!("Done without ack {n}: the metrics file lists no card ids for it.")
            }
            _ => "No findings.".to_string(),
        };
        return no_data(f, find_body, &msg, t);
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


fn note(f: &mut Frame, area: Rect, msg: &str, t: &Theme) {
    f.render_widget(
        Paragraph::new(Span::styled(msg.to_string(), t.dim())).wrap(Wrap { trim: true }),
        area,
    );
}

// ---- Flow page: strip, wire and card table (docs/design/loopview-flow.md) ----------------------

/// Pipeline stages in wire order. `owner`, `advisor` and `done` are fixed columns after them, so
/// the `done` entry of this list is not a column of its own.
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


/// Width bands (section 4): compact below 100 columns, standard 100 to 159, wide from 160.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Band {
    Compact,
    Standard,
    Wide,
}

fn band_of(width: usize) -> Band {
    match width {
        0..=99 => Band::Compact,
        100..=159 => Band::Standard,
        _ => Band::Wide,
    }
}

/// A wire column: the plan stage, a pipeline stage, or one of the three fixed ones.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Col {
    Plan,
    Stage(usize),
    Owner,
    Advisor,
    Done,
}

fn col_of(c: &FlowCard) -> Col {
    match (c.state.as_str(), c.wire_stage.as_str()) {
        ("done", _) | (_, "done") => Col::Done,
        ("on_you", _) | (_, "owner") => Col::Owner,
        // Queued cards wait for the orchestrator column on every lane, whatever their wire stage.
        ("queued", _) => Col::Stage(0),
        (_, "advisor") => Col::Advisor,
        (_, "plan") => Col::Plan,
        (_, s) => Col::Stage(WIRE[..8].iter().position(|w| *w == s).unwrap_or(0)),
    }
}

/// The column name. At 80 columns the plan column is abbreviated to `pl`.
fn col_label(c: Col, band: Band) -> &'static str {
    match c {
        Col::Plan if band == Band::Compact => "pl",
        Col::Plan => "plan",
        Col::Stage(i) => WIRE[i],
        Col::Owner => "owner",
        Col::Advisor => "advisor",
        Col::Done => "done",
    }
}

/// The wire columns: plan, then the stages that hold a card (all of them when wide), then owner,
/// advisor, done.
fn columns(cards: &[&FlowCard], band: Band) -> Vec<Col> {
    let mut v = vec![Col::Plan];
    v.extend(
        (0..8)
            .filter(|&i| band == Band::Wide || cards.iter().any(|c| col_of(c) == Col::Stage(i)))
            .map(Col::Stage),
    );
    v.extend([Col::Owner, Col::Advisor, Col::Done]);
    v
}

fn state_mark(s: &str) -> &'static str {
    match s {
        "run" => "▶",
        "stuck" => "!",
        "on_you" => "■",
        "queued" => "·",
        "done" => "✓",
        _ => " ",
    }
}

fn state_word(s: &str) -> &'static str {
    match s {
        "run" => "run",
        "stuck" => "stuck",
        "on_you" => "on you",
        "queued" => "queued",
        "done" => "done",
        _ => "",
    }
}

/// Worse states first: stuck, then on you, then run, then queued, then done.
fn state_rank(s: &str) -> u8 {
    match s {
        "stuck" => 0,
        "on_you" => 1,
        "run" => 2,
        "queued" => 3,
        _ => 4,
    }
}

fn paint(t: &Theme, c: (u8, u8, u8)) -> Style {
    if !t.colour {
        return Style::default();
    }
    let col = if t.truecolor {
        Color::Rgb(c.0, c.1, c.2)
    } else {
        Color::Indexed(nearest_256(c))
    };
    Style::default().fg(col)
}

fn state_colour(t: &Theme, s: &str) -> Style {
    match s {
        "run" => paint(t, RUN_C),
        "stuck" => paint(t, STUCK_C),
        "on_you" => paint(t, AMBER_C),
        "done" => paint(t, DIM_C),
        _ => paint(t, TEXT_C),
    }
}

fn sel_style(t: &Theme) -> Style {
    if t.colour {
        Style::default().bg(match t.truecolor {
            true => Color::Rgb(SEL_C.0, SEL_C.1, SEL_C.2),
            false => Color::Indexed(nearest_256(SEL_C)),
        })
    } else {
        Style::default().add_modifier(Modifier::REVERSED)
    }
}

/// Minutes in the current state; 0 when the file has none.
fn minutes(c: &FlowCard) -> f64 {
    c.minutes_in_stage.unwrap_or(0.0)
}

/// `3m`, `1h 10m`, `4d 14h`. Two units at most. Empty when unknown.
fn age_text(min: Option<f64>) -> String {
    let Some(m) = min else {
        return String::new();
    };
    let m = m.max(0.0).round() as u64;
    if m < 60 {
        format!("{m}m")
    } else if m < 1440 {
        match m % 60 {
            0 => format!("{}h", m / 60),
            r => format!("{}h {r}m", m / 60),
        }
    } else {
        match (m % 1440) / 60 {
            0 => format!("{}d", m / 1440),
            h => format!("{}d {h}h", m / 1440),
        }
    }
}

/// The clock of an ISO time, `15:32`. `?` when the text is not one.
fn clock(s: &str) -> &str {
    s.get(11..16).unwrap_or("?")
}

/// Cuts or pads text to `n` columns. A cut ends in `…`.
fn pad(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len > n {
        let head: String = s.chars().take(n.saturating_sub(1)).collect();
        format!("{head}…")
    } else {
        format!("{s}{}", " ".repeat(n - len))
    }
}

/// Text of the card title without the card code and the tags, e.g. `[fix]`.
fn clean_title(code: &str, title: &str) -> String {
    let mut s = title.trim();
    if let Some(rest) = s.strip_prefix(code) {
        s = rest.trim_start();
    }
    while s.starts_with('[') {
        match s.find(']') {
            Some(i) => s = s[i + 1..].trim_start(),
            None => break,
        }
    }
    s.to_string()
}

fn group_name(flow: &Flow, g: &str) -> String {
    let default = match g {
        "LOOP" => "loop tooling",
        "P2" => "resume",
        "P3" => "apply",
        _ => "",
    };
    flow.group_names
        .get(g)
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

/// The strip's HEALTH part. The file's `health` wins; else the first metric that is not green.
fn health_spans(flow: &Flow, app: &App, t: &Theme) -> Vec<Span<'static>> {
    let (state, cause) = match &flow.health {
        Some((s, c)) => (s.clone(), c.clone()),
        None => {
            let cause = app
                .metrics
                .metrics
                .iter()
                .find(|m| m.state != State::Green)
                .map(|m| format!("{} {}", m.name.replace('_', " "), m.value.map_or(String::new(), |v| v.to_string())))
                .unwrap_or_default();
            (app.metrics.overall.word().to_string(), cause.trim().to_string())
        }
    };
    let press = " (press 2)";
    match state.as_str() {
        "green" => vec![Span::styled("✓ HEALTH green", t.dim())],
        "amber" | "red" => {
            let (mark, style) = if state == "amber" {
                ("▲", paint(t, AMBER_C))
            } else {
                ("✕", paint(t, STUCK_C))
            };
            let why = if cause.is_empty() { state.clone() } else { format!("{state}: {cause}") };
            vec![Span::styled(format!("{mark} HEALTH {why}{press}"), style)]
        }
        _ => vec![Span::styled("? HEALTH no data (press 2)", t.dim())],
    }
}

fn watch_spans(w: &Log, t: &Theme) -> Vec<Span<'static>> {
    let Some(time) = w.last_run.as_deref() else {
        return vec![Span::styled("WATCH ? no data", t.dim())];
    };
    match w.alerts.first() {
        Some(first) => vec![Span::styled(
            format!("WATCH ▲ {} · {} open alerts: {first}", clock(time), w.alerts.len()),
            paint(t, AMBER_C),
        )],
        None => vec![Span::styled(format!("WATCH ✓ {} · no open alerts", clock(time)), t.text())],
    }
}

fn engine_spans(e: &Log, long: bool, t: &Theme) -> Vec<Span<'static>> {
    let Some(time) = e.last_cycle.as_deref().or(e.last_run.as_deref()) else {
        return vec![Span::styled("ENGINE ? no cycle recorded", t.dim())];
    };
    let bad_status = e.status.as_deref().is_some_and(|s| s != "ok");
    let (mark, style) = if !e.refused.is_empty() {
        ("▲", paint(t, AMBER_C))
    } else if e.errors > 0 || bad_status {
        ("!", paint(t, STUCK_C))
    } else {
        ("✓", t.dim())
    };
    let errors = if e.errors == 0 { "no errors".to_string() } else { format!("{} errors", e.errors) };
    let mut rest = format!(" · {errors}");
    if let Some((code, reason)) = e.refused.first() {
        if !long {
            rest += &format!(" · {code} release refused");
        } else {
            rest += &format!(" · {} release refused: {code} ({reason})", e.refused.len());
        }
    }
    if let Some(r) = &e.last_release {
        rest += &format!(" · last release {r}");
    }
    vec![
        Span::styled(format!("ENGINE {mark} {}", clock(time)), style),
        Span::styled(rest, t.text()),
    ]
}

/// The strip's MEM line (loop/flow.py read_system). Amber when the memory gate is shut. Long form from 120 columns.
fn mem_spans(flow: &Flow, long: bool, t: &Theme) -> Vec<Span<'static>> {
    let Some(s) = flow.system.as_ref() else {
        return vec![Span::styled("MEM ? no system block", t.dim())];
    };
    let free = s.mem_free_pct.map_or("MEM ?".to_string(), |p| format!("MEM {p:.0}%"));
    let (mark, style) = match s.gate_ok {
        Some(false) => ("▲", paint(t, AMBER_C)),
        Some(true) => ("✓", t.text()),
        None => ("?", t.dim()),
    };
    let llm = match s.llm_rss_gb {
        None => "LLM ?".to_string(),
        Some(r) if r <= 0.0 => "LLM off".to_string(), // no process: ps found none, so the sum is 0.0
        Some(r) => {
            let state = match s.llm_loaded {
                Some(true) if long => " loaded",
                Some(false) if long => " idle",
                _ => "",
            };
            format!("LLM {r:.1}G{state}")
        }
    };
    let text = if long {
        let gate = s.gate_threshold_pct.map_or(String::new(), |g| format!(" (gate {g:.0}%)"));
        let agents = match (s.agents, s.agents_rss_gb) {
            (Some(n), Some(r)) => format!("agents {n} · {r:.1}G"),
            (Some(n), None) => format!("agents {n}"),
            _ => "agents ?".to_string(),
        };
        format!("{free} free {mark}{gate} · {llm} · {agents}")
    } else {
        format!("{free} {mark} · {llm}")
    };
    vec![Span::styled(text, style)]
}

/// The strip's counts. Zero counts are dim.
fn count_spans(cards: &[&FlowCard], sep: &'static str, t: &Theme) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for s in ["run", "stuck", "on_you", "queued", "done"] {
        let n = cards.iter().filter(|c| c.state == s).count();
        let style = if n == 0 { t.dim() } else { state_colour(t, s) };
        if !spans.is_empty() {
            spans.push(Span::raw(sep));
        }
        spans.push(Span::styled(format!("{} {} {n}", state_mark(s), state_word(s)), style));
    }
    spans.push(Span::styled(format!("{sep}= {} cards", cards.len()), t.dim()));
    spans
}

fn join(parts: Vec<Vec<Span<'static>>>, sep: &'static str, t: &Theme) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(sep, t.line()));
        }
        spans.extend(p);
    }
    Line::from(spans)
}

/// One chip: the cards of a lane in one column. The worst state shows first, with its codes; the
/// others are a count. Queued and done chips show a count and the state word. Returns (text, state).
fn chip(cells: &[&FlowCard], col: Col, band: Band, limit: usize) -> Option<(String, String)> {
    let worst = cells.iter().map(|c| c.state.as_str()).min_by_key(|s| state_rank(s))?;
    let n = cells.len();
    let compact = band == Band::Compact;
    let text = match worst {
        _ if col == Col::Plan => {
            let round = cells.iter().filter_map(|c| c.round).max().unwrap_or(1);
            format!("[{} plan {round}/3]", state_mark(worst))
        }
        "queued" => format!("[· {n} queued]"),
        "done" if compact => format!("[✓ {n}]"),
        "done" => format!("[✓ {n} done]"),
        _ if limit == 0 || (compact && matches!(col, Col::Owner | Col::Advisor)) => {
            format!("[{} {n}]", state_mark(worst))
        }
        _ => {
            let codes: Vec<&str> = cells
                .iter()
                .filter(|c| c.state == worst)
                .map(|c| c.code.as_str())
                .collect();
            let shown = codes.len().min(limit);
            let rest = n - shown;
            let more = if rest > 0 { format!(" +{rest}") } else { String::new() };
            format!("[{} {}{more}]", state_mark(worst), codes[..shown].join(", "))
        }
    };
    Some((text, worst.to_string()))
}

/// The chips of every lane in every column, at one code limit (see `chip`).
fn lane_chips(groups: &[String], cards: &[&FlowCard], cols: &[Col], band: Band, limit: usize) -> Vec<Vec<Option<(String, String)>>> {
    groups
        .iter()
        .map(|g| {
            let mine: Vec<&FlowCard> = cards.iter().filter(|c| c.group == *g).copied().collect();
            cols.iter()
                .map(|col| {
                    let cell: Vec<&FlowCard> =
                        mine.iter().filter(|c| col_of(c) == *col).copied().collect();
                    chip(&cell, *col, band, limit)
                })
                .collect()
        })
        .collect()
}

fn blank(w: usize) -> Vec<(char, Style)> {
    vec![(' ', Style::default()); w]
}

fn put(cells: &mut [(char, Style)], x: usize, s: &str, style: Style) {
    for (i, ch) in s.chars().enumerate() {
        if let Some(c) = cells.get_mut(x + i) {
            *c = (ch, style);
        }
    }
}

fn fill(cells: &mut [(char, Style)], x: usize, n: usize, ch: char, style: Style) {
    for i in x..x + n {
        if let Some(c) = cells.get_mut(i) {
            *c = (ch, style);
        }
    }
}

fn to_line(cells: Vec<(char, Style)>) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut cur = Style::default();
    for (ch, st) in cells {
        if !buf.is_empty() && st != cur {
            spans.push(Span::styled(std::mem::take(&mut buf), cur));
        }
        cur = st;
        buf.push(ch);
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, cur));
    }
    Line::from(spans)
}

/// The wire: a names row, one row per lane with a card, and a legend row. Chips sit in one grid:
/// each column is as wide as its widest chip or its name, and the spare width goes to the joins.
fn wire_lines(flow: &Flow, cards: &[&FlowCard], band: Band, w: usize, tick: u64, t: &Theme) -> Vec<Line<'static>> {
    let groups: Vec<String> = flow
        .groups()
        .into_iter()
        .filter(|g| cards.iter().any(|c| c.group == *g))
        .collect();
    let cols = columns(cards, band);
    let n = cols.len();
    let label_w = if band == Band::Wide { 20 } else { 6 };
    // A join is 2 wire characters, or 1 below 100 columns where the plan column needs the room.
    let join_min = if band == Band::Compact { 1 } else { 2 };
    // Chips show as many card codes as the width allows: the band's maximum first, then fewer,
    // then counts only (limit 0).
    let cap = match band {
        Band::Compact => 1,
        Band::Standard => 2,
        Band::Wide => 3,
    };
    let mut limit = cap;
    let (lanes, cw) = loop {
        let lanes = lane_chips(&groups, cards, &cols, band, limit);
        let cw: Vec<usize> = (0..n)
            .map(|k| {
                let widest = lanes
                    .iter()
                    .filter_map(|l| l[k].as_ref())
                    .map(|(s, _)| s.chars().count())
                    .max()
                    .unwrap_or(0);
                widest.max(col_label(cols[k], band).chars().count())
            })
            .collect();
        let fits = label_w + 2 + cw.iter().sum::<usize>() + join_min * (n - 1) <= w;
        if fits || limit == 0 {
            break (lanes, cw);
        }
        limit -= 1;
    };
    // seg[k] is the wire before column k (seg[0] is the lead-in); seg[n] is the tail, not drawn.
    let joins = n - 1;
    let used = label_w + 2 + cw.iter().sum::<usize>() + join_min * joins;
    let extra = w.saturating_sub(used);
    let mut seg = vec![2usize; n + 1];
    seg[n] = 0;
    for k in 1..n {
        seg[k] = join_min + extra / joins + usize::from(k - 1 < extra % joins);
    }
    let mut xs = Vec::with_capacity(n);
    let mut x = label_w + seg[0];
    for k in 0..n {
        xs.push(x);
        x += cw[k] + seg[k + 1];
    }
    let mut out = Vec::new();
    let mut names = blank(w);
    for k in 0..n {
        put(&mut names, xs[k], col_label(cols[k], band), t.dim());
    }
    out.push(to_line(names));
    for (gi, g) in groups.iter().enumerate() {
        let chips = &lanes[gi];
        let lit_upto = (0..n)
            .filter(|&k| {
                matches!(&chips[k], Some((_, s)) if s.as_str() == "run" || s.as_str() == "stuck")
            })
            .max();
        // The lit wire runs from the left end to the last chip with a run or stuck card.
        let lit = |k: usize| lit_upto.is_some_and(|u| k <= u);
        let wire_char = |l: bool| if l { '━' } else { '─' };
        let wire_style = |l: bool| if l { paint(t, TEXT_C) } else { paint(t, LINE_C) };
        let mut c = blank(w);
        let label = match band {
            Band::Wide => format!(" {:<4} {:<14}", g, group_name(flow, g)),
            _ => format!(" {:<4} ", g),
        };
        put(&mut c, 0, &label, t.text());
        for k in 0..n {
            let start = xs[k] - seg[k];
            fill(&mut c, start, seg[k], wire_char(lit(k)), wire_style(lit(k)));
        }
        for k in 0..n {
            fill(&mut c, xs[k], cw[k], wire_char(lit(k + 1)), wire_style(lit(k + 1)));
            if let Some((text, st)) = &chips[k] {
                put(&mut c, xs[k], text, state_colour(t, st));
            }
        }
        // The pulse: one dot on the lit wire, one step per tick, only on a lane with a run card.
        let runs = cards.iter().any(|c| c.group == *g && c.state == "run");
        let lit_xs: Vec<usize> = (0..n)
            .filter(|&k| lit(k))
            .flat_map(|k| (xs[k] - seg[k])..xs[k])
            .collect();
        if runs && !lit_xs.is_empty() {
            let at = lit_xs[tick as usize % lit_xs.len()];
            put(&mut c, at, "●", paint(t, RUN_C));
        }
        out.push(to_line(c));
    }
    let legend: Vec<String> = groups
        .iter()
        .map(|g| match group_name(flow, g) {
            name if name.is_empty() => g.clone(),
            name => format!("{g} = {name}"),
        })
        .collect();
    out.push(Line::from(Span::styled(format!("lanes: {}", legend.join(" · ")), t.dim())));
    out
}

/// Table grid (section 4): width and gap of each column after the mark. WHY takes the rest.
fn grid(band: Band) -> Vec<(usize, usize)> {
    match band {
        Band::Compact => vec![(8, 1), (14, 1), (8, 1), (10, 1), (8, 1)],
        Band::Standard => vec![(8, 2), (14, 2), (12, 2), (17, 1), (9, 2)],
        Band::Wide => vec![(8, 2), (14, 2), (12, 2), (12, 2), (17, 1), (9, 2), (14, 2)],
    }
}

/// The table's column names, in grid order. The last one is WHY.
fn header_names(band: Band) -> Vec<&'static str> {
    match band {
        Band::Compact => vec!["STATE", "CARD", "STAGE", "MODEL", "IN STATE"],
        Band::Standard => vec!["STATE", "CARD", "STAGE", "MODEL", "IN STATE"],
        Band::Wide => vec!["STATE", "CARD", "NEXT", "STAGE", "MODEL", "IN STATE", "AFTER"],
    }
}

/// One table line: mark, the cells in grid order, then WHY in the rest of the width.
fn table_row(band: Band, cells: Vec<(String, Style)>, why: (String, Style), sel: bool, t: &Theme) -> Line<'static> {
    let g = grid(band);
    let mut spans = vec![Span::styled(if sel { "▌" } else { " " }, t.text())];
    for ((text, style), (width, gap)) in cells.into_iter().zip(g.iter()) {
        spans.push(Span::styled(pad(&text, *width), style));
        spans.push(Span::raw(" ".repeat(*gap)));
    }
    spans.push(Span::styled(why.0, why.1));
    let line = Line::from(spans);
    if sel {
        line.style(sel_style(t))
    } else {
        line
    }
}

fn table_header(band: Band, t: &Theme) -> Line<'static> {
    let names = header_names(band);
    let cells: Vec<(String, Style)> = names.iter().map(|n| (n.to_string(), t.dim())).collect();
    let why = if band == Band::Compact { "WHY → NEXT" } else { "WHY, AND WHAT IS NEXT" };
    table_row(band, cells, (why.to_string(), t.dim()), false, t)
}

/// The WHY cell of a card and, when the cell is too narrow, the action for its own line.
fn why_cell(c: &FlowCard, width: usize, done: &[&str]) -> (String, Option<String>) {
    match c.state.as_str() {
        "stuck" | "on_you" => {
            let (cause_d, action_d) = if c.state == "stuck" {
                ("stuck", "no next action recorded")
            } else {
                ("paused", "resume or archive?")
            };
            let cause: &str = if c.cause.is_empty() { cause_d } else { &c.cause };
            let action: &str = if c.next_action.is_empty() { action_d } else { &c.next_action };
            let full = format!("{cause}: {action}");
            if full.chars().count() <= width {
                (full, None)
            } else {
                (cause.to_string(), Some(action.to_string()))
            }
        }
        "queued" => {
            let mut head = String::new();
            if let Some(r) = &c.refused {
                head += &format!("▲ refused: {r} · ");
            }
            if c.cause.starts_with("paused by") {
                head += &format!("{} · ", c.cause);
            }
            let open: Vec<&str> = c
                .parents
                .iter()
                .map(|p| p.as_str())
                .filter(|p| !done.contains(p))
                .collect();
            let full = if open.is_empty() {
                match head.trim_end_matches(" · ") {
                    "" => "no open parents".to_string(),
                    h => h.to_string(),
                }
            } else {
                format!("{head}after {}", open.join(", "))
            };
            if full.chars().count() <= width || open.len() < 2 {
                (full, None)
            } else {
                (format!("{head}after {} +{}", open[0], open.len() - 1), None)
            }
        }
        "done" => (clean_title(&c.code, &c.title), None),
        // A running card has no WHY of its own: show its next action, else where it is.
        _ if c.state == "run" => {
            let why = if c.next_action.is_empty() { format!("running at {}", c.wire_stage) } else { c.next_action.clone() };
            (why, None)
        }
        _ => (String::new(), None),
    }
}

/// Rows of one card: its table line, and the action line when the WHY cell cannot hold it.
fn card_lines(c: &FlowCard, band: Band, w: usize, sel: bool, oldest_you: bool, done: &[&str], t: &Theme) -> Vec<Line<'static>> {
    let g = grid(band);
    let fixed = 1 + g.iter().map(|(wd, gap)| wd + gap).sum::<usize>();
    let why_w = w.saturating_sub(fixed);
    // IN STATE: the fifth column, or the sixth when the wide band adds NEXT.
    let (age_w, _) = g[if band == Band::Wide { 5 } else { 4 }];
    let warn = (c.state == "run" && minutes(c) > 60.0) || oldest_you;
    let age = match age_text(c.minutes_in_stage) {
        a if a.is_empty() => " ".repeat(age_w),
        a => format!("{:>nw$} {}", a, if warn { "▲" } else { " " }, nw = age_w - 2),
    };
    let stage = match c.state.as_str() {
        "on_you" => "owner".to_string(),
        _ if c.wire_stage == "advisor" => "advisor".to_string(),
        _ if band == Band::Compact && c.wire_stage == "orchestrator" => "orch.".to_string(),
        _ => c.wire_stage.clone(),
    };
    let model = match (&c.served_model, c.state.as_str()) {
        (_, "on_you") | (None, _) => String::new(),
        (Some(m), _) if band == Band::Compact => m.strip_prefix("claude-").unwrap_or(m).to_string(),
        (Some(m), _) => m.clone(),
    };
    // The selected row is drawn on the selection background, so every cell uses the text colour.
    let model_style = if !sel && c.model_source.as_deref() == Some("cfg") { t.dim() } else { t.text() };
    let bold = matches!(c.state.as_str(), "stuck" | "on_you");
    let emph = |s: Style| if bold { s.add_modifier(Modifier::BOLD) } else { s };
    let (why, action) = why_cell(c, why_w, done);
    let mut cells = vec![
        (format!("{} {}", state_mark(&c.state), state_word(&c.state)), emph(state_colour(t, &c.state))),
        (c.code.clone(), emph(t.text())),
    ];
    if band == Band::Wide {
        cells.push((next_stage(c), t.text()));
    }
    cells.push((stage, t.text()));
    cells.push((model, model_style));
    cells.push((age, t.text()));
    if band == Band::Wide {
        let after_style = if sel { t.text() } else { t.dim() };
        cells.push((open_parents(c, done).join(", "), after_style));
    }
    let mut lines = vec![table_row(band, cells, (why, emph(t.text())), sel, t)];
    if let Some(a) = action {
        let indent = " ".repeat(1 + g[0].0 + g[0].1);
        lines.push(Line::from(vec![
            Span::raw(indent),
            Span::styled(format!("└ {a}"), t.text()),
        ]));
    }
    lines
}

/// The title line under a row: `└ <title>`, dim, at the CARD column.
fn title_line(c: &FlowCard, band: Band, t: &Theme) -> Line<'static> {
    let g = grid(band);
    let indent = " ".repeat(1 + g[0].0 + g[0].1);
    Line::from(vec![
        Span::raw(indent),
        Span::styled(format!("└ {}", clean_title(&c.code, &c.title)), t.dim()),
    ])
}

/// The queued cards in one line (section 5, rule 5): the refused card, then the oldest, then the count.
fn queued_line(q: &[&FlowCard], t: &Theme) -> Line<'static> {
    let refused = q.iter().find(|c| c.refused.is_some()).copied();
    let mut parts: Vec<String> = Vec::new();
    if let Some(r) = refused {
        parts.push(format!("▲ {} release refused", r.code));
    }
    if let Some(first) = q.iter().find(|c| Some(**c) != refused) {
        let open: Vec<&str> = first.parents.iter().map(|p| p.as_str()).collect();
        let after = if open.is_empty() { String::new() } else { format!(" after {}", open[0]) };
        parts.push(format!("{}{after}", first.code));
    }
    let more = q.len().saturating_sub(parts.len());
    if more > 0 {
        parts.push(format!("+{more} ↓"));
    }
    Line::from(Span::styled(format!("· queued {} · {}", q.len(), parts.join(" · ")), t.text()))
}

/// How much of the table is shown. The first level that fits is used (section 5). Title lines go
/// by group, run first: the stuck titles are the last to go.
#[derive(Clone, Copy)]
struct Level {
    /// Title lines for run, stuck and on you, in that order.
    titles: [bool; 3],
    blanks: bool,
    collapse: bool,
}

const LEVELS: [Level; 6] = [
    Level { titles: [true, true, true], blanks: true, collapse: false },
    Level { titles: [false, true, true], blanks: true, collapse: false },
    Level { titles: [false, false, true], blanks: true, collapse: false },
    Level { titles: [false, false, false], blanks: true, collapse: false },
    Level { titles: [false, false, false], blanks: false, collapse: false },
    Level { titles: [false, false, false], blanks: false, collapse: true },
];

/// The table body: run, stuck, on you, then queued. Each group is sorted by the longest time.
/// Returns the lines and the index of the selected card's first line (None when its row is not drawn).
fn table_body(cards: &[&FlowCard], band: Band, w: usize, lvl: Level, done: &[&str], sel: Option<&str>, t: &Theme) -> (Vec<Line<'static>>, Option<usize>) {
    let mut groups: Vec<Vec<&FlowCard>> = ["run", "stuck", "on_you", "queued"]
        .iter()
        .map(|s| {
            let mut v: Vec<&FlowCard> = cards.iter().filter(|c| c.state == *s).copied().collect();
            v.sort_by(|a, b| minutes(b).total_cmp(&minutes(a)));
            v
        })
        .collect();
    let oldest_you = groups[2].first().map(|c| c.card.clone());
    let mut out = Vec::new();
    let mut sel_at = None;
    for gi in 0..groups.len() {
        let g = std::mem::take(&mut groups[gi]);
        if g.is_empty() {
            continue;
        }
        if lvl.blanks && !out.is_empty() {
            out.push(Line::from(""));
        }
        if gi == 3 && lvl.collapse {
            out.push(queued_line(&g, t));
            continue;
        }
        for c in g {
            let is_sel = sel == Some(c.card.as_str());
            if is_sel {
                sel_at = Some(out.len());
            }
            let oldest = oldest_you.as_deref() == Some(c.card.as_str());
            out.extend(card_lines(c, band, w, is_sel, oldest, done, t));
            if gi < 3 && lvl.titles[gi] {
                out.push(title_line(c, band, t));
            }
        }
    }
    (out, sel_at)
}

/// The done line: `✓ 22 done · last P3-B2 14m ago · d: done list`.
fn done_line(cards: &[&FlowCard], t: &Theme) -> Line<'static> {
    let done: Vec<&FlowCard> = cards.iter().filter(|c| c.state == "done").copied().collect();
    if done.is_empty() {
        return Line::from(Span::styled("✓ 0 done", t.dim()));
    }
    let last = done
        .iter()
        .min_by(|a, b| minutes(a).total_cmp(&minutes(b)))
        .copied();
    let text = match last {
        Some(l) => format!("✓ {} done · last {} {} ago · d: done list", done.len(), l.code, age_text(l.minutes_in_stage)),
        None => format!("✓ {} done · d: done list", done.len()),
    };
    Line::from(Span::styled(text, t.dim()))
}

/// Width of the selected-card pane (200 columns and more), without its one-column divider.
const PANE_W: usize = 56;

/// The flow rows in selection order: run, stuck, on you, queued (each longest first), then the done
/// cards when the done list is shown (newest first). The selection indexes this list.
fn flow_order<'a>(cards: &[&'a FlowCard], done_list: bool) -> Vec<&'a FlowCard> {
    let mut out = Vec::new();
    for s in ["run", "stuck", "on_you", "queued"] {
        let mut v: Vec<&FlowCard> = cards.iter().filter(|c| c.state == s).copied().collect();
        v.sort_by(|a, b| minutes(b).total_cmp(&minutes(a)));
        out.extend(v);
    }
    if done_list {
        let mut v: Vec<&FlowCard> = cards.iter().filter(|c| c.state == "done").copied().collect();
        v.sort_by(|a, b| minutes(a).total_cmp(&minutes(b)));
        out.extend(v);
    }
    out
}

/// The NEXT cell: the file's `next_stage`, else the pipeline stage after the card's wire stage.
/// Owner, advisor and done cards have none.
fn next_stage(c: &FlowCard) -> String {
    if !c.next_stage.is_empty() {
        return c.next_stage.clone();
    }
    match WIRE[..8].iter().position(|w| *w == c.wire_stage) {
        Some(i) => WIRE[i + 1].to_string(),
        None if c.wire_stage == "plan" => "orchestrator".to_string(),
        None => String::new(),
    }
}

/// Parents that are not done yet, in file order.
fn open_parents<'a>(c: &'a FlowCard, done: &[&str]) -> Vec<&'a str> {
    c.parents.iter().map(|p| p.as_str()).filter(|p| !done.contains(p)).collect()
}

/// Cuts a styled line to `w` columns. A cut line ends in `…`, so no text crosses the pane divider.
fn fit_line(l: Line<'static>, w: usize) -> Line<'static> {
    if l.width() <= w {
        return l;
    }
    let style = l.style;
    let mut left = w.saturating_sub(1);
    let mut spans: Vec<Span<'static>> = Vec::new();
    for s in l.spans {
        let n = s.content.chars().count();
        if n <= left {
            left -= n;
            spans.push(s);
        } else {
            let head: String = s.content.chars().take(left).chain(std::iter::once('…')).collect();
            spans.push(Span::styled(head, s.style));
            break;
        }
    }
    Line::from(spans).style(style)
}

/// The selected-card pane (200 columns and more): the card in full, one fact per line.
fn pane_lines(c: &FlowCard, flow: &Flow, done: &[&str], t: &Theme) -> Vec<Line<'static>> {
    let row = |s: String, style: Style| Line::from(Span::styled(pad(&s, PANE_W), style));
    let kv = |k: &str, v: String| row(format!("{k:<9}{v}"), t.text());
    let (why, action) = why_cell(c, PANE_W - 9, done);
    let model = match (&c.served_model, c.model_source.as_deref()) {
        (Some(m), Some("cfg")) => format!("{m} (configured)"),
        (Some(m), _) => m.clone(),
        (None, _) => String::new(),
    };
    let mut v = vec![
        row(
            format!("{}  {} {}", c.code, state_mark(&c.state), state_word(&c.state)),
            state_colour(t, &c.state).add_modifier(Modifier::BOLD),
        ),
        row(format!("└ {}", clean_title(&c.code, &c.title)), t.dim()),
        row(String::new(), t.text()),
        kv("lane", format!("{} {}", c.group, group_name(flow, &c.group))),
        kv("stage", c.wire_stage.clone()),
        kv("model", model),
        kv("profile", c.profile.clone().unwrap_or_default()),
        kv("in state", age_text(c.minutes_in_stage)),
        kv("why", why),
    ];
    if let Some(a) = action {
        v.push(row(format!("{:<9}└ {a}", ""), t.text()));
    }
    let after = open_parents(c, done);
    if !after.is_empty() {
        v.push(kv("after", after.join(", ")));
    }
    v
}

/// The table rows that fit in `room` rows: the first level that fits, else the last level in a
/// window that keeps the selected row on screen. Returns the rows and the selected row's index.
fn table_rows(cards: &[&FlowCard], band: Band, w: usize, room: usize, done: &[&str], sel: Option<&str>, app: &App, t: &Theme) -> (Vec<Line<'static>>, Option<usize>) {
    for lvl in LEVELS {
        let (rows, at) = table_body(cards, band, w, lvl, done, sel, t);
        if rows.len() <= room {
            app.flow_top.set(0);
            return (rows, at);
        }
    }
    let (rows, at) = table_body(cards, band, w, LEVELS[LEVELS.len() - 1], done, sel, t);
    let mut start = app.flow_top.get().min(rows.len().saturating_sub(room));
    if let Some(i) = at {
        if i < start {
            start = i;
        } else if i >= start + room {
            start = i + 1 - room;
        }
    }
    app.flow_top.set(start);
    (rows.into_iter().skip(start).take(room).collect(), at)
}

/// Cuts or pads the page to `h` rows.
fn finish(mut out: Vec<Line<'static>>, h: usize) -> Vec<Line<'static>> {
    out.truncate(h);
    while out.len() < h {
        out.push(Line::from(""));
    }
    out
}

/// The page: the strip, the wire and the table, in `h` rows. At 200 columns and more, with 30 rows,
/// the selected card has a pane at the right of the table. The keys line is drawn by `draw`.
fn flow_page(flow: &Flow, cards: &[&FlowCard], app: &App, t: &Theme, w: usize, h: usize) -> Vec<Line<'static>> {
    let band = band_of(w);
    let done: Vec<&str> = flow
        .cards
        .iter()
        .filter(|c| c.state == "done")
        .map(|c| c.code.as_str())
        .collect();
    let mut top: Vec<Line<'static>> = Vec::new();
    if app.flow_error.is_some() {
        top.push(Line::from(Span::styled(
            "Last reload failed. Showing the last good read.",
            paint(t, AMBER_C),
        )));
    }
    // Below 120 columns the strip is three stacked rows (ENGINE and WATCH need about 125 columns).
    let stacked = w < 120;
    let long = w >= 130;
    let sep = if w >= 120 { "   " } else { "  " };
    let health = health_spans(flow, app, t);
    if stacked {
        top.push(join(vec![health, watch_spans(&flow.watch, t)], "  │  ", t));
        top.push(join(vec![count_spans(cards, sep, t)], "", t));
        top.push(join(vec![engine_spans(&flow.engine, long, t)], "", t));
        top.push(join(vec![mem_spans(flow, !stacked, t)], "", t));
    } else {
        top.push(join(vec![health, count_spans(cards, sep, t)], "  │  ", t));
        top.push(join(
            vec![engine_spans(&flow.engine, long, t), watch_spans(&flow.watch, t)],
            "  │  ",
            t,
        ));
        top.push(join(vec![mem_spans(flow, !stacked, t)], "", t));
        top.push(Line::from(""));
    }
    if cards.is_empty() {
        top.push(Line::from(Span::styled("no cards on this board", t.dim())));
        return finish(top, h);
    }
    top.extend(wire_lines(flow, cards, band, w, app.tick, t));
    if !stacked {
        top.push(Line::from("")); // the compact screen keeps this row for the queued line
    }

    // The table, and the pane beside it when the screen is wide and tall enough.
    let pane = w >= 200 && h >= 30;
    let tw = if pane { w - PANE_W - 1 } else { w };
    let all_done = cards.iter().all(|c| c.state == "done");
    let order = flow_order(cards, app.flow_done);
    let sel = order.get(app.flow_sel.min(order.len().saturating_sub(1))).copied();
    let sel_id = sel.map(|c| c.card.as_str());
    let room = h.saturating_sub(top.len());
    // One row for the table header, one for the done line when open cards exist.
    let body_room = room.saturating_sub(1 + usize::from(!all_done));
    let (body, _) = if all_done {
        let msg = format!("no open cards · {} done", cards.len());
        (vec![Line::from(Span::styled(msg, t.dim()))], None)
    } else {
        table_rows(cards, band, tw, body_room, &done, sel_id, app, t)
    };
    let mut footer: Vec<Line<'static>> = Vec::new();
    if !all_done {
        footer.push(done_line(cards, t));
    }
    if app.flow_done {
        let mut dn: Vec<&FlowCard> = cards.iter().filter(|c| c.state == "done").copied().collect();
        dn.sort_by(|a, b| minutes(a).total_cmp(&minutes(b)));
        let budget = room.saturating_sub(1 + body.len() + footer.len());
        for c in dn.into_iter().take(budget) {
            footer.extend(card_lines(c, band, tw, sel_id == Some(c.card.as_str()), false, &done, t));
        }
    }
    let mut left: Vec<Line<'static>> = vec![table_header(band, t)];
    left.extend(body);
    left.extend(footer);
    left.truncate(room);
    // Table rows are cut at the table's right edge (the pane divider or the screen edge).
    let mut left: Vec<Line<'static>> = left.into_iter().map(|l| fit_line(l, tw)).collect();
    if pane {
        let p = sel.map(|c| pane_lines(c, flow, &done, t)).unwrap_or_default();
        left = left
            .into_iter()
            .enumerate()
            .map(|(i, l)| {
                let style = l.style;
                let used = l.width();
                let mut spans: Vec<Span<'static>> = l
                    .spans
                    .into_iter()
                    .map(|s| Span::styled(s.content, style.patch(s.style)))
                    .collect();
                spans.push(Span::styled(" ".repeat(tw.saturating_sub(used)), style));
                spans.push(Span::styled("│", t.line()));
                if let Some(pl) = p.get(i) {
                    spans.extend(pl.spans.iter().cloned());
                }
                Line::from(spans)
            })
            .collect();
    }
    let mut out = top;
    out.extend(left);
    finish(out, h)
}

fn flow(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let Some(flow) = app.flow.as_ref() else {
        let msg = app
            .flow_error
            .clone()
            .unwrap_or_else(|| format!("no flow data: run python3 -m loop flow {}", app.board));
        return note(f, area, &msg, t);
    };
    // The page needs 80 columns and 24 rows: the title, the tabs and the keys line take 3 more.
    if area.width < 80 || area.height + 3 < 24 {
        return note(f, area, "terminal too small: 80x24 at least", t);
    }
    let group = app.group();
    let cards: Vec<&FlowCard> = flow
        .cards
        .iter()
        .filter(|c| group.as_deref().map_or(true, |g| c.group == g))
        .filter(|c| app.flow_text(c))
        .collect();
    let lines = flow_page(flow, &cards, app, t, area.width as usize, area.height as usize);
    f.render_widget(Paragraph::new(lines), area);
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
    let [table_area, legend_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(body);
    // At 80 columns Cache write and Per run are dropped; the other columns stay.
    let wide = body.width >= 110;
    let rows = app
        .metrics
        .models
        .iter()
        .map(|m| {
            let flags = if m.flags.is_empty() {
                "none".to_string()
            } else {
                m.flags.join(", ")
            };
            let mut cells = vec![m.name.clone(), num_opt(m.runs), count(m.fresh_in)];
            if wide {
                cells.push(count(m.cache_write));
            }
            cells.push(count(m.cache_read));
            cells.push(count(m.tokens_out));
            cells.push(pct(m.cache_hit));
            if wide {
                cells.push(tokens_mean(m.tokens_per_run));
            }
            cells.push(cost(m.est_cost_usd));
            cells.push(flags);
            row(cells)
        })
        .collect();
    let mut head = vec!["Model", "Runs", "Fresh"];
    let mut widths = vec![
        Constraint::Length(18),
        Constraint::Length(5),
        Constraint::Length(7),
    ];
    if wide {
        head.push("Cache write");
        widths.push(Constraint::Length(11));
    }
    head.extend(["Cache read", "Out", "Hit %"]);
    widths.extend([
        Constraint::Length(10),
        Constraint::Length(7),
        Constraint::Length(7),
    ]);
    if wide {
        head.push("Per run");
        widths.push(Constraint::Length(7));
    }
    head.push("Est. $");
    widths.push(Constraint::Length(7));
    head.push("Flags");
    widths.push(Constraint::Min(10));
    table(f, table_area, &head, rows, widths, None, t);
    f.render_widget(
        Paragraph::new(Line::styled(
            "input = fresh + cache write + cache read; cache read costs ~1/10 of fresh",
            t.dim(),
        )),
        legend_area,
    );
}

fn help(f: &mut Frame, area: Rect, t: &Theme) {
    let lines = [
        "Tab / Shift-Tab    next or previous page",
        "1 to 7             jump to a page",
        "Up / Down, j / k   move the selection",
        "Enter              open the selected row",
        "Backspace          clear filter, else go back",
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

