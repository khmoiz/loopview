//! Screens. Each page is one topic; widgets come from ratatui.
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Bar, BarChart, BarGroup, Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Tabs, Wrap,
};
use ratatui::Frame;
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use std::collections::BTreeMap;

use crate::actions::{Load, Pending};
use crate::app::{App, Page};
use crate::data::{self, CardState, Flow, FlowCard, Group, Log, Metrics, State};
use crate::theme::{
    nearest_256, Theme, FLOW_AMBER as AMBER_C, FLOW_DIM as DIM_C, FLOW_LINE as LINE_C, FLOW_OWNER as OWNER_C,
    FLOW_RUN as RUN_C, FLOW_SEL as SEL_C, FLOW_STUCK as STUCK_C, FLOW_TEXT as TEXT_C,
};

const NO_METRICS: &str = "No data. Write runs/loop/metrics/latest.json (or try loopview --demo).";
const NO_AREAS: &str = "No data. Write runs/loop/metrics/latest.json (or try loopview --demo).";

/// Draws the whole frame, then cleans it once. The buffer pass is the backstop for every cell, see `clean_buffer`.
pub fn draw(f: &mut Frame, app: &App, t: &Theme) {
    draw_widgets(f, app, t);
    clean_buffer(f.buffer_mut());
}

/// The render boundary. Each cell symbol goes through the title cleaner (`claude::title_text`): C0 and C1 controls,
/// ESC sequences, and bidi or stray format chars go. Joiners and tag chars stay where the cleaner keeps them, inside
/// emoji, flag and Indic or Arabic sequences. A cell that cleans to nothing becomes a space, so the layout keeps its width.
pub fn clean_buffer(buf: &mut ratatui::buffer::Buffer) {
    let w = buf.area.width as usize;
    let syms: Vec<String> = buf.content.iter().map(|c| c.symbol().to_string()).collect();
    for (i, cell) in buf.content.iter_mut().enumerate() {
        let sym = &syms[i];
        if !sym.chars().any(|c| c.is_control() || crate::plain::is_format(c)) {
            continue;
        }
        // A joiner ends its cell (`ی` + ZWNJ), so the cleaner needs the next cell's first char to keep it.
        let next = if w > 0 && (i + 1) % w != 0 { syms[i + 1].chars().next() } else { None };
        let cleaned = match next {
            Some(n) => {
                let full = format!("{sym}{n}");
                let mut c = crate::claude::title_text(&full).unwrap_or_default();
                if c.ends_with(n) {
                    c.pop();
                }
                c
            }
            None => crate::claude::title_text(sym).unwrap_or_default(),
        };
        if cleaned != *sym {
            cell.set_symbol(if cleaned.is_empty() { " " } else { &cleaned });
        }
    }
}

fn draw_widgets(f: &mut Frame, app: &App, t: &Theme) {
    let warn_h = u16::from(matches!(app.actions, Load::Invalid(_)));
    let [head, tabs, body, warn, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(warn_h),
        Constraint::Length(1),
    ])
    .areas(f.area());
    if let Load::Invalid(msg) = &app.actions {
        let text = format!("Actions off, {msg}");
        f.render_widget(Paragraph::new(Span::styled(text, paint(t, AMBER_C))), warn);
    }
    let mut title = header(app, t, head.width as usize);
    if !app.text.is_empty() {
        title.spans.push(Span::styled(" · ", t.dim()));
        title.spans.push(Span::styled(format!("filter: {} (Backspace clears)", app.text), t.text()));
    }
    f.render_widget(Paragraph::new(title), head);
    let pages = app.pages();
    let mut titles: Vec<&str> = pages.iter().map(|p| p.title()).collect();
    // With the Sessions tab an 80-column row overflows: the other tabs then show their key only.
    if titles.iter().map(|s| s.cols() + 1).sum::<usize>() > f.area().width as usize {
        for (s, p) in titles.iter_mut().zip(&pages) {
            if *p != app.page {
                *s = &s[..1];
            }
        }
    }
    let tabs_w = Tabs::new(titles)
        .select(pages.iter().position(|p| *p == app.page).unwrap_or(0))
        .highlight_style(t.tab())
        .style(t.dim())
        // The mock's two-column gap needs 90 columns; below that the tabs stay on one row at 80.
        .padding(if f.area().width >= 90 { " " } else { "" }, "")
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
        Page::Queue => queue(f, body, app, t),
        Page::Sessions => sessions(f, body, app, t),
    }
    // The action hints go before "r reload" when they fit. Without room they are dropped; `?` still lists them.
    let mut keys: Vec<String> = page_keys(app).into_iter().map(|(k, l)| format!("{k} {l}")).collect();
    if matches!(app.page, Page::Flow | Page::Cards) {
        let action = app.action_hints();
        let hints: Vec<String> =
            action.split(" · ").map(str::trim).filter(|h| !h.is_empty()).map(String::from).collect();
        let at = keys.len() - 1;
        keys.splice(at..at, hints);
    }
    // A run's status (running or its result) shows in full when it fits. `? keys · q quit` always stays.
    let foot_text = footer_text(app.status.as_deref(), &footer_tiers(&keys), foot.width as usize);
    f.render_widget(Paragraph::new(Span::styled(foot_text, t.dim())), foot);
    if let Some(pending) = &app.pending {
        confirm(f, body, pending, t);
    }
    if app.show_help {
        let mut lines = app.action_help();
        let hidden: Vec<&str> = Page::ALL
            .into_iter()
            .filter(|p| !app.has_data(*p) && (app.jobhunter || !p.is_job_page()))
            .map(|p| p.title())
            .collect();
        if !hidden.is_empty() {
            lines.push(format!("hidden: no data ({})", hidden.join(", ")));
        }
        help(f, f.area(), t, &lines);
    }
}

/// The confirm overlay: the exact argv and the cost, drawn at the foot of the body. Enter runs; other keys cancel.
fn confirm(f: &mut Frame, area: Rect, p: &Pending, t: &Theme) {
    let inner = (area.width as usize).saturating_sub(4);
    let mut lines: Vec<Line<'static>> =
        wrap_words(&p.confirm_line(), inner).into_iter().map(|s| Line::from(Span::styled(s, t.text()))).collect();
    if p.action.typed {
        lines.push(Line::from(Span::styled(format!("typed: {}", p.typed_text()), t.text())));
    }
    let h = (lines.len() as u16 + 2).min(area.height);
    let rect = Rect::new(area.x, area.y + area.height.saturating_sub(h), area.width, h);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(t.line())
        .title(Line::styled(" Confirm action ", t.dim()))
        .style(Style::default());
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

/// A header segment that the header can drop. The steps below drop in this order, first listed first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Seg {
    Zone,
    Metrics,
    CodexWeekRate,
    ClaudeWeekRate,
    CodexFiveRate,
    ClaudeFiveRate,
    CodexWeek,
    ClaudeWeek,
    CodexFive,
    ClaudeFive,
    Checked,
    State,
}

/// The fixed drop order. The header drops the first `k` steps, the least `k` that fits the width. So a step dropped at
/// one width stays dropped at every narrower width. The app name and board are never dropped. A limit drops in two
/// steps: its rate and reset times first (the short form `5h 42%` stays), then the whole unit, label and percent
/// together, so a label never shows without its percent. The weekly unit goes before the 5h unit of the same source,
/// the metrics date before both, and the checked time after the limits. The state goes last.
const HEADER_DROPS: [Seg; 12] = [
    Seg::Zone,
    Seg::Metrics,
    Seg::CodexWeekRate,
    Seg::ClaudeWeekRate,
    Seg::CodexFiveRate,
    Seg::ClaudeFiveRate,
    Seg::CodexWeek,
    Seg::ClaudeWeek,
    Seg::CodexFive,
    Seg::ClaudeFive,
    Seg::Checked,
    Seg::State,
];

/// A header part: the step that drops it (None: never dropped) and its spans, in display order.
type Part = (Option<Seg>, Vec<Span<'static>>);

/// The Flow file's text, cleaned for display. Agents write the file, so each text field goes through `sess_text`.
/// Only the copy the screen draws is changed. `--json` and `--mcp` read the raw file.
fn clean_flow(flow: &Flow) -> Flow {
    let o = |x: &Option<String>| x.as_deref().map(sess_text);
    let v = |xs: &[String]| xs.iter().map(|x| sess_text(x)).collect::<Vec<String>>();
    let mut out = flow.clone();
    out.board = sess_text(&flow.board);
    out.owner = v(&flow.owner);
    out.advisor = v(&flow.advisor);
    out.listed_groups = v(&flow.listed_groups);
    for c in &mut out.cards {
        c.card = sess_text(&c.card);
        c.code = sess_text(&c.code);
        c.title = sess_text(&c.title);
        c.group = sess_text(&c.group);
        c.status = sess_text(&c.status);
        c.stage = sess_text(&c.stage);
        c.action = sess_text(&c.action);
        c.reason = sess_text(&c.reason);
        c.cause = sess_text(&c.cause);
        c.next_action = sess_text(&c.next_action);
        c.next_stage = sess_text(&c.next_stage);
        c.wire_stage = sess_text(&c.wire_stage);
        c.profile = o(&c.profile);
        c.served_model = o(&c.served_model);
        c.model_source = o(&c.model_source);
        c.model_pin = o(&c.model_pin);
        c.profile_default = o(&c.profile_default);
        c.detour_from = o(&c.detour_from);
        c.refused = o(&c.refused);
        c.parents = v(&c.parents);
        c.open_parents = v(&c.open_parents);
    }
    out
}

fn header(app: &App, t: &Theme, w: usize) -> Line<'static> {
    if let (Page::Flow, Some(flow)) = (app.page, app.flow.as_ref()) {
        return flow_header(&clean_flow(flow), app, t);
    }
    let parts = header_parts(app, t);
    let mut line = Line::default();
    for k in 0..=HEADER_DROPS.len() {
        let dropped = &HEADER_DROPS[..k];
        let spans: Vec<Span<'static>> = parts
            .iter()
            .filter(|(seg, _)| match seg {
                None => true,
                Some(s) => !dropped.contains(s),
            })
            .flat_map(|(_, sp)| sp.clone())
            .collect();
        line = Line::from(spans);
        if line.width() <= w {
            break;
        }
    }
    line
}

fn header_parts(app: &App, t: &Theme) -> Vec<Part> {
    let g = &app.metrics.generated;
    let mut parts: Vec<Part> = vec![(
        None,
        vec![
            Span::styled("loopview", t.text()),
            Span::styled(" · ", t.dim()),
            Span::styled(app.board.clone(), t.text()),
        ],
    )];
    if g.is_empty() && !app.metrics.sessions.is_empty() {
        // Transcripts only: there is no metrics file to date, so the count of sessions read stands in.
        let n = app.metrics.sessions.len();
        parts.push((
            None,
            vec![Span::styled(format!(" · {n} {}", if n == 1 { "session" } else { "sessions" }), t.text())],
        ));
    } else {
        // Local time: `metrics 2026-12-05 13:44`, then the zone once (`EST`).
        let date = match crate::data::parse_iso(g) {
            Some(at) => crate::data::local_stamp(at, app.utc_offset),
            None => "no data".to_string(),
        };
        let scope = scope_label(app.metrics.scope.as_deref());
        parts.push((
            Some(Seg::Metrics),
            vec![
                Span::styled(" · ", t.dim()),
                Span::styled(scope, t.text()),
                Span::styled(" · metrics ", t.dim()),
                Span::styled(date, t.text()),
            ],
        ));
        parts.push((Some(Seg::Zone), vec![Span::styled(format!(" {}", app.zone), t.text())]));
    }
    parts.extend(rate_parts(app, t));
    if let Some(at) = app.sessions_read.filter(|_| !app.metrics.sessions.is_empty()) {
        // The checked time is the time of the last source check, in the local clock.
        let clock = crate::claude::hms(Some(at), app.utc_offset);
        let text = format!(" · checked {}", clock.get(..5).unwrap_or("?"));
        parts.push((Some(Seg::Checked), vec![Span::styled(text, t.dim())]));
    }
    parts.push((Some(Seg::State), vec![Span::styled(" · ", t.dim()), state_span(app.metrics.overall, t)]));
    parts
}

/// One limit window as the header shows it: the short form `5h 42%` (label and percent, one unit) and the rest,
/// `rate 1.2%/h resets 15:40` (empty when there is none). `primary` picks the 5h window, else the weekly one.
/// None when the source has no such window. The bool is the reached flag.
fn window_text(r: &crate::ratelimit::RateLimits, offset: i64, primary: bool) -> Option<(String, String, bool)> {
    let mut one = r.clone();
    if primary {
        one.secondary = None;
    } else {
        one.primary = None;
    }
    for w in [one.primary.as_mut(), one.secondary.as_mut()].into_iter().flatten() {
        w.age_s = None;
    }
    let (text, reached) = crate::ratelimit::segments_with_rate(&one, offset, true, true).into_iter().next()?;
    let (short, rest) = split_unit(&text)?;
    Some((short, rest, reached))
}

/// Splits a window text at its percent: the label, a space, and the percent form one unit, so a label with a space
/// (`5 h 42%`) stays whole. The rest is what follows, without its leading space.
fn split_unit(text: &str) -> Option<(String, String)> {
    let end = text.find('%')? + 1;
    Some((text[..end].to_string(), text[end..].trim_start().to_string()))
}

/// The rate-limit parts per source, Codex then Claude: `· codex (12m ago) 5h 42% rate 6.5%/h resets 10:50 · wk 13%`.
/// The source name and its age sit before its first unit. An old snapshot shows its age, as before.
fn rate_parts(app: &App, t: &Theme) -> Vec<Part> {
    let rate_now = app.metrics.generated_epoch.unwrap_or(app.now);
    let offset = app.utc_offset;
    let mut out: Vec<Part> = Vec::new();
    let sources = [
        ("codex", [(Seg::CodexFive, Seg::CodexFiveRate), (Seg::CodexWeek, Seg::CodexWeekRate)]),
        ("claude", [(Seg::ClaudeFive, Seg::ClaudeFiveRate), (Seg::ClaudeWeek, Seg::ClaudeWeekRate)]),
    ];
    for (name, [(five_unit, five_rate), (week_unit, week_rate)]) in sources {
        let Some(r) = app.metrics.rate_limits.get(name) else { continue };
        let r = r.at(rate_now);
        let mut head = vec![Span::styled(" · ", t.dim()), Span::styled(format!("{name} "), t.text())];
        if let Some(a) = crate::ratelimit::age_label(rate_now - r.time) {
            // An old value is still within its window but can be low: usage only grows until the reset.
            head.push(Span::styled(format!("{a} "), data_age(rate_now - r.time, t).1));
        }
        let mut name_pending = Some(head);
        for (win, unit, rate) in [(true, five_unit, five_rate), (false, week_unit, week_rate)] {
            let Some((short, rest, reached)) = window_text(&r, offset, win) else { continue };
            let style = if reached { paint(t, STUCK_C) } else { t.text() };
            // The unit: the name (once per source), the label and the percent, one unit.
            let mut spans = Vec::new();
            match name_pending.take() {
                Some(h) => spans.extend(h),
                None if !win => spans.push(Span::styled(" · ", t.dim())),
                None => {}
            }
            spans.push(Span::styled(short, style));
            out.push((Some(unit), spans));
            if !rest.is_empty() {
                out.push((Some(rate), vec![Span::styled(format!(" {rest}"), style)]));
            }
        }
    }
    out
}
/// Narrowest width that shows the Sessions Branch and Ctx columns.
const BRANCH_MIN_WIDTH: usize = 120;
/// Narrowest width that shows the Sessions Card column.
const CARD_MIN_WIDTH: usize = 140;

/// Seconds of data age after which the Flow header turns amber (two engine cycles) and red (five cycles).
pub const DATA_AMBER_SECS: i64 = 6 * 60;
pub const DATA_RED_SECS: i64 = 15 * 60;

/// The Flow header's data age: `(12s ago)`, in amber past DATA_AMBER_SECS and red past DATA_RED_SECS.
pub fn data_age(age: i64, t: &Theme) -> (String, Style) {
    let style = if age > DATA_RED_SECS {
        paint(t, STUCK_C)
    } else if age > DATA_AMBER_SECS {
        paint(t, AMBER_C)
    } else {
        t.text()
    };
    (format!("({age}s ago)"), style)
}

/// The Flow page's title line: `loopview · jobhunter · data 15:33:42 (5s ago)`. The age counts from the screen clock,
/// so it ticks each second; the clock is the flow file's generated time.
fn flow_header(flow: &Flow, app: &App, t: &Theme) -> Line<'static> {
    let clock = data::clock_of(&flow.generated, app.utc_offset).unwrap_or_else(|| "?".to_string());
    // The zone follows the clock once, as in the header of the other pages.
    let clock = format!("{clock} {}", app.zone);
    let mut spans = vec![
        Span::styled("loopview", t.text()),
        Span::styled(" · ", t.dim()),
        Span::styled(app.board.clone(), t.text()),
        Span::styled(" · data ", t.dim()),
        Span::styled(clock, t.text()),
    ];
    if let Some(age) = data::parse_iso(&flow.generated).map(|g| (app.now - g).max(0)) {
        let (text, style) = data_age(age, t);
        spans.push(Span::styled(format!(" {text}"), style));
    }
    Line::from(spans)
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
    // A line wider than the area ends in `…` after a whole word; the panel edge does not cut it.
    f.render_widget(Paragraph::new(Span::styled(clip_words(msg, area.width as usize), t.dim())), area);
}

/// A section: a rule with a title, then the body. Returns the body area.
fn section(f: &mut Frame, area: Rect, title: &str, t: &Theme) -> Rect {
    // The title keeps the two spaces around it; a long title ends in `…` after a whole word.
    let title = clip_words(title, (area.width as usize).saturating_sub(2));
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
    table_right(f, area, header, rows, widths, selected, t, &[]);
}

/// `table`, with the header of the `right` columns right-aligned to match their values.
#[allow(clippy::too_many_arguments)]
/// The area one column narrower, so a right-aligned last column keeps a column of margin.
fn right_margin(area: Rect) -> Rect {
    Rect { width: area.width.saturating_sub(1), ..area }
}

// shortcut: 8 args, clippy's limit is 7; a params struct is not worth it for one call-site family.
#[allow(clippy::too_many_arguments)]
fn table_right(
    f: &mut Frame,
    area: Rect,
    header: &[&str],
    rows: Vec<Row<'static>>,
    widths: Vec<Constraint>,
    selected: Option<usize>,
    t: &Theme,
    right: &[usize],
) {
    table_right_gap(f, area, header, rows, widths, selected, t, right, 1);
}

/// `table_right` with `gap` spaces between the columns.
#[allow(clippy::too_many_arguments)]
fn table_right_gap(
    f: &mut Frame,
    area: Rect,
    header: &[&str],
    rows: Vec<Row<'static>>,
    widths: Vec<Constraint>,
    selected: Option<usize>,
    t: &Theme,
    right: &[usize],
    gap: usize,
) {
    let head = Row::new(
        header
            .iter()
            .enumerate()
            .map(|(i, h)| {
                if right.contains(&i) {
                    Cell::from(Line::from(h.to_string()).right_aligned())
                } else {
                    Cell::from(h.to_string())
                }
            })
            .collect::<Vec<_>>(),
    )
    .style(t.dim());
    let tbl = Table::new(rows, widths)
        .column_spacing(gap as u16)
        .header(head)
        .style(t.text())
        .row_highlight_style(t.selected());
    let mut state = TableState::default().with_selected(selected);
    f.render_stateful_widget(tbl, area, &mut state);
}

/// Most blank lines a row gets below it when a table grows to its area.
const SPREAD_CAP: u16 = 2;

/// A table that grows to its area: the spare lines go between the rows, at most SPREAD_CAP per row, so a tall
/// terminal shows the rows spread out instead of a blank band.
fn table_spread(
    f: &mut Frame,
    area: Rect,
    header: &[&str],
    rows: Vec<Row<'static>>,
    widths: Vec<Constraint>,
    selected: Option<usize>,
    t: &Theme,
) {
    let n = rows.len() as u16;
    let per_row = area.height.saturating_sub(1).checked_div(n).unwrap_or(0);
    let margin = per_row.saturating_sub(1).min(SPREAD_CAP);
    let rows = rows.into_iter().map(|r| r.bottom_margin(margin)).collect();
    table(f, area, header, rows, widths, selected, t);
}

/// How a table column shrinks. A `Number` is never cut: it keeps its width. A `Text` may be cut down to `min`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Number,
    Text,
}

/// One table column for `fit_columns`: its kind, its width when whole, its least width (Text), and its drop order.
/// `drop: Some(n)` drops before the default order, lowest `n` first.
pub struct Col {
    pub kind: Kind,
    pub natural: usize,
    pub min: usize,
    pub drop: Option<u8>,
}

/// The width of each column that fits `width` with `gap` columns between them, 0 for a dropped column. The first
/// column never drops. Columns drop in their `drop` order, then Text from the right, then Number from the right.
/// Text columns that stay take the room left over, up to their natural width.
pub fn fit_columns(cols: &[Col], width: usize, gap: usize) -> Vec<usize> {
    let mut keep = vec![true; cols.len()];
    let mut order: Vec<usize> = (1..cols.len()).collect();
    order.sort_by_key(|&i| {
        let c = &cols[i];
        (c.drop.is_none(), c.drop.unwrap_or(0), c.kind == Kind::Number, std::cmp::Reverse(i))
    });
    let need = |keep: &[bool]| -> usize {
        let kept: Vec<&Col> = cols.iter().zip(keep).filter(|(_, k)| **k).map(|(c, _)| c).collect();
        let cells: usize = kept.iter().map(|c| if c.kind == Kind::Number { c.natural } else { c.min }).sum();
        cells + gap * kept.len().saturating_sub(1)
    };
    for &i in &order {
        if need(&keep) <= width {
            break;
        }
        keep[i] = false;
    }
    let mut w: Vec<usize> = cols
        .iter()
        .zip(&keep)
        .map(|(c, &k)| match (k, c.kind) {
            (false, _) => 0,
            (true, Kind::Number) => c.natural,
            (true, Kind::Text) => c.min,
        })
        .collect();
    let mut room = width.saturating_sub(need(&keep));
    for (i, c) in cols.iter().enumerate() {
        if keep[i] && c.kind == Kind::Text {
            let add = room.min(c.natural.saturating_sub(w[i]));
            w[i] += add;
            room -= add;
        }
    }
    w
}

/// The least width that keeps `vals` apart: the shortest prefix that tells every value from the others, plus one column
/// for the `…`. A set with two equal values needs the whole text.
fn distinct_min(vals: &[&str]) -> usize {
    let longest = vals.iter().map(|s| s.cols()).max().unwrap_or(0);
    for k in 1..=longest {
        let mut heads: Vec<String> = vals.iter().map(|s| s.cut_cols(k)).collect();
        heads.sort();
        heads.dedup();
        if heads.len() == vals.len() {
            return k + 1;
        }
    }
    longest
}

/// A table of text cells whose columns fit `area` with `fit_columns`: `kinds` gives each column's kind. Text cells are
/// cut at whole words, Number cells are shown whole, and a dropped column is not drawn. A Text column is never cut
/// so short that two of its values look the same. Number columns are right-aligned. When the first Number column
/// does not fit, one line replaces the table (`3 platforms (widen to see)`): a table of names alone tells nothing.
fn table_fit(
    f: &mut Frame,
    area: Rect,
    head: &[&str],
    data: Vec<Vec<String>>,
    kinds: &[Kind],
    selected: Option<usize>,
    t: &Theme,
) {
    // The first column never drops in fit_columns, so it must be Text: a Number first column could be cut.
    assert!(kinds[0] == Kind::Text, "table_fit: the first column is text");
    let cols: Vec<Col> = (0..head.len())
        .map(|i| {
            // Equal values need no prefix to tell them apart (`none` on many rows): judge each value once.
            let mut vals: Vec<&str> = data.iter().map(|r| r[i].as_str()).collect();
            vals.sort();
            vals.dedup();
            let natural = vals.iter().map(|s| s.cols()).chain([head[i].cols()]).max().unwrap_or(0);
            Col {
                kind: kinds[i],
                natural,
                min: if kinds[i] == Kind::Text { distinct_min(&vals).max(head[i].cols()).max(6) } else { 0 },
                drop: None,
            }
        })
        .collect();
    let w = fit_columns(&cols, area.width as usize, 1);
    if kinds.iter().position(|k| *k == Kind::Number).is_some_and(|i| w[i] == 0) {
        let noun = head[0].split_whitespace().next().unwrap_or("row").to_lowercase();
        let msg = format!("{} {noun}{} (widen to see)", data.len(), if data.len() == 1 { "" } else { "s" });
        // A narrow area wraps the line at whole words, so the count and the hint stay whole.
        f.render_widget(Paragraph::new(Span::styled(msg, t.dim())).wrap(Wrap { trim: true }), area);
        return;
    }
    let kept: Vec<usize> = (0..head.len()).filter(|&i| w[i] > 0).collect();
    let names: Vec<&str> = kept.iter().map(|&i| head[i]).collect();
    let widths = kept.iter().map(|&i| Constraint::Length(w[i] as u16)).collect();
    let right: Vec<usize> =
        kept.iter().enumerate().filter(|(_, &i)| kinds[i] == Kind::Number).map(|(j, _)| j).collect();
    let rows = data
        .iter()
        .map(|r| {
            let cells =
                kept.iter().map(|&i| if kinds[i] == Kind::Text { clip_text(&r[i], w[i]) } else { r[i].clone() });
            row_right(cells.collect(), &right)
        })
        .collect();
    table_right(f, area, &names, rows, widths, selected, t, &right);
}

/// A row whose cells at the `right` indexes are right-aligned, so numbers line up.
fn row_right(cells: Vec<String>, right: &[usize]) -> Row<'static> {
    row_right_with(cells, right, Vec::new())
}

/// `row_right` with some cells in their own style.
fn row_right_with(cells: Vec<String>, right: &[usize], styled: Vec<(usize, Style)>) -> Row<'static> {
    let cell = |(i, c): (usize, String)| {
        let cell = if right.contains(&i) { Cell::from(Line::from(c).right_aligned()) } else { Cell::from(c) };
        match styled.iter().find(|(at, _)| *at == i) {
            Some((_, st)) => cell.style(*st),
            None => cell,
        }
    };
    Row::new(cells.into_iter().enumerate().map(cell).collect::<Vec<_>>())
}

/// Rates are at most 100%. A fill can be far above it; ">999%" keeps the 9-column Fill cell from cutting it.
fn pct(v: Option<f64>) -> String {
    v.map_or(
        "no data".to_string(),
        |x| if x * 100.0 > 999.0 { ">999%".to_string() } else { format!("{:.1}%", x * 100.0) },
    )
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
    v.get(key).and_then(Value::as_u64).map_or("no data".to_string(), |n| n.to_string())
}

fn value_text(v: Option<f64>) -> String {
    v.map_or("no data".to_string(), |x| format!("{x}"))
}

/// Measures and cuts text in terminal columns. A width is the display width (`unicode-width`), so a Hindi, Thai or
/// Arabic title counts what it shows. A cut keeps whole grapheme clusters (`unicode-segmentation`), so no mark is
/// left without its base letter.
trait Cols {
    fn cols(&self) -> usize;
    fn cut_cols(&self, max: usize) -> String;
}

impl Cols for str {
    fn cols(&self) -> usize {
        UnicodeWidthStr::width(self)
    }

    fn cut_cols(&self, max: usize) -> String {
        let mut out = String::new();
        let mut used = 0;
        for g in self.graphemes(true) {
            let w = UnicodeWidthStr::width(g);
            if used + w > max {
                break;
            }
            used += w;
            out.push_str(g);
        }
        out
    }
}

/// Cuts text to `max` columns. A cut text ends with an ellipsis.
fn clip(s: &str, max: usize) -> String {
    if max == 0 {
        String::new()
    } else if s.cols() <= max {
        s.to_string()
    } else {
        format!("{}…", s.cut_cols(max - 1))
    }
}

/// The Top tools cell of a Sessions row, most used first: whole `name count` entries while they fit in `w` columns.
/// When some do not fit, the cell ends in ` +N` (N = tools not shown), and a later tool is dropped before the mark
/// is. If the first entry fits alone but not with its mark, it is shown alone. A name is cut (its count kept, `…`
/// inside the name) only when the first entry alone does not fit.
fn top_tools(tools: &[(String, &u64)], w: usize) -> String {
    let Some((name, count)) = tools.first().map(|(n, c)| (n.clone(), **c)) else { return String::new() };
    let all: Vec<String> = tools.iter().map(|(n, c)| format!("{n} {c}")).collect();
    let whole = all.join(", ");
    if whole.cols() <= w {
        return whole;
    }
    for k in (1..all.len()).rev() {
        let line = format!("{} +{}", all[..k].join(", "), all.len() - k);
        if line.cols() <= w {
            return line;
        }
    }
    if all[0].cols() <= w {
        return all[0].clone();
    }
    let count = count.to_string();
    let room = w.saturating_sub(count.len() + 1);
    if room == 0 {
        clip(&all[0], w)
    } else {
        format!("{} {count}", clip(&name, room))
    }
}

/// `clip_words` for a text that holds numbers: a number is never the last word before the `…`, since `0.1…` reads as
/// a cut number. The number goes with the rest of the text.
fn clip_text(s: &str, max: usize) -> String {
    let cut = clip_words(s, max);
    let Some(mut head) = cut.strip_suffix('…') else { return cut };
    // `4d 14h` is one number: drop each number word at the end, not only the last.
    while let Some((rest, last)) = head.rsplit_once(' ') {
        if !last.starts_with(|c: char| c.is_ascii_digit()) {
            break;
        }
        head = rest.trim_end();
    }
    if head.starts_with(|c: char| c.is_ascii_digit()) && !head.contains(' ') {
        return "…".to_string();
    }
    format!("{head}…")
}

/// Like `clip`, but a cut text ends after a whole word, so a reason never breaks mid-word. One long word is cut hard.
fn clip_words(s: &str, max: usize) -> String {
    if s.cols() <= max || max == 0 {
        return clip(s, max);
    }
    let head: String = s.cut_cols(max - 1);
    let whole = s[head.len()..].starts_with(' ');
    match (whole, head.rfind(' ')) {
        (false, Some(i)) => format!("{}…", head[..i].trim_end()),
        _ => format!("{head}…"),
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

/// The Worker cell of a finding: "name · role · model" when it fits, else "name · role" cut at a word boundary.
/// A model cut mid-word (`claude-haik…`) is never shown.
fn worker_cell(metrics: &Metrics, name: &str, max: usize) -> String {
    let full = profile_label(metrics, name, usize::MAX);
    if full.cols() <= max {
        return full;
    }
    let role = metrics.profiles.get(name).and_then(|p| p.role.clone()).unwrap_or_else(|| "no data".to_string());
    // The model is left out, so the cell ends in `…` to show that more text exists.
    let short = format!("{name} · {role} …");
    if short.cols() <= max {
        short
    } else {
        clip_words(&short, max)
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
    if full.cols() <= max {
        return full;
    }
    let fixed = name.cols() + role.cols() + 6; // two " · " separators
    if max > fixed {
        format!("{name} · {role} · {}", clip_words(&model, max - fixed))
    } else {
        clip_words(&format!("{name} · {role}"), max)
    }
}

fn health(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    // The demo board shows invented data only, so the real verdict file is not read there.
    let fp = if app.board == "demo" {
        Vec::new()
    } else {
        // Below 30 rows the block is one line per repo. The no-verdict and top-role details stay in --plain and --json.
        first_pass_block(&app.metrics, app.now, t, area.width as usize, area.height < FIRST_PASS_FULL_ROWS)
    };
    health_page(f, area, app, t, fp);
}

/// The Health page. `fp_lines` is the First pass block (empty when it is off).
fn health_page(f: &mut Frame, area: Rect, app: &App, t: &Theme, fp_lines: Vec<Line<'static>>) {
    let [head, body, age] =
        Layout::vertical([Constraint::Length(2), Constraint::Min(0), Constraint::Length(3)]).areas(area);
    // The one place the cause shows: the first red metric, else the first amber one.
    let ranked = app.metrics.ranked_metrics();
    let cause =
        ranked.iter().find(|x| x.state == State::Red).or_else(|| ranked.iter().find(|x| x.state == State::Amber));
    let mut spans = vec![Span::styled("Overall  ", t.dim()), state_span(app.metrics.overall, t)];
    // The cause goes whole or not at all: a clipped cause reads as a wrong fact.
    if let Some(x) = cause {
        let seg = format!("  ·  cause: {} {}", sess_text(&x.name), value_text(x.value));
        if Line::from(spans.clone()).width() + seg.cols() <= area.width as usize {
            spans.push(Span::styled(seg, t.state(x.state)));
        }
    }
    let overall = Line::from(spans);
    f.render_widget(Paragraph::new(vec![overall, Line::default()]), head);
    // The shared legend has its own row under the body, so no panel footer shares it.
    let [body, leg] = if body.height > 4 {
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(body)
    } else {
        [body, Rect { height: 0, ..body }]
    };
    if leg.height > 0 && body.width >= 85 && !app.metrics.metrics.is_empty() {
        let text = " █ value · ┃ limit · ◦ zero · » past scale · counts log to 100";
        f.render_widget(Paragraph::new(Line::styled(text, t.dim())), leg);
    }
    // The time block: a title rule, a header, then one row for cards and one per profile (or one "no data" line).
    let rows = app.metrics.durations.as_ref().map_or(0, |d| d.profiles.len() + usize::from(d.cards.is_some()));
    let dur_h = 2 + rows.max(1) as u16;
    let fp_h = fp_lines.len() as u16;
    let [body, fp_area, dur] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(fp_h), Constraint::Length(dur_h)]).areas(body);
    if fp_h > 0 {
        f.render_widget(Paragraph::new(fp_lines), fp_area);
    }
    durations(f, dur, &app.metrics, t);
    if app.metrics.metrics.is_empty() {
        no_data(f, body, NO_METRICS, t);
    } else if body.width >= 120 {
        // Wide: the series on the left, the metric table on the right (round 1 B). The series take the width
        // their bars need, so the bars fill the panel; the table gets the rest. Below 130 the table has the width.
        let n = window_cards(&app.metrics).len();
        let (bw, gap) = bar_geom(n, (body.width as usize).saturating_sub(1 + TABLE_MIN + YAXIS));
        let left_w = (YAXIS + n * bw + n.saturating_sub(1) * gap).max(36) as u16;
        let [left, right] =
            Layout::horizontal([Constraint::Length(left_w), Constraint::Fill(1)]).spacing(1).areas(body);
        health_series(f, left, &app.metrics, t);
        metric_table(f, right, &app.metrics, t);
    } else {
        metric_table(f, body, &app.metrics, t);
    }
    let m = &app.metrics;
    let line = match m.newest_age_hours(app.now) {
        Some(h) if m.is_stale(app.now) => Line::styled(
            format!("Data age: {h} h, stale (over {} h). Fix: write the metrics file", m.stale_after_hours),
            t.state(State::Amber),
        ),
        Some(h) => Line::styled(format!("Data age: {h} h"), t.dim()),
        None => Line::styled("Data age: no data".to_string(), t.dim()),
    };
    let unconfirmed = m.unconfirmed().len();
    let mut rows = vec![line];
    if unconfirmed > 0 {
        rows.push(Line::styled(format!("unconfirmed: {unconfirmed}"), t.dim()));
        let oldest = m.oldest_unconfirmed().unwrap_or_else(|| "no date".to_string());
        rows.push(Line::styled(format!("oldest: {oldest}"), t.dim()));
    }
    f.render_widget(Paragraph::new(rows), age);
}

const NO_WINDOW: &str = "No window in the file.";

/// Health pages shorter than this many rows show the First pass block in one line per repo.
pub const FIRST_PASS_FULL_ROWS: u16 = 30;

/// The three most frequent keys of a count map, as `key=n` pairs. `none` when empty. Ties go to the name.
fn top_counts_text(m: &std::collections::BTreeMap<String, usize>) -> String {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    if v.is_empty() {
        return "none".to_string();
    }
    v.iter().take(3).map(|(k, n)| format!("{}={n}", sess_text(k))).collect::<Vec<_>>().join(" ")
}

/// The First pass block of the Health page: one row per PR loop, red below the floor, and the verdict file's age.
/// Empty when there is no verdict file, so the page is as on main. `compact`: one line per repo.
fn first_pass_block(m: &Metrics, now: i64, t: &Theme, width: usize, compact: bool) -> Vec<Line<'static>> {
    let Some(v) = crate::firstpass::load(&crate::firstpass::verdict_file()) else { return Vec::new() };
    first_pass_lines(&v, m, now, t, width, compact)
}

/// The rows of the First pass block, from a loaded verdict file.
fn first_pass_lines(
    v: &crate::firstpass::Verdicts,
    m: &Metrics,
    now: i64,
    t: &Theme,
    width: usize,
    compact: bool,
) -> Vec<Line<'static>> {
    let floor = crate::firstpass::floor_of(m);
    let mut out = vec![Line::styled(
        format!("First pass (last {} / all time; floor {floor})", crate::firstpass::LAST_N),
        t.dim(),
    )];
    let rate = |x: Option<f64>| x.map_or("no data".to_string(), |x| format!("{x:.2}"));
    // Two lines per repo, each cut to the area width, so no row wraps and the red row stays on screen.
    for r in &v.rows {
        let top = r.top_role.as_deref().map_or("none".to_string(), |role| {
            format!("{} ({})", sess_text(role), r.changes_by_role.get(role).copied().unwrap_or(0))
        });
        let state = r.state(floor);
        // "no data" (only no-verdict PRs) is neither red nor green.
        let style = match state {
            "red" => t.state(State::Red),
            "amber" => t.state(State::Amber),
            "green" => t.state(State::Green),
            _ => t.dim(),
        };
        let first = format!(
            "{:<22} {state:<7} last {} {}/{}  all {} {}/{}  {}",
            clip(&sess_text(&r.repo), 22),
            rate(r.last_rate()),
            r.last_passed,
            r.last_count,
            rate(r.all_rate()),
            r.passed,
            r.count,
            r.escaped_text()
        );
        out.push(Line::styled(clip(&first, width), style));
        if !compact {
            out.push(Line::styled(clip(&format!("  no verdict {}  top CHANGES {top}", r.no_verdict), width), t.dim()));
            out.push(Line::styled(clip(&format!("  causes {}", top_counts_text(&r.causes)), width), t.dim()));
            let models: Vec<String> =
                r.models.iter().map(|(role, m)| format!("{} {}", sess_text(role), top_counts_text(m))).collect();
            let models = if models.is_empty() { "none".to_string() } else { models.join("; ") };
            out.push(Line::styled(clip(&format!("  models {models}"), width), t.dim()));
        }
    }
    if v.rows.is_empty() {
        out.push(Line::styled("no records".to_string(), t.dim()));
    }
    if let Some(newest) = v.newest {
        let hours = (now - newest).max(0) / 3600;
        let stale = hours > m.stale_after_hours;
        let text = if stale {
            format!("First pass data age: {hours} h, stale (over {} h)", m.stale_after_hours)
        } else {
            format!("First pass data age: {hours} h")
        };
        out.push(Line::styled(text, if stale { t.state(State::Amber) } else { t.dim() }));
    }
    out
}
/// The "Time to complete" block (minutes): one row for cards, one per profile. "no data" when the file has none.
fn durations(f: &mut Frame, area: Rect, m: &Metrics, t: &Theme) {
    let body = section(f, area, "Time to complete", t);
    let Some(d) = m.durations.as_ref().filter(|d| d.cards.is_some() || !d.profiles.is_empty()) else {
        return no_data(f, body, "no data", t);
    };
    let stat = |name: &str, s: &data::DurStats| {
        vec![
            clip(name, 16),
            num_opt(s.n),
            mean(s.shortest),
            mean(s.avg_short_10),
            mean(s.average),
            mean(s.avg_long_10),
            mean(s.longest),
        ]
    };
    let mut data: Vec<Vec<String>> = d.cards.iter().map(|s| stat("cards", s)).collect();
    data.extend(d.profiles.iter().map(|(p, s)| stat(p, s)));
    let head = ["Row (min)", "n", "shortest", "avg short 10%", "average", "avg long 10%", "longest"];
    let kinds = [Kind::Text, Kind::Number, Kind::Number, Kind::Number, Kind::Number, Kind::Number, Kind::Number];
    table_fit(f, body, &head, data, &kinds, None, t);
}

fn metric_table(f: &mut Frame, area: Rect, m: &Metrics, t: &Theme) {
    // Columns fit the width: the bar drops first, then the threshold text is cut by whole words. Numbers are whole.
    let ranked = m.ranked_metrics();
    let thresholds: Vec<String> = ranked.iter().map(|x| m.threshold_text(&x.name)).collect();
    let values: Vec<String> = ranked.iter().map(|x| value_text(x.value)).collect();
    let states: Vec<String> = ranked.iter().map(|x| format!("{} {}", x.state.symbol(), x.state.word())).collect();
    let longest = |v: &[String], head: &str| v.iter().map(|s| s.cols()).chain([head.len()]).max().unwrap_or(0);
    let cols = [
        Col {
            kind: Kind::Text,
            natural: longest(&ranked.iter().map(|x| x.name.clone()).collect::<Vec<_>>(), "Metric"),
            min: 8,
            drop: None,
        },
        Col { kind: Kind::Number, natural: longest(&values, "Value"), min: 0, drop: None },
        Col { kind: Kind::Text, natural: 8, min: 8, drop: Some(0) },
        // A threshold is never cut: its numbers are part of it. It drops whole before the state and the value do.
        Col { kind: Kind::Number, natural: longest(&thresholds, "Threshold"), min: 0, drop: Some(1) },
        Col { kind: Kind::Number, natural: longest(&states, "State"), min: 0, drop: None },
    ];
    let w = fit_columns(&cols, area.width as usize, 1);
    let names = ["Metric", "Value", "Bar", "Threshold", "State"];
    let head: Vec<&str> = names.iter().zip(&w).filter(|(_, &k)| k > 0).map(|(h, _)| *h).collect();
    let widths: Vec<Constraint> = w.iter().filter(|&&k| k > 0).map(|&k| Constraint::Length(k as u16)).collect();
    let rows = ranked
        .iter()
        .zip(thresholds.iter().zip(&values))
        .map(|(x, (thr, val))| {
            let mut cells = Vec::new();
            if w[0] > 0 {
                cells.push(Cell::from(clip_words(&sess_text(&x.name), w[0])));
            }
            if w[1] > 0 {
                cells.push(Cell::from(val.clone()));
            }
            if w[2] > 0 {
                cells.push(Cell::from(Line::from(bullet(x, m.limit(&x.name), 8, t))));
            }
            if w[3] > 0 {
                cells.push(Cell::from(clip_text(thr, w[3])));
            }
            if w[4] > 0 {
                cells.push(Cell::from(Line::from(state_span(x.state, t))));
            }
            Row::new(cells)
        })
        .collect();
    table(f, area, &head, rows, widths, None, t);
}

/// Counts fill their bar on a log scale up to this value. A count past it draws the `»` overflow mark.
const COUNT_CAP: f64 = 100.0;

/// A bullet bar of `width` cells: the value in its state colour, `┃` (text colour) at the limit, `◦` for a zero
/// value. Rates fill to their scale (1, or 0.3 and 0.2 for the two small rates, above their amber limits); counts
/// fill on a log scale to COUNT_CAP. Value and limit share that scale. Eighth blocks show the part of a cell. A value
/// past the scale draws `»`. A missing value draws no bar.
fn bullet(x: &data::Metric, limit: Option<f64>, width: usize, t: &Theme) -> Vec<Span<'static>> {
    const EIGHTHS: [&str; 7] = ["▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let Some(v) = x.value else {
        return vec![Span::styled(" ".repeat(width), t.dim())];
    };
    let v = v.max(0.0);
    let rate = x.name.contains("rate") || x.name.contains("pass");
    let scale = match x.name.as_str() {
        "escalation_rate" => 0.3,
        "schema_fault_rate" => 0.2,
        _ => 1.0,
    };
    let over = if rate { v > scale } else { v > COUNT_CAP };
    let frac = if rate { (v / scale).min(1.0) } else { (1.0 + v.min(COUNT_CAP)).ln() / (1.0 + COUNT_CAP).ln() };
    let eighths = (frac * (width * 8) as f64).round() as usize;
    // The cell that holds the limit on the same scale as the value: floor, so a value at the limit ends in that cell.
    let tick = limit.map(|l| ((l / scale * width as f64).floor() as usize).min(width - 1));
    (0..width)
        .map(|i| {
            if Some(i) == tick {
                Span::styled("┃", t.text())
            } else if over && i == width - 1 {
                Span::styled("»", t.state(x.state))
            } else if v == 0.0 && i == 0 {
                Span::styled("◦", t.dim())
            } else {
                match eighths.saturating_sub(i * 8).min(8) {
                    0 => Span::styled(" ", t.dim()),
                    8 => Span::styled("█", t.state(x.state)),
                    e => Span::styled(EIGHTHS[e - 1], t.state(x.state)),
                }
            }
        })
        .collect()
}

/// The last 20 finished cards, oldest first. metrics.py `_card_window` sorts by last LOOP entry time, oldest first.
fn window_cards(m: &Metrics) -> Vec<&data::Card> {
    m.system
        .pointer("/window/cards/ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|id| m.card(id.as_str()?))
        .collect()
}

/// Columns of the y-axis labels in a series panel.
const YAXIS: usize = 5;
/// Columns the metric table keeps beside the series: Metric 19, Value 7, Bar 8, Threshold 38 (the longest text), State 9, and 4 gaps.
const TABLE_MIN: usize = 85;

/// Bar width and gap for `n` bars in `max_w` columns. Gap 1 when the bars fit, else gap 0; the widest bar that fits (1 to 10).
fn bar_geom(n: usize, max_w: usize) -> (usize, usize) {
    for gap in [1, 0] {
        for bw in (1..=10).rev() {
            if n * bw + n.saturating_sub(1) * gap <= max_w {
                return (bw, gap);
            }
        }
    }
    (1, 0)
}

/// One series as a bar per card. `cols` has one style per bar.
struct Bars<'a> {
    title: &'a str,
    now: String,
    vals: Vec<f64>,
    cols: Vec<Style>,
    ymax: f64,
    unit: &'a str,
    /// (value, footer text). Drawn as a dotted line in the empty cells only, never over a bar; its value sits on the axis.
    limit: Option<(f64, &'a str)>,
    /// Axis ticks in priority order: a tick whose row is taken by an earlier one is skipped.
    ticks: Vec<f64>,
}

fn bars_panel(f: &mut Frame, area: Rect, b: &Bars, t: &Theme) {
    let body = section(f, area, &format!("{} · {}", sess_text(b.title), sess_text(&b.now)), t);
    if body.height < 3 || body.width < 8 {
        return;
    }
    if b.vals.is_empty() {
        return no_data(f, body, NO_WINDOW, t);
    }
    let [main, xrow] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(body);
    let [ylab, chart] = Layout::horizontal([Constraint::Length(5), Constraint::Min(1)]).areas(main);
    let lab = |v: f64| {
        if b.ymax <= 1.0 || b.unit == "M" {
            format!("{v:.1}{}", b.unit)
        } else {
            format!("{v:.0}{}", b.unit)
        }
    };
    let h = ylab.height as usize;
    // Every tick sits on its own row: the same rounding the bars use. The limit is a dotted line only; its words sit
    // in the footer, never on the axis.
    let lim_row = b.limit.map(|(l, _)| (h - 1).saturating_sub((l / b.ymax * (h - 1) as f64).round() as usize));
    let mut axis = vec![Line::default(); h];
    for &v in &b.ticks {
        let r = (h - 1).saturating_sub((v / b.ymax * (h - 1) as f64).round() as usize);
        if axis[r].spans.is_empty() {
            axis[r] = Line::styled(format!("{:>4} ", lab(v)), t.dim());
        }
    }
    f.render_widget(Paragraph::new(axis), ylab);
    let n = b.vals.len();
    // Bars fill the panel: the width and gap come from the panel width (see bar_geom).
    let (bw, gap) = bar_geom(n, chart.width as usize);
    let (bw, gap) = (bw as u16, gap as u16);
    let scale = 100.0 / b.ymax;
    let bars: Vec<Bar> = b
        .vals
        .iter()
        .zip(&b.cols)
        .map(|(v, c)| {
            Bar::default().value((v * scale).round().clamp(0.0, 100.0) as u64).text_value(String::new()).style(*c)
        })
        .collect();
    f.render_widget(
        BarChart::default().data(BarGroup::default().bars(&bars)).bar_width(bw).bar_gap(gap).max(100),
        chart,
    );
    if let (Some(_), Some(r), true) = (b.limit, lim_row, chart.height > 0) {
        let row = chart.y + r as u16;
        let buf = f.buffer_mut();
        for x in chart.x..chart.right() {
            let c = &mut buf[(x, row)];
            if c.symbol() == " " {
                c.set_symbol("╌").set_style(t.dim());
            }
        }
    }
    // Footer: the axis words on the left, the limit words on the right (never on the bars).
    let left = format!("{}oldest -> now", " ".repeat(YAXIS));
    // A narrow panel drops the gloss after " = " first ("╌ limit 1 = one try" becomes "╌ limit 1"), then clips at a
    // word, so the legend is never cut mid-word.
    let room = (xrow.width as usize).saturating_sub(left.cols());
    let full = b.limit.map(|(_, name)| name).unwrap_or("");
    let short = full.split(" = ").next().unwrap_or(full);
    let right = if full.cols() <= room {
        full.to_string()
    } else if short.cols() <= room {
        short.to_string()
    } else {
        clip_words(full, room)
    };
    let gap = (xrow.width as usize).saturating_sub(left.cols() + right.cols());
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(left, t.dim()),
            Span::raw(" ".repeat(gap)),
            Span::styled(right.to_string(), t.dim()),
        ])),
        xrow,
    );
}

/// The three series of round 2 B: pass@1, tokens per card and tries per card, one bar per card.
fn health_series(f: &mut Frame, area: Rect, m: &Metrics, t: &Theme) {
    let cards = window_cards(m);
    let mut yes = 0.0;
    let mut known = 0.0;
    // Same denominator as the metrics file: cards whose first try is known.
    let pass: Vec<f64> = cards
        .iter()
        .map(|c| {
            if let Some(v) = c.first_pass.as_deref() {
                known += 1.0;
                if v == "yes" {
                    yes += 1.0;
                }
            }
            if known > 0.0 {
                yes / known
            } else {
                0.0
            }
        })
        .collect();
    let limit = m.limit("pass_at_1").unwrap_or(data::PASS_AT_1_LIMIT);
    let pass_style = |v: f64| {
        t.state(if v >= limit {
            State::Green
        } else if v >= data::PASS_AT_1_AMBER {
            State::Amber
        } else {
            State::Red
        })
    };
    let now = pass.last().copied().unwrap_or(0.0);
    let now_word = if now >= limit {
        "green"
    } else if now >= 0.4 {
        "amber"
    } else {
        "red"
    };
    let pass_now = if pass.is_empty() { "no window".to_string() } else { format!("now {now:.3} {now_word}") };
    let pass_title = "pass@1 by card";
    let [p, k, r] = Layout::vertical([Constraint::Fill(1); 3]).areas(area);
    bars_panel(
        f,
        p,
        &Bars {
            title: pass_title,
            now: pass_now,
            cols: pass.iter().map(|v| pass_style(*v)).collect(),
            vals: pass,
            ymax: 1.0,
            unit: "",
            limit: Some((limit, &format!("╌ limit {limit}"))),
            ticks: vec![0.0, 1.0, 0.5],
        },
        t,
    );
    let tokens: Vec<f64> = cards.iter().map(|c| c.total_tokens.unwrap_or(0) as f64 / 1e6).collect();
    let ymax_tok = tokens.iter().copied().fold(0.0_f64, f64::max).max(1.0);
    bars_panel(
        f,
        k,
        &Bars {
            title: "tokens per card",
            now: if cards.is_empty() { "no window".to_string() } else { format!("max {ymax_tok:.1}M") },
            cols: cards.iter().map(|_| t.text()).collect(),
            vals: tokens,
            ymax: ymax_tok,
            unit: "M",
            limit: None,
            ticks: vec![0.0, ymax_tok, ymax_tok / 2.0],
        },
        t,
    );
    let tries: Vec<f64> = cards.iter().map(|c| c.tries.max(1) as f64).collect();
    bars_panel(
        f,
        r,
        &Bars {
            title: "tries per card",
            now: format!("{} cards", cards.len()),
            cols: cards
                .iter()
                .map(|c| {
                    t.state(if c.escalations > 0 || c.tries >= 3 {
                        State::Red
                    } else if c.tries == 2 {
                        State::Amber
                    } else {
                        State::Green
                    })
                })
                .collect(),
            vals: tries,
            ymax: 3.0,
            unit: "",
            limit: Some((1.0, "╌ limit 1 = one try")),
            ticks: vec![0.0, 3.0, 1.0, 2.0],
        },
        t,
    );
}

fn cards(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.cards.is_empty() {
        return no_data(f, area, NO_METRICS, t);
    }
    // The card ids of the loaded data, once per draw: the detail pane looks up each selected card's session.
    let ids = crate::cardlink::known_ids(app);
    let visible = app.visible_cards();
    let nat = cards_natural(app, &visible);
    let (list, detail) = if !app.cards_detail {
        (area, area)
    } else if cards_is_side_by_side(app, area.width) {
        let [l, d] = Layout::horizontal([Constraint::Length(cards_list_width(app, area.width)), Constraint::Min(0)])
            .spacing(CARDS_GAP)
            .areas(area);
        (l, d)
    } else {
        // Stacked: the Detail pane keeps all its lines at 80x24 (13 rows), so the list shows fewer rows and scrolls.
        let [l, d] = Layout::vertical([Constraint::Min(4), Constraint::Length(13)]).areas(area);
        (l, d)
    };
    let sort = match app.sort {
        crate::app::Sort::Worst => "worst state",
        crate::app::Sort::Id => "card id",
    };
    let list_body = section(f, list, &format!("Cards · sort {sort} · filter {}", app.filter().label()), t);
    let avail = list_body.width as usize;
    // First pass is as wide as its longest value (its header at least, 23 at most). Tries is a number: never cut.
    let pass_nat =
        visible.iter().map(|c| c.first_pass_text().cols()).chain(["First pass".len()]).max().unwrap_or(10).min(23);
    let tries_w = visible.iter().map(|c| c.tries.to_string().cols()).chain(["Tries".len()]).max().unwrap_or(5);
    // The name column takes what the others leave, at least 24 (a title shows its words). Final action fills the last of the row (16 at least).
    // Too narrow for that: drop Final action, then First pass, then Tries.
    let name_for = |pass: bool, fin: bool, tries: bool| {
        let n = 2 + usize::from(pass) + usize::from(fin) + usize::from(tries);
        let fixed =
            nat.state + if tries { tries_w } else { 0 } + if pass { pass_nat } else { 0 } + if fin { 16 } else { 0 };
        avail.saturating_sub(fixed + n - 1)
    };
    let (mut show_pass, mut show_final, mut show_tries) = (true, true, true);
    while name_for(show_pass, show_final, show_tries) < 24.min(nat.name) {
        if show_final {
            show_final = false;
        } else if show_pass {
            show_pass = false;
        } else if show_tries {
            show_tries = false;
        } else {
            break;
        }
    }
    // The title takes the free width, up to its longest value (`nat.name`).
    let name_w = name_for(show_pass, show_final, show_tries).min(nat.name);
    // Columns other than Final action, their widths, and the gaps between all columns (Final action included).
    let others = nat.state + name_w + if show_tries { tries_w } else { 0 } + if show_pass { pass_nat } else { 0 };
    let gaps = 2 + usize::from(show_pass) + usize::from(show_tries);
    let final_w = avail.saturating_sub(others + gaps);
    let rows = visible
        .iter()
        .map(|c| {
            let s = c.state();
            let name = {
                // A two-column marker cell (`⚠ `, or two spaces when the card is not heavy), so the codes line up.
                let mark = if c.heavy == Some(true) { "⚠ " } else { "  " };
                format!("{mark}{}", clip_words(&sess_text(&app.metrics.name(&c.id)), name_w.saturating_sub(2)))
            };
            let mut cells =
                vec![Cell::from(Line::from(Span::styled(card_state_text(s), t.card_state(s)))), Cell::from(name)];
            if show_tries {
                cells.push(Cell::from(c.tries.to_string()));
            }
            if show_pass {
                cells.push(Cell::from(clip(&sess_text(&c.first_pass_text()), pass_nat)));
            }
            if show_final {
                cells.push(Cell::from(clip(&card_final_text(app, c), final_w)));
            }
            Row::new(cells)
        })
        .collect();
    let sel = if visible.is_empty() { None } else { Some(app.selected()) };
    let [table_area, legend_area] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(list_body);
    let mut names = vec!["State", "Card"];
    let mut widths = vec![Constraint::Length(nat.state as u16), Constraint::Length(name_w as u16)];
    if show_tries {
        names.push("Tries");
        widths.push(Constraint::Length(tries_w as u16));
    }
    if show_pass {
        names.push("First pass");
        widths.push(Constraint::Length(pass_nat as u16));
    }
    if show_final {
        names.push("Final action");
        widths.push(Constraint::Fill(1));
    }
    table_spread(f, table_area, &names, rows, widths, sel, t);
    f.render_widget(
        Paragraph::new(Line::styled(
            clip_words("First pass counts verdicts. Tries count receipts.", legend_area.width as usize),
            t.dim(),
        )),
        legend_area,
    );
    // Hidden with i: the list takes the whole body and no Detail pane is drawn.
    if !app.cards_detail {
        return;
    }
    let detail_body = section(f, detail, "Selected card", t);
    match visible.get(app.selected()) {
        None => no_data(f, detail_body, "No card matches the filter. Press f to change it.", t),
        Some(c) => {
            // Values are not clipped: the paragraph wraps them at whole words (no cut number).
            let label_w = usize::MAX;
            let worker = c
                .executor
                .as_deref()
                .map_or("no data".to_string(), |n| sess_text(&profile_label(&app.metrics, n, label_w)));
            let mut names = c.reviewers.clone();
            names.sort();
            names.dedup();
            let review = if names.is_empty() {
                "no data".to_string()
            } else {
                names.iter().map(|n| sess_text(&profile_label(&app.metrics, n, label_w))).collect::<Vec<_>>().join("; ")
            };
            let trail = c.trail().iter().map(|t| sess_text(t)).collect::<Vec<_>>().join(" → ");
            // The live session on this card: the newest one whose folder or branch names the card id.
            let linked = app
                .metrics
                .sessions
                .iter()
                .find(|s| crate::cardlink::card_of(s, &ids).as_deref() == Some(c.id.as_str()));
            let session = match linked {
                Some(s) => format!("session {} {}", s.id.cut_cols(8), s.health.unwrap_or("-")),
                None => "session -".to_string(),
            };
            let lines = vec![
                Line::from(vec![
                    Span::styled("Code    ", t.dim()),
                    Span::styled(c.code.as_deref().map(sess_text).unwrap_or_else(|| "no data".into()), t.text()),
                ]),
                Line::from(vec![
                    Span::styled("Title   ", t.dim()),
                    Span::styled(c.title.as_deref().map(sess_text).unwrap_or_else(|| "no data".into()), t.text()),
                ]),
                Line::from(vec![
                    Span::styled("Card    ", t.dim()),
                    Span::styled(format!("{} · {session}", sess_text(&c.id)), t.text()),
                ]),
                Line::from(vec![
                    Span::styled("State   ", t.dim()),
                    Span::styled(card_state_text(c.state()), t.card_state(c.state())),
                ]),
                Line::from(vec![Span::styled("Worker  ", t.dim()), Span::styled(worker, t.text())]),
                Line::from(vec![Span::styled("Review  ", t.dim()), Span::styled(review, t.text())]),
                Line::from(vec![Span::styled("Trail   ", t.dim()), Span::styled(trail, t.text())]),
                Line::from(vec![
                    Span::styled("Tokens  ", t.dim()),
                    Span::styled(format!("in {}, out {}", count(c.tokens_in), count(c.tokens_out)), t.text()),
                ]),
                Line::from(vec![Span::styled("Cost    ", t.dim()), Span::styled(cost(c.cost_usd), t.text())]),
                Line::from(Span::styled("Rejection cause: no data (the metrics file does not carry it yet)", t.dim())),
                Line::from(Span::styled(
                    "Trail is rebuilt from counts and verdict order. Receipts and refreshes are not dated.",
                    t.dim(),
                )),
            ];
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), detail_body);
        }
    }
}

/// The Detail pane's least width. Below it, the pane moves under the list (the list keeps the full width).
const DETAIL_MIN: usize = 36;

/// Columns between the Cards list (its Final action column ends it) and the Detail pane. Two, so the text does not touch the pane.
const CARDS_GAP: u16 = 2;

/// The Final action cell text of a card: its last step, and the last run line when one is set.
fn card_final_text(app: &App, c: &crate::data::Card) -> String {
    match app.runs.get(&c.id) {
        Some(l) => format!("{} · last action: {l}", c.final_action()),
        None => c.final_action().to_string(),
    }
}

/// The widths the Cards columns need in full: State, Card (marker and title), Tries, First pass, Final action.
struct CardsNat {
    state: usize,
    name: usize,
    tries: usize,
    pass: usize,
    last: usize,
}

fn cards_natural(app: &App, visible: &[&crate::data::Card]) -> CardsNat {
    let state = visible.iter().map(|c| card_state_text(c.state()).cols()).chain([5]).max().unwrap_or(5);
    // The title column: the marker (two columns) and the name, `CODE title`.
    let name = visible.iter().map(|c| 2 + app.metrics.name(&c.id).cols()).chain([4]).max().unwrap_or(4);
    let tries = visible.iter().map(|c| c.tries.to_string().cols()).chain([5]).max().unwrap_or(5);
    let pass = visible.iter().map(|c| c.first_pass_text().cols()).chain([10]).max().unwrap_or(10).min(23);
    let last = visible.iter().map(|c| card_final_text(app, c).cols()).chain([12]).max().unwrap_or(12);
    CardsNat { state, name, tries, pass, last }
}

/// The width of the Cards list at a terminal `w` columns wide: its columns' full width when the Detail pane fits
/// beside it, else the terminal width (or the columns' width when that is less). Never shrinks as `w` grows.
fn cards_list_width(app: &App, w: u16) -> u16 {
    let visible = app.visible_cards();
    let n = cards_natural(app, &visible);
    let full = n.state + n.name + n.tries + n.pass + n.last + 4;
    let w = w as usize;
    if cards_is_side_by_side(app, w as u16) {
        full as u16
    } else {
        full.min(w) as u16
    }
}

/// True when the Detail pane fits beside the list at `w` columns, with its least width.
fn cards_is_side_by_side(app: &App, w: u16) -> bool {
    let visible = app.visible_cards();
    let n = cards_natural(app, &visible);
    let full = n.state + n.name + n.tries + n.pass + n.last + 4;
    w as usize >= full + CARDS_GAP as usize + DETAIL_MIN
}

fn card_state_text(s: CardState) -> String {
    match s {
        CardState::Green => "● green".to_string(),
        CardState::Amber => "▲ amber".to_string(),
        CardState::Red => "✕ red".to_string(),
        CardState::Open => "· open".to_string(),
    }
}

/// Page height (rows) from which Roles and Models add their tall-terminal sections. 80x24 stays as it was.
const TALL_BODY: u16 = 24;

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
    let ex_rows: Vec<Vec<String>> = app
        .metrics
        .executors
        .iter()
        .map(|a| {
            let cs = executor_cards(&app.metrics, &a.name);
            vec![
                sess_text(&profile_label(&app.metrics, &a.name, ex_body.width as usize)),
                cs.len().to_string(),
                // Same cards[] source as Card outcomes: done in one try over done.
                pct(first_pass_rate(&cs)),
                mean(mean_tries(&cs)),
            ]
        })
        .collect();
    table_fit(
        f,
        ex_body,
        &["Profile", "Cards", "First pass", "Mean tries"],
        ex_rows,
        &[Kind::Text, Kind::Number, Kind::Number, Kind::Number],
        (sel < n_ex).then_some(sel),
        t,
    );
    let rv_body = section(f, rv, "Reviewers", t);
    let rv_rows: Vec<Vec<String>> = app
        .metrics
        .reviewers
        .iter()
        .map(|a| {
            vec![
                sess_text(&profile_label(&app.metrics, &a.name, rv_body.width as usize)),
                num_opt(a.verdicts),
                pct(a.reject_rate),
                num_opt(a.cards_reviewed),
            ]
        })
        .collect();
    table_fit(
        f,
        rv_body,
        &["Profile", "Verdicts", "Reject rate", "Cards"],
        rv_rows,
        &[Kind::Text, Kind::Number, Kind::Number, Kind::Number],
        (sel >= n_ex).then(|| sel - n_ex),
        t,
    );
    let orch_body = section(f, orch, "Orchestrator (the chat model)", t);
    let orch_text = profile_label(&app.metrics, "default", orch_body.width as usize);
    f.render_widget(Paragraph::new(Line::styled(orch_text, t.text())), orch_body);
    // On a tall body the card outcomes and the per-role tokens take the rows the models table would leave empty.
    let outcomes = outcome_rows(&app.metrics.cards);
    let bottom = if area.height >= TALL_BODY && !outcomes.is_empty() {
        let [out_area, rest] =
            Layout::vertical([Constraint::Length(outcomes.len() as u16 + 3), Constraint::Min(0)]).areas(bottom);
        let out_body = section(f, out_area, "Card outcomes per executor (from cards)", t);
        let mut kinds = [Kind::Number; 7];
        kinds[0] = Kind::Text;
        table_fit(
            f,
            right_margin(out_body),
            &["Executor", "Cards", "Done", "First pass", "Escalated", "No ack", "Mean tries"],
            outcomes,
            &kinds,
            None,
            t,
        );
        rest
    } else {
        bottom
    };
    // Usage with no span is left out, as on Tokens.
    let roles_ctx: Vec<Group> =
        app.metrics.context_groups("per_role").into_iter().filter(|g| g.name != "not_in_span").collect();
    let bottom = if area.height >= TALL_BODY && !roles_ctx.is_empty() {
        let [role_area, rest] =
            Layout::vertical([Constraint::Length(roles_ctx.len() as u16 + 3), Constraint::Min(0)]).areas(bottom);
        let role_body = section(f, role_area, "Tokens per run by role", t);
        table_fit(
            f,
            right_margin(role_body),
            &["Role", "Runs", "Tokens in", "Tokens out", "Cost"],
            roles_ctx.iter().map(group_cells).collect(),
            &[Kind::Text, Kind::Number, Kind::Number, Kind::Number, Kind::Number],
            None,
            t,
        );
        rest
    } else {
        bottom
    };
    let model_body = section(f, bottom, "Models (tokens per run)", t);
    let models = app.metrics.context_groups("per_model");
    if models.is_empty() {
        no_data(f, model_body, NO_METRICS, t);
    } else {
        let rows = models.iter().map(group_cells).collect();
        table_fit(
            f,
            model_body,
            &["Model", "Runs", "Tokens in", "Tokens out", "Cost"],
            rows,
            &[Kind::Text, Kind::Number, Kind::Number, Kind::Number, Kind::Number],
            None,
            t,
        );
    }
}

// One card source: cards[] only. The per-model and per-executor counts (Models, Roles) are
// computed from it, never from the models[].cards or executors[].cards summaries, which drift.
// A card's model is its executor's profile, as seen (else configured).

/// The model a card ran on, through its executor's profile. "no data" when either is missing.
fn card_model(m: &Metrics, c: &data::Card) -> String {
    m.card_model(c).unwrap_or_else(|| "no data".to_string())
}

/// The cards of one executor, from cards[].
fn executor_cards<'a>(m: &'a Metrics, name: &str) -> Vec<&'a data::Card> {
    m.cards.iter().filter(|c| c.executor.as_deref() == Some(name)).collect()
}

/// Mean tries over the cards given; None when there are none.
fn mean_tries(cs: &[&data::Card]) -> Option<f64> {
    (!cs.is_empty()).then(|| cs.iter().map(|c| c.tries as f64).sum::<f64>() / cs.len() as f64)
}

/// One row per executor from metrics.json cards[]: cards, done, first pass (done on the first try), escalated, done without ack, mean tries.
fn outcome_rows(cards: &[data::Card]) -> Vec<Vec<String>> {
    let mut by: BTreeMap<String, Vec<&data::Card>> = BTreeMap::new();
    for c in cards {
        by.entry(c.executor.clone().unwrap_or_else(|| "no data".to_string())).or_default().push(c);
    }
    by.into_iter()
        .map(|(name, cs)| {
            let n = cs.len();
            let done = cs.iter().filter(|c| c.done).count();
            let first = cs.iter().filter(|c| c.done && c.tries == 1).count();
            let escalated = cs.iter().filter(|c| c.escalations > 0).count();
            let no_ack = cs.iter().filter(|c| c.done_without_ack.unwrap_or(c.done && !c.acked)).count();
            vec![
                sess_text(&name),
                n.to_string(),
                done.to_string(),
                first.to_string(),
                escalated.to_string(),
                no_ack.to_string(),
                mean(mean_tries(&cs)),
            ]
        })
        .collect()
}

fn first_pass_rate(cs: &[&data::Card]) -> Option<f64> {
    // Fresh rate: unconfirmed cards (done without ack) are left out.
    let fresh: Vec<&&data::Card> = cs.iter().filter(|c| !data::is_unconfirmed(c)).collect();
    let done = fresh.iter().filter(|c| c.done).count();
    let first = fresh.iter().filter(|c| c.done && c.tries == 1).count();
    (done > 0).then(|| first as f64 / done as f64)
}

fn num_opt(v: Option<u64>) -> String {
    v.map_or("no data".to_string(), |n| n.to_string())
}

fn group_cells(g: &Group) -> Vec<String> {
    vec![
        sess_text(&g.name),
        g.count.to_string(),
        tokens_mean(g.tokens_in_mean),
        tokens_mean(g.tokens_out_mean),
        cost(g.cost_usd),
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

/// The short form of the schema fault value: `3/38 (0.08)`. It keeps every number of the long form.
fn schema_faults_short(s: &Value) -> String {
    match s.get("schema_faults").filter(|v| v.is_object()) {
        Some(o) => format!(
            "{}/{} ({})",
            num(o, "invalid"),
            num(o, "entries"),
            value_text(o.get("rate").and_then(Value::as_f64))
        ),
        None => "no data".to_string(),
    }
}

/// A cause name under its bar: the whole name when it fits, else a short form, else a word-cut.
/// A single word is never cut mid-word (`execut…`): `executor` shows as `exec`.
fn cause_label(name: &str, w: usize) -> String {
    if name.cols() <= w {
        return name.to_string();
    }
    let short = match name {
        "executor" => "exec",
        "orchestrator" => "orch",
        "unknown" => "unk",
        other => other,
    };
    if short.cols() <= w {
        short.to_string()
    } else {
        clip_words(name, w)
    }
}

fn failures(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.cards.is_empty() && app.metrics.system.is_null() {
        return no_data(f, area, NO_METRICS, t);
    }
    let [top, bottom] = Layout::vertical([Constraint::Percentage(45), Constraint::Min(0)]).areas(area);
    let [left, right] = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(top);
    let causes_body = section(f, left, "Rejection causes", t);
    // One bar for every cause with a value, zero included, so bars and labels share one index.
    let causes: Vec<(&str, u64)> = app.metrics.causes.iter().filter_map(|(name, v)| v.map(|n| (*name, n))).collect();
    // Bars are as wide as the space allows (at most 12, the longest cause name), so a label fits its bar.
    let cause_count = causes.len().max(1);
    let mut gap = 3;
    let mut bar_w = ((causes_body.width as usize + gap) / cause_count).saturating_sub(gap).clamp(1, 12);
    if bar_w < 4 {
        // Narrow: one column between bars, so each bar is wide enough for its short label (`exec`, `orch`).
        gap = 1;
        bar_w = ((causes_body.width as usize + gap) / cause_count).saturating_sub(gap).clamp(1, 12);
    }
    if causes.is_empty() {
        no_data(f, causes_body, "No data. Causes are not in the metrics file.", t);
    } else {
        // The chart takes all rows but the last; the labels go on the last row, each at its bar's start column.
        let [chart_a, label_a] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(causes_body);
        let bars: Vec<Bar> = causes.iter().map(|(_, n)| Bar::default().value(*n)).collect();
        let chart = BarChart::default()
            .data(BarGroup::default().bars(&bars))
            .bar_width(bar_w as u16)
            .bar_gap(gap as u16)
            .bar_style(t.dim())
            .value_style(t.text());
        f.render_widget(chart, chart_a);
        let buf = f.buffer_mut();
        for (i, (name, n)) in causes.iter().enumerate() {
            let x = causes_body.x + (i * (bar_w + gap)) as u16;
            if x >= causes_body.right() {
                break;
            }
            let room = (causes_body.right() - x) as usize;
            buf.set_string(x, label_a.y, clip(&cause_label(name, bar_w), room), t.text());
            // ratatui draws no number on a zero bar: write `0` on the bar's bottom row, so zero is not read as missing.
            if *n == 0 && chart_a.height > 0 {
                buf.set_string(x, chart_a.bottom() - 1, "0", t.text());
            }
        }
    }
    let audit_body = section(f, right, "Faults and audit", t);
    let s = &app.metrics.system;
    let escalated = app.metrics.cards.iter().filter(|c| c.escalations > 0).count();
    let spec = app.metrics.causes.iter().find(|(n, _)| *n == "spec").and_then(|(_, v)| *v);
    // Each fact tries three forms in order: the long form, the short form padded to the label column, and the short
    // form unpadded. The first that fits is shown. A fact that fits in none is hidden and counted in the `+N more` mark.
    let field = |label: &str, value: String| format!("{label:<17}{value}");
    let runtime = value_text(s.get("runtime_faults").and_then(Value::as_f64));
    let spec_v = spec.map_or("no data".to_string(), |v| v.to_string());
    let unhooked = app.metrics.sys_u64("unhooked_actions").map_or("no data".to_string(), |v| v.to_string());
    let no_ack = value_text(app.metrics.done_without_ack());
    let escalated_v = escalated.to_string();
    // (long form, short label, short value)
    let facts: Vec<(String, &str, String)> = vec![
        (field("Schema faults", schema_faults(s)), "Schema", schema_faults_short(s)),
        (field("Runtime faults", runtime.clone()), "Runtime", runtime.clone()),
        (field("Spec causes", spec_v.clone()), "Spec", spec_v.clone()),
        (field("Unhooked actions", unhooked.clone()), "Unhooked", unhooked.clone()),
        (field("Done without ack", no_ack.clone()), "No ack", no_ack.clone()),
        (field("Escalated cards", escalated_v.clone()), "Escalated", escalated_v.clone()),
    ];
    let note_w = audit_body.width as usize;
    let mut audit: Vec<Line> = Vec::new();
    // The `+N more` mark takes the place of the first hidden fact, so it reads in order with the facts.
    let mut mark_at: Option<usize> = None;
    let mut hidden = 0;
    for (long, short_label, short_value) in facts {
        let has_num = long.chars().any(|c| c.is_ascii_digit());
        let padded = field(short_label, short_value.clone());
        let plain = format!("{short_label} {short_value}");
        let fits = |l: &str| l.cols() <= note_w;
        if fits(&long) || !has_num {
            audit.push(Line::from(long));
        } else if fits(&padded) {
            audit.push(Line::from(padded));
        } else if fits(&plain) {
            audit.push(Line::from(plain));
        } else {
            if mark_at.is_none() {
                mark_at = Some(audit.len());
                audit.push(Line::default());
            }
            hidden += 1;
        }
    }
    if let (true, Some(at)) = (hidden > 0, mark_at) {
        let full = format!("+{hidden} more (widen)");
        let mark = if full.cols() <= note_w { full } else { format!("+{hidden} more") };
        audit[at] = Line::styled(clip(&mark, note_w), t.dim());
    }
    let mut lines: Vec<Line> = audit;
    // A note wider than the panel ends in `…` after a whole word, not cut mid-word.
    lines.extend(app.metrics.notes.iter().map(|n| Line::styled(clip_words(&format!("Note: {n}"), note_w), t.dim())));
    f.render_widget(Paragraph::new(lines).style(t.text()), audit_body);
    let find_body = section(f, bottom, "Findings (Enter opens the card)", t);
    let findings: Vec<&crate::data::Card> =
        app.metrics.cards.iter().filter(|c| c.escalations > 0 || c.done_without_ack == Some(true)).collect();
    if findings.is_empty() {
        let msg = match app.metrics.done_without_ack() {
            Some(n) if n > 0.0 => {
                format!("Done without ack {n}: the metrics file lists no card ids for it.")
            }
            _ => "No findings.".to_string(),
        };
        return no_data(f, find_body, &msg, t);
    }
    let avail = find_body.width as usize;
    let texts: Vec<String> = findings
        .iter()
        .map(|c| {
            if c.escalations > 0 {
                format!("escalated {} time(s)", c.escalations)
            } else {
                "done without ack".to_string()
            }
        })
        .collect();
    // The id and the finding are never cut: each column is as wide as its longest value.
    let card_w = findings.iter().map(|c| c.id.cols()).chain(["Card".len()]).max().unwrap_or(4);
    let finding_w = texts.iter().map(|x| x.cols()).chain(["Finding".len()]).max().unwrap_or(7);
    // Worker takes the leftover, at least 8. Too narrow: drop Worker first, then Finding.
    let need = |worker: bool, finding: bool| {
        10 + card_w + if finding { finding_w } else { 0 } + 1 + usize::from(worker) + usize::from(finding)
    };
    let (mut show_worker, mut show_finding) = (true, true);
    loop {
        if show_worker && avail < need(true, show_finding) + 8 {
            show_worker = false;
            continue;
        }
        if !show_worker && show_finding && avail < need(false, true) {
            show_finding = false;
            continue;
        }
        break;
    }
    let worker_w = avail.saturating_sub(need(true, show_finding));
    let rows = findings
        .iter()
        .zip(texts.iter())
        .map(|(c, finding)| {
            let s = c.state();
            let mut cells = vec![
                Cell::from(Line::from(Span::styled(card_state_text(s), t.card_state(s)))),
                Cell::from(sess_text(&c.id)),
            ];
            if show_finding {
                cells.push(Cell::from(finding.clone()));
            }
            if show_worker {
                let worker = c
                    .executor
                    .as_deref()
                    .map_or("no data".to_string(), |n| sess_text(&worker_cell(&app.metrics, n, worker_w)));
                cells.push(Cell::from(worker));
            }
            Row::new(cells)
        })
        .collect();
    let mut names = vec!["State", "Card"];
    let mut widths = vec![Constraint::Length(10), Constraint::Length(card_w as u16)];
    if show_finding {
        names.push("Finding");
        widths.push(Constraint::Length(finding_w as u16));
    }
    if show_worker {
        names.push("Worker");
        widths.push(Constraint::Fill(1));
    }
    table(f, find_body, &names, rows, widths, Some(app.selected()), t);
}

/// One row of the context fill table: name, model, peak prompt tokens, window, fill.
type FillRow = (String, String, Option<u64>, Option<u64>, f64);

fn tokens(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.context.is_none() && !app.metrics.sessions.is_empty() {
        return session_peaks(f, area, app, t);
    }
    if app.metrics.context.is_none() {
        return no_data(f, area, NO_METRICS, t);
    }
    let [top, mid, bottom] =
        Layout::vertical([Constraint::Percentage(40), Constraint::Min(0), Constraint::Length(6)]).areas(area);
    // Without --jobhunter the cards table takes the whole row: no Top 10 jobs.
    let (cards_a, jobs_a) = if app.jobhunter {
        let [c, _gap, j] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(1), Constraint::Fill(1)]).areas(top);
        (c, Some(j))
    } else {
        (top, None)
    };
    let top_cards = app.metrics.top_rows("top_cards");
    let top_jobs = app.top_jobs();
    let sel = app.selected();
    let n = top_cards.len();
    // Two 10-column numbers and two gaps leave the rest of the row for the name.
    let to_rows = |rows: &[(String, Option<u64>, Option<u64>)]| -> Vec<Vec<String>> {
        rows.iter().map(|(id, i, o)| vec![sess_text(&app.metrics.name(id)), count(*i), count(*o)]).collect()
    };
    let text_num = [Kind::Text, Kind::Number, Kind::Number];
    let cards_body = section(f, cards_a, "Top 10 cards by tokens (Enter opens Cards)", t);
    table_fit(f, cards_body, &["Card", "In", "Out"], to_rows(&top_cards), &text_num, (sel < n).then_some(sel), t);
    if let Some(jobs_a) = jobs_a {
        let jobs_title = if app.has_data(Page::Resumes) {
            "Top 10 jobs by tokens (Enter opens CVs)"
        } else {
            "Top 10 jobs by tokens"
        };
        let jobs_body = section(f, jobs_a, jobs_title, t);
        let [jobs_table, jobs_detail] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(jobs_body);
        table_fit(f, jobs_table, &["Job", "In", "Out"], to_rows(&top_jobs), &text_num, (sel >= n).then(|| sel - n), t);
        let detail = match sel.checked_sub(n).and_then(|i| top_jobs.get(i)) {
            Some((id, _, _)) => {
                let name = sess_text(&app.metrics.name(id));
                let line = if name == *id { format!("Job {id}") } else { format!("Job {id} · {name}") };
                Line::styled(clip(&line, jobs_body.width as usize), t.text())
            }
            None => Line::default(),
        };
        f.render_widget(Paragraph::new(detail), jobs_detail);
    }
    let mut groups = Vec::new();
    // The job step group is a job-hunter field: left out without --jobhunter.
    for (kind, key) in [("role", "per_role"), ("model", "per_model"), ("step", "per_step")]
        .into_iter()
        .filter(|(kind, _)| app.jobhunter || *kind != "step")
    {
        for g in app.metrics.context_groups(key) {
            // The usage items with no span carry role "not_in_span"; name them plainly.
            let label = match (kind, g.name.as_str()) {
                ("role", "not_in_span") => "other (no span)".to_string(),
                _ => format!("{kind}: {}", sess_text(&g.name)),
            };
            // Fill is per model; the other groups leave the cell empty.
            let fill = if kind == "model" { pct(app.metrics.model_fill(&g.name)) } else { String::new() };
            groups.push(vec![
                label,
                g.count.to_string(),
                tokens_mean(g.tokens_in_mean),
                tokens_mean(g.tokens_out_mean),
                cost(g.cost_usd),
                fill,
            ]);
        }
    }
    // The fill rows take the rows the group table leaves: each model with a fill, then the top cards by fill.
    let groups_h = groups.len() as u16 + 2;
    let room = mid.height.saturating_sub(groups_h + 2) as usize;
    let mut fill: Vec<FillRow> = app
        .metrics
        .models
        .iter()
        .filter_map(|m| {
            let f = app.metrics.model_fill(&m.name)?;
            Some((
                format!("model: {}", sess_text(&m.name)),
                String::new(),
                app.metrics.model_peak(&m.name),
                app.metrics.window_of(&m.name),
                f,
            ))
        })
        .collect();
    let cards = app.metrics.top_fill(room.saturating_sub(fill.len()));
    fill.extend(cards.into_iter().map(|(name, model, peak, f)| {
        let window = app.metrics.window_of(&model);
        (name, model, Some(peak), window, f)
    }));
    fill.truncate(room);
    let (mid, fill_area) = if fill.is_empty() {
        (mid, None)
    } else {
        let [g, rest] = Layout::vertical([Constraint::Length(groups_h), Constraint::Min(0)]).areas(mid);
        (g, Some(rest))
    };
    let mid_body = section(
        f,
        mid,
        if app.jobhunter { "Mean tokens per run: role, model, job step" } else { "Mean tokens per run: role, model" },
        t,
    );
    let kinds6 = [Kind::Text, Kind::Number, Kind::Number, Kind::Number, Kind::Number, Kind::Number];
    table_fit(f, mid_body, &["Group", "Runs", "Tokens in", "Tokens out", "Cost", "Fill"], groups, &kinds6, None, t);
    if let Some(fill_area) = fill_area {
        let fill_body = section(f, fill_area, "Context fill: peak prompt over window (models, then top cards)", t);
        let rows = fill
            .iter()
            .map(|(name, model, peak, window, f)| {
                vec![name.clone(), model.clone(), count(*peak), count(*window), pct(Some(*f))]
            })
            .collect();
        let kinds = [Kind::Text, Kind::Text, Kind::Number, Kind::Number, Kind::Number];
        table_fit(f, fill_body, &["Name", "Model", "Peak", "Window", "Fill"], rows, &kinds, None, t);
    }
    let spark_body = section(f, bottom, "Mean tokens in per try", t);
    let tries = app.metrics.per_try();
    if tries.is_empty() {
        no_data(f, spark_body, "No data.", t);
    } else {
        // One bar per try, spread over the whole pane (a sparkline would keep one column per try).
        let bar_w = (spark_body.width / tries.len() as u16).saturating_sub(1).max(1);
        let bars: Vec<Bar> = tries
            .iter()
            .map(|(k, v)| {
                Bar::default()
                    .value(v.round() as u64)
                    .text_value(count(Some(v.round() as u64)))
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

/// Tokens with transcripts only: peak prompt tokens per model, with the fill when the model has a window.
fn session_peaks(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let m = &app.metrics;
    let mut models: Vec<&str> = m.sessions.iter().filter_map(|s| s.model.as_deref()).collect();
    models.sort_unstable();
    models.dedup();
    let rows = models
        .iter()
        .map(|name| {
            let n = m.sessions.iter().filter(|s| s.model.as_deref() == Some(*name)).count();
            let fill = m.model_fill(name).map_or("-".to_string(), |x| pct(Some(x)));
            let cells = vec![sess_text(name), n.to_string(), count(m.model_peak(name)), count(m.window_of(name)), fill];
            row_right(cells, &[1, 2, 3, 4])
        })
        .collect();
    let body = section(f, area, "Peak prompt tokens per model (agent transcripts)", t);
    let widths = vec![
        Constraint::Min(18),
        Constraint::Length(9),
        Constraint::Length(12),
        Constraint::Length(10),
        Constraint::Length(9),
    ];
    table_right(
        f,
        right_margin(body),
        &["Model", "Sessions", "Peak prompt", "Window", "Fill"],
        rows,
        widths,
        None,
        t,
        &[1, 2, 3, 4],
    );
}

/// The model name without its `claude-` prefix; `?` when unknown.
fn short_claude(m: Option<&str>) -> String {
    let c = m.map(sess_text).unwrap_or_default();
    if c.is_empty() {
        return "?".to_string();
    }
    c.strip_prefix("claude-").unwrap_or(&c).to_string()
}

/// The one cleaning point for session text the TUI shows: model, provider, tool names, branch, title, card, snapshot.
/// The text is untrusted. `claude::title_text` removes escape sequences, C0/C1 controls and bidi or format chars,
/// and keeps one line. Blank after cleaning gives "". Every new session text cell goes through this.
fn sess_text(raw: &str) -> String {
    crate::claude::title_text(raw).unwrap_or_default()
}

/// The Health column text: `limit` for a limit stop (the reason is in the detail view), else the health word or `-`.
fn health_cell(h: Option<&str>) -> &str {
    match h {
        Some("limit_stopped") => "limit",
        other => other.unwrap_or("-"),
    }
}

/// The detail title for a limit stop: the reason in words. An unknown reason gets the plain `stopped: limit`.
fn limit_label(reason: &str) -> &'static str {
    match reason {
        "rate_limit" => "stopped: rate limit",
        "usage_limit" => "stopped: usage limit",
        _ => "stopped: limit",
    }
}

/// The entries joined by `, `, cut to `w` columns by whole entries, so no shown entry is cut; `…` marks dropped ones.
fn whole_entries(entries: &[String], w: usize) -> String {
    let mut shown = String::new();
    for (i, e) in entries.iter().enumerate() {
        let sep = if shown.is_empty() { "" } else { ", " };
        let more = usize::from(i + 1 < entries.len());
        if !shown.is_empty() && shown.cols() + sep.len() + e.cols() + more > w {
            shown.push('…');
            break;
        }
        shown += sep;
        shown += e;
    }
    shown
}

/// The primary window of the session's tool, as `(source key, label, rate text)`. None for a tool with no window (Hermes),
/// a stale window, or a source with no snapshot. The rate text is `+4.1%/h`, or `no data`.
fn session_window_rate(s: &crate::claude::Session, app: &App) -> Option<(&'static str, String, String)> {
    let key = match s.source {
        crate::claude::Source::Claude => "claude",
        crate::claude::Source::Codex => "codex",
        crate::claude::Source::Hermes => return None,
    };
    let now = app.metrics.generated_epoch.unwrap_or(app.now);
    let r = app.metrics.rate_limits.get(key)?.at(now);
    let w = r.primary.as_ref().filter(|w| !w.stale)?;
    // The source key names the window, as the header and the Sessions title do: `claude 5h`.
    Some((key, crate::ratelimit::label(w.window_minutes, "primary"), rate_text(crate::ratelimit::burn_rate(w))))
}

/// A burn rate for the screen: `+4.1%/h`, or `no data` when there is none.
fn rate_text(burn: Option<f64>) -> String {
    burn.map_or("no data".to_string(), |b| format!("{b:+.1}%/h"))
}

/// The Sessions title's rate parts, one per live window: `codex 5h +4.1%/h`. Codex first, then Claude, each 5h then wk.
/// Each part is (with the forecast, without it). A forecast shows only when the back-test gate passed.
fn session_title_rates(app: &App) -> Vec<(String, String)> {
    let now = app.metrics.generated_epoch.unwrap_or(app.now);
    let mut out = Vec::new();
    for key in ["codex", "claude"] {
        let Some(r) = app.metrics.rate_limits.get(key).map(|r| r.at(now)) else { continue };
        for (slot, w) in [("primary", &r.primary), ("secondary", &r.secondary)] {
            let Some(w) = w.as_ref().filter(|w| !w.stale) else { continue };
            let plain = format!(
                "{key} {} {}",
                crate::ratelimit::label(w.window_minutes, slot),
                rate_text(crate::ratelimit::burn_rate(w))
            );
            let full = match forecast_text(app, key, w) {
                Some(f) => format!("{plain} {f}"),
                None => plain.clone(),
            };
            out.push((full, plain));
        }
    }
    out
}

/// The forecast part of a window: `out 14:20 7f3a9c21` (the time it runs out, then the 8-char id of the session with
/// the largest window share of this source), or `end 120% 7f3a9c21` when it does not run out before reset.
/// None when the gate did not pass or no session has a share.
fn forecast_text(app: &App, key: &str, w: &crate::ratelimit::Window) -> Option<String> {
    let f = crate::ratelimit::forecast(w)?;
    let tool = if key == "claude" { crate::claude::Source::Claude } else { crate::claude::Source::Codex };
    let top = app
        .metrics
        .sessions
        .iter()
        .filter(|s| s.source == tool)
        .filter_map(|s| Some((s.window_share?, s)))
        // Equal shares: the smaller id wins, so the pick does not depend on the list order.
        .reduce(|a, b| if b.0 > a.0 || (b.0 == a.0 && b.1.id < a.1.id) { b } else { a })?;
    let id: String = top.1.id.cut_cols(8);
    let tail = match f.exhausts_at {
        Some(t) => format!("full {}", crate::claude::hms(Some(t), app.utc_offset).get(..5)?),
        None => format!("ends {:.0}%", f.end_percent),
    };
    Some(format!("{tail} top {id}"))
}

/// One session's requests: time, model, prompt and output tokens, tool names, error flag. Esc/Bksp goes back.
fn session_requests(f: &mut Frame, area: Rect, app: &App, s: &crate::claude::Session, t: &Theme) {
    // An old value gets its age, as an old limit snapshot does: `ctx 74% (12m ago)`.
    let age = ctx_age(s, app).and_then(crate::ratelimit::age_label).map(|a| format!(" {a}")).unwrap_or_default();
    let ctx = s.context_pct.map(|p| format!(" · ctx {p:.0}%{age}")).unwrap_or_default();
    // The share of the window's tokens this session used. `no data` when it has no value.
    let share = s.window_share.map_or("no data".to_string(), |p| format!("{:.0}%", p * 100.0));
    // The newest title replaces the id when the tool wrote one; a long title ends in `…`.
    let id: String = match s.title.as_deref() {
        Some(t) => clip(&sess_text(t), 40),
        None => s.id.cut_cols(8),
    };
    // The sub-header adds the window rate of the session's tool: `· claude 5h +4.1%/h`. It is dropped when the
    // title would not fit, so no word is cut.
    let rate = session_window_rate(s, app).map(|(provider, label, burn)| format!(" · {provider} {label} {burn}"));
    let width = (area.width as usize).saturating_sub(2);
    // A limit stop names its reason here; the Health column shows only `limit`.
    let limit = s.limit_reason.map(|r| format!(" · {}", limit_label(r))).unwrap_or_default();
    // Parts drop whole while the title is too wide, the window rate first, so no number in it is cut.
    let mut parts =
        [format!(" · window share {share}"), rate.unwrap_or_default(), ctx, limit, " (Esc/Bksp back)".into()];
    for i in [1, 4, 3, 2, 0] {
        if format!("Session {id} requests{}", parts.concat()).cols() > width {
            parts[i].clear();
        }
    }
    let title = format!("Session {id} requests{}", parts.concat());
    let mut body = section(f, area, &title, t);
    // The newest monk snapshot takes the last body line: `saved: <branch> <age> (<event>)`, or `saved: no data`.
    if body.height > 2 {
        body.height -= 1;
        let width = body.width as usize;
        // Parts drop whole while the line is too wide (event first, then branch), so no number is cut.
        let text = match &s.last_snapshot {
            Some(snap) => {
                let age = crate::monk::age_text(snap.age_secs);
                let (branch, event) = (sess_text(&snap.branch), sess_text(&snap.event));
                let full = format!("saved: {branch} {age} ({event})");
                let short = format!("saved: {branch} {age}");
                [full, short, format!("saved: {age}")]
                    .into_iter()
                    .find(|t| t.cols() <= width)
                    .unwrap_or_else(|| "saved".into())
            }
            None => "saved: no data".to_string(),
        };
        let at = Rect { y: body.y + body.height, height: 1, ..body };
        f.render_widget(Paragraph::new(clip(&text, width)), at);
    }
    // Hook marks (failures, compaction) take the last body line, newest first so a cut drops the oldest.
    if !s.marks.is_empty() && body.height > 2 {
        body.height -= 1;
        let marks: Vec<String> = s
            .marks
            .iter()
            .rev()
            .map(|(time, label)| format!("{} {label}", crate::claude::hms(Some(*time), app.utc_offset)))
            .collect();
        let line = clip(&format!("Hooks: {}", marks.join(" · ")), body.width as usize);
        let at = Rect { y: body.y + body.height, height: 1, ..body };
        f.render_widget(Paragraph::new(line).style(t.state(State::Amber)), at);
    }
    // Time and the token counts keep their width; Model, Err and Tools shrink, then drop from the right.
    let col = |kind, natural, min| Col { kind, natural, min, drop: None };
    let w = fit_columns(
        &[
            col(Kind::Number, 8, 8),
            col(Kind::Text, 13, 6),
            col(Kind::Number, 7, 7),
            col(Kind::Number, 6, 6),
            col(Kind::Text, 7, 7),
            col(Kind::Text, usize::MAX / 2, 8),
        ],
        body.width as usize,
        1,
    );
    let tools_w = w[5];
    let rows = s
        .requests
        .iter()
        .map(|r| {
            let names: Vec<String> = r.tools.iter().map(|n| sess_text(n)).collect();
            let tools = whole_entries(&names, tools_w);
            let cells = vec![
                crate::claude::hms(r.time, app.utc_offset),
                clip_words(&short_claude(r.model.as_deref()), w[1]),
                count(Some(r.prompt)),
                count(Some(r.output)),
                // `rep` adds to `err`, never hides it: a loop row is still a failed request.
                match (r.error, r.repeat) {
                    (true, true) => "err rep",
                    (false, true) => "rep",
                    (true, false) => "err",
                    _ => "-",
                }
                .to_string(),
                if tools.is_empty() { "-".to_string() } else { clip(&tools, tools_w) },
            ];
            let kept = cells.into_iter().zip(&w).filter(|(_, n)| **n > 0).map(|(c, _)| c).collect();
            row_right(kept, &[2, 3])
        })
        .collect();
    let head = ["Time", "Model", "Prompt", "Output", "Err", "Tools"];
    let names: Vec<&str> = head.iter().zip(&w).filter(|(_, n)| **n > 0).map(|(h, _)| *h).collect();
    let widths = w.iter().filter(|n| **n > 0).map(|n| Constraint::Length(*n as u16)).collect();
    table_right(f, body, &names, rows, widths, Some(app.selected()), t, &[2, 3]);
}

/// Agent sessions: counts and tool names only, never prompt, code or error text.
/// The Sessions columns, in display order.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SCol {
    Session,
    Title,
    Branch,
    Card,
    Model,
    Provider,
    Turns,
    Tools,
    Errors,
    Peak,
    Ctx,
    Health,
    Top,
}

const SCOLS: [SCol; 13] = [
    SCol::Session,
    SCol::Title,
    SCol::Branch,
    SCol::Card,
    SCol::Model,
    SCol::Provider,
    SCol::Turns,
    SCol::Tools,
    SCol::Errors,
    SCol::Peak,
    SCol::Ctx,
    SCol::Health,
    SCol::Top,
];

/// Drop order when the Sessions table is too narrow: the first listed goes first. Session is never dropped. Numbers
/// are dropped whole, never cut: the Peak column goes last.
const SESSION_DROP: [SCol; 12] = [
    SCol::Top,
    SCol::Branch,
    SCol::Card,
    SCol::Provider,
    SCol::Ctx,
    SCol::Tools,
    SCol::Turns,
    SCol::Errors,
    SCol::Model,
    SCol::Health,
    SCol::Title,
    SCol::Peak,
];

/// Narrowest width that shows the Sessions Title column.
const TITLE_MIN_WIDTH: usize = 100;
/// Widest a Title cell is. A longer title ends in `…` in its cell; the title is text, numbers are never cut.
const TITLE_MAX: usize = 24;

/// The Top tools column needs this much to show anything. Below it the column is dropped.
const TOP_TOOLS_MIN: usize = 8;

fn sessions_header(c: SCol, peak: &'static str) -> &'static str {
    match c {
        SCol::Session => "Session",
        SCol::Title => "Title",
        SCol::Branch => "Branch",
        SCol::Card => "Card",
        SCol::Model => "Model",
        SCol::Provider => "Provider",
        SCol::Turns => "Turns",
        SCol::Tools => "Tools",
        SCol::Errors => "Errors",
        SCol::Peak => peak,
        SCol::Ctx => "Ctx",
        SCol::Health => "Health",
        SCol::Top => "Top tools",
    }
}

fn sessions(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let m = &app.metrics;
    if let Some(s) = app.open_session() {
        return session_requests(f, area, app, s, t);
    }
    if m.sessions.is_empty() {
        return no_data(f, area, "No data. Run with --claude-code [DIR].", t);
    }
    // The headers name the columns, so the title shows only the active sort.
    // The title rule and the table stop one column short: the last screen column stays blank.
    // The window rates follow the sort label, one part each, in order. A part that does not fit is dropped whole.
    let mut title = format!("Agent sessions (sort: {})", app.session_sort.label());
    let room = (right_margin(area).width as usize).saturating_sub(2);
    for (full, plain) in session_title_rates(app) {
        // The forecast is one part of the rate: a title that does not fit drops it whole, and keeps the rate.
        let mut next = format!("{title} · {full}");
        if next.cols() > room {
            next = format!("{title} · {plain}");
        }
        if next.cols() > room {
            break;
        }
        title = next;
    }
    let body = section(f, right_margin(area), &title, t);
    let avail = body.width as usize;
    // Session is 11 wide from 100 columns up, else 8: narrow screens keep the 15-wide Model column for Codex names.
    let session_w: usize = if area.width >= 100 { 11 } else { 8 };
    let peak_label: &'static str = if area.width >= 100 { "Peak prompt" } else { "Peak" };
    let ids = crate::cardlink::known_ids(app);
    let tree = crate::claude::tree(&app.visible_sessions());
    // Every cell as text, before any cut. A column is as wide as its longest value, so a number is never cut.
    let raw: Vec<Vec<String>> = tree
        .rows
        .iter()
        .enumerate()
        .map(|(i, &(s, child))| {
            // `├` while a later child of the same parent follows in this subtree, `└` on the last one.
            let last = !tree.rows[i + 1..].iter().take_while(|n| n.1).any(|n| n.0.parent_id == s.parent_id);
            let mut v = vec![String::new(); SCOLS.len()];
            let mut cell = session_cell(s, child.then_some(last), tree.depth[i], &tree.counts, session_w);
            // A pinned session carries ` *`: its cell gives up two columns for it. Other rows keep the full width.
            if app.is_pinned(&s.id) {
                cell = format!("{}{}", cell.cut_cols(session_w.saturating_sub(2)), " *");
            }
            v[SCol::Session as usize] = cell;
            // The newest title the tool wrote; a missing one is `no data`, never a guess.
            v[SCol::Title as usize] = s.title.as_deref().map(sess_text).unwrap_or_else(|| "no data".to_string());
            v[SCol::Branch as usize] =
                s.branch.as_deref().map(sess_text).filter(|b| !b.is_empty()).unwrap_or_else(|| "-".to_string());
            v[SCol::Card as usize] =
                crate::cardlink::card_of(s, &ids).map(|c| sess_text(&c)).unwrap_or_else(|| "-".to_string());
            v[SCol::Model as usize] = short_claude(s.model.as_deref());
            v[SCol::Provider as usize] =
                s.provider.as_deref().map(sess_text).filter(|p| !p.is_empty()).unwrap_or_else(|| "no data".to_string());
            v[SCol::Turns as usize] = s.turns.to_string();
            v[SCol::Tools as usize] = s.tool_calls.to_string();
            v[SCol::Errors as usize] = s.tool_errors.map_or("-".to_string(), |e| e.to_string());
            v[SCol::Peak as usize] = s.peak_prompt_tokens.map_or("-".to_string(), |p| count(Some(p)));
            v[SCol::Ctx as usize] = s.context_pct.map_or("-".to_string(), |p| format!("{p:.0}%"));
            v[SCol::Health as usize] = health_cell(s.health).to_string();
            v
        })
        .collect();
    // The width a column takes when nothing is cut: its header or its longest value, text columns capped.
    let natural = |c: SCol| -> usize {
        match c {
            SCol::Session => session_w,
            SCol::Top => TOP_TOOLS_MIN,
            _ => {
                let longest = raw.iter().map(|r| r[c as usize].cols()).max().unwrap_or(0);
                let cap = match c {
                    SCol::Branch => 20,
                    SCol::Title => TITLE_MAX,
                    SCol::Card => 12,
                    SCol::Model => 15,
                    _ => usize::MAX,
                };
                sessions_header(c, peak_label).cols().max(longest).min(cap)
            }
        }
    };
    let wanted = |c: SCol| match c {
        SCol::Title => area.width as usize >= TITLE_MIN_WIDTH,
        SCol::Branch => area.width as usize >= BRANCH_MIN_WIDTH,
        SCol::Card => area.width as usize >= CARD_MIN_WIDTH,
        SCol::Ctx => area.width as usize >= BRANCH_MIN_WIDTH,
        _ => true,
    };
    let mut keep: Vec<SCol> = SCOLS.into_iter().filter(|c| wanted(*c)).collect();
    let total = |keep: &[SCol]| keep.iter().map(|c| natural(*c)).sum::<usize>() + keep.len().saturating_sub(1);
    // Too narrow: drop whole columns in SESSION_DROP order. No cell of a kept column is cut for a number.
    while total(&keep) > avail {
        let Some(d) = SESSION_DROP.into_iter().find(|d| keep.contains(d)) else { break };
        keep.retain(|k| *k != d);
    }
    // Top tools takes the room the other columns leave. Its entries are whole, so the room is its width.
    let fixed: usize = keep.iter().filter(|c| **c != SCol::Top).map(|c| natural(*c)).sum();
    let tools_w = avail.saturating_sub(fixed + keep.len().saturating_sub(1));
    let right: Vec<usize> = keep
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, SCol::Turns | SCol::Tools | SCol::Errors | SCol::Peak | SCol::Ctx))
        .map(|(i, _)| i)
        .collect();
    let ctx_at = keep.iter().position(|c| *c == SCol::Ctx);
    let health_at = keep.iter().position(|c| *c == SCol::Health);
    let ids_rows = tree.rows.iter().enumerate();
    let rows = ids_rows
        .map(|(i, &(s, _))| {
            let mut tools: Vec<(&String, &u64)> = s.tools.iter().collect();
            tools.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            let cleaned: Vec<(String, &u64)> = tools.iter().map(|(n, c)| (sess_text(n), *c)).collect();
            let shown = top_tools(&cleaned, tools_w);
            // A Hermes row with tool calls but no names it can read says so; `-` is for a row with no calls.
            let top = if shown.is_empty() && matches!(s.source, crate::claude::Source::Hermes) && s.tool_calls > 0 {
                "no data".to_string()
            } else {
                shown
            };
            let cells: Vec<String> = keep
                .iter()
                .map(|c| match c {
                    SCol::Top => clip(&top, tools_w),
                    _ => clip(&raw[i][*c as usize], natural(*c)),
                })
                .collect();
            let mut styled = Vec::new();
            // An old context value keeps its place and turns amber (red past DATA_RED_SECS), like an old limit snapshot.
            if let Some(j) = ctx_at {
                if let Some(a) = ctx_age(s, app).filter(|_| s.context_pct.is_some()) {
                    styled.push((j, data_age(a, t).1));
                }
            }
            // The Health cell of a limit stop takes the theme warning state. The text carries the state too.
            if let (Some(j), Some("limit_stopped" | "blocked")) = (health_at, s.health) {
                styled.push((j, t.state(State::Amber)));
            }
            let row = row_right_with(cells, &right, styled);
            // A looping session is the one to stop or nudge: the whole row takes the error colour.
            // A waiting session needs a human: amber.
            match s.health {
                Some("looping") => row.style(t.state(State::Red)),
                Some("waiting" | "limit_stopped" | "blocked") => row.style(t.state(State::Amber)),
                _ => row,
            }
        })
        .collect();
    let names: Vec<&str> = keep.iter().map(|c| sessions_header(*c, peak_label)).collect();
    let widths: Vec<Constraint> = keep
        .iter()
        .map(|c| match c {
            SCol::Top => Constraint::Fill(1),
            _ => Constraint::Length(natural(*c) as u16),
        })
        .collect();
    table_right_gap(f, body, &names, rows, widths, Some(app.selected()), t, &right, 1);
}

/// Seconds after which a context percent is old: the screen marks it.
pub const CTX_OLD_SECS: i64 = 10 * 60;

/// The age of a session's context snapshot when it is older than CTX_OLD_SECS, else None.
fn ctx_age(s: &crate::claude::Session, app: &App) -> Option<i64> {
    let now = app.metrics.generated_epoch.unwrap_or(app.now);
    s.context_time.map(|c| now - c).filter(|a| *a > CTX_OLD_SECS)
}

/// The Session cell: a child is indented under its parent, and every row with descendants shows `+N` (children,
/// grandchildren, ...). `child` is Some(is last child) for a child row; `depth` is its level (1 = direct child), and
/// each level below the first adds 2 columns of indent before the glyph. The cell never runs past `w` chars, so it
/// cannot touch Model; the id gives up chars before the glyph and the count do.
fn session_cell(
    s: &crate::claude::Session,
    child: Option<bool>,
    depth: usize,
    counts: &std::collections::HashMap<&str, usize>,
    w: usize,
) -> String {
    let n = counts.get(s.id.as_str()).copied().unwrap_or(0);
    let count = if n > 0 { format!(" +{n}") } else { String::new() };
    let (prefix, id) = match child {
        Some(last) => {
            let indent = (2 * depth.saturating_sub(1)).min(w.saturating_sub(2));
            let glyph = if last { '└' } else { '├' };
            let id = s.id.strip_prefix("agent-").unwrap_or(&s.id);
            (format!("{}{glyph} ", " ".repeat(indent)), id)
        }
        None => (String::new(), s.id.as_str()),
    };
    // The prefix and count keep their place; the id gives up chars first.
    let room = w.saturating_sub(prefix.cols() + count.len());
    let id: String = id.cut_cols(room.min(8));
    let cell = format!("{prefix}{id}{count}");
    cell.cut_cols(w)
}

fn resumes(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let [top, bottom] = Layout::vertical([Constraint::Percentage(45), Constraint::Min(0)]).areas(area);
    let body = section(f, top, "Pass rate and review rounds per writer model", t);
    match app.metrics.area("resume").and_then(Value::as_object) {
        None => no_data(f, body, NO_AREAS, t),
        Some(models) => {
            let rows = models
                .iter()
                .map(|(m, v)| {
                    vec![
                        m.clone(),
                        pct(v.get("pass_rate").and_then(Value::as_f64)),
                        num(v, "records"),
                        mean(v.get("review_rounds_mean").and_then(Value::as_f64)),
                    ]
                })
                .collect();
            table_fit(
                f,
                body,
                &["Writer model", "Pass rate", "Records", "Review rounds"],
                rows,
                &[Kind::Text, Kind::Number, Kind::Number, Kind::Number],
                None,
                t,
            );
        }
    }
    let job_body = section(f, bottom, "Tokens per job", t);
    match app.metrics.context_total("per_job") {
        None => no_data(f, job_body, NO_METRICS, t),
        Some(g) => {
            let [sum, table_a] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(job_body);
            // The summary line goes whole or not at all: a cut count reads as a wrong fact.
            let summary = format!(
                "Jobs {}. Mean tokens in {}, out {}.",
                g.count,
                tokens_mean(g.tokens_in_mean),
                tokens_mean(g.tokens_out_mean)
            );
            if summary.cols() <= sum.width as usize {
                f.render_widget(Paragraph::new(Line::styled(summary, t.text())), sum);
            }
            let rows = app
                .metrics
                .top_rows("top_jobs")
                .iter()
                .map(|(id, i, o)| vec![sess_text(&app.metrics.name(id)), count(*i), count(*o)])
                .collect();
            table_fit(f, table_a, &["Job", "In", "Out"], rows, &[Kind::Text, Kind::Number, Kind::Number], None, t);
        }
    }
}

fn applications(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let [top, mid, bottom] =
        Layout::vertical([Constraint::Percentage(40), Constraint::Length(5), Constraint::Min(0)]).areas(area);
    let [fill_a, apply_a] = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(top);
    let fill_body = section(f, fill_a, "Fill errors per platform", t);
    // Two spare columns between the two tables: Error rate must not run into the next Platform.
    let fill_body = Rect { width: fill_body.width.saturating_sub(2), ..fill_body };
    match app.metrics.area("fill").and_then(Value::as_object) {
        None => no_data(f, fill_body, NO_AREAS, t),
        Some(m) => {
            let rows = m
                .iter()
                .map(|(p, v)| {
                    vec![
                        p.clone(),
                        num(v, "records"),
                        num(v, "errors"),
                        pct(v.get("error_rate").and_then(Value::as_f64)),
                    ]
                })
                .collect();
            table_fit(
                f,
                fill_body,
                &["Platform", "Records", "Errors", "Error rate"],
                rows,
                &[Kind::Text, Kind::Number, Kind::Number, Kind::Number],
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
                .map(|(p, v)| vec![p.clone(), num(v, "applied"), num(v, "blocked"), num(v, "pending"), num(v, "step")])
                .collect();
            table_fit(
                f,
                apply_body,
                &["Platform", "Applied", "Blocked", "Pending", "Steps"],
                rows,
                &[Kind::Text, Kind::Number, Kind::Number, Kind::Number, Kind::Number],
                None,
                t,
            );
        }
    }
    let mid_body = section(f, mid, "Accounts and mail", t);
    let account = app.metrics.area("account");
    let mail = app.metrics.area("mail");
    // Each line wraps at whole words, so it never hides a number. When the lines do not fit, each shows only its
    // record count (`Mail: records 17`).
    let w = mid_body.width as usize;
    let line = |label: &str, v: Option<&Value>, key: &str| -> (Vec<String>, String) {
        match v {
            None => (vec![format!("{label}: {NO_AREAS}")], format!("{label}: {NO_AREAS}")),
            Some(v) => {
                let parts: Vec<String> = v
                    .get(key)
                    .and_then(Value::as_object)
                    .map(|m| m.iter().map(|(k, n)| format!("{k} {}", n.as_u64().unwrap_or(0))).collect())
                    .unwrap_or_default();
                let full = format!("{label}: {} (records {})", parts.join(", "), num(v, "records"));
                (queue_fit(&full, w), format!("{label}: records {}", num(v, "records")))
            }
        }
    };
    let (a, b) = (line("Accounts", account, "by_status"), line("Mail", mail, "by_class"));
    let style = if account.is_none() && mail.is_none() { t.dim() } else { t.text() };
    let lines = if a.0.len() + b.0.len() <= mid_body.height as usize { [a.0, b.0].concat() } else { vec![a.1, b.1] };
    f.render_widget(
        Paragraph::new(lines.into_iter().map(|l| Line::styled(clip_text(&l, w), style)).collect::<Vec<_>>()),
        mid_body,
    );
    let cap_body = section(f, bottom, "Captcha solve rate per widget", t);
    match app.metrics.area("captcha").and_then(Value::as_object) {
        None => no_data(f, cap_body, NO_AREAS, t),
        Some(m) => {
            let rows = m
                .iter()
                .map(|(w, v)| {
                    vec![
                        w.clone(),
                        num(v, "outcomes"),
                        num(v, "solved"),
                        pct(v.get("solve_rate").and_then(Value::as_f64)),
                    ]
                })
                .collect();
            table_fit(
                f,
                cap_body,
                &["Widget", "Outcomes", "Solved", "Solve rate"],
                rows,
                &[Kind::Text, Kind::Number, Kind::Number, Kind::Number],
                None,
                t,
            );
        }
    }
}

fn note(f: &mut Frame, area: Rect, msg: &str, t: &Theme) {
    f.render_widget(Paragraph::new(Span::styled(msg.to_string(), t.dim())).wrap(Wrap { trim: true }), area);
}

// ---- Flow page (docs/design/loopview-flow.md sections 2, 3, 4, 8, 11) ------------------------------------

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

/// The wire columns: the file's `stages`, or today's five. The advisor is a detour line under a step, never a column.
fn stage_names(flow: &Flow) -> Vec<String> {
    flow.stages.clone().unwrap_or_else(|| data::DEFAULT_STAGES.iter().map(|s| s.to_string()).collect())
}

/// Where a card's chip sits, as an index into the columns. Queued cards (and cards paused in the queue) are always
/// in queued, so a running chip never holds them. A running card sits at its real stage. An owner pause sits where
/// it stopped. A wire stage the list does not name falls back to the first column, and so does a done card when the
/// list has no `done`. Advisor cards are detours, so
/// they have no column (None). `worker` reads as `executor` only when the file has no `stages`.
fn col_of(c: &FlowCard, names: &[String], custom: bool) -> Option<usize> {
    let wire = match c.wire_stage.as_str() {
        "worker" if !custom => "executor",
        other => other,
    };
    match (c.state.as_str(), wire) {
        ("done", _) | (_, "done") => Some(data::stage_index(names, "done").unwrap_or(0)),
        ("queued", _) => Some(data::stage_index(names, "queued").unwrap_or(0)),
        (_, "advisor") => None,
        (_, wire) => Some(data::stage_index(names, wire).unwrap_or(0)),
    }
}

/// The column name. Below 100 columns the default names are abbreviated (owner rule: q, pl, exe, rev, ✓).
/// A file's own names are shown in full; the wire cuts them to the column.
fn col_label(name: &str, custom: bool, band: Band) -> String {
    let short = match (name, custom || band != Band::Compact) {
        ("plan", true) if !custom => "▼ plan",
        (_, true) => name,
        ("queued", false) => "q",
        ("plan", false) => "▼ pl",
        ("executor", false) => "exe",
        ("reviewer", false) => "rev",
        ("done", false) => "✓",
        _ => name,
    };
    short.to_string()
}

/// Where each wire column starts (x) and how wide it is. The label takes the left edge, then one lead character.
/// The default five keep their widths: the done column takes the rest, and a narrow standard screen gives the
/// executor and reviewer columns less room. A file's own list shares the width equally, the last column takes the rest.
struct Geom {
    label: usize,
    x: Vec<usize>,
    span: Vec<usize>,
}

fn geom(band: Band, w: usize, n: usize, custom: bool) -> Geom {
    let label = match band {
        Band::Compact => 10,
        Band::Standard => 12,
        Band::Wide => 20,
    };
    let x0 = label + 1;
    let span: Vec<usize> = if custom {
        let each = w.saturating_sub(x0) / n;
        (0..n).map(|k| if k + 1 == n { w.saturating_sub(x0 + each * (n - 1)) } else { each }).collect()
    } else {
        let (q, p, e, r) = match band {
            Band::Compact => (20, 10, 14, 14),
            _ => (27, 14, 32, 32),
        };
        let spare = w.saturating_sub(x0 + q + p + 12); // the done column keeps 12 columns
        let (e, r) = if e + r <= spare { (e, r) } else { ((spare / 2).max(4), (spare / 2).max(4)) };
        vec![q, p, e, r, w.saturating_sub(x0 + q + p + e + r)]
    };
    let mut x = Vec::with_capacity(n);
    let mut at = x0;
    for s in &span {
        x.push(at);
        at += s;
    }
    Geom { label, x, span }
}

/// The chip of one column in one lane. It shows card codes per state when that fits `room`, else counts.
/// When counts do not fit, the lowest-priority labels become bare counts (D1), so the chip keeps its
/// own column. A chip that still does not fit is cut to `room`. Returns (text, worst state).
fn chip_text(cells: &[&FlowCard], room: usize) -> Option<(String, String)> {
    let worst = cells.iter().map(|c| c.state.as_str()).min_by_key(|s| state_rank(s))?;
    // (state, count, codes) of the states present, in chip order.
    let parts: Vec<(&str, usize, String)> = ["queued", "parked", "on_you", "stuck", "run", "done"]
        .iter()
        .filter_map(|s| {
            let of: Vec<&str> = cells.iter().filter(|c| c.state == *s).map(|c| c.code.as_str()).collect();
            (!of.is_empty()).then(|| (*s, of.len(), of.join(", ")))
        })
        .collect();
    let with_codes: Vec<String> = parts
        .iter()
        .map(|(s, n, codes)| match *s {
            "run" => format!("{} {codes}", state_mark(s)),
            "stuck" => format!("{} {codes} stuck", state_mark(s)),
            "on_you" => format!("{} {codes}", state_mark(s)),
            _ => format!("{} {n} {}", state_mark(s), count_word(s)),
        })
        .collect();
    let full = format!("[{}]", with_codes.join("  "));
    if full.cols() <= room {
        return Some((full, worst.to_string()));
    }
    // Lowest priority first (done, parked, queued, ...): each one becomes a bare count until the chip fits.
    let mut demote: Vec<usize> = (0..parts.len()).collect();
    demote.sort_by_key(|&i| std::cmp::Reverse(state_rank(parts[i].0)));
    let mut bare = vec![false; parts.len()];
    for step in 0..parts.len() {
        if step > 0 {
            bare[demote[step - 1]] = true;
        }
        let text: Vec<String> = parts
            .iter()
            .enumerate()
            .map(|(i, (s, n, _))| match bare[i] {
                true => format!("{} {n}", state_mark(s)),
                false => format!("{} {n} {}", state_mark(s), count_word(s)),
            })
            .collect();
        let t = format!("[{}]", text.join("  "));
        if t.cols() <= room {
            return Some((t, worst.to_string()));
        }
    }
    let all: Vec<String> = parts.iter().map(|(s, n, _)| format!("{} {n}", state_mark(s))).collect();
    let t = format!("[{}]", all.join("  "));
    Some((t.cut_cols(room), worst.to_string()))
}

/// The label word of a state in a chip's count.
fn count_word(s: &str) -> &'static str {
    match s {
        "queued" => "queued",
        "parked" => "parked",
        "on_you" => "owner queue",
        "stuck" => "stuck",
        "run" => "running",
        _ => "done",
    }
}

/// One wire cell: a grapheme cluster in the first of its columns, `""` in the columns a wide cluster spans after it.
type WireCell = (String, Style);

fn blank(w: usize) -> Vec<WireCell> {
    vec![(" ".to_string(), Style::default()); w]
}

/// The first `n` characters of `s`. A name longer than its column is cut, never wrapped.
fn cut(s: &str, n: usize) -> String {
    s.cut_cols(n)
}

/// Writes `s` from column `x`, one grapheme cluster per cell group. A cluster takes its display width in columns
/// and is never split: a combining mark stays in its base cell. A cluster that does not fit ends the text.
fn put(cells: &mut [WireCell], x: usize, s: &str, style: Style) {
    let mut col = x;
    let mut base: Option<usize> = None;
    for g in s.graphemes(true) {
        let w = g.cols();
        if w == 0 {
            // A cluster with no width joins the cell before it, or is dropped at the start of the text.
            if let Some(b) = base.filter(|b| *b < cells.len()) {
                cells[b].0.push_str(g);
            }
            continue;
        }
        if col + w > cells.len() {
            break;
        }
        cells[col] = (g.to_string(), style);
        for c in &mut cells[col + 1..col + w] {
            *c = (String::new(), style);
        }
        base = Some(col);
        col += w;
    }
}

fn fill(cells: &mut [WireCell], x: usize, n: usize, ch: char, style: Style) {
    for i in x..x + n {
        if let Some(c) = cells.get_mut(i) {
            *c = (ch.to_string(), style);
        }
    }
}

fn to_line(cells: Vec<WireCell>) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut cur = Style::default();
    for (sym, st) in cells {
        // The empty cells of a wide cluster are drawn by the cluster before them.
        if sym.is_empty() {
            continue;
        }
        if !buf.is_empty() && st != cur {
            spans.push(Span::styled(std::mem::take(&mut buf), cur));
        }
        cur = st;
        buf.push_str(&sym);
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, cur));
    }
    Line::from(spans)
}

/// The short model name of a card: claude-fable-5-2 gives Fable.
fn short_model(c: &FlowCard) -> String {
    let Some(m) = c.served_model.as_deref() else {
        return "?".to_string();
    };
    let base = m.strip_prefix("claude-").unwrap_or(m);
    let name = base.split('-').next().unwrap_or(base);
    let mut cs = name.chars();
    match cs.next() {
        Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
        None => "?".to_string(),
    }
}

/// The wire: a names row, then one row per lane with its chips and its advisor detours, the legend and the
/// NEEDS YOU line. Each chip sits in the column of the step where its card is now.
fn wire_lines(flow: &Flow, cards: &[&FlowCard], band: Band, w: usize, t: &Theme) -> Vec<Line<'static>> {
    let cols = stage_names(flow);
    let n = cols.len();
    let custom = flow.stages.is_some();
    let g = geom(band, w, n, custom);
    let groups: Vec<String> = flow.groups().into_iter().filter(|grp| cards.iter().any(|c| c.group == *grp)).collect();
    let mut out = Vec::new();
    let mut names = blank(w);
    for k in 0..n {
        let label = col_label(&cols[k], custom, band);
        put(&mut names, g.x[k], &cut(&label, g.span[k].saturating_sub(1)), t.dim());
    }
    out.push(to_line(names));
    for grp in &groups {
        let mine: Vec<&FlowCard> = cards.iter().filter(|c| c.group == *grp).copied().collect();
        // Each card's column is worked out once, then the cards are sorted into their columns.
        let mut cells: Vec<Vec<&FlowCard>> = vec![Vec::new(); n];
        for c in &mine {
            if let Some(k) = col_of(c, &cols, custom) {
                cells[k].push(c);
            }
        }
        // The wire is lit from the left edge to the last column with a run or stuck card.
        let lit_upto = (0..n).filter(|&k| cells[k].iter().any(|c| c.state == "run" || c.state == "stuck")).max();
        let lit = |k: usize| k == 0 || lit_upto.is_some_and(|u| k <= u);
        let wire_fill = |l: bool| (if l { '━' } else { '─' }, if l { paint(t, TEXT_C) } else { paint(t, LINE_C) });
        let label = match band {
            Band::Wide => format!(" {:<4} {}", grp, pad(&group_name(flow, grp), 14)),
            _ => format!(" {:<w$} ", grp, w = g.label - 2),
        };
        let mut line = blank(w);
        put(&mut line, 0, &label, t.text());
        fill(&mut line, g.label, g.x[0] - g.label, wire_fill(true).0, wire_fill(true).1);
        for k in 0..n - 1 {
            let (ch, st) = wire_fill(lit(k + 1));
            fill(&mut line, g.x[k], g.span[k], ch, st);
        }
        for k in 0..n {
            let room = g.span[k]
                + (k + 1..n).take_while(|&j| cells[j].is_empty()).map(|j| g.span[j]).sum::<usize>()
                    * usize::from(k + 1 < n);
            if let Some((text, worst)) = chip_text(&cells[k], room) {
                put(&mut line, g.x[k], &text, state_colour(t, &worst));
            }
        }
        out.push(to_line(line));
        // Row 2 (not compact): the time in step of the longest-waiting card of each step.
        if band != Band::Compact {
            let mut tm = blank(w);
            for k in 0..n {
                if let Some(c) = cells[k].iter().copied().max_by(|a, b| minutes(a).total_cmp(&minutes(b))) {
                    put(&mut tm, g.x[k], &age_text(Some(minutes(c))), t.dim());
                }
            }
            out.push(to_line(tm));
        }
        // Rework arc: an open card that has run twice or more loops back under its step.
        let mut arc = blank(w);
        let mut any = false;
        for k in 0..n {
            for c in cells[k].iter().filter(|c| c.state != "done" && c.runs >= 2) {
                put(&mut arc, g.x[k], &format!("╰─ rework x{} ─╯", c.runs - 1), state_colour(t, &c.state));
                any = true;
            }
        }
        if any {
            out.push(to_line(arc));
        }
        // An advisor detour loops back from the executor or the reviewer: its line sits under that step.
        for c in mine
            .iter()
            .filter(|c| c.wire_stage == "advisor" && (c.state == "run" || c.state == "stuck" || c.state == "on_you"))
        {
            let from = data::stage_index(
                &cols,
                if c.detour_from.as_deref() == Some("reviewer") { "reviewer" } else { "executor" },
            )
            .unwrap_or(0);
            let mut d = blank(w);
            let text = if band == Band::Compact {
                format!(
                    "↺ detour: {} {} ({}, {})",
                    state_mark(&c.state),
                    c.code,
                    short_model(c),
                    age_text(c.minutes_in_stage)
                )
            } else {
                format!(
                    "↺ advisor detour: {} {} ({}, {})",
                    state_mark(&c.state),
                    c.code,
                    short_model(c),
                    age_text(c.minutes_in_stage)
                )
            };
            put(&mut d, g.x[from], &text, t.text());
            out.push(to_line(d));
        }
    }
    let legend: Vec<String> = groups
        .iter()
        .map(|grp| match group_name(flow, grp) {
            name if name.is_empty() => grp.clone(),
            name => format!("{grp} = {name}"),
        })
        .collect();
    let lanes = format!(" lanes: {}", legend.join(" · "));
    let mut lg = vec![Span::styled(lanes.clone(), t.dim())];
    if band != Band::Compact {
        // The owner key takes "      " and "◆" first. The long form only when it fits whole, else the short one, cut at a word.
        let used = lanes.cols() + 7;
        let long = " owner queue = waits on you, shown where it stopped";
        let short = " owner queue = waits on you";
        let text = if used + long.cols() <= w { long } else { short };
        lg.push(Span::styled("      ", t.dim()));
        lg.push(Span::styled("◆", paint(t, OWNER_C)));
        lg.push(Span::styled(clip_words(text, w.saturating_sub(used)), t.dim()));
    }
    out.push(Line::from(lg));
    out.push(needs_line(cards, band == Band::Compact, t));
    out
}

/// The NEEDS YOU line: the cards that wait on the owner, oldest first, with how long they have waited.
/// Below 100 columns the reason in brackets is left out.
fn needs_line(cards: &[&FlowCard], narrow: bool, t: &Theme) -> Line<'static> {
    let mut you: Vec<&FlowCard> = cards.iter().filter(|c| c.state == "on_you").copied().collect();
    if you.is_empty() {
        return Line::from(Span::styled(" ✓ Owner queue none", t.dim()));
    }
    you.sort_by(|a, b| minutes(b).total_cmp(&minutes(a)));
    let list: Vec<String> = you.iter().map(|c| format!("{} {}", c.code, age_text(c.minutes_in_stage))).collect();
    let reason = if narrow { "" } else { "   (paused: resume or archive?)" };
    Line::from(vec![
        Span::styled(" ◆ Owner queue", paint(t, OWNER_C).add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {}{reason}", list.join(" · ")), t.text()),
    ])
}

/// Table grid (section 4): width and gap of each column after the mark. WHY takes the rest.
fn grid(band: Band) -> Vec<(usize, usize)> {
    match band {
        Band::Compact => vec![(13, 1), (14, 1), (8, 1), (10, 1), (8, 1)],
        // Gaps of 1 keep the WHY column wide enough for a whole reason at 100 columns.
        // Wide Model is 20 so `sonnet (rework step)` fits whole. Standard keeps 17: the v3b mock pins its WHY width.
        Band::Standard => vec![(13, 1), (14, 1), (8, 1), (15, 1), (17, 1), (8, 1)],
        Band::Wide => vec![(13, 2), (14, 2), (9, 2), (9, 2), (15, 1), (20, 1), (8, 2), (17, 1)],
    }
}

/// The table's column names, in grid order. WHY follows them.
fn header_names(band: Band) -> Vec<&'static str> {
    match band {
        Band::Compact => vec!["State", "Card", "Stage", "Model", "In state"],
        Band::Standard => vec!["State", "Card", "Stage", "Profile", "Model", "In state"],
        Band::Wide => vec!["State", "Card", "Next", "Stage", "Profile", "Model", "In state", "After"],
    }
}

/// One table line: mark, the cells in grid order, then WHY in the rest of the width. A selected line is padded to
/// the full table width, so the highlight spans the table.
fn table_row(
    band: Band,
    cells: Vec<(String, Style)>,
    why: (String, Style),
    sel: bool,
    w: usize,
    t: &Theme,
) -> Line<'static> {
    let g = grid(band);
    let mut spans = vec![Span::styled(if sel { "▌" } else { " " }, t.text())];
    for ((text, style), (width, gap)) in cells.into_iter().zip(g.iter()) {
        spans.push(Span::styled(pad(&text, *width), style));
        spans.push(Span::raw(" ".repeat(*gap)));
    }
    spans.push(Span::styled(why.0, why.1));
    let mut line = Line::from(spans);
    if sel {
        let fill = w.saturating_sub(line.width());
        line.spans.push(Span::raw(" ".repeat(fill)));
        line.style(sel_style(t))
    } else {
        line
    }
}

fn table_header(band: Band, w: usize, t: &Theme) -> Line<'static> {
    let cells: Vec<(String, Style)> = header_names(band).iter().map(|n| (n.to_string(), t.dim())).collect();
    let why = if band == Band::Compact || w < 120 { "Why → next" } else { "Why, and what is next" };
    table_row(band, cells, (why.to_string(), t.dim()), false, w, t)
}

/// The stage of a card in the table and the pane: `you` for an owner pause, `advisor` for a detour, else the
/// column the card is drawn in. Queued cards have none. With a `stages` list the label is the name of the column
/// `col_of` draws the card in. A wire the list does not name gets a ` ?` mark (see the README); the name is cut
/// to `width` first so the mark always shows. Without `stages` the five default names are shown as before.
fn stage_cell(c: &FlowCard, stages: Option<&[String]>, width: usize) -> String {
    match c.state.as_str() {
        "on_you" => "you".to_string(),
        "queued" | "parked" => String::new(),
        _ if c.wire_stage == "advisor" => "advisor".to_string(),
        _ => match (stages, c.wire_stage.as_str()) {
            (Some(list), wire) => {
                let name = col_of(c, list, true).and_then(|k| list.get(k)).cloned().unwrap_or_default();
                if data::stage_index(list, wire).is_some() {
                    name
                } else {
                    let cut: String = name.cut_cols(width.saturating_sub(2));
                    format!("{cut} ?")
                }
            }
            (None, "worker" | "executor") => "executor".to_string(),
            (None, "orchestrator" | "owner") => "queued".to_string(),
            (None, other) => other.to_string(),
        },
    }
}

/// The NEXT cell (wide band): the file's `next_stage`, else the column after the card's own.
fn next_stage(c: &FlowCard, stages: Option<&[String]>) -> String {
    if !c.next_stage.is_empty() {
        return c.next_stage.clone();
    }
    if let Some(list) = stages {
        return col_of(c, list, true).and_then(|k| list.get(k + 1)).cloned().unwrap_or_default();
    }
    match c.wire_stage.as_str() {
        "queued" => "plan",
        "plan" => "executor",
        "worker" | "executor" => "reviewer",
        "reviewer" => "done",
        _ => "",
    }
    .to_string()
}

/// The AFTER cell (wide band): the open parents, or the first one and a count when they do not fit.
fn after_text(open: &[&str]) -> String {
    let all = open.join(", ");
    if all.cols() <= 17 || open.len() < 2 {
        return all;
    }
    format!("{} +{}", open[0], open.len() - 1)
}

/// Parents that are not done yet, in file order.
fn open_parents<'a>(c: &'a FlowCard, done: &[&str]) -> Vec<&'a str> {
    c.open_parents.iter().map(|p| p.as_str()).filter(|p| !done.contains(p)).collect()
}

/// The WHY cell of a card and, when the cell is too narrow, the action for its own line.
fn why_cell(c: &FlowCard, width: usize, done: &[&str], oldest: bool) -> (String, Option<String>) {
    match c.state.as_str() {
        "stuck" | "on_you" => {
            // A stuck card shows its reason when it has no cause of its own (a triage card, or a route stale).
            let reason = if c.state == "stuck" && !c.reason.is_empty() { c.reason.as_str() } else { "" };
            let cause_d = if c.state == "stuck" { "stuck" } else { "paused" };
            let cause: &str = if !c.cause.is_empty() {
                &c.cause
            } else if !reason.is_empty() {
                reason
            } else {
                cause_d
            };
            let action_d = if !reason.is_empty() {
                ""
            } else if c.state == "stuck" {
                "no next action recorded"
            } else {
                "resume or archive?"
            };
            let action: &str = if c.next_action.is_empty() { action_d } else { &c.next_action };
            let mark = if oldest { " ▲ oldest" } else { "" };
            let full = if action.is_empty() { format!("{cause}{mark}") } else { format!("{cause}: {action}{mark}") };
            if full.cols() <= width || action.is_empty() {
                (full, None)
            } else {
                (format!("{cause}{mark}"), Some(action.to_string()))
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
            let open = open_parents(c, done);
            let full = if !open.is_empty() {
                format!("{head}after {}", open.join(", "))
            } else if head.is_empty() && !c.next_action.is_empty() {
                c.next_action.clone()
            } else {
                match head.trim_end_matches(" · ") {
                    "" => "no open parents".to_string(),
                    h => h.to_string(),
                }
            };
            if full.cols() <= width || open.len() < 2 {
                (full, None)
            } else {
                (format!("{head}after {} +{}", open[0], open.len() - 1), None)
            }
        }
        "parked" => (if c.reason.is_empty() { "parked".to_string() } else { c.reason.clone() }, None),
        "done" => (clean_title(&c.code, &c.title), None),
        // A running card shows its next action. Past an hour it is slow, and says so.
        "run" => {
            let why = match (minutes(c) > 60.0, c.next_action.is_empty()) {
                (true, true) => "▲ slow: over 1h".to_string(),
                (true, false) => format!("▲ slow: over 1h · {}", c.next_action),
                (false, true) => String::new(),
                (false, false) => c.next_action.clone(),
            };
            (why, None)
        }
        _ => (String::new(), None),
    }
}

/// Rows of one card: its table line, and the action line when the WHY cell cannot hold it.
#[allow(clippy::too_many_arguments)]
fn card_lines(
    c: &FlowCard,
    band: Band,
    w: usize,
    sel: bool,
    oldest: bool,
    done: &[&str],
    stages: Option<&[String]>,
    last: Option<&str>,
    t: &Theme,
) -> Vec<Line<'static>> {
    let g = grid(band);
    let fixed = 1 + g.iter().map(|(wd, gap)| wd + gap).sum::<usize>();
    let why_w = w.saturating_sub(fixed);
    let model = match (&c.served_model, c.state.as_str()) {
        (_, "on_you") | (None, _) => String::new(),
        (Some(_), _) if band == Band::Compact => data::model_label(c).replace("claude-", ""),
        (Some(_), _) => data::model_label(c),
    };
    // The selected row is drawn on the selection background, so every cell uses the text colour.
    let model_style = if !sel && c.model_source.as_deref() == Some("cfg") { t.dim() } else { t.text() };
    let bold = matches!(c.state.as_str(), "stuck" | "on_you");
    let emph = |s: Style| if bold { s.add_modifier(Modifier::BOLD) } else { s };
    let (why, action) = why_cell(c, why_w, done, oldest);
    // At 80 columns an empty Why cell on a running card reads as a missing field, so it says so. Wider keeps the mock.
    let why =
        if band == Band::Compact && c.state == "run" && why.is_empty() { "no next action".to_string() } else { why };
    let why = clip_words(&why, why_w);
    let mut cells = vec![
        (format!("{} {}", state_mark(&c.state), state_word(&c.state)), emph(state_colour(t, &c.state))),
        (c.code.clone(), emph(t.text())),
    ];
    if band == Band::Wide {
        cells.push((next_stage(c, stages), t.text()));
    }
    let stage_w = grid(band)[if band == Band::Wide { 3 } else { 2 }].0;
    cells.push((stage_cell(c, stages, stage_w), t.text()));
    if band != Band::Compact {
        cells.push((c.profile.clone().unwrap_or_default(), t.text()));
    }
    // A label too long for its column is cut at a word boundary, not mid-word.
    let model_w = grid(band)[if band == Band::Wide { 5 } else { 4 }].0;
    cells.push((clip_words(&model, model_w), model_style));
    // IN STATE is right-aligned in its column.
    let age = format!("{:>8}", age_text(c.minutes_in_stage));
    cells.push((age, t.text()));
    if band == Band::Wide {
        let after_style = if sel { t.text() } else { t.dim() };
        cells.push((after_text(&open_parents(c, done)), after_style));
    }
    let mut lines = vec![table_row(band, cells, (why, emph(t.text())), sel, w, t)];
    let indent = " ".repeat(1 + g[0].0 + g[0].1);
    if let Some(a) = action {
        lines.push(Line::from(vec![Span::raw(indent.clone()), Span::styled(format!("└ {a}"), t.text())]));
    }
    if let Some(l) = last {
        lines.push(Line::from(vec![Span::raw(indent), Span::styled(format!("└ last action: {l}"), t.dim())]));
    }
    lines
}

/// The queued cards in one line (section 5, rule 5): the refused card, then the oldest, then the count.
fn queued_line(q: &[&FlowCard], t: &Theme) -> Line<'static> {
    let refused = q.iter().find(|c| c.refused.is_some()).copied();
    let mut parts: Vec<String> = Vec::new();
    if let Some(r) = refused {
        parts.push(format!("▲ {} release refused", r.code));
    }
    if let Some(first) = q.iter().find(|c| Some(**c) != refused) {
        let open: Vec<&str> = first.open_parents.iter().map(|p| p.as_str()).collect();
        let after = if open.is_empty() { String::new() } else { format!(" after {}", open[0]) };
        parts.push(format!("{}{after}", first.code));
    }
    let more = q.len().saturating_sub(parts.len());
    if more > 0 {
        parts.push(format!("+{more} ↓"));
    }
    Line::from(Span::styled(format!("· queued {} · {}", q.len(), parts.join(" · ")), t.text()))
}

/// How much of the table is shown. The first level that fits is used. Queued cards collapse to one line last.
#[derive(Clone, Copy)]
struct Level {
    blanks: bool,
    collapse: bool,
}

const LEVELS: [Level; 3] = [
    Level { blanks: true, collapse: false },
    Level { blanks: false, collapse: false },
    Level { blanks: false, collapse: true },
];

/// The table body: run, stuck, on you, then queued. Each group is sorted by the longest time.
/// Returns the lines and the index of the selected card's first line (None when its row is not drawn).
#[allow(clippy::too_many_arguments)]
fn table_body(
    cards: &[&FlowCard],
    band: Band,
    w: usize,
    lvl: Level,
    done: &[&str],
    sel: Option<&str>,
    stages: Option<&[String]>,
    runs: &BTreeMap<String, String>,
    t: &Theme,
) -> (Vec<Line<'static>>, Option<usize>) {
    let groups: Vec<Vec<&FlowCard>> = ["run", "stuck", "on_you", "queued", "parked"]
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
    for (gi, g) in groups.into_iter().enumerate() {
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
            out.extend(card_lines(c, band, w, is_sel, oldest, done, stages, runs.get(&c.card).map(String::as_str), t));
        }
    }
    (out, sel_at)
}

/// The done line: `✓ 22 done · last P3-B2 14m ago · d: done list`. The count is the live done cards, as the strip and the lanes count them.
fn done_line(cards: &[&FlowCard], t: &Theme) -> Line<'static> {
    let done: Vec<&FlowCard> = cards.iter().filter(|c| c.state == "done").copied().collect();
    let n = done.len();
    if done.is_empty() {
        return Line::from(Span::styled(format!("✓ {n} done"), t.dim()));
    }
    let last = done.iter().min_by(|a, b| minutes(a).total_cmp(&minutes(b))).copied();
    let text = match last {
        Some(l) => format!(" ✓ {n} done · last {} {} ago · d: done list", l.code, age_text(l.minutes_in_stage)),
        None => format!(" ✓ {n} done · d: done list"),
    };
    Line::from(Span::styled(text, t.dim()))
}

/// Width of the selected-card pane (200 columns and more), without its one-column divider.
const PANE_W: usize = 56;

/// The flow rows in selection order: run, stuck, on you, queued (each longest first), then the done
/// cards when the done list is shown (newest first). The selection indexes this list.
pub fn flow_order<'a>(cards: &[&'a FlowCard], done_list: bool) -> Vec<&'a FlowCard> {
    let mut out = Vec::new();
    for s in ["run", "stuck", "on_you", "queued", "parked"] {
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

/// Cuts a styled line to `w` columns. A cut line ends in `…`, so no text crosses the pane divider.
fn fit_line(l: Line<'static>, w: usize) -> Line<'static> {
    if l.width() <= w {
        return l;
    }
    let style = l.style;
    let mut left = w.saturating_sub(1);
    let mut spans: Vec<Span<'static>> = Vec::new();
    for s in l.spans {
        let n = s.content.cols();
        if n <= left {
            left -= n;
            spans.push(s);
        } else {
            let head = format!("{}…", s.content.cut_cols(left));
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
    let (why, action) = why_cell(c, PANE_W - 9, done, false);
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
        kv("stage", stage_cell(c, flow.stages.as_deref(), usize::MAX)),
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
#[allow(clippy::too_many_arguments)]
fn table_rows(
    cards: &[&FlowCard],
    band: Band,
    w: usize,
    room: usize,
    done: &[&str],
    sel: Option<&str>,
    app: &App,
    stages: Option<&[String]>,
    t: &Theme,
) -> (Vec<Line<'static>>, Option<usize>) {
    for lvl in LEVELS {
        let (rows, at) = table_body(cards, band, w, lvl, done, sel, stages, &app.runs, t);
        if rows.len() <= room {
            app.flow_top.set(0);
            return (rows, at);
        }
    }
    let (rows, at) = table_body(cards, band, w, LEVELS[LEVELS.len() - 1], done, sel, stages, &app.runs, t);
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

/// The Flow page's rows start one column in, as in the owner mock.
fn lead(l: Line<'static>) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    spans.extend(l.spans);
    Line::from(spans).style(l.style)
}

/// The page: the system lines, the wire and the table, in `h` rows. At 200 columns and more, with 30 rows,
/// the selected card has a pane at the right of the table. The keys line is drawn by `draw`.
fn flow_page(flow: &Flow, cards: &[&FlowCard], app: &App, t: &Theme, w: usize, h: usize) -> Vec<Line<'static>> {
    let band = band_of(w);
    let done: Vec<&str> = flow.cards.iter().filter(|c| c.state == "done").map(|c| c.code.as_str()).collect();
    let mut top: Vec<Line<'static>> = Vec::new();
    if app.flow_error.is_some() {
        top.push(Line::from(Span::styled("Last reload failed. Showing the last good read.", paint(t, AMBER_C))));
    }
    if flow.format > 2 {
        let text =
            format!("Flow format {} is newer than this viewer (reads 1 and 2). Showing what it can.", flow.format);
        top.push(Line::from(Span::styled(text, paint(t, AMBER_C))));
    }
    top.push(Line::from("")); // the row under the tabs
    top.extend(strip_lines(flow, cards, app, t, w.saturating_sub(1)).into_iter().map(lead));
    if w >= 120 {
        top.push(lead(join(
            vec![engine_spans(flow, w < 100, app.utc_offset, t), watch_spans(&flow.watch, app.utc_offset, t)],
            "  │  ",
            t,
        )));
    } else {
        top.push(lead(join(vec![engine_spans(flow, w < 100, app.utc_offset, t)], "", t)));
        top.push(lead(join(vec![watch_spans(&flow.watch, app.utc_offset, t)], "", t)));
    }
    let running = cards.iter().filter(|c| c.state == "run").count();
    top.push(lead(join(vec![mem_spans(flow, running, w < 100, t)], "", t)));
    top.push(Line::from(""));
    if cards.is_empty() {
        top.push(Line::from(Span::styled("no cards on this board", t.dim())));
        return finish(top, h);
    }
    top.extend(wire_lines(flow, cards, band, w, t).into_iter().map(|l| fit_line(l, w)));
    top.push(Line::from(""));

    // The table, and the pane beside it when the screen is wide and tall enough.
    let pane = w >= 200 && h >= 30;
    let tw = if pane { w - PANE_W - 1 } else { w };
    let all_done = cards.iter().all(|c| c.state == "done");
    let order = flow_order(cards, app.flow_done);
    let sel = order.get(app.flow_sel.min(order.len().saturating_sub(1))).copied();
    let sel_id = sel.map(|c| c.card.as_str());
    // The selected row's full Why sits under the table, wrapped, so a long reason is never cut.
    let detail = sel.map(|c| why_detail(c, &done, w, t)).unwrap_or_default();
    let room = h.saturating_sub(top.len() + detail.len());
    // One row for the table header, one for the done line when open cards exist.
    let body_room = room.saturating_sub(1 + usize::from(!all_done));
    let (body, _) = if all_done {
        let msg = format!("no open cards · {} done", cards.len());
        (vec![Line::from(Span::styled(msg, t.dim()))], None)
    } else {
        table_rows(cards, band, tw, body_room, &done, sel_id, app, flow.stages.as_deref(), t)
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
            footer.extend(card_lines(
                c,
                band,
                tw,
                sel_id == Some(c.card.as_str()),
                false,
                &done,
                flow.stages.as_deref(),
                app.runs.get(&c.card).map(String::as_str),
                t,
            ));
        }
    }
    let mut left: Vec<Line<'static>> = vec![table_header(band, w, t)];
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
                let mut spans: Vec<Span<'static>> =
                    l.spans.into_iter().map(|s| Span::styled(s.content, style.patch(s.style))).collect();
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
    out.extend(detail);
    finish(out, h)
}

/// The Why text of a card in full, one "Why:" block under the table. Wraps at the screen width. Empty when the card has no Why.
fn why_detail(c: &FlowCard, done: &[&str], w: usize, t: &Theme) -> Vec<Line<'static>> {
    let why = why_cell(c, usize::MAX, done, false).0;
    if why.is_empty() {
        return Vec::new();
    }
    wrap_words(&format!("Why: {why}"), w.saturating_sub(2))
        .into_iter()
        .map(|s| lead(Line::from(Span::styled(s, t.text()))))
        .collect()
}

/// The last footer line left at any width. `?` lists the keys, `q` quits.
const CORE_TIER: &str = "? keys · q quit";

/// The footer keys of the current page as (key, label). A key is listed only when the key handler in
/// app.rs acts on it on this page. `r reload` is handled on every page. `Esc/Bksp back` shows only while
/// Esc goes back (a detail or a jump is open): on a top page Bksp does nothing, so the footer does not list it.
fn page_keys(app: &App) -> Vec<(&'static str, &'static str)> {
    let moves = match app.page {
        Page::Flow => app.flow_rows() > 0,
        _ => !app.selectable().is_empty(),
    };
    // Enter opens a row in the list. In a Sessions detail view it does nothing. On Cards it opens the card's session, if one is linked.
    let opens =
        moves && app.page != Page::Flow && app.session.is_none() && (app.page != Page::Cards || app.card_opens());
    let mut keys = Vec::new();
    // The back key goes first: the footer drops keys from the right, and Esc/Bksp back must show at 80 columns.
    if app.esc_goes_back() {
        keys.push(("Esc/Bksp", "back"));
    }
    if moves {
        keys.push(("↑↓", "select"));
    }
    if opens {
        keys.push(("Enter", "open"));
    }
    match app.page {
        Page::Flow => keys.extend([("g", "lane"), ("d", "done list")]),
        // i goes first: the footer drops keys from the right, so the lowest-value hint (f filter) goes first at 80 columns.
        Page::Cards => keys.extend([("i", "detail"), ("s", "sort"), ("f", "filter")]),
        Page::Sessions if app.session.is_none() => {
            keys.push(("s", "sort"));
            // p pins the selected row, so the hint shows only when there is a row.
            if !app.visible_sessions().is_empty() {
                keys.push(("p", "pin"));
            }
        }
        _ => {}
    }
    keys.push(("r", "reload"));
    keys
}

/// The footer lines, widest first. Page keys drop from the right. `Tab page` stays while it fits,
/// then `? keys · q quit` is the last line left.
fn footer_tiers(keys: &[String]) -> Vec<String> {
    let mut tiers: Vec<String> = (0..=keys.len())
        .rev()
        .map(|n| {
            let mut parts: Vec<&str> = keys[..n].iter().map(String::as_str).collect();
            parts.extend(["Tab page", "? keys", "q quit"]);
            parts.join(" · ")
        })
        .collect();
    tiers.push(CORE_TIER.to_string());
    tiers
}

/// The footer line for the status. The widest tier that fits wins. Otherwise the status is cut at a
/// word with `…` and `? keys · q quit` stays.
fn footer_text(status: Option<&str>, tiers: &[String], width: usize) -> String {
    let Some(s) = status else {
        return tiers.iter().find(|t| t.cols() <= width).map_or_else(|| CORE_TIER.cut_cols(width), Clone::clone);
    };
    if let Some(t) = tiers.iter().find(|t| format!("{s} · {t}").cols() <= width) {
        return format!("{s} · {t}");
    }
    let room = width.saturating_sub(CORE_TIER.cols() + 3);
    match cut_words(s, room) {
        Some(cut) => format!("{cut} · {CORE_TIER}"),
        None => CORE_TIER.cut_cols(width),
    }
}

/// Keeps whole words that fit in `max` columns, counting the `…` that marks the cut.
/// Returns None when not even one word fits.
fn cut_words(text: &str, max: usize) -> Option<String> {
    if text.cols() <= max {
        return (max > 0).then(|| text.to_string());
    }
    let mut out = String::new();
    for word in text.split_whitespace() {
        let next = if out.is_empty() { word.to_string() } else { format!("{out} {word}") };
        if next.cols() + 1 > max {
            break;
        }
        out = next;
    }
    (!out.is_empty()).then(|| format!("{out}…"))
}

/// Greedy word wrap. A word longer than the width keeps its own line; the renderer cuts it at the edge.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![String::new()];
    for word in text.split_whitespace() {
        let cur = lines.last_mut().expect("one line at least");
        let n = cur.cols();
        if n == 0 {
            cur.push_str(word);
        } else if n + 1 + word.cols() <= width {
            cur.push(' ');
            cur.push_str(word);
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}

fn flow(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let Some(raw) = app.flow.as_ref() else {
        let msg = app.flow_error.clone().unwrap_or_else(|| {
            format!("no flow data: write runs/loop/flow/{}.json (or try loopview --demo)", app.board)
        });
        return note(f, area, &msg, t);
    };
    // The Flow file is written by agents: every text field is cleaned once, here.
    let flow = &clean_flow(raw);
    // The page needs 80 columns and 24 rows: the title, the tabs and the keys line take 3 more.
    if area.width < 80 || area.height + 3 < 24 {
        return note(f, area, "terminal too small: 80x24 at least", t);
    }
    let group = app.group();
    let cards: Vec<&FlowCard> = flow
        .cards
        .iter()
        .filter(|c| group.as_deref().is_none_or(|g| c.group == g))
        .filter(|c| app.flow_text(c))
        .collect();
    let lines = flow_page(flow, &cards, app, t, area.width as usize, area.height as usize);
    f.render_widget(Paragraph::new(lines), area);
}

fn state_mark(s: &str) -> &'static str {
    match s {
        "run" => "▶",
        "stuck" => "!",
        "on_you" => "◆",
        "queued" => "·",
        "parked" => "◦",
        "done" => "✓",
        _ => " ",
    }
}

fn state_word(s: &str) -> &'static str {
    match s {
        "run" => "run",
        "stuck" => "stuck",
        "on_you" => "owner queue",
        "queued" => "queued",
        "parked" => "parked",
        "done" => "done",
        _ => "",
    }
}

/// Worse states first: stuck, then on you, then run, then queued, then parked, then done.
fn state_rank(s: &str) -> u8 {
    match s {
        "stuck" => 0,
        "on_you" => 1,
        "run" => 2,
        "queued" => 3,
        "parked" => 4,
        _ => 5,
    }
}

fn paint(t: &Theme, c: (u8, u8, u8)) -> Style {
    if !t.colour {
        return Style::default();
    }
    let col = if t.truecolor { Color::Rgb(c.0, c.1, c.2) } else { Color::Indexed(nearest_256(c)) };
    Style::default().fg(col)
}

fn state_colour(t: &Theme, s: &str) -> Style {
    match s {
        "run" => paint(t, RUN_C),
        "stuck" => paint(t, STUCK_C),
        "on_you" => paint(t, OWNER_C),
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
pub fn age_text(min: Option<f64>) -> String {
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
fn clock(s: &str, offset: i64) -> String {
    crate::data::clock_of(s, offset).and_then(|c| c.get(..5).map(str::to_string)).unwrap_or_else(|| "?".to_string())
}

/// Cuts or pads text to `n` columns. A cut ends in `…`.
fn pad(s: &str, n: usize) -> String {
    let len = s.cols();
    if len > n {
        let head: String = s.cut_cols(n.saturating_sub(1));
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
    flow.group_names.get(g).cloned().unwrap_or_else(|| default.to_string())
}

/// The strip's HEALTH part. The file's `health` wins; else the first metric that is not green.
fn health_spans(flow: &Flow, app: &App, t: &Theme) -> Vec<Span<'static>> {
    let (state, cause) = data::worst_health(flow.health.as_ref(), &app.metrics);
    match state.as_str() {
        "green" => vec![Span::styled("✓ Health green", t.dim())],
        "amber" | "red" => {
            let (mark, style) = if state == "amber" { ("▲", paint(t, AMBER_C)) } else { ("✕", paint(t, STUCK_C)) };
            let why =
                if cause.is_empty() { state.clone() } else { format!("{}: {}", sess_text(&state), sess_text(&cause)) };
            vec![Span::styled(format!("{mark} Health {why} · press 2"), style)]
        }
        _ => vec![Span::styled("? Health no data · press 2", t.dim())],
    }
}

fn watch_spans(w: &Log, offset: i64, t: &Theme) -> Vec<Span<'static>> {
    let Some(time) = w.last_run.as_deref() else {
        return vec![Span::styled("Watch ? no data", t.dim())];
    };
    match w.alerts.first() {
        Some(first) => vec![Span::styled(
            format!("Watch ▲ {} · {} open alerts: {first}", clock(time, offset), w.alerts.len()),
            paint(t, AMBER_C),
        )],
        None => vec![Span::styled(format!("Watch ✓ {} · no open alerts", clock(time, offset)), t.text())],
    }
}

/// The ENGINE line: the last cycle, its errors, the last release and the cards held for their parents.
fn engine_spans(flow: &Flow, narrow: bool, offset: i64, t: &Theme) -> Vec<Span<'static>> {
    let e = &flow.engine;
    let Some(time) = e.last_cycle.as_deref().or(e.last_run.as_deref()) else {
        return vec![Span::styled("Engine ? no cycle recorded", t.dim())];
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
    if let Some((code, _)) = e.refused.first() {
        rest += &format!(" · {} release refused", sess_text(code));
    }
    if let Some(r) = &e.last_release {
        rest += &format!(" · last release {}", sess_text(r));
    }
    if flow.held > 0 {
        let noun = if flow.held == 1 { "card" } else { "cards" };
        rest += &if narrow {
            format!(" · {} held", flow.held)
        } else {
            format!(" · {} queued {noun} held for parents", flow.held)
        };
    }
    vec![Span::styled(format!("Engine {mark} {}", clock(time, offset)), style), Span::styled(rest, t.text())]
}

/// `1 agent`, `2 agents`.
fn agent_word(n: u64) -> &'static str {
    if n == 1 {
        "agent"
    } else {
        "agents"
    }
}

/// The MEMORY line: the gate and the agents. Amber when the memory gate is shut.
/// Agents show `agents ?` when fewer agents run than cards are in the run state.
fn mem_spans(flow: &Flow, running: usize, narrow: bool, t: &Theme) -> Vec<Span<'static>> {
    let Some(s) = flow.system.as_ref() else {
        return vec![Span::styled("Memory ? no system block", t.dim())];
    };
    let (mark, style) = match s.gate_ok {
        Some(false) => ("▲", paint(t, AMBER_C)),
        Some(true) => ("✓", t.text()),
        None => ("?", t.dim()),
    };
    let free = s.mem_free_pct.map_or("? free".to_string(), |p| format!("{p:.0}% free"));
    let gate = match (s.gate_threshold_pct, narrow) {
        (Some(g), true) => format!(" · gate {g:.0}%"),
        (Some(g), false) => format!(" · workers start above {g:.0}%"),
        (None, _) => String::new(),
    };
    let agents = match (s.agents, s.agents_rss_gb, narrow) {
        (Some(n), _, _) if (n as usize) < running => "agents ?".to_string(),
        (Some(n), Some(gb), true) => format!("{n} {} {gb:.1}G", agent_word(n)),
        (Some(n), Some(gb), false) => format!("{n} {} use {gb:.1} GB", agent_word(n)),
        (Some(n), None, _) => format!("{n} {}", agent_word(n)),
        (None, _, _) => "agents ?".to_string(),
    };
    vec![Span::styled(format!("Memory {mark} {free}{gate} · {agents}"), style)]
}

/// The strip's counts: `▶ RUN 3`, `! STUCK 2`, and so on. Zero counts are dim.
fn count_spans(cards: &[&FlowCard], sep: &'static str, total: bool, t: &Theme) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for s in ["run", "stuck", "on_you", "queued", "parked", "done"] {
        let n = cards.iter().filter(|c| c.state == s).count();
        if n == 0 && s == "parked" {
            continue; // the approved V3b strip has no PARKED part until a card is parked
        }
        let style = if n == 0 { t.dim() } else { state_colour(t, s) };
        if !spans.is_empty() {
            spans.push(Span::raw(sep));
        }
        let word = match s {
            "run" => "Run",
            "stuck" => "Stuck",
            "on_you" => "Owner queue",
            "queued" => "Queued",
            "parked" => "Parked",
            _ => "Done",
        };
        spans.push(Span::styled(format!("{} {word} {n}", state_mark(s)), style));
    }
    if total {
        spans.push(Span::styled(format!("{sep}= {} cards", cards.len()), t.dim()));
    }
    spans
}

/// The strip: counts, then HEALTH. Four spaces between parts when they fit, else two, else HEALTH on its own row.
fn strip_lines(flow: &Flow, cards: &[&FlowCard], app: &App, t: &Theme, w: usize) -> Vec<Line<'static>> {
    for sep in ["    ", "  "] {
        let line = join(vec![count_spans(cards, sep, true, t), health_spans(flow, app, t)], sep, t);
        if line.width() <= w {
            return vec![line];
        }
    }
    // Too narrow for the total on the count row: the total moves to the health row.
    vec![
        join(vec![count_spans(cards, "  ", false, t)], "", t),
        join(
            vec![health_spans(flow, app, t), vec![Span::styled(format!("  = {} cards", cards.len()), t.dim())]],
            "",
            t,
        ),
    ]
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

// ---- Models: one row per served model ------------------------------------------

/// A queue line in `w` columns with each number shown: the text after the last number is cut first. A line that
/// would hide a number wraps onto more lines at whole words instead, its spaces closed up.
fn queue_fit(l: &str, w: usize) -> Vec<String> {
    let nums = |s: &str| s.split_whitespace().filter(|x| x.starts_with(|c: char| c.is_ascii_digit())).count();
    let cut = clip_text(l, w);
    if nums(&cut) == nums(l)
        && !cut.split_whitespace().any(|x| x.starts_with(|c: char| c.is_ascii_digit()) && x.ends_with('…'))
    {
        return vec![cut];
    }
    let indent = &l[..l.len() - l.trim_start().len()];
    let mut out = vec![indent.to_string()];
    for word in l.split_whitespace() {
        let last = out.last_mut().expect("one line");
        if last.trim().is_empty() || last.cols() + 1 + word.cols() <= w {
            if !last.trim().is_empty() {
                last.push(' ');
            }
            last.push_str(word);
        } else {
            out.push(format!("{indent}  {word}"));
        }
    }
    out
}

// Owner queue first, then role queues, ladder counts and every open card. Same lines as --plain. The role queues
// are a table, so their values stay under their headers.
fn queue(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let Some(q) = &app.queue else {
        let why = app.queue_error.as_deref().unwrap_or("queue data missing");
        return note(f, area, &format!("{why}. Write the queue file (or try loopview --demo)."), t);
    };
    let w = area.width as usize;
    let all = crate::plain::queue_lines(q);
    // The role table: the line after `Role queues`, its header, then one line per role.
    let at = all.iter().position(|l| l == "Role queues").map_or(all.len(), |i| i + 1);
    let fit = |ls: &[String]| -> Vec<Line<'static>> {
        ls.iter()
            .flat_map(|l| {
                let style = if l.starts_with(' ') { t.dim() } else { t.text().add_modifier(Modifier::BOLD) };
                queue_fit(l, w).into_iter().map(move |x| Line::from(Span::styled(x, style)))
            })
            .collect()
    };
    let top = fit(&all[..at]);
    let mut rest = fit(&all[(at + 1 + q.roles.len()).min(all.len())..]);
    let table_h = (1 + q.roles.len()) as u16;
    let [a, b, c] =
        Layout::vertical([Constraint::Length(top.len() as u16), Constraint::Length(table_h), Constraint::Min(0)])
            .areas(area);
    f.render_widget(Paragraph::new(top), a);
    let data = q
        .roles
        .iter()
        .map(|(role, depth, oldest, running)| {
            vec![sess_text(role), depth.to_string(), crate::plain::age(*oldest), running.to_string()]
        })
        .collect();
    let kinds = [Kind::Text, Kind::Number, Kind::Number, Kind::Number];
    let inset = Rect { x: b.x + 2, width: b.width.saturating_sub(2), ..b };
    table_fit(f, inset, &["Role", "Ready", "Oldest", "In flight"], data, &kinds, None, t);
    let room = c.height as usize;
    if rest.len() > room && room > 0 {
        // A card's wrapped lines start with four spaces: count cards, not lines.
        let card =
            |l: &Line| l.spans.first().is_some_and(|s| s.content.starts_with("  ") && !s.content.starts_with("    "));
        let hidden = rest[room - 1..].iter().filter(|l| card(l)).count();
        rest.truncate(room - 1);
        rest.push(Line::from(Span::styled(format!("  … {hidden} more cards"), t.dim())));
    }
    f.render_widget(Paragraph::new(rest), c);
}

fn models(f: &mut Frame, area: Rect, app: &App, t: &Theme) {
    if app.metrics.models.is_empty() {
        return note(
            f,
            area,
            "No data. Write runs/loop/metrics/latest.json with a models section (or try loopview --demo).",
            t,
        );
    }
    let body = section(f, area, "Models served (one row per model that ran; Flags names a fallback)", t);
    // On a tall body the cards and profiles of each model fill the rows under its table.
    let tall = area.height >= TALL_BODY;
    let table_h = if tall { app.metrics.models.len() as u16 + 1 } else { 0 };
    let [table_area, detail_area, legend_area] = Layout::vertical([
        if tall { Constraint::Length(table_h) } else { Constraint::Min(0) },
        if tall { Constraint::Min(0) } else { Constraint::Length(0) },
        Constraint::Length(1),
    ])
    .areas(body);
    if tall {
        let rows = app
            .metrics
            .models
            .iter()
            .map(|m| {
                let cards = app.metrics.cards.iter().filter(|c| card_model(&app.metrics, c) == m.name).count();
                vec![
                    sess_text(&m.name),
                    cards.to_string(),
                    sess_text(&m.profiles.join(", ")),
                    tokens_mean(m.tokens_per_run),
                ]
            })
            .collect();
        let [detail_area, cards_area] =
            Layout::vertical([Constraint::Length(app.metrics.models.len() as u16 + 2), Constraint::Min(0)])
                .areas(detail_area);
        let detail = section(f, detail_area, "Cards and profiles per model", t);
        table_fit(
            f,
            right_margin(detail),
            &["Model", "Cards", "Profiles", "Tokens per run"],
            rows,
            &[Kind::Text, Kind::Number, Kind::Text, Kind::Number],
            None,
            t,
        );
        // One row per card: the model its executor was seen on, with the card's tokens and cost.
        if !app.metrics.cards.is_empty() {
            let cards_body = section(f, cards_area, "Card rows (tokens and cost per card)", t);
            let card_rows = app
                .metrics
                .cards
                .iter()
                .map(|c| {
                    let model = c
                        .executor
                        .as_ref()
                        .and_then(|e| app.metrics.profiles.get(e))
                        .map_or("no data".to_string(), |p| model_shown(p.seen.as_deref(), p.configured.as_deref()));
                    vec![
                        sess_text(&c.code.clone().unwrap_or_else(|| c.id.clone())),
                        model,
                        count(c.tokens_in),
                        count(c.tokens_out),
                        cost(c.cost_usd),
                    ]
                })
                .collect();
            table_fit(
                f,
                right_margin(cards_body),
                &["Card", "Model", "Tokens in", "Tokens out", "Cost"],
                card_rows,
                &[Kind::Text, Kind::Text, Kind::Number, Kind::Number, Kind::Number],
                None,
                t,
            );
        }
    }
    // Numbers stay whole; the Model and Flags text cuts with `…` when the width is short.
    let wide = body.width >= 110;
    let mut head = vec!["Model", "Runs", "Fresh"];
    let mut kinds = vec![Kind::Text, Kind::Number, Kind::Number];
    if wide {
        head.push("Cache write");
        kinds.push(Kind::Number);
    }
    head.extend(["Cache read", "Out", "Hit %"]);
    kinds.extend([Kind::Number, Kind::Number, Kind::Number]);
    if wide {
        head.push("Per run");
        kinds.push(Kind::Number);
    }
    head.push("Est. $");
    kinds.push(Kind::Number);
    head.push("Flags");
    kinds.push(Kind::Text);
    let data: Vec<Vec<String>> = app
        .metrics
        .models
        .iter()
        .map(|m| {
            let flags = if m.flags.is_empty() { "none".to_string() } else { sess_text(&m.flags.join(", ")) };
            let mut cells = vec![sess_text(&m.name), num_opt(m.runs), count(m.fresh_in)];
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
            cells
        })
        .collect();
    table_fit(f, table_area, &head, data, &kinds, None, t);
    f.render_widget(
        Paragraph::new(Line::styled(
            clip_text(
                "input = fresh + cache write + cache read; cache read costs ~1/10 of fresh",
                legend_area.width as usize,
            ),
            t.dim(),
        )),
        legend_area,
    );
}

fn help(f: &mut Frame, area: Rect, t: &Theme, actions: &[String]) {
    let mut lines: Vec<String> = [
        "Tab / Shift-Tab    next or previous page",
        "1 to 9, 0          jump to a page",
        "S                  Sessions. Needs a source flag:",
        "                   --claude-code, --codex, --hermes, --demo",
        "Health             looping · limit · alive",
        "                   stalled >10m · gone · - old",
        "Err                err failed · rep failed in the loop",
        "Up / Down, j / k   move the selection",
        "Enter              open the selected row",
        "Backspace          clear filter, else go back",
        "s (Cards)          sort: worst state or card id",
        "s (Sessions)       sort: newest, peak prompt, errors, turns",
        "p (Sessions)       pin or unpin; * marks a pinned session",
        "f (Cards)          cycle the filter",
        "i (Cards)          show or hide the Selected card pane",
        "g (Flow)           cycle the lane",
        "d (Flow)           toggle the done list",
        "r                  reload the metrics and session sources",
        "q                  quit",
        "?                  show or hide this list",
        "Esc                back / close; quits on a top page",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    lines.extend(actions.iter().cloned());
    let w = 66.min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let rect =
        Rect::new(area.x + (area.width.saturating_sub(w)) / 2, area.y + (area.height.saturating_sub(h)) / 2, w, h);
    // Clear one column past the right border too: a list cell that ends there would show beside the box.
    let clear = Rect::new(rect.x, rect.y, (rect.width + 1).min(area.right().saturating_sub(rect.x)), rect.height);
    f.render_widget(Clear, clear);
    let body: Vec<Line> = lines.iter().map(|l| Line::styled(l.clone(), t.text())).collect();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(t.line())
        .title(Line::styled(" Keys ", t.dim()))
        .style(Style::default());
    f.render_widget(Paragraph::new(body).block(block), rect);
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::app::Page;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn screen(page: Page, w: u16, h: u16) -> Vec<String> {
        let mut metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
        // The demo has no CVs or Apps data (#310). These pages get their own invented fixture.
        if matches!(page, Page::Applications | Page::Resumes) {
            let job: serde_json::Value =
                serde_json::from_str(include_str!("../tests/fixtures/job_areas.json")).expect("job fixture");
            metrics.areas = job.get("areas").cloned();
        }
        let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
        app.page = page;
        // The job-hunter tests run with --jobhunter on.
        app.jobhunter = true;
        let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        let theme = Theme::new(false, false);
        term.draw(|f| draw(f, &app, &theme)).expect("draw");
        let buf = term.backend().buffer().clone();
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect()
    }

    #[test]
    fn help_overlay_names_every_session_source_flag() {
        let metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
        let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
        app.show_help = true;
        let mut term = Terminal::new(TestBackend::new(120, 40)).expect("terminal");
        term.draw(|f| draw(f, &app, &Theme::new(false, false))).expect("draw");
        let buf = term.backend().buffer().clone();
        let text: String = (0..40)
            .map(|y| (0..120).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        for flag in ["--claude-code", "--codex", "--hermes", "--demo"] {
            assert!(text.contains(flag), "help overlay lacks {flag}");
        }
    }

    #[test]
    fn fails_note_is_clipped_with_ellipsis_at_80x24() {
        let rows = screen(Page::Failures, 80, 24);
        let note = rows.iter().find(|r| r.contains("Note:")).expect("note row shown");
        assert!(note.trim_end().ends_with('…'), "note cut without ellipsis: {note:?}");
        assert!(!note.contains("made up."), "full note should not fit at 80 columns: {note:?}");
    }

    #[test]
    fn queue_fit_keeps_numbers_whole() {
        let l = "  API-20                   orchestrator     owner   4d 14h  [dev] webhook signing key rotation";
        for w in 20..60 {
            let out = queue_fit(l, w).join("\n");
            assert!(!out.contains("4d…") && !out.contains(" 1…") && !out.contains("14…"), "{w}: {out:?}");
        }
    }

    #[test]
    fn queue_card_title_is_cut_at_a_word_with_ellipsis_at_80x24() {
        let metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
        let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
        app.page = Page::Queue;
        app.queue = Some(crate::data::parse_queue(include_str!("../demo/queue.json")).expect("demo queue parse"));
        let mut term = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
        term.draw(|f| draw(f, &app, &Theme::new(false, false))).expect("draw");
        let buf = term.backend().buffer().clone();
        let rows: Vec<String> = (0..24).map(|y| (0..80).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
        let row = rows.iter().find(|r| r.contains("WEB-9")).expect("card row shown");
        assert!(row.trim_end().ends_with("focus ring on…"), "title cut mid-word: {row:?}");
    }

    /// The demo app with its invented Codex limits and sessions loaded, as `--demo` builds them.
    fn demo_with_limits(reached: bool) -> App {
        let mut metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
        let root: serde_json::Value = serde_json::from_str(include_str!("../demo/sessions.json")).expect("demo json");
        metrics.rate_limits = crate::ratelimit::demo(&root, 1_800_000_000);
        if reached {
            for r in metrics.rate_limits.values_mut() {
                r.reached = Some("primary".into());
            }
        }
        metrics.sessions = crate::claude::demo_sessions(include_str!("../demo/sessions.json"), crate::claude::DEMO_NOW);
        App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0)
    }

    fn rows_of(mut app: App, page: Page, w: u16, h: u16, colour: bool) -> (Vec<String>, ratatui::buffer::Buffer) {
        app.page = page;
        let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        term.draw(|f| draw(f, &app, &Theme::new(colour, false))).expect("draw");
        let buf = term.backend().buffer().clone();
        let rows = (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect();
        (rows, buf)
    }

    /// The demo Health page reads its age on the demo clock: `Data age: 0 h`, and no Fix line at 80 columns.
    #[test]
    fn demo_health_age_is_fresh_and_has_no_fix_line() {
        let now = crate::claude::DEMO_NOW;
        let text = include_str!("../demo/metrics.json").replace("__GENERATED__", &crate::data::iso_utc(now));
        let metrics = crate::data::parse(&text).expect("demo metrics");
        let app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), now);
        let (rows, _) = rows_of(app, Page::Health, 80, 24, false);
        assert!(rows.iter().any(|r| r.contains("Data age: 0 h")), "{rows:#?}");
        assert!(!rows.iter().any(|r| r.contains("Fix:") || r.contains("older than 24 h")), "{rows:#?}");
    }

    #[test]
    fn limit_label_names_the_reason_and_falls_back() {
        assert_eq!(limit_label("rate_limit"), "stopped: rate limit");
        assert_eq!(limit_label("usage_limit"), "stopped: usage limit");
        assert_eq!(limit_label("other"), "stopped: limit");
    }

    /// Style check, read from the buffer (colour is not in the text render): a limit stop's Health cell is amber,
    /// and a looping row keeps its red row style, cell included. Without colour, no fg is set.
    #[test]
    fn health_cell_style_limit_amber_looping_unchanged() {
        let theme = Theme::new(true, false);
        let (rows, buf) = rows_of(demo_with_limits(false), Page::Sessions, 120, 40, true);
        let cell = |word: &str| {
            let y = rows.iter().position(|r| r.contains(word)).expect("row");
            let x = rows[y].split(word).next().expect("prefix").cols() as u16;
            (x, y as u16)
        };
        let (x, y) = cell("limit");
        assert_eq!(buf[(x, y)].fg, theme.state(State::Amber).fg.expect("amber fg"));
        let (x, y) = cell("looping");
        assert_eq!(buf[(x, y)].fg, theme.state(State::Red).fg.expect("red fg"));
        let (_, plain) = rows_of(demo_with_limits(false), Page::Sessions, 120, 40, false);
        assert_eq!(plain[(x, y)].fg, ratatui::style::Color::Reset);
    }

    /// Red below the floor: the first-pass row names its state in the text, and the age line is there.
    #[test]
    fn first_pass_rows_show_red_below_the_floor() {
        let v = crate::firstpass::parse(
            r#"{"repo":"o/a","pr":1,"head":"0123456789abcdef0123456789abcdef01234567","round":{},"roles":{"ui_ux":"CHANGES"},"time":"2026-12-01T00:00:00Z"}"#,
        );
        let m = crate::data::empty();
        let lines = first_pass_lines(&v, &m, 1_764_849_570, &Theme::new(false, false), 80, false);
        let text: Vec<String> =
            lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect();
        assert!(text[0].starts_with("First pass"), "{text:?}");
        assert!(text.iter().any(|l| l.contains("o/a") && l.contains("red")), "{text:?}");
        assert!(text.iter().any(|l| l.contains("top CHANGES ui_ux (1)")), "{text:?}");
        assert!(text.iter().any(|l| l.starts_with("First pass data age:")), "{text:?}");
    }

    /// At 80x24 the red row is on screen and no row is wider than 80 columns.
    #[test]
    fn first_pass_red_row_is_visible_at_80x24() {
        let v = crate::firstpass::parse(
            r#"{"repo":"o/a","pr":1,"head":"0123456789abcdef0123456789abcdef01234567","round":{},"roles":{"ui_ux":"CHANGES"},"time":"2026-12-01T00:00:00Z"}
{"repo":"khmoiz/a-very-long-repository-name-for-the-first-pass-block","pr":2,"head":"0123456789abcdef0123456789abcdef01234568","round":{},"roles":{"ui_ux":"CHANGES"},"time":"2026-12-02T00:00:00Z"}
{"repo":"o/c","pr":3,"head":"0123456789abcdef0123456789abcdef01234569","round":{},"roles":{"ui_ux":"missing"},"time":"2026-12-02T00:00:00Z"}"#,
        );
        let app =
            App::new(crate::data::empty(), std::path::PathBuf::from("main.json"), "main".to_string(), 1_764_849_570);
        let t = Theme::new(false, false);
        let lines = first_pass_lines(&v, &app.metrics, app.now, &t, 80, true);
        assert!(lines.iter().all(|l| l.width() <= 80), "a first-pass row is wider than 80 columns");
        let mut term = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
        term.draw(|f| health_page(f, f.area(), &app, &t, lines.clone())).expect("draw");
        let buf = term.backend().buffer().clone();
        let rows: Vec<String> =
            (0..24).map(|y| (0..80).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect();
        assert!(rows.iter().any(|r| r.contains("o/a") && r.contains("red")), "red row hidden:\n{}", rows.join("\n"));
        assert!(rows.iter().any(|r| r.contains("no data")), "no-data row hidden:\n{}", rows.join("\n"));
    }

    #[test]
    fn first_pass_full_block_shows_causes_and_models_at_130x40_only() {
        let v = crate::firstpass::parse(
            r#"{"repo":"o/a","pr":1,"head":"0123456789abcdef0123456789abcdef01234567","round":{},"roles":{"ui_ux":"CHANGES"},"time":"2026-12-01T00:00:00Z","first_reject_cause":"ui","model_served":{"ui_ux":"opus"}}"#,
        );
        let app =
            App::new(crate::data::empty(), std::path::PathBuf::from("main.json"), "main".to_string(), 1_764_849_570);
        let t = Theme::new(false, false);
        let rows_at = |w: u16, h: u16, compact: bool| -> Vec<String> {
            let lines = first_pass_lines(&v, &app.metrics, app.now, &t, w as usize, compact);
            let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
            term.draw(|f| health_page(f, f.area(), &app, &t, lines.clone())).expect("draw");
            let buf = term.backend().buffer().clone();
            (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect()
        };
        let full = rows_at(130, 40, false).join("\n");
        assert!(full.contains("causes ui=1"), "cause line missing at 130x40:\n{full}");
        assert!(full.contains("models ui_ux opus=1"), "model line missing at 130x40:\n{full}");
        let small = rows_at(80, 24, true).join("\n");
        assert!(!small.contains("causes"), "compact page must keep one line per repo:\n{small}");
    }

    #[test]
    fn health_chart_now_and_table_show_the_same_pass_at_1() {
        // The chart's `now` and the table's pass_at_1 row are one value: the demo cards give 9 of 13, the file says 0.692.
        let app = demo_with_limits(false);
        let (rows, _) = rows_of(app, Page::Health, 120, 40, false);
        let text = rows.join("\n");
        assert!(text.contains("now 0.692 amber"), "chart now not 0.692: {text}");
        assert!(rows.iter().any(|r| r.contains("pass_at_1") && r.contains("0.692")), "table not 0.692: {text}");
        assert!(!text.contains("0.72"), "a stale 0.72 is still on screen: {text}");
    }

    #[test]
    fn one_age_formatter_gives_the_demo_api_20_age_on_flow_and_plain() {
        // API-20 is 6600 minutes on both demo files; the plain queue prints this same text (see the --plain golden file).
        assert_eq!(age_text(Some(6600.0)), "4d 14h");
        assert_eq!(age_text(Some(70.0)), "1h 10m");
    }

    #[test]
    fn header_shows_the_metrics_and_read_times_in_the_local_clock_with_the_zone_once() {
        // The metrics time is 14:00 UTC; at UTC+3 it is 17:00. The read 151 s later shows 17:02, the same clock.
        let setup = || {
            let mut app = demo_with_limits(false);
            app.metrics.generated = "1970-01-01T14:00:00+00:00".into();
            app.utc_offset = 3 * 3600;
            app.zone = "MSK".into();
            app.sessions_read = Some(14 * 3600 + 2 * 60 + 31);
            app
        };
        let (rows, _) = rows_of(setup(), Page::Sessions, 120, 40, false);
        // At 120 columns the metrics date drops first (#339); the checked time stays, in the local clock.
        assert!(rows[0].contains("checked 17:02"), "read time missing or not local: {:?}", rows[0]);
        assert!(!rows[0].contains("14:00") && !rows[0].contains("checked 14:"), "UTC clock shown: {:?}", rows[0]);
        // The zone goes after the metrics time when the header has room for it (not at 120 columns with the full rates).
        // The full rates need about 260 columns, so the metrics date and zone show there (#339).
        let (wide, _) = rows_of(setup(), Page::Sessions, 260, 40, false);
        assert!(
            wide[0].contains("metrics 1970-01-01 17:00 MSK"),
            "metrics time or zone missing at 260 columns: {:?}",
            wide[0]
        );
    }

    #[test]
    fn header_keeps_codex_and_claude_rates_at_120_columns_with_read_time() {
        let app = demo_with_limits(false);
        let (rows, _) = rows_of(app, Page::Sessions, 120, 40, false);
        let head = rows[0].trim_end();
        assert!(head.contains("codex 5h"), "codex rate dropped: {head:?}");
        assert!(head.contains("claude 5h"), "claude rate dropped: {head:?}");
        assert!(head.cols() <= 120, "header wider than 120: {head:?}");
    }

    /// No Cards cut ends a word that holds a digit: a cut number reads as another value (no-cut-numbers, round 2).
    #[test]
    fn cards_never_cuts_a_word_that_holds_a_digit() {
        for w in [80u16, 100, 120, 160, 200] {
            let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, w, 40, false);
            for row in &rows {
                for (at, _) in row.match_indices('…') {
                    let word = row[..at].rsplit(' ').next().unwrap_or("");
                    assert!(!word.chars().any(|c| c.is_ascii_digit()), "cut number at {w} columns: {row:?}");
                }
            }
        }
    }

    /// The Detail pane starts CARDS_GAP columns after the Cards list at 160 columns (its title row, one space before).
    #[test]
    fn cards_detail_pane_is_two_columns_past_the_list_at_160() {
        let rows = screen(Page::Cards, 160, 40);
        // The top border row holds the list's border, the gap, then the Detail pane's border and title.
        let row = rows.iter().find(|r| r.contains("Selected card")).expect("detail title row");
        let chars: Vec<char> = row.chars().collect();
        let title = row.find("Selected card").map(|b| row[..b].cols()).expect("title");
        // The title line starts one space before the title text. Before it: the gap, then the list border.
        let mut i = title - 1;
        let mut gap = 0;
        while i > 0 && chars[i - 1] == ' ' {
            gap += 1;
            i -= 1;
        }
        // A literal 2, not CARDS_GAP: the test must fail when the constant drops to 1.
        assert_eq!(gap, 2, "gap between list and detail: {row:?}");
    }

    /// The Cards list never gets narrower as the terminal grows, from 80 to 200 columns (N5 round 2).
    #[test]
    fn cards_list_width_never_shrinks_as_the_terminal_grows() {
        let app = demo_with_limits(false);
        let mut prev = 0;
        for w in 80u16..=200 {
            let lw = cards_list_width(&app, w);
            assert!(lw >= prev, "list narrower at {w} columns: {lw} after {prev}");
            prev = lw;
        }
    }

    /// The Review model value keeps its version at every width: a detail value wraps, it is never cut (#340 round 2).
    #[test]
    fn cards_detail_keeps_the_review_model_version_whole() {
        for w in [80u16, 120, 160, 200] {
            let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, w, 40, false);
            let all = rows.join("\n");
            assert!(all.contains("claude-sonnet-5-5"), "model version cut at {w} columns");
            assert!(!all.contains("claude-sonnet-…"), "model version cut at {w} columns");
        }
    }

    /// At 120 columns every visible card's title shows whole when it fits, on every row (not only the first).
    #[test]
    fn cards_titles_show_whole_on_every_row_at_120_columns() {
        let app = demo_with_limits(false);
        let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, 120, 40, false);
        for c in app.visible_cards() {
            let name = app.metrics.name(&c.id);
            assert!(rows.iter().any(|r| r.contains(&name)), "title cut or missing at 120 columns: {name:?}");
        }
    }

    /// The Cards title takes the free width: a title is not cut to one word (#340, a later round tests every row).
    #[test]
    fn cards_title_takes_the_free_width_at_120_columns() {
        let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, 120, 30, false);
        let row = rows.iter().find(|r| r.contains("API-12 [dev]")).expect("API-12 row");
        assert!(row.contains("API-12 [dev] rate limit"), "title cut to one word at 120 columns: {row:?}");
    }

    /// The fails audit at 30 columns: a hidden fact leaves its `+N more` mark where it was, not at the bottom.
    #[test]
    fn fails_audit_mark_sits_where_the_hidden_fact_was_at_30_columns() {
        let rows = screen(Page::Failures, 30, 40);
        let mark = rows.iter().position(|r| r.contains("more (widen)")).expect("a +N more mark at 30 columns");
        let first_visible = rows.iter().position(|r| r.contains("Runtime")).expect("a visible fact after the mark");
        assert!(mark < first_visible, "the mark sits below the facts it counts, not in place: {rows:?}");
    }

    #[test]
    fn limit_unit_keeps_a_label_with_a_space_and_its_percent() {
        assert_eq!(split_unit("5 h 42% rate 1.0%/h"), Some(("5 h 42%".into(), "rate 1.0%/h".into())));
        assert_eq!(split_unit("wk 13%"), Some(("wk 13%".into(), String::new())));
        assert_eq!(split_unit("no percent"), None);
    }

    /// Over 40 to 200 columns, a header segment that drops stays dropped at every narrower width, and the header
    /// fits the width. The markers are the segments of the drop order (#339).
    #[test]
    fn header_drop_order_is_stable_from_200_down_to_40_columns() {
        let markers = ["metrics", "42%", "65%", "wk ", "codex 5h", "claude 5h", "checked"];
        // Walk down from 200: once a marker is gone at some width, it must stay gone at every narrower width.
        let mut gone: Vec<&str> = Vec::new();
        for w in (40u16..=200).rev() {
            let mut app = demo_with_limits(false);
            app.sessions_read = Some(14 * 3600 + 2 * 60 + 31);
            let (rows, _) = rows_of(app, Page::Sessions, w, 24, false);
            let head = rows[0].trim_end().to_string();
            assert!(head.cols() <= w as usize, "header wider than {w}: {head:?}");
            for m in markers {
                let shown = head.contains(m);
                if gone.contains(&m) {
                    assert!(!shown, "{m:?} came back at {w} columns: {head:?}");
                } else if !shown {
                    gone.push(m);
                }
            }
            // A limit label never shows without its percent: every `5h` or `wk` token is followed by `NN%` (#343).
            let words: Vec<&str> = head.split(' ').collect();
            for (i, word) in words.iter().enumerate() {
                if *word == "5h" || *word == "wk" {
                    let pct = words.get(i + 1).copied().unwrap_or("");
                    assert!(
                        pct.strip_suffix('%').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())),
                        "{word} shows without its percent at {w} columns: {head:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn header_shows_codex_headroom_and_stays_within_80_columns() {
        let mut app = demo_with_limits(false);
        app.metrics.rate_limits.remove("claude");
        let (rows, _) = rows_of(app, Page::Cards, 80, 24, false);
        let head = rows[0].trim_end();
        assert!(head.contains("codex 5h 42%"), "5h window missing: {head:?}");
        // #343: the weekly rate and reset times drop first; the short form `wk 13%` stays while the 5h figure does.
        assert!(head.contains("wk 13%"), "weekly short form dropped before its rate: {head:?}");
        assert!(!head.contains("resets"), "reset times kept at 80 columns: {head:?}");
        assert!(head.cols() <= 80, "header wider than 80: {head:?}");
    }

    /// Both sources fit: Codex, then Claude.
    #[test]
    fn header_shows_codex_then_claude_when_both_fit() {
        let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, 200, 24, false);
        let head = rows[0].trim_end();
        let (codex, claude) = (head.find("codex 5h 42%"), head.find("claude 5h 65%"));
        assert!(codex.is_some() && claude.is_some() && codex < claude, "both sources, codex first: {head:?}");
    }

    #[test]
    fn header_shows_age_of_an_old_window_at_80_and_120_columns() {
        for cols in [80u16, 120] {
            let mut app = demo_with_limits(false);
            app.metrics.rate_limits.remove("claude");
            let now = app.metrics.generated_epoch.unwrap_or(app.now);
            let r = app.metrics.rate_limits.get_mut("codex").expect("codex");
            r.time = now - 1080;
            for w in [r.primary.as_mut(), r.secondary.as_mut()].into_iter().flatten() {
                w.observed_at = Some(now - 1080);
            }
            let (rows, _) = rows_of(app, Page::Cards, cols, 24, false);
            let head = rows[0].trim_end();
            // 120 columns: the window shows its age. 80 columns: the rate block does not fit and is dropped whole,
            // so no cut age is left behind.
            if cols == 120 {
                assert!(head.contains("codex (18m ago) 5h 42%"), "{cols} columns, source age missing: {head:?}");
            } else {
                assert!(!head.contains("ago") || head.contains("(18m ago)"), "{cols} columns, age cut: {head:?}");
            }
            assert!(head.cols() <= cols as usize, "{cols} columns: header wider: {head:?}");
        }
    }

    /// Demo data at 120 columns, Codex 20 min old: the header keeps both sources, and the age sits right after the
    /// Codex name, before its windows. Fails when the age follows the windows (the old layout) or a source is dropped.
    #[test]
    fn header_keeps_both_sources_and_the_codex_age_at_120_columns() {
        let mut app = demo_with_limits(false);
        let now = app.metrics.generated_epoch.unwrap_or(app.now);
        let r = app.metrics.rate_limits.get_mut("codex").expect("codex");
        r.time = now - 1200;
        for w in [r.primary.as_mut(), r.secondary.as_mut()].into_iter().flatten() {
            w.observed_at = Some(now - 1200);
        }
        let (rows, _) = rows_of(app, Page::Cards, 120, 24, false);
        let head = rows[0].trim_end();
        assert!(head.contains("codex (20m ago) 5h 42%"), "age must follow the codex name: {head:?}");
        assert!(head.contains("claude 5h 65%"), "claude source must show at 120 columns: {head:?}");
    }

    /// The Sessions Provider column: a provider shows at 80 and at 120 columns, and a null one reads "no data".
    #[test]
    fn sessions_show_the_provider_at_80_and_120_columns() {
        for cols in [80u16, 120] {
            let mut app = demo_with_limits(false);
            app.metrics.sessions[0].provider = Some("anthropic".into());
            app.metrics.sessions[1].provider = None;
            let (rows, _) = rows_of(app, Page::Sessions, cols, 34, false);
            assert!(rows.iter().any(|r| r.contains("Provider")), "{cols} columns: no Provider header");
            assert!(
                rows.iter().any(|r| r.contains("anthropic")),
                "{cols} columns: provider cut or missing\n{}",
                rows.join("\n")
            );
            assert!(rows.iter().any(|r| r.contains("no data")), "{cols} columns: null provider not 'no data'");
        }
    }

    /// A Hermes row with tool calls and no readable names shows "no data" in Top tools, never `-`.
    #[test]
    fn hermes_row_with_tool_calls_shows_no_data_not_dash() {
        let mut app = demo_with_limits(false);
        let s = &mut app.metrics.sessions[0];
        s.source = crate::claude::Source::Hermes;
        s.tool_calls = 3;
        s.tools.clear();
        let (rows, _) = rows_of(app, Page::Sessions, 140, 34, false);
        assert!(rows.iter().any(|r| r.trim_end().ends_with("no data")), "no 'no data' in Top tools: {rows:?}");
    }

    /// Only one fits: the Codex unit goes first (#339 fixed order), the Claude 5h unit stays.
    #[test]
    fn header_drops_codex_before_claude_when_both_do_not_fit() {
        // #339 fixed order: the codex unit drops before the claude unit, whatever the snapshot age.
        let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, 85, 24, false);
        let head = rows[0].trim_end();
        assert!(head.contains("claude 5h 65%"), "claude 5h missing at 85: {head:?}");
        assert!(head.cols() <= 85, "header wider than 85: {head:?}");
        let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, 60, 24, false);
        let head = rows[0].trim_end();
        assert!(head.contains("claude 5h 65%"), "claude 5h missing at 60: {head:?}");
        assert!(!head.contains("codex"), "codex kept before claude: {head:?}");
    }

    /// The Codex tree fixture: the middle session is a child with a child, so its row shows `+1`, and the root `+2`.
    /// The leaf shows no count. Old code gave child rows no count.
    #[test]
    fn child_row_with_children_shows_plus_n_at_120x34() {
        let mut app = demo_with_limits(false);
        app.metrics.sessions = crate::codex::read_dir(std::path::Path::new("tests/fixtures/codex_tree")).sessions;
        let (rows, _) = rows_of(app, Page::Sessions, 120, 34, false);
        let row =
            |id: &str| rows.iter().find(|r| r.contains(id)).unwrap_or_else(|| panic!("no row for {id}: {rows:?}"));
        assert!(row("c0tree01").contains(" +2"), "root: {:?}", row("c0tree01"));
        let middle = rows.iter().find(|r| r.contains('└') && r.contains(" +1")).expect("child row with +1");
        assert!(!middle.contains("c0tree03"), "{middle:?}");
    }

    /// The Session cell never runs past its width, even at 1 or 2 columns, with or without a count.
    #[test]
    fn session_cell_stays_within_its_width() {
        let child = crate::claude::Session { id: "agent-c0000001".into(), ..Default::default() };
        let parent = crate::claude::Session { id: "p0000001".into(), ..Default::default() };
        let counts = std::collections::HashMap::from([("p0000001", 12usize)]);
        for w in 0..=12 {
            let c = session_cell(&child, Some(true), 3, &counts, w);
            assert!(c.cols() <= w, "child w={w}: {c:?}");
            let p = session_cell(&parent, None, 0, &counts, w);
            assert!(p.cols() <= w, "parent w={w}: {p:?}");
        }
        assert_eq!(session_cell(&parent, None, 0, &counts, 1), " ", "w=1 keeps the space, no glyph past it");
    }

    /// The Title column shows the newest title from 100 columns. A session without one shows `no data`. Below 100 it is gone.
    #[test]
    fn sessions_title_column_at_160_and_80() {
        let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, 160, 40, false);
        assert!(rows.iter().any(|r| r.contains("Title")), "{rows:#?}");
        assert!(rows.iter().any(|r| r.contains("Invented rate headroom")), "{rows:#?}");
        assert!(rows.iter().any(|r| r.contains("no data")), "{rows:#?}");
        let (narrow, _) = rows_of(demo_with_limits(false), Page::Sessions, 80, 24, false);
        assert!(narrow.iter().all(|r| !r.contains("Title")), "{narrow:#?}");
        assert!(narrow.iter().any(|r| r.contains("7f3a9c21")), "sessions still listed at 80: {narrow:#?}");
    }

    /// A title with escape sequences and control chars shows as clean text: no escape byte reaches the screen.
    #[test]
    fn sessions_title_is_clean_on_screen() {
        let mut app = demo_with_limits(false);
        for s in app.metrics.sessions.iter_mut().filter(|s| s.id.starts_with("7f3a9c21")) {
            s.title = crate::claude::title_text("\x1b[31mInvented red\x1b[2J\x1b]52;c;SGk=\x07 title\r\u{202E}");
        }
        let (rows, _) = rows_of(app, Page::Sessions, 160, 40, false);
        let row = rows.iter().find(|r| r.contains("7f3a9c21")).expect("demo row");
        assert!(row.contains("Invented red title"), "{row:?}");
        assert!(!row.contains('\x1b') && !row.contains("[31m") && !row.contains("52;c"), "{row:?}");
    }

    /// A branch with ESC, OSC 52, BEL and a newline shows as clean text in the Branch column: no control byte on screen.
    #[test]
    fn sessions_branch_is_clean_on_screen() {
        let mut app = demo_with_limits(false);
        for s in app.metrics.sessions.iter_mut().filter(|s| s.id.starts_with("7f3a9c21")) {
            s.branch = Some("feat/\x1b]52;c;SGk=\x07x\nrm\x1b[31m".into());
        }
        let (rows, _) = rows_of(app, Page::Sessions, 160, 40, false);
        let row = rows.iter().find(|r| r.contains("7f3a9c21")).expect("demo row");
        assert!(row.contains("feat/x rm"), "{row:?}");
        assert!(!row.chars().any(|c| c.is_control()), "control char on screen: {row:?}");
    }

    /// Every session text field, from each source, holds ESC, OSC 52, OSC 8, BEL, C1 CSI, RLO and a newline.
    /// No TUI page, the session detail or `--plain` shows any of them, or a piece of the sequence after its ESC.
    #[test]
    fn every_session_text_field_is_clean_on_every_page_and_plain() {
        const H: &str = "\x1b]52;c;SGk=\x07 \x1b]8;;http://e.x\x1b\\ \u{9b}31m \u{202e}x\u{200b}\u{e0041}\u{9d}\nend";
        let hostile = || {
            let mut app = demo_with_limits(false);
            let sources = [crate::claude::Source::Hermes, crate::claude::Source::Claude, crate::claude::Source::Codex];
            for (i, s) in app.metrics.sessions.iter_mut().enumerate() {
                s.source = sources[i % 3];
                s.title = Some(H.into());
                s.model = Some(H.into());
                s.provider = Some(H.into());
                s.branch = Some(H.into());
                s.repo = Some(H.into());
                s.cwd = Some(format!("/w/{H}"));
                s.tools.insert(H.into(), 3);
                for r in s.requests.iter_mut() {
                    r.model = Some(std::sync::Arc::from(H));
                    r.tools = vec![std::sync::Arc::from(H)];
                }
                s.last_snapshot = Some(crate::monk::Snapshot {
                    ref_name: "refs/monk/x/1".into(),
                    branch: H.into(),
                    age_secs: 60,
                    event: H.into(),
                });
            }
            if let Some(f) = app.flow.as_mut() {
                for c in f.cards.iter_mut() {
                    c.code = H.into();
                    c.title = H.into();
                    c.next_action = H.into();
                    c.reason = H.into();
                    c.cause = H.into();
                    c.profile = Some(H.into());
                }
            }
            if let Some(q) = app.queue.as_mut() {
                for c in q.cards.iter_mut() {
                    c.title = H.into();
                    c.why = H.into();
                    c.queue = H.into();
                }
            }
            for m in app.metrics.metrics.iter_mut() {
                m.name = H.into();
            }
            for c in app.metrics.cards.iter_mut() {
                c.title = Some(H.into());
            }
            for m in app.metrics.models.iter_mut() {
                m.name = H.into();
            }
            for c in app.metrics.cards.iter_mut() {
                c.executor = Some(H.into());
                c.reviewers = vec![H.into()];
                c.first_pass = Some(H.into());
            }
            for m in app.metrics.models.iter_mut() {
                m.flags = vec![H.into()];
            }
            if let Some(q) = app.queue.as_mut() {
                for r in q.roles.iter_mut() {
                    r.0 = H.into();
                }
            }
            if let Some(f) = app.flow.as_mut() {
                f.health = Some((H.into(), H.into()));
                f.engine.refused = vec![(H.into(), H.into())];
                f.engine.last_release = Some(H.into());
            }
            app
        };
        // Sequence pieces that would show if only the ESC were dropped, plus the bytes themselves.
        let leaks = |row: &str| {
            row.chars().any(|c| {
                c.is_control()
                    || ('\u{200b}'..='\u{200f}').contains(&c)
                    || ('\u{202a}'..='\u{202e}').contains(&c)
                    || ('\u{e0000}'..='\u{e007f}').contains(&c)
            }) || ["52;c;", "]8;;", "31m", "http://e.x"].iter().any(|f| row.contains(f))
        };
        let check = |rows: &[String], label: &str| {
            for row in rows {
                assert!(!leaks(row), "{label}: hostile text on screen: {row:?}");
            }
        };
        for page in Page::ALL {
            let (rows, _) = rows_of(hostile(), page, 200, 60, false);
            check(&rows, &format!("{page:?}"));
        }
        let mut detail = hostile();
        detail.session = Some(detail.metrics.sessions[0].id.clone());
        let (rows, _) = rows_of(detail, Page::Sessions, 200, 60, false);
        check(&rows, "session detail");

        let list = hostile().metrics.sessions;
        let queue_text = hostile().queue.map(|q| crate::plain::queue_lines(&q).join("\n")).unwrap_or_default();
        let plain = format!(
            "{}{}{}{}",
            crate::plain::sessions(&list),
            crate::plain::requests(&list, 0, "UTC", None).unwrap_or_default(),
            queue_text,
            crate::plain::summary(&hostile().metrics, 0)
        );
        assert!(!plain.bytes().any(|b| b < 0x20 && b != b'\n'), "control byte in --plain: {plain:?}");
        assert!(!plain.contains('\u{9b}') && !plain.contains('\u{202e}'), "raw C1 or RLO in --plain");
    }

    /// Real text (Devanagari with virama and ZWJ, Persian with ZWNJ, a ZWJ family emoji, a Scotland tag flag) prints
    /// unchanged in the TUI and in `--plain`. The render boundary and the `--plain` writer keep the joiners and tags.
    #[test]
    fn real_text_prints_unchanged_in_tui_and_plain() {
        let real = [
            "क्\u{200d}ष",
            "می\u{200c}خواهم",
            "👨\u{200d}👩\u{200d}👧",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
        ];
        let mut app = demo_with_limits(false);
        for (s, m) in app.metrics.sessions.iter_mut().zip(real.iter()) {
            s.model = Some(m.to_string());
        }
        let list = app.metrics.sessions.clone();
        let plain = crate::plain::sessions(&list);
        for m in real.iter() {
            assert!(plain.contains(m), "real text changed in --plain: {m:?}\n{plain}");
        }
        let (rows, _) = rows_of(app, Page::Sessions, 200, 40, false);
        let all = rows.join("\n");
        for m in real.iter() {
            assert!(
                all.contains(m),
                "real text changed on screen: {m:?}\n{}",
                rows.iter()
                    .filter(|r| r.contains("7f3a") || r.contains("b6f3"))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    }

    /// The Title column shows at 100 and 120 columns too, with the demo titles and `no data`.
    #[test]
    fn sessions_title_column_at_100_and_120() {
        for w in [100u16, 120] {
            let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, w, 30, false);
            assert!(rows.iter().any(|r| r.contains("Title")), "w={w}: {rows:#?}");
            assert!(rows.iter().any(|r| r.contains("Invented")), "w={w}: {rows:#?}");
            assert!(rows.iter().any(|r| r.contains("no data")), "w={w}: {rows:#?}");
        }
    }

    /// A long title ends in `…` inside its column. The numbers of the row stay whole.
    #[test]
    fn sessions_long_title_is_cut_and_numbers_stay_whole() {
        let mut app = demo_with_limits(false);
        for s in app.metrics.sessions.iter_mut().filter(|s| s.id.starts_with("7f3a9c21")) {
            s.title = Some("Invented long title that is much wider than the column".to_string());
        }
        let (rows, _) = rows_of(app, Page::Sessions, 160, 40, false);
        let row = rows.iter().find(|r| r.contains("7f3a9c21")).expect("demo row");
        assert!(row.contains("Invented long title"), "{row:?}");
        assert!(row.contains('…') && !row.contains("column"), "{row:?}");
        assert!(row.contains("74%") && row.contains("alive"), "{row:?}");
    }

    /// The session detail names the session by its title when the tool wrote one, at 80 and 160 columns.
    #[test]
    fn session_detail_header_uses_the_title_at_80_and_160() {
        for w in [80u16, 160] {
            let mut app = demo_with_limits(false);
            app.page = Page::Sessions;
            key(&mut app, crossterm::event::KeyCode::Enter);
            let Some(open) = app.open_session() else { panic!("Enter opens the session") };
            let title = open.title.clone().expect("demo session has a title");
            let (rows, _) = rows_of(app, Page::Sessions, w, 24, false);
            let head = rows.iter().find(|r| r.contains("requests")).expect("detail header");
            assert!(head.contains(&title[..title.len().min(12)]), "w={w}: {head:?}");
            assert!(!head.contains("Session 7f3a9c21") && !head.contains("Session b6f3e2a1"), "w={w}: {head:?}");
        }
    }

    /// The Ctx column shows from 120 columns with the statusline percent, and not below.
    #[test]
    fn sessions_ctx_column_from_120_columns() {
        let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, 120, 40, false);
        let head = rows.iter().find(|r| r.contains("Peak prompt")).expect("header row");
        assert!(head.contains("Ctx") && head.contains("Health") && head.contains("Model"), "{head:?}");
        let row = rows.iter().find(|r| r.contains("7f3a9c21")).expect("demo row");
        assert!(row.contains("74%") && row.contains("alive"), "{row:?}");
        let (narrow, _) = rows_of(demo_with_limits(false), Page::Sessions, 119, 40, false);
        assert!(narrow.iter().all(|r| !r.contains("Ctx")), "Ctx below 120");
    }

    /// The detail's last body line names the newest monk snapshot, or says there is no data.
    #[test]
    fn session_detail_shows_last_monk_snapshot() {
        let id = "7f3a9c21-4b8e-4d2a-9e61-0c5d8b2f1a47";
        let setup = || {
            let mut a = demo_with_limits(false);
            a.session = Some(id.into());
            a
        };
        // The demo session 7f3a has a snapshot now, so the empty case uses the demo session without one.
        let none = "b6f3e2a1-8c47-4d09-a5e2-2f9d6c1b7e30";
        let mut no_data = demo_with_limits(false);
        no_data.session = Some(none.into());
        let (rows, _) = rows_of(no_data, Page::Sessions, 100, 30, false);
        assert!(rows.iter().any(|r| r.contains("saved: no data")), "no empty saved line");
        let mut app = setup();
        let s = app.metrics.sessions.iter_mut().find(|s| s.id == id).unwrap();
        s.last_snapshot = Some(crate::monk::Snapshot {
            ref_name: "refs/monk/feat%2Fx/2".into(),
            branch: "feat/x".into(),
            age_secs: 720,
            event: "pre-merge".into(),
        });
        let (rows, _) = rows_of(app, Page::Sessions, 100, 30, false);
        assert!(rows.iter().any(|r| r.contains("saved: feat/x 12m ago (pre-merge)")), "no saved line: {rows:?}");
    }

    #[test]
    fn session_detail_title_shows_statusline_context() {
        let mut app = demo_with_limits(false);
        app.session = Some("7f3a9c21-4b8e-4d2a-9e61-0c5d8b2f1a47".into());
        let (rows, _) = rows_of(app, Page::Sessions, 80, 24, false);
        assert!(rows.iter().any(|r| r.contains("ctx 74%")), "no ctx in detail title");
    }

    /// A context value older than 10 min: amber in the Ctx cell and its age in the detail title. A fresh one: no mark.
    #[test]
    fn old_context_percent_is_marked() {
        // Not the first row: the selected row's highlight would hide the cell colour.
        let id = "98c06d2b-e4a1-47f5-9b38-3d6e0a1c7f29";
        let with_age = |age: i64| {
            let mut app = demo_with_limits(false);
            let now = app.metrics.generated_epoch.unwrap_or(app.now);
            let s = app.metrics.sessions.iter_mut().find(|s| s.id == id).unwrap();
            (s.context_pct, s.context_time) = (Some(33.0), Some(now - age));
            app
        };
        let cell_fg = |app: App| {
            let (rows, buf) = rows_of(app, Page::Sessions, 120, 40, true);
            let y = rows.iter().position(|r| r.contains("98c06d2b")).expect("demo row");
            let x = rows[y].find("33%").expect("ctx cell");
            let x = rows[y][..x].cols() as u16;
            buf[(x, y as u16)].fg
        };
        let theme = Theme::new(true, false);
        assert_eq!(Some(cell_fg(with_age(12 * 60))), paint(&theme, AMBER_C).fg, "old ctx not amber");
        assert_ne!(Some(cell_fg(with_age(60))), paint(&theme, AMBER_C).fg, "fresh ctx marked");
        for (age, want) in [(12 * 60, "ctx 33% (12m ago)"), (60, "ctx 33% (Esc/Bksp")] {
            let mut app = with_age(age);
            app.session = Some(id.into());
            let (rows, _) = rows_of(app, Page::Sessions, 80, 24, false);
            assert!(rows.iter().any(|r| r.contains(want)), "{want:?} not in detail title");
        }
    }

    #[test]
    fn sessions_page_shows_the_card_column_from_140_columns() {
        let mut app = demo_with_limits(false);
        app.metrics.cards.truncate(1);
        app.metrics.cards[0].id = "t_api12".into();
        let (rows, _) = rows_of(app, Page::Sessions, 140, 40, false);
        assert!(rows.iter().filter(|r| r.contains("Branch")).any(|r| r.contains("Card")), "header lacks Card");
        assert!(rows.iter().any(|r| r.contains("t_api12")), "no linked card row");
    }

    #[test]
    fn sessions_page_has_no_card_column_below_140_columns() {
        let mut app = demo_with_limits(false);
        app.metrics.cards.truncate(1);
        app.metrics.cards[0].id = "t_api12".into();
        let (rows, _) = rows_of(app, Page::Sessions, 130, 40, false);
        assert!(
            rows.iter().filter(|r| r.contains("Branch")).all(|r| !r.contains("Card")),
            "Card column shows below 140"
        );
    }

    /// Char column of the first `pat` in `row` (the rows hold one char per cell here).
    fn col_of(row: &str, pat: &str) -> Option<usize> {
        let byte = row.find(pat)?;
        Some(row[..byte].cols())
    }

    /// The Turns value of the demo row for session 7f3a9c21: `42`. Model is left-aligned under its header, and Turns
    /// is right-aligned under its header, at `w` columns.
    fn assert_columns_align(w: u16) {
        let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, w, 40, false);
        let head = rows.iter().find(|r| r.contains("Turns")).expect("header row");
        let data = rows.iter().find(|r| r.contains("7f3a9c21")).expect("demo row 7f3a9c21");
        let model_head = col_of(head, "Model").expect("Model header");
        let model = col_of(data, "sonnet-4-5").expect("model value");
        assert_eq!(model, model_head, "Model is left-aligned under its header at {w} cols:\n{head}\n{data}");
        let turns_end = col_of(head, "Turns").unwrap() + "Turns".len();
        let chars: Vec<char> = data.chars().collect();
        // The two digits of `42` end at the Turns header's last char. The Provider column sits before Turns, so the
        // value is found from the header, not from the Model text.
        let p = turns_end;
        let digits_start = p - "42".len();
        assert!(
            chars[digits_start..p].iter().all(char::is_ascii_digit) && chars.get(p) == Some(&' '),
            "Turns is right-aligned under its header at {w} cols:\n{head}\n{data}"
        );
    }

    #[test]
    fn sessions_columns_align_at_130_columns() {
        assert_columns_align(130);
    }

    #[test]
    fn sessions_columns_align_at_160_columns_with_the_card_column() {
        assert_columns_align(160);
    }

    #[test]
    fn cards_page_names_the_live_session_of_a_card() {
        let mut app = demo_with_limits(false);
        app.metrics.cards.truncate(1);
        app.metrics.cards[0].id = "t_api12".into();
        let (rows, _) = rows_of(app, Page::Cards, 140, 40, false);
        assert!(rows.iter().any(|r| r.contains("t_api12 · session 7f3a9c21 alive")), "{rows:?}");
    }

    #[test]
    fn cards_page_shows_dash_for_a_card_without_a_session() {
        let mut app = demo_with_limits(false);
        app.metrics.cards.truncate(1);
        app.metrics.cards[0].id = "t_web09".into();
        let (rows, _) = rows_of(app, Page::Cards, 140, 40, false);
        assert!(rows.iter().any(|r| r.contains("t_web09 · session -")), "{rows:?}");
    }

    #[test]
    fn header_drops_reset_times_before_it_overflows() {
        let (rows, _) = rows_of(demo_with_limits(false), Page::Cards, 80, 24, false);
        let head = rows[0].trim_end();
        assert!(!head.contains("resets"), "long form shown at 80 columns: {head:?}");
        let (wide, _) = rows_of(demo_with_limits(false), Page::Cards, 160, 40, false);
        assert!(wide[0].contains("resets"), "long form missing at 160 columns: {:?}", wide[0]);
    }

    #[test]
    fn reached_limit_header_uses_error_colour() {
        let (_, buf) = rows_of(demo_with_limits(true), Page::Cards, 80, 24, true);
        let want = paint(&Theme::new(true, false), STUCK_C).fg;
        let cell = (0..80u16).find(|&x| buf[(x, 0)].symbol() == "5").expect("5h text on row 0");
        assert_eq!(buf[(cell, 0)].fg, want.expect("error colour"), "reached limit not in error colour");
    }

    #[test]
    fn sessions_branch_column_only_in_wide_band() {
        let (narrow, _) = rows_of(demo_with_limits(false), Page::Sessions, 80, 24, false);
        assert!(!narrow.iter().any(|r| r.contains("Branch")), "Branch shown at 80 columns");
        let (mid, _) = rows_of(demo_with_limits(false), Page::Sessions, 119, 40, false);
        assert!(!mid.iter().any(|r| r.contains("Branch")), "Branch shown at 119 columns");
        let (line, _) = rows_of(demo_with_limits(false), Page::Sessions, 130, 40, false);
        assert!(line.iter().any(|r| r.contains("Branch")), "Branch missing at 130 columns");
        let (wide, _) = rows_of(demo_with_limits(false), Page::Sessions, 160, 40, false);
        assert!(wide.iter().any(|r| r.contains("Branch")), "Branch missing at 160 columns");
        assert!(wide.iter().any(|r| r.contains("feat/rate-headroom")), "demo branch missing");
        assert!(wide.iter().any(|r| r.contains("4e1c9a2")), "detached sha missing");
    }

    /// Health is the state column: at 60 columns it stays and Provider goes first (order: SESSION_DROP).
    #[test]
    fn sessions_health_is_shown_at_60_columns() {
        let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, 60, 34, false);
        let head = rows.iter().find(|r| r.contains("Turns")).expect("sessions header");
        assert!(head.contains("Health"), "60 columns: Health header missing: {head:?}");
        assert!(!head.contains("Provider"), "60 columns: Provider should go before Health: {head:?}");
        let row = rows.iter().find(|r| r.contains("7f3a9c21")).expect("demo row");
        assert!(row.contains("alive") && row.contains("148.2 k"), "60 columns: {row:?}");
    }

    /// Top tools: at 120 columns the first tool is whole (demo Codex row: `apply_patch 40`). At 80 the column has 10
    /// cells: the name is cut with `…` and its count kept, with no stray `…` after it. The last screen column is
    /// blank on every row at both widths.
    #[test]
    fn sessions_top_tools_keep_the_first_name_whole_and_leave_a_right_margin() {
        // From 120 columns the Title column takes the room that Top tools had. Top tools is dropped before Title,
        // so its wide checks run at 160.
        for cols in [80u16, 160] {
            let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, cols, 34, false);
            let row = rows.iter().find(|r| r.contains("c2e8d104")).expect("codex demo row");
            if cols == 160 {
                assert!(row.contains("apply_patch 40"), "120 columns: first tool cut or missing: {row:?}");
            } else {
                assert!(row.trim_end().ends_with("apply_pat… 40"), "80 columns: cut shape wrong: {row:?}");
            }
            for r in &rows {
                assert!(r.ends_with(' '), "{cols} columns: last column not blank: {r:?}");
            }
        }
    }

    /// More tools than fit: the cell ends in ` +N`, N is whole and counts the tools not shown, and the shown entries
    /// are the first ones in order (demo row 4d91b6e7 has six tools, most used first). The last column is blank.
    /// At 80 columns the Top tools cell has 10 columns: `Bash 49 +5` fits whole.
    #[test]
    fn sessions_top_tools_mark_more_tools_with_plus_n() {
        let order = ["Bash 49", "Edit 39", "Glob 31", "Grep 23", "Read 15", "TodoWrite 7"];
        let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, 140, 34, false);
        let row = rows.iter().find(|r| r.contains("4d91b6e7")).expect("demo row with six tools");
        let hit = (1..order.len())
            .find(|&n| row.trim_end().ends_with(&format!("{} +{n}", order[..order.len() - n].join(", "))));
        assert!(hit.is_some(), "140 columns: no whole entries with a ` +N` mark: {row:?}");
        assert!(row.ends_with(' '), "140 columns: last column not blank: {row:?}");
        let (rows, _) = rows_of(demo_with_limits(false), Page::Sessions, 80, 24, false);
        let row = rows.iter().find(|r| r.contains("4d91b6e7")).expect("demo row with six tools");
        assert!(row.trim_end().ends_with("Bash 49 +5"), "80 columns: whole first entry and count not shown: {row:?}");
        assert!(row.ends_with(' '), "80 columns: last column not blank: {row:?}");
    }

    #[test]
    fn applications_tables_have_a_gap_between_them_at_80x24() {
        let apps = screen(Page::Applications, 80, 24);
        assert!(!apps.iter().any(|r| r.contains("ratePlatform")), "tables run together: {apps:?}");
    }

    #[test]
    fn tokens_titles_and_fill_headers_are_not_cut_mid_word_at_80x24() {
        let tokens = screen(Page::Tokens, 80, 24);
        for title in ["Top 10 cards by tokens", "Top 10 jobs by tokens"] {
            let row = tokens.iter().find(|r| r.contains(title)).expect("title row");
            assert!(row.trim_end().contains('…'), "title cut without ellipsis: {row:?}");
        }
        let apps = screen(Page::Applications, 80, 24);
        assert!(apps.iter().any(|r| r.contains("Error rate")), "Error rate header whole");
        assert!(apps.iter().any(|r| r.contains("Pending")), "Pending header whole");
        assert!(!apps.iter().any(|r| r.contains("Error ra ") || r.contains("Pendin ")), "header cut");
    }

    #[test]
    fn footer_keeps_reload_and_quit_with_long_status_at_80x24() {
        let long = "nudge: not allowed on a run card because the card is still running now";
        for page in [Page::Cards, Page::Flow] {
            let metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
            let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
            app.page = page;
            app.status = Some(long.to_string());
            let mut term = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
            term.draw(|f| draw(f, &app, &Theme::new(false, false))).expect("draw");
            let buf = term.backend().buffer().clone();
            let foot: String = (0..80).map(|x| buf[(x, 23)].symbol().to_string()).collect();
            let foot = foot.trim_end();
            assert!(foot.contains("? keys") && foot.ends_with("q quit"), "core keys lost: {foot:?}");
            assert!(foot.contains("…"), "status not cut at a word with ellipsis: {foot:?}");
            assert!(!foot.contains("still running now"), "full status shown at 80 columns: {foot:?}");
            assert!(foot.cols() <= 80, "footer too wide: {foot:?}");
        }
    }

    fn footer_app(page: Page, detail: bool) -> App {
        let mut metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
        metrics.sessions = crate::claude::demo_sessions(include_str!("../demo/sessions.json"), crate::claude::DEMO_NOW);
        let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
        app.page = page;
        if detail {
            app.session = app.visible_sessions().first().map(|s| s.id.clone());
        }
        app
    }

    /// Everything a footer key can change. `r` and Backspace are global, so they are not sent here.
    fn footer_state(app: &App) -> String {
        format!(
            "{:?} {:?} {} {} {} {} {:?} {:?} {:?} {} {:?} {} {} {}",
            app.page,
            app.session,
            app.selected(),
            app.flow_sel,
            app.flow_done,
            app.group_idx,
            app.sort,
            app.session_sort,
            app.filter(),
            app.show_help,
            app.text,
            app.esc_goes_back(),
            app.cards_detail,
            app.pins.len()
        )
    }

    fn screen_app(app: &App, w: u16, h: u16) -> Vec<String> {
        let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        term.draw(|f| draw(f, app, &Theme::new(false, false))).expect("draw");
        let buf = term.backend().buffer().clone();
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect()
    }

    #[test]
    fn footer_keys_each_have_a_handler_on_their_page() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let pages = Page::ALL.into_iter().flat_map(|p| [(p, false), (p, true)]);
        for (page, detail) in pages {
            let keys = page_keys(&footer_app(page, detail));
            for (key, label) in keys {
                let code = match key {
                    "↑↓" => KeyCode::Down,
                    "Enter" => KeyCode::Enter,
                    "g" | "d" | "s" | "f" | "i" | "p" => KeyCode::Char(key.chars().next().expect("one char")),
                    "Bksp" | "Esc/Bksp" | "r" => continue,
                    other => panic!("no key for footer entry {other} {label}"),
                };
                let mut app = footer_app(page, detail);
                let before = footer_state(&app);
                app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
                // The demo has one lane, so `g` has nothing to cycle to. Skip it there.
                if key == "g" && app.group_options().len() < 2 {
                    continue;
                }
                assert_ne!(
                    footer_state(&app),
                    before,
                    "{page:?} detail={detail}: footer lists {key} {label}, but it does nothing"
                );
            }
        }
    }

    #[test]
    fn detail_footers_show_esc_back_and_top_pages_do_not() {
        for w in [80u16, 120] {
            let rows = screen_app(&footer_app(Page::Sessions, true), w, 24);
            assert!(rows[23].contains("Esc/Bksp back"), "{w}: {:?}", rows[23]);
            let rows = screen_app(&footer_app(Page::Sessions, false), w, 24);
            assert!(!rows[23].contains("Esc"), "{w}: {:?}", rows[23]);
        }
        // A card opened from Failures: Esc goes back to Failures, so the footer offers it.
        let mut app = footer_app(Page::Failures, false);
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.page, Page::Cards, "Enter on a failed card jumps to Cards");
        let rows = screen_app(&app, 120, 24);
        assert!(rows[23].contains("Esc/Bksp back"), "jump from Failures: {:?}", rows[23]);
    }

    fn key(app: &mut App, code: crossterm::event::KeyCode) {
        app.handle_key(crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE));
    }

    /// #338: Enter on a Cards row changes the screen (opens the card's session) or Enter is not offered and does nothing.
    #[test]
    fn enter_on_cards_shows_a_visible_change_or_is_not_offered() {
        use crossterm::event::KeyCode;
        let n = footer_app(Page::Cards, false).selectable().len();
        let mut opened = 0;
        for i in 0..n {
            let mut a = footer_app(Page::Cards, false);
            a.sel_for_test(i);
            let before = screen_app(&a, 80, 24);
            let filter = a.filter();
            let offered = page_keys(&a).contains(&("Enter", "open"));
            key(&mut a, KeyCode::Enter);
            let after = screen_app(&a, 80, 24);
            assert_eq!(a.filter(), filter, "row {i}: Enter changed the filter");
            if offered {
                opened += 1;
                assert_eq!(a.page, Page::Sessions, "row {i}");
                assert!(a.session.is_some(), "row {i}: no session open");
                assert_ne!(before[1..23], after[1..23], "row {i}: Enter changed only the footer");
            } else {
                assert_eq!(before[..23], after[..23], "row {i}: Enter not offered, but the body changed");
                assert!(after[23].contains("no session for this card"), "row {i}: no status line: {:?}", after[23]);
            }
        }
        assert!(opened > 0, "no demo card opens a session");
    }

    /// #338: Roles, Enter, Enter, Esc gives Cards with the role filter; a second Esc gives Roles.
    #[test]
    fn esc_after_cards_enter_restores_the_role_filter() {
        use crossterm::event::KeyCode;
        let mut app = footer_app(Page::Roles, false);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.page, Page::Cards);
        let role = app.filter();
        assert_ne!(role, crate::app::Filter::All, "the jump sets a role filter");
        // Select a card with a linked session, so the second Enter opens a view.
        let rows = app.selectable().len();
        let i = (0..rows)
            .find(|&i| {
                app.sel_for_test(i);
                app.card_opens()
            })
            .expect("a card under the role filter with a linked session");
        app.sel_for_test(i);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.page, Page::Sessions, "Enter opens the linked session");
        assert_eq!(app.filter(), role, "Enter changed the filter");
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.page, Page::Cards);
        assert_eq!(app.session, None);
        assert_eq!(app.filter(), role, "Esc did not bring back the role filter");
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.page, Page::Roles);
        assert!(!app.quit);
    }

    #[test]
    fn jump_footer_shows_esc_back_at_80_columns() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = footer_app(Page::Failures, false);
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.page, Page::Cards);
        let rows = screen_app(&app, 80, 24);
        assert!(rows[23].contains("Esc/Bksp back"), "jump from Failures at 80: {:?}", rows[23]);
    }

    #[test]
    fn run_status_footer_keeps_help_and_quit() {
        for w in [60u16, 80, 120] {
            let mut app = footer_app(Page::Cards, false);
            let status = "nudge: running on P2-RENDER";
            app.status = Some(status.to_string());
            app.runs.insert("P2-RENDER".to_string(), status.to_string());
            let rows = screen_app(&app, w, 24);
            let foot = rows[23].trim_end();
            assert!(foot.contains("? keys") && foot.ends_with("q quit"), "{w}: {foot:?}");
        }
    }

    #[test]
    fn footer_keeps_help_and_quit_on_every_page_at_60_80_120() {
        for page in Page::ALL {
            for w in [60u16, 80, 120] {
                let rows = screen(page, w, 24);
                let foot = rows[23].trim_end();
                assert!(foot.contains("? keys") && foot.ends_with("q quit"), "{page:?} {w}: {foot:?}");
            }
        }
    }

    #[test]
    fn footer_drops_page_keys_from_the_right_first() {
        let keys: Vec<String> = ["↑↓ select", "Enter open", "s sort"].iter().map(|s| s.to_string()).collect();
        let tiers = footer_tiers(&keys);
        assert_eq!(tiers[0], "↑↓ select · Enter open · s sort · Tab page · ? keys · q quit");
        assert_eq!(tiers[1], "↑↓ select · Enter open · Tab page · ? keys · q quit");
        assert_eq!(tiers[3], "Tab page · ? keys · q quit");
        assert_eq!(tiers[4], "? keys · q quit");
        assert_eq!(footer_text(None, &tiers, 20), "? keys · q quit");
    }

    #[test]
    fn footer_top_pages_never_list_bksp_back() {
        for page in Page::ALL {
            for (w, h) in [(80, 24), (120, 40)] {
                let rows = screen_app(&footer_app(page, false), w, h);
                assert!(!rows[h as usize - 1].contains("Bksp"), "{page:?} {w}: {:?}", rows[h as usize - 1]);
            }
        }
        let rows = screen_app(&footer_app(Page::Sessions, true), 120, 40);
        assert!(rows[39].contains("Esc/Bksp back"), "detail footer: {:?}", rows[39]);
        assert!(rows.iter().any(|r| r.contains("(Esc/Bksp back)")), "detail title names the same keys");
    }

    #[test]
    fn help_overlay_lists_q_question_g_d_and_says_r_reads_the_sessions() {
        let mut app = footer_app(Page::Cards, false);
        app.show_help = true;
        let rows = screen_app(&app, 80, 40);
        let row = |s: &str| rows.iter().find(|r| r.contains(s)).cloned();
        for key in ["│q ", "│? ", "g (Flow)", "d (Flow)"] {
            assert!(row(key).is_some(), "help lacks a row for {key:?}");
        }
        assert!(row("reload the metrics and session sources").is_some(), "r row does not say sessions");
        assert!(row("rep failed in the loop").is_some(), "Err row cut: {rows:?}");
        let col = |r: &str, s: &str| r.find(s).map(|b| r[..b].cols());
        let health = row("looping").expect("Health row");
        let err = row("err failed").expect("Err row");
        assert_eq!(col(&health, "looping"), col(&err, "err failed"), "Health and Err rows not aligned");
    }

    #[test]
    fn tokens_page_names_the_cvs_tab_and_labels_tries_in_k_and_m() {
        let mut app = footer_app(Page::Tokens, false);
        app.jobhunter = true;
        // CVs has data only through the job fixture now (#310): the title names it when CVs shows.
        let job: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/job_areas.json")).expect("job fixture");
        app.metrics.areas = job.get("areas").cloned();
        let rows = screen_app(&app, 120, 40);
        assert!(rows.iter().any(|r| r.contains("Enter opens CVs")), "title names CVs");
        assert!(!rows.iter().any(|r| r.contains("Resumes")), "title still names Resumes");
        for r in &rows {
            assert!(
                !r.as_bytes().windows(6).any(|w| w.iter().all(u8::is_ascii_digit)),
                "raw count on the chart: {r:?}"
            );
        }
    }

    #[test]
    fn header_says_one_session_in_the_singular() {
        let mut app = footer_app(Page::Cards, false);
        app.metrics.generated = String::new();
        app.metrics.sessions.truncate(1);
        let rows = screen_app(&app, 120, 40);
        assert!(rows[0].contains(" · 1 session"), "{:?}", rows[0]);
        assert!(!rows[0].contains("1 sessions"), "{:?}", rows[0]);
    }

    #[test]
    fn enter_on_a_card_without_a_session_shows_a_status_line() {
        use crossterm::event::KeyCode;
        let n = footer_app(Page::Cards, false).selectable().len();
        let mut hit = 0;
        for i in 0..n {
            let mut a = footer_app(Page::Cards, false);
            a.sel_for_test(i);
            if a.card_opens() {
                continue;
            }
            key(&mut a, KeyCode::Enter);
            assert_eq!(a.page, Page::Cards, "row {i}: Enter left Cards");
            assert!(screen_app(&a, 80, 24)[23].contains("no session for this card"), "row {i}");
            hit += 1;
        }
        assert!(hit > 0, "no demo card without a session");
    }

    #[test]
    fn help_rows_describe_in_one_column() {
        let mut app = footer_app(Page::Cards, false);
        app.show_help = true;
        let rows = screen_app(&app, 80, 40);
        let top = rows.iter().find(|r| r.contains("┌ Keys")).expect("help box top");
        let left = top.chars().position(|c| c == '┌').expect("corner");
        let (mut seen, mut continued) = (0, false);
        for r in &rows {
            let chars: Vec<char> = r.chars().collect();
            if chars.get(left) != Some(&'│') {
                continue;
            }
            let inner = &chars[left + 1..];
            // A key row starts at column 0 of the box text. Its description starts at column 19.
            if inner[0] != ' ' || r.contains("stalled >10m") {
                assert_ne!(inner[19], ' ', "no description at column 19: {r:?}");
                assert_eq!(inner[18], ' ', "description starts early: {r:?}");
                seen += 1;
                continued |= r.contains("stalled >10m");
            }
        }
        assert!(seen >= 18 && continued, "help rows checked: {seen}");
    }

    #[test]
    fn no_session_status_clears_on_the_next_key() {
        use crossterm::event::KeyCode;
        let n = footer_app(Page::Cards, false).selectable().len();
        let mut tested = false;
        for i in 0..n {
            let mut a = footer_app(Page::Cards, false);
            a.sel_for_test(i);
            if a.card_opens() {
                continue;
            }
            let before = screen_app(&a, 80, 24)[23].clone();
            key(&mut a, KeyCode::Enter);
            assert!(screen_app(&a, 80, 24)[23].contains("no session for this card"), "row {i}: no status");
            key(&mut a, KeyCode::Char('x'));
            // x has no action, so the next key shows its hint in place of the old note, not the old footer.
            let after = screen_app(&a, 80, 24)[23].clone();
            assert!(!after.contains("no session for this card"), "row {i}: status stays: {after:?}");
            assert!(after.contains("x: no action here"), "row {i}: x hint missing: {after:?}");
            assert_ne!(after, before, "row {i}: footer did not change");
            tested = true;
            break;
        }
        assert!(tested, "no demo card without a session");
    }

    #[test]
    fn no_data_notes_name_the_demo_command_not_a_repo_path() {
        for note in [NO_METRICS, NO_AREAS] {
            assert!(!note.contains("demo/") && note.contains("loopview --demo"), "{note}");
        }
    }

    #[test]
    fn model_flags_are_clipped_with_ellipsis_at_80x24() {
        let rows = screen(Page::Models, 80, 24);
        let line = rows.iter().find(|r| r.contains("claude-sonnet-5-5")).expect("model row");
        assert!(line.trim_end().ends_with('…'), "flags cut without ellipsis: {line:?}");
        assert!(!line.contains("fallback fro "), "flags cut mid-word: {line:?}");
    }

    #[test]
    fn tokens_context_fill_column_shows_at_80x24_and_120x34() {
        let narrow = screen(Page::Tokens, 80, 24);
        let head = narrow.iter().find(|r| r.contains("Group") && r.contains("Fill")).expect("fill header at 80x24");
        assert!(head.trim_end().ends_with("Fill"), "{head:?}");
        let sonnet = narrow.iter().find(|r| r.contains("model: claude-sonnet-5-5")).expect("model row");
        assert!(sonnet.contains("97.0%"), "fill of the demo model at 80x24: {sonnet:?}");
        let wide = screen(Page::Tokens, 120, 34);
        assert!(wide.iter().any(|r| r.contains("Context fill: peak prompt over window")), "fill section at 120x34");
        assert!(wide.iter().any(|r| r.contains("model: claude-sonnet-5-5") && r.contains("194.0 k")), "peak per model");
        assert!(wide.iter().any(|r| r.contains("97.0%")), "fill at 120x34");
    }

    #[test]
    fn model_without_a_window_shows_no_data_in_the_fill_column() {
        let mut metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
        for m in metrics.models.iter_mut() {
            m.context_window = None;
        }
        let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
        app.page = Page::Tokens;
        let mut term = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
        term.draw(|f| draw(f, &app, &Theme::new(false, false))).expect("draw");
        let buf = term.backend().buffer().clone();
        let rows: Vec<String> = (0..24).map(|y| (0..80).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
        let sonnet = rows.iter().find(|r| r.contains("model: claude-sonnet-5-5")).expect("sonnet row");
        assert!(sonnet.contains("no data") && !sonnet.contains("97.0%"), "{sonnet:?}");
    }

    #[test]
    fn fill_above_999_percent_shows_the_cap() {
        let mut metrics = crate::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
        for m in metrics.models.iter_mut() {
            m.context_window = Some(1);
        }
        let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
        app.page = Page::Tokens;
        let mut term = Terminal::new(TestBackend::new(120, 34)).expect("terminal");
        term.draw(|f| draw(f, &app, &Theme::new(false, false))).expect("draw");
        let buf = term.backend().buffer().clone();
        let rows: Vec<String> = (0..34).map(|y| (0..120).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
        let sonnet = rows.iter().find(|r| r.contains("model: claude-sonnet-5-5")).expect("sonnet row");
        assert!(sonnet.contains(">999%") && !sonnet.contains(".0%"), "{sonnet:?}");
    }
}

#[cfg(test)]
mod fresh_rate_tests {
    use super::*;

    #[test]
    fn fresh_rate_leaves_out_unconfirmed_cards() {
        // Three confirmed cards (first pass in 2 of 3) and two done without ack (first pass, not acked).
        let card = |id: &str, acked: bool, tries: u64| {
            format!(r#"{{"card":"{id}","done":true,"acked":{acked},"tries":{tries},"first_pass":"yes"}}"#)
        };
        let cards =
            [card("c1", true, 1), card("c2", true, 1), card("c3", true, 2), card("u1", false, 1), card("u2", false, 1)];
        let file = format!(r#"{{"health":{{"overall":"green"}},"cards":[{}]}}"#, cards.join(","));
        let m = data::parse(&file).expect("synthetic file");
        let cs: Vec<&data::Card> = m.cards.iter().collect();
        assert_eq!(first_pass_rate(&cs), Some(2.0 / 3.0), "the unconfirmed two must not count");
    }
}
