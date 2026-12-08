use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::error::ErrorKind;
use clap::Parser;
use loopview::actions;
use loopview::app::{self, App};
use loopview::banner;
use loopview::check;
use loopview::hooks;
use loopview::procs;
use loopview::rules;
use loopview::theme::Theme;
use loopview::usage_check;
use loopview::{claude, codex, gitinfo, hermes, ratelimit, worktree_disk};
use loopview::{data, disk, mcp, monk, plain, scope, session_source, tier, ui, watch};
use ratatui::crossterm::event::{self, DisableFocusChange, EnableFocusChange, Event, KeyEventKind};
use ratatui::DefaultTerminal;

/// Idle time between redraws. Each idle redraw is one tick of the Flow pulse.
const TICK: Duration = Duration::from_millis(250);
/// How often the metrics and flow files are checked for a new write (the viewer never writes them).
const AUTO_EVERY: Duration = Duration::from_secs(2);

/// Read-only terminal dashboard for a team of coding agents. Try: loopview --demo
#[derive(Parser)]
#[command(name = "loopview", version, about, long_about = None)]
struct Cli {
    /// Metrics JSON to read (default: latest-live.json when it exists, else latest.json).
    #[arg(long, value_name = "PATH")]
    file: Option<PathBuf>,
    /// Flow JSON to read (default: runs/loop/flow/<board>.json).
    #[arg(long, value_name = "PATH")]
    flow: Option<PathBuf>,
    /// Queue JSON to read (default: runs/loop/live/queue.json).
    #[arg(long, value_name = "PATH")]
    queue: Option<PathBuf>,
    /// Loop instance (board). Picks runs/loop/flow/<board>.json and is shown in the header.
    #[arg(long, default_value = "main", value_name = "NAME")]
    board: String,
    /// Print the plain summary and exit. Also used when stdout is not a terminal.
    #[arg(long)]
    plain: bool,
    /// One JSON object: Flow data, and `sessions` with --claude-code or --codex. Has `schema_version`.
    #[arg(long)]
    json: bool,
    /// Show the job-hunter pages (CVs, Apps) and job fields. Off by default. Env: LOOPVIEW_JOBHUNTER.
    #[arg(long)]
    jobhunter: bool,
    /// With --json or --plain: keep sessions with activity in the last DURATION (for example 30m, 2h, 1d).
    #[arg(
        long,
        value_name = "DURATION",
        value_parser = parse_since,
        allow_hyphen_values = true,
        conflicts_with_all = ["check", "mcp", "watch", "hook", "statusline", "dry_clean", "clean"]
    )]
    since: Option<u64>,
    /// With --json or --plain: keep the N sessions with the newest activity, newest first.
    #[arg(
        long,
        value_name = "N",
        value_parser = parse_limit,
        allow_hyphen_values = true,
        conflicts_with_all = ["check", "mcp", "watch", "hook", "statusline", "dry_clean", "clean"]
    )]
    limit: Option<usize>,
    /// With --json or --mcp: which sessions the caller sees. self and children need --as. Default all.
    #[arg(long, value_name = "SCOPE", value_parser = scope::parse)]
    scope: Option<scope::Scope>,
    /// With --scope self or children: the caller's session id (exact). Not --session (request rows).
    #[arg(long = "as", value_name = "ID")]
    as_id: Option<String>,
    /// With --json or --mcp: `summary` (short rows) or `detail` (default). Fixed at start.
    #[arg(long, value_name = "TIER", value_parser = tier::parse)]
    tier: Option<tier::Tier>,
    /// TUI only, not --plain: narrow Cards and Flow rows to these terms (any term matches; Esc clears).
    #[arg(long, value_name = "TEXT")]
    filter: Option<String>,
    /// Session id prefix: request rows (--plain) or `requests` (--json). Exit 1 if none match.
    #[arg(long, value_name = "ID_PREFIX")]
    session: Option<String>,
    /// Show the built-in demo board (invented data, board `demo`). Combines with --plain and --json.
    #[arg(long, conflicts_with_all = ["file", "flow", "queue", "board"])]
    demo: bool,
    /// Check the three data files; print each problem. Exit 1 on an error. Never writes your files.
    #[arg(long)]
    check: bool,
    /// With --check: usage numbers (window echo, Codex parse).
    #[arg(long, requires = "check")]
    usage: bool,
    /// Read Claude Code transcripts in DIR (default ~/.claude/projects). Alone: no metrics file. --file wins.
    #[arg(long, value_name = "DIR", num_args = 0..=1, conflicts_with = "demo")]
    claude_code: Option<Option<PathBuf>>,
    /// Read Codex CLI transcripts in DIR (default ~/.codex/sessions). Alone: no metrics file. --file wins.
    #[arg(long, value_name = "DIR", num_args = 0..=1, conflicts_with = "demo")]
    codex: Option<Option<PathBuf>>,
    /// A repo whose `refs/monk` holds snapshots. Repeatable; worktrees count once.
    #[arg(long, value_name = "REPO")]
    monk: Vec<PathBuf>,
    /// Hermes state DB (default ~/.hermes/state.db), read only via sqlite3. Alone: no metrics file.
    #[arg(long, value_name = "DB", num_args = 0..=1, conflicts_with = "demo")]
    hermes: Option<Option<PathBuf>>,
    /// With --json and a source: stay open, print one JSON line per session change.
    #[arg(long, requires = "json", conflicts_with_all = ["check", "plain", "session", "file"])]
    watch: bool,
    /// Agent hook sink: one hook JSON on stdin, one line to the events file. Always exits 0.
    #[arg(long)]
    hook: bool,
    /// Claude Code statusline: JSON on stdin, prints context and limit use, saves it. Always exits 0.
    #[arg(long)]
    statusline: bool,
    /// Serve four session tools over MCP (stdio JSON-RPC). Needs --claude-code, --codex, --hermes or --demo.
    #[arg(
        long,
        conflicts_with_all = ["check", "plain", "json", "session", "file", "flow", "queue", "watch", "filter"]
    )]
    mcp: bool,
    /// Dry run: worktree build folders (target/) safe to clean. Read only. DIR is a repo.
    #[arg(
        long,
        value_name = "DIR",
        num_args = 0..=1,
        conflicts_with_all = ["demo", "check", "mcp", "watch", "hook", "statusline", "file", "flow", "queue", "claude_code", "codex", "hermes", "session", "filter"]
    )]
    dry_clean: Option<Option<PathBuf>>,
    /// Deletes the build folders that `--dry-clean` lists. Needs `--confirm <code>`. DIR is a repo.
    #[arg(
        long,
        value_name = "DIR",
        num_args = 0..=1,
        requires = "confirm",
        conflicts_with_all = ["dry_clean", "demo", "check", "mcp", "watch", "hook", "statusline", "file", "flow", "queue", "claude_code", "codex", "hermes", "session", "filter"]
    )]
    clean: Option<Option<PathBuf>>,
    /// The confirm code that `--dry-clean` prints. For `--clean`.
    #[arg(long, value_name = "CODE", requires = "clean")]
    confirm: Option<String>,
    /// The clock of `--demo`, set once at start (not a flag).
    #[arg(skip)]
    demo_now: i64,
}

/// `--since`: a whole number then `s`, `m`, `h` or `d`. Returns seconds.
fn parse_since(text: &str) -> Result<u64, String> {
    let bad = || format!("invalid --since '{text}': use a whole number and s, m, h or d, for example --since 30m");
    let (digits, unit) = match text.as_bytes().last() {
        Some(b's') => (&text[..text.len() - 1], 1),
        Some(b'm') => (&text[..text.len() - 1], 60),
        Some(b'h') => (&text[..text.len() - 1], 3600),
        Some(b'd') => (&text[..text.len() - 1], 86_400),
        _ => return Err(bad()),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let n: u64 = digits.parse().map_err(|_| bad())?;
    if n == 0 {
        return Err(bad());
    }
    n.checked_mul(unit).ok_or_else(bad)
}

/// `--limit`: a whole number of 1 or more.
fn parse_limit(text: &str) -> Result<usize, String> {
    let bad = || format!("invalid --limit '{text}': use a whole number of 1 or more, for example --limit 20");
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    match text.parse::<usize>() {
        Ok(n) if n >= 1 => Ok(n),
        _ => Err(bad()),
    }
}

/// The scope the flags name. Checked before this runs, so an absent flag means all.
fn scope_of(cli: &Cli) -> scope::Scope {
    cli.scope.unwrap_or(scope::Scope::All)
}

/// The tier the flags name. An absent `--tier` means detail.
fn tier_of(cli: &Cli) -> tier::Tier {
    cli.tier.unwrap_or_default()
}

/// Keeps the sessions active in the last `since` seconds, then the newest `limit` (by `last_record`, newest first).
/// A session with no activity time fails `since` and sorts last. Returns how many sessions were left out.
fn window_sessions(sessions: &mut Vec<claude::Session>, since: Option<u64>, limit: Option<usize>, now: i64) -> usize {
    let before = sessions.len();
    if let Some(secs) = since {
        let cutoff = now.saturating_sub(i64::try_from(secs).unwrap_or(i64::MAX));
        sessions.retain(|s| s.last_record.is_some_and(|t| t >= cutoff));
    }
    if let Some(n) = limit {
        sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
        sessions.truncate(n);
    }
    before - sessions.len()
}

/// The clock of `--demo`: the wall clock at start. `LOOPVIEW_DEMO_NOW` (epoch seconds) pins it, for the tests.
fn demo_clock() -> i64 {
    std::env::var("LOOPVIEW_DEMO_NOW").ok().and_then(|s| s.parse().ok()).unwrap_or_else(now_epoch)
}

/// The demo files. Their `generated` time is a placeholder that the write replaces with the demo clock.
const DEMO_METRICS: &str = include_str!("../demo/metrics.json");
const DEMO_FLOW: &str = include_str!("../demo/flow.json");
const DEMO_QUEUE: &str = include_str!("../demo/queue.json");
const DEMO_SESSIONS: &str = include_str!("../demo/sessions.json");
const DEMO_TIME: &str = "__GENERATED__";

/// Writes the demo files under the temp dir and makes that dir the current folder, so the default paths read them.
/// The returned guard deletes the folder when it drops: at exit, on a failed write and on a panic.
fn enter_demo(now: i64) -> std::io::Result<DemoDir> {
    // A new folder each run: create_dir fails on a path that exists, so a planted symlink in a shared temp dir is never followed.
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let tmp = std::env::temp_dir();
    sweep_dead_demo_dirs(&tmp);
    let dir = tmp.join(format!("loopview-demo-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let dir = DemoDir(dir);
    let stamp = data::iso_utc(now);
    for (path, body) in [
        (["runs", "loop", "metrics", "latest.json"], DEMO_METRICS),
        (["runs", "loop", "flow", "demo.json"], DEMO_FLOW),
        (["runs", "loop", "live", "queue.json"], DEMO_QUEUE),
    ] {
        let file = dir.0.join(PathBuf::from_iter(path));
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(file, body.replace(DEMO_TIME, &stamp))?;
    }
    std::env::set_current_dir(&dir.0)?;
    Ok(dir)
}

struct DemoDir(PathBuf);

impl Drop for DemoDir {
    fn drop(&mut self) {
        remove_demo_dir(&self.0);
    }
}

fn remove_demo_dir(dir: &Path) {
    // Leave the folder first: Windows cannot delete the current folder.
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let _ = std::fs::remove_dir_all(dir);
}

/// A demo folder older than this is swept when no process list exists (Windows, no `ps`).
const SWEEP_AGE: Duration = Duration::from_secs(24 * 3600);

/// Deletes the demo folders that dead runs left behind. A run killed by a signal or SIGKILL skips Drop, so its
/// folder stays until the next demo run. Only real folders (not symlinks) are deleted, and see `sweep_decision`.
// shortcut: cleanup happens at the next demo run, not at the signal. Upgrade to a signal handler only if a user
// needs the folder gone at once.
fn sweep_dead_demo_dirs(tmp: &Path) {
    // An empty list is no list: a working `ps` always lists at least one process.
    let live: Option<Vec<u32>> = procs::list().filter(|p| !p.is_empty()).map(|p| p.iter().map(|x| x.pid).collect());
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir(tmp) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let path = entry.path();
        // symlink_metadata: a symlink is never followed, so its target is never touched.
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if !meta.is_dir() {
            continue;
        }
        let age = meta.modified().ok().and_then(|t| t.elapsed().ok()).unwrap_or(Duration::ZERO);
        if sweep_decision(live.as_deref(), name, age, me) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// Whether the sweep deletes the entry `name`. `live` is the process list, None when none is available.
/// With a list, a pid not in it is dead. Without one, the folder is swept when older than `SWEEP_AGE`.
/// `me` (our own pid) and any name that is not an exact demo folder name are never swept.
// shortcut: no process list (Windows), so age decides; a demo running over 24 h there can lose its folder;
// upgrade with a Windows process list.
fn sweep_decision(live: Option<&[u32]>, name: &str, age: Duration, me: u32) -> bool {
    let Some(pid) = demo_dir_pid(name) else { return false };
    if pid == me {
        return false;
    }
    match live {
        Some(list) if !list.is_empty() => !list.contains(&pid),
        _ => age > SWEEP_AGE,
    }
}

/// The pid in a demo folder name `loopview-demo-<pid>-<nanos>`. Both parts must be ASCII digits only.
/// None for any other name (a sign such as `+12`, an empty part, or a space is refused).
fn demo_dir_pid(name: &str) -> Option<u32> {
    let (pid, nanos) = name.strip_prefix("loopview-demo-")?.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(pid) || !digits(nanos) {
        return None;
    }
    pid.parse().ok()
}

fn now_epoch() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

fn run(terminal: &mut DefaultTerminal, app: &mut App, theme: &Theme) -> std::io::Result<()> {
    let mut checked = Instant::now();
    while !app.quit {
        app.set_clock(now_epoch());
        app.poll_action();
        terminal.draw(|f| ui::draw(f, app, theme))?;
        if event::poll(TICK)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    let before = app.reloads;
                    app.handle_key(key);
                    if app.reloads != before {
                        terminal.clear()?;
                    }
                }
                // A resize, a wake from sleep or a focus change can leave the screen unlike the buffer the diff
                // renderer keeps, and the diff then does not repaint those cells. A full redraw fixes that.
                Event::Resize(..) | Event::FocusGained => terminal.clear()?,
                _ => {}
            }
        } else {
            app.tick();
        }
        if checked.elapsed() >= AUTO_EVERY {
            if app.refresh_changed() {
                terminal.clear()?;
            }
            checked = Instant::now();
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    // `--hook` runs inside the agent's hook: before clap, so no argument mix can make it fail or print.
    if std::env::args_os().skip(1).any(|a| a == "--hook") {
        hooks::run_stdin(now_epoch());
        return ExitCode::SUCCESS;
    }
    // `--statusline` runs on every Claude Code status refresh: before clap too, always prints, always exits 0.
    // Only as the first argument: a value of another flag never turns into the statusline mode.
    if std::env::args_os().nth(1).is_some_and(|a| a == "--statusline") {
        hooks::run_statusline(now_epoch());
        return ExitCode::SUCCESS;
    }
    let mut cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // The banner goes above clap's help and version text, on a terminal only. A usage error gets none.
            if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) && std::io::stdout().is_terminal()
            {
                banner::print_above_help(&Theme::from_env());
            }
            e.exit();
        }
    };
    let mut _demo_dir = None;
    if cli.demo {
        cli.demo_now = demo_clock();
        match enter_demo(cli.demo_now) {
            Ok(dir) => _demo_dir = Some(dir),
            Err(e) => {
                eprintln!("loopview: cannot write the demo files: {e}");
                return ExitCode::from(1);
            }
        }
        cli.file = Some(PathBuf::from_iter(["runs", "loop", "metrics", "latest.json"]));
        cli.flow = None;
        cli.queue = None;
        cli.board = "demo".to_string();
    }
    view(&cli)
}

/// Next steps when no metrics file loads: `--demo`, then each agent folder that exists here (names only, no paths).
fn next_steps() -> Vec<String> {
    let mut steps = vec!["next step: try loopview --demo".to_string()];
    let found = [
        ("Claude Code", "claude-code", claude::default_dir().is_dir()),
        ("Codex", "codex", codex::default_dir().is_dir()),
        ("Hermes", "hermes", hermes::default_db().is_file()),
    ];
    for (tool, flag, here) in found {
        if here {
            steps.push(format!("found {tool} data: try loopview --{flag}"));
        }
    }
    steps
}

/// The session sources the flags name: the default folder when a flag has no value.
fn session_paths(cli: &Cli) -> session_source::Paths {
    session_source::Paths {
        claude: cli.claude_code.as_ref().map(|d| d.clone().unwrap_or_else(claude::default_dir)),
        codex: cli.codex.as_ref().map(|d| d.clone().unwrap_or_else(codex::default_dir)),
        hermes: cli.hermes.as_ref().map(|d| d.clone().unwrap_or_else(hermes::default_db)),
    }
}

/// The repos that hold snapshots: `--monk` and `[monk] repos` from the config, `~` expanded, worktrees counted once.
/// A demo reads no user repo. A path that is not a repo gives one stderr line.
fn monk_repos(cli: &Cli) -> Vec<PathBuf> {
    if cli.demo {
        return Vec::new();
    }
    let (mut named, bad) = monk::config_repos(&actions::config_path());
    for line in bad {
        eprintln!("loopview: {line}");
    }
    named.extend(cli.monk.iter().cloned());
    monk::resolve_repos(&named, &mut |m| eprintln!("loopview: {m}"))
}

/// The steps after a read that the start, `r` and the live refresh share: git info, health from the processes and
/// the hook sink, and the statusline join (Claude Code only).
fn finish_sessions(
    statusline: bool,
    events: Option<PathBuf>,
    monk_repos: &[PathBuf],
    mut sessions: Vec<claude::Session>,
    mut rates: Rates,
) -> (Vec<claude::Session>, Rates) {
    gitinfo::fill(&mut sessions);
    let now = now_epoch();
    monk::fill(&mut sessions, now, monk_repos);
    set_health(&mut sessions, loopview::ratelimit::codex_hold(&rates, now), now, events.as_deref());
    join_statusline(statusline, events.as_deref(), &mut sessions, &mut rates);
    (sessions, rates)
}

fn view(cli: &Cli) -> ExitCode {
    if !data::valid_board(&cli.board) {
        eprintln!("loopview: --board takes letters, digits, '-' and '_' only: {}", cli.board);
        return ExitCode::from(2);
    }
    if let Some(dir) = &cli.dry_clean {
        let repo = dir.clone().unwrap_or_else(|| PathBuf::from("."));
        return worktree_disk::run(&repo, cli.json);
    }
    if let (Some(dir), Some(code)) = (&cli.clean, &cli.confirm) {
        let repo = dir.clone().unwrap_or_else(|| PathBuf::from("."));
        return worktree_disk::run_clean(&repo, code, cli.json);
    }
    if cli.scope.is_some() || cli.as_id.is_some() {
        if !(cli.json || cli.mcp) || cli.watch {
            eprintln!("loopview: --scope and --as need --json or --mcp (not --watch), e.g. loopview --hermes --json --scope children --as <ID>");
            return ExitCode::from(2);
        }
        if let Err(why) = scope::check(cli.scope, cli.as_id.as_deref()) {
            eprintln!("loopview: {why}");
            return ExitCode::from(2);
        }
    }
    if cli.tier.is_some() && (!(cli.json || cli.mcp) || cli.watch) {
        eprintln!("loopview: --tier needs --json or --mcp (not --watch), e.g. loopview --hermes --json --tier summary");
        return ExitCode::from(2);
    }
    if cli.session.is_some() && tier_of(cli) == tier::Tier::Summary {
        eprintln!("loopview: --session needs --tier detail: summary rows have no requests");
        return ExitCode::from(2);
    }
    if cli.mcp {
        return serve_mcp(cli);
    }
    if cli.watch {
        return watch(cli);
    }
    let paths = session_paths(cli);
    // --demo is a session source too: its sessions come from the demo file (see below).
    let sessions_on = paths.any() || cli.demo;
    let ingest_only = paths.any() && cli.file.is_none();
    if cli.check {
        // Bad `[rules]` lines stop the check with exit 1. A demo never reads the user's config.
        if !cli.demo {
            let bad = rules::check(&actions::config_path());
            if !bad.is_empty() {
                for line in &bad {
                    println!("{line}");
                }
                return ExitCode::FAILURE;
            }
        }
        if cli.usage {
            // The usage check reads the real agent folders and events file, so --demo never runs it.
            if cli.demo {
                println!("usage check: no demo data");
                return ExitCode::SUCCESS;
            }
            return usage_check::run(now_epoch());
        }
        if paths.any() {
            let parts = session_source::read(&paths, &mut session_source::Readers::default(), &mut |m| {
                eprintln!("loopview: {m}")
            });
            for (name, i) in &parts {
                println!(
                    "{name}: {} files, {} sessions, {} malformed lines skipped",
                    i.files,
                    i.sessions.len(),
                    i.malformed
                );
            }
            let (mut sessions, rates) = session_source::combine(&parts);
            set_health(
                &mut sessions,
                loopview::ratelimit::codex_hold(&rates, now_epoch()),
                now_epoch(),
                events_file(cli.demo).as_deref(),
            );
            // Ended and no-data sessions give one count line each, not one line per session. A `no data` count can
            // show a broken data source, so it is never dropped. None (`-`, finished long ago) prints nothing.
            let (mut gone, mut no_data) = (0usize, 0usize);
            for s in &sessions {
                match s.health {
                    Some("gone") => gone += 1,
                    Some("no data") => no_data += 1,
                    Some(h @ ("alive" | "stalled" | "waiting" | "looping" | "limit_stopped" | "blocked")) => {
                        println!("session {}: {h}", s.id);
                    }
                    _ => {}
                }
            }
            if gone > 0 {
                println!("sessions gone: {gone}");
            }
            if no_data > 0 {
                println!("sessions no data: {no_data}");
            }
            let loops = sessions.iter().filter(|s| s.health == Some("looping")).count();
            if loops > 0 {
                println!(
                    "error sessions (looping): {loops} session(s) where one tool failed {} times or more in a row",
                    claude::LOOP_THRESHOLD
                );
                if !ingest_only {
                    // Its own findings print too; the exit is 1 either way.
                    let _ = check::run(
                        cli.file.clone(),
                        cli.flow.clone(),
                        cli.queue.clone(),
                        &cli.board,
                        now_epoch(),
                        cli.demo,
                    );
                }
                return ExitCode::FAILURE;
            }
            if ingest_only {
                return ExitCode::SUCCESS;
            }
        }
        return check::run(cli.file.clone(), cli.flow.clone(), cli.queue.clone(), &cli.board, now_epoch(), cli.demo);
    }
    let (file, mut metrics) = if ingest_only {
        (PathBuf::new(), data::empty())
    } else {
        let file = cli.file.clone().unwrap_or_else(data::default_file);
        match data::load(&file) {
            Ok(m) => (file, m),
            Err(e) => {
                eprintln!("loopview: {e}");
                if cli.file.is_none()
                    && !cli.demo
                    && cli.claude_code.is_none()
                    && cli.codex.is_none()
                    && cli.hermes.is_none()
                {
                    for step in next_steps() {
                        eprintln!("loopview: {step}");
                    }
                }
                return ExitCode::from(1);
            }
        }
    };
    let now = if cli.demo { cli.demo_now } else { now_epoch() };
    // The sessions, read once here and again on `r` or a source change. The stamp is taken before the read.
    let statusline = cli.claude_code.is_some();
    let tui = !cli.json && !cli.plain && std::io::stdout().is_terminal();
    // The hook events file: none in a demo. Its stamp then reads nothing (an empty path).
    let events = events_file(cli.demo);
    let monk_repos = monk_repos(cli);
    let mut source = session_source::source(
        paths.clone(),
        events.clone().unwrap_or_default(),
        Box::new(move |m| {
            if !tui {
                eprintln!("loopview: {m}");
            }
            data::append_log(&data::log_file(), now_epoch(), m);
        }),
        move |sessions, rates| finish_sessions(statusline, events.clone(), &monk_repos, sessions, rates),
    );
    let seen = (source.stamp)();
    let (sessions, rates) = if paths.any() && !cli.demo { (source.read)() } else { (Vec::new(), Rates::new()) };
    if cli.demo {
        // Health from the file; times moved to the demo clock, so the Health age, --json and the MCP tools agree.
        metrics.generated_epoch = Some(now);
        metrics.sessions = claude::demo_sessions(DEMO_SESSIONS, now);
        metrics.sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
        metrics.rate_limits = serde_json::from_str(DEMO_SESSIONS).map(|v| ratelimit::demo(&v, now)).unwrap_or_default();
        ratelimit::set_shares(&mut metrics.sessions, &metrics.rate_limits);
    } else {
        metrics.rate_limits = rates;
        metrics.sessions = sessions;
    }
    let text_out = cli.json || cli.plain || !std::io::stdout().is_terminal();
    if (cli.since.is_some() || cli.limit.is_some()) && !text_out {
        eprintln!(
            "loopview: --since and --limit need --json or --plain, e.g. loopview --hermes --json --since 1h --limit 20"
        );
        return ExitCode::from(2);
    }
    // --scope runs first: it picks whose sessions are in view, then --since and --limit narrow that set.
    if let Err(why) = scope::apply(&mut metrics.sessions, scope_of(cli), cli.as_id.as_deref()) {
        eprintln!("loopview: {why}");
        return ExitCode::from(2);
    }
    // --since and --limit narrow what --json and --plain print. The TUI keeps every session.
    // --session looks up the full set: an id is already a precise filter, so the window does not apply to it.
    let left_out = if text_out && cli.session.is_none() {
        window_sessions(&mut metrics.sessions, cli.since, cli.limit, now)
    } else {
        0
    };
    if cli.json {
        let mut app = App::new(metrics, file, cli.board.clone(), now);
        if let Some(flow) = cli.flow.clone() {
            app.flow_path = flow;
        }
        app.reload_flow();
        let sessions = sessions_on.then_some(app.metrics.sessions.as_slice());
        return match plain::json(&app, sessions, cli.session.as_deref()) {
            Ok(Some(mut value)) => {
                if tier_of(cli) == tier::Tier::Summary {
                    // Summary rows replace the detail rows. Pins are read here, as --mcp reads them per call.
                    if sessions_on {
                        let pins: std::collections::BTreeSet<String> = if cli.demo {
                            Default::default()
                        } else {
                            loopview::pins::load(&loopview::pins::path()).ids
                        };
                        let rows = app.metrics.sessions.iter().map(|s| tier::summary(s, pins.contains(&s.id), now));
                        value["sessions"] = serde_json::Value::Array(rows.collect());
                    }
                    tier::flow_summary(&mut value);
                    value["rate_limits"] = tier::numbers_only(&value["rate_limits"]);
                }
                if sessions_on && left_out > 0 {
                    if let serde_json::Value::Object(map) = &mut value {
                        map.insert("truncated".into(), serde_json::Value::from(left_out));
                    }
                }
                println!("{value}");
                ExitCode::SUCCESS
            }
            Ok(None) => {
                let why = app.flow_error.unwrap_or_else(|| "no flow data".to_string());
                eprintln!("loopview: {why}");
                ExitCode::from(1)
            }
            Err(why) => {
                eprintln!("loopview: {why}");
                ExitCode::from(1)
            }
        };
    }
    if cli.plain || !std::io::stdout().is_terminal() {
        // write_all, not print!: a closed pipe (`loopview --plain | head`) must end quietly, and print! panics on it.
        let queue_path = cli.queue.clone().unwrap_or_else(data::queue_file);
        let requests = match plain::requests(
            &metrics.sessions,
            claude::local_offset(),
            &claude::local_zone(),
            cli.session.as_deref(),
        ) {
            Ok(text) => text,
            Err(why) => {
                let _ = std::io::Write::write_all(&mut std::io::stdout(), why.as_bytes());
                return ExitCode::from(1);
            }
        };
        // No metrics file read: say no data. No queue flag and no queue file: skip the queue section.
        let summary = if ingest_only { plain::no_data() } else { plain::summary(&metrics, now) };
        let queue = if cli.queue.is_none() && !queue_path.is_file() {
            String::new()
        } else {
            plain::queue(data::load_queue(&queue_path).as_ref())
        };
        let listed = if ingest_only && cli.limit.is_none() {
            plain::sessions_short(&metrics.sessions)
        } else {
            plain::sessions(&metrics.sessions)
        };
        let text = summary + &listed + &requests + &queue;
        let _ = std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes());
        return ExitCode::SUCCESS;
    }
    let theme = Theme::from_env();
    let mut app = App::new(metrics, file, cli.board.clone(), now);
    app.text = cli.filter.clone().unwrap_or_default();
    app.utc_offset = claude::local_offset();
    app.zone = claude::local_zone();
    app.jobhunter = cli.jobhunter || std::env::var("LOOPVIEW_JOBHUNTER").is_ok_and(|v| v == "1");
    if ingest_only && !app.metrics.sessions.is_empty() {
        app.page = app::Page::Sessions;
    }
    if paths.any() && !cli.demo {
        app.seen_sources = seen;
        app.session_source = Some(source);
    }
    // Actions are opt-in: only the user's config file turns them on. Read here, not in App::new.
    app.actions = actions::load_config(&actions::config_path(), cli.demo);
    if let Some(flow) = cli.flow.clone() {
        app.flow_path = flow;
    }
    if let Some(queue) = cli.queue.clone() {
        app.queue_path = queue;
    }
    app.reload_flow();
    app.reload_queue();
    let mut terminal = ratatui::init();
    // Focus events let the viewer redraw in full when its window comes back (see run). Off again at exit.
    let _ = ratatui::crossterm::execute!(std::io::stdout(), EnableFocusChange);
    // The splash shows for up to 1 s. The key that ends it is consumed; only a quit key reaches the app.
    if banner::splash_wanted(&theme) {
        if let Ok(Some(key)) = banner::splash(&theme) {
            app.splash_key(key);
        }
    }
    let _ = terminal.clear();
    let result = run(&mut terminal, &mut app, &theme);
    let _ = ratatui::crossterm::execute!(std::io::stdout(), DisableFocusChange);
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("loopview: terminal error: {e}");
            ExitCode::from(1)
        }
    }
}

/// `--mcp`: serves the session tools on stdin and stdout. Each tools/call reads only the transcript bytes that changed.
fn serve_mcp(cli: &Cli) -> ExitCode {
    if !cli.demo && cli.claude_code.is_none() && cli.codex.is_none() && cli.hermes.is_none() {
        eprintln!("loopview: --mcp needs --claude-code, --codex, --hermes or --demo");
        return ExitCode::from(2);
    }
    let mut caches = (claude::Cache::default(), codex::Cache::default());
    // The scope is fixed here. A caller id that matches no session at start is a usage error (exit 2).
    let (caller, scope) = (cli.as_id.clone(), scope_of(cli));
    // The monk repos are read once at start, like the scope. Their refs are read again on each call.
    let repos = monk_repos(cli);
    let (mut first, _, _) = mcp_sessions(cli, &mut caches, &repos);
    if let Err(why) = scope::apply(&mut first, scope, caller.as_deref()) {
        eprintln!("loopview: {why}");
        return ExitCode::from(2);
    }
    let load = move || {
        let (mut sessions, rates, unreadable) = mcp_sessions(cli, &mut caches, &repos);
        // Fail closed: if the caller's session has gone, every tool sees no session.
        if scope::apply(&mut sessions, scope, caller.as_deref()).is_err() {
            sessions.clear();
        }
        // The pins are read on each call, like the sessions. A pin only sorts a session already in scope.
        // Demo reads no user data, so it reads no pins file either.
        let pins = if cli.demo { Default::default() } else { loopview::pins::load(&loopview::pins::path()).ids };
        (sessions, mcp_card_ids(cli), rates, unreadable, pins, mcp_floor(cli))
    };
    let stdin = std::io::stdin().lock();
    match mcp::serve_scoped(stdin, std::io::stdout().lock(), load, now_epoch, tier_of(cli), scope_of(cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("loopview: {e}");
            ExitCode::from(1)
        }
    }
}

/// The first-pass floor the MCP `health` tool uses: the same metrics file `--plain` reads (`--file`, else the default).
fn mcp_floor(cli: &Cli) -> f64 {
    let metrics = if cli.demo {
        data::parse(DEMO_METRICS).ok()
    } else {
        data::load(&cli.file.clone().unwrap_or_else(data::default_file)).ok()
    };
    metrics.map_or(loopview::firstpass::FLOOR, |m| loopview::firstpass::floor_of(&m))
}

/// The card ids the MCP tools link sessions to: the Flow and metrics cards of the same data `--json` reads.
fn mcp_card_ids(cli: &Cli) -> Vec<String> {
    let (flow, metrics) = if cli.demo {
        (data::parse_flow(DEMO_FLOW).ok(), data::parse(DEMO_METRICS).ok())
    } else {
        let flow = cli.flow.clone().unwrap_or_else(|| data::flow_file(&cli.board));
        (data::load_flow(&flow).ok(), data::load(&cli.file.clone().unwrap_or_else(data::default_file)).ok())
    };
    loopview::cardlink::ids_of(flow.as_ref(), metrics.as_ref().map_or(&[][..], |m| m.cards.as_slice()))
}

/// The sessions and rate limits the MCP tools see: the same sources, health and snapshots as `--json`.
/// The caches keep each file's parse state, so a call reads only what changed since the last one.
/// The third value is one message per Hermes db that could not be read, so each MCP tool call can fail with it.
fn mcp_sessions(
    cli: &Cli,
    caches: &mut (claude::Cache, codex::Cache),
    monk_repos: &[PathBuf],
) -> (Vec<loopview::claude::Session>, Rates, Vec<String>) {
    if cli.demo {
        let now = cli.demo_now;
        let mut sessions = claude::demo_sessions(DEMO_SESSIONS, now);
        sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
        let rates = serde_json::from_str(DEMO_SESSIONS).map(|v| ratelimit::demo(&v, now)).unwrap_or_default();
        ratelimit::set_shares(&mut sessions, &rates);
        return (sessions, rates, Vec::new());
    }
    let mut all = Vec::new();
    let mut rates = Rates::new();
    let mut unreadable = Vec::new();
    if let Some(d) = &cli.claude_code {
        check_folder(&mut unreadable, "claude-code", &d.clone().unwrap_or_else(claude::default_dir));
    }
    if let Some(d) = &cli.codex {
        check_folder(&mut unreadable, "codex", &d.clone().unwrap_or_else(codex::default_dir));
    }
    let claude = cli.claude_code.iter().map(|d| caches.0.refresh(&d.clone().unwrap_or_else(claude::default_dir)));
    let claude: Vec<_> = claude.collect();
    let codex = cli.codex.iter().map(|d| caches.1.refresh(&d.clone().unwrap_or_else(codex::default_dir)));
    let hermes = cli.hermes.iter().filter_map(|d| {
        let db = d.clone().unwrap_or_else(hermes::default_db);
        hermes::read_db_reason(&db)
            .map_err(|r| unreadable.push(format!("hermes source: cannot open the db ({r})")))
            .ok()
    });
    for i in claude.into_iter().chain(codex).chain(hermes) {
        all.extend(i.sessions);
        rates.extend(i.rate_limits);
    }
    all.sort_by_key(|s| std::cmp::Reverse(s.last_record));
    set_health(
        &mut all,
        loopview::ratelimit::codex_hold(&rates, now_epoch()),
        now_epoch(),
        events_file(cli.demo).as_deref(),
    );
    join_statusline(cli.claude_code.is_some(), events_file(cli.demo).as_deref(), &mut all, &mut rates);
    monk::fill(&mut all, now_epoch(), monk_repos);
    (all, rates, unreadable)
}

type Rates = session_source::Rates;

/// Records one MCP error when a named transcript folder cannot be listed. The text has no path.
fn check_folder(unreadable: &mut Vec<String>, name: &str, dir: &std::path::Path) {
    if let Err(e) = std::fs::read_dir(dir) {
        let reason =
            if e.kind() == std::io::ErrorKind::NotFound { "folder not found" } else { "folder cannot be read" };
        unreadable.push(format!("{name} source: {reason}"));
    }
}

/// With --claude-code: the `--statusline` snapshots give the Claude limits and each session's context percent.
/// The screen, `--json`, `--watch` and `--mcp` all read them here.
fn join_statusline(
    statusline: bool,
    events: Option<&std::path::Path>,
    sessions: &mut [loopview::claude::Session],
    rates: &mut Rates,
) {
    if statusline {
        if let Some(events) = events {
            hooks::join_statusline(sessions, rates, &hooks::read_statusline(events));
        }
    }
    ratelimit::set_shares(sessions, rates);
}

/// `--watch --json`: watches the transcript dirs given by --claude-code and --codex, and the Hermes db given by --hermes.
fn watch(cli: &Cli) -> ExitCode {
    if cli.demo {
        // The demo board's events, once. No watch, no read of the user's data (see `watch::demo_stream`).
        let sessions = claude::demo_sessions(DEMO_SESSIONS, cli.demo_now);
        let rates = serde_json::from_str(DEMO_SESSIONS).map(|v| ratelimit::demo(&v, cli.demo_now)).unwrap_or_default();
        watch::demo_stream(&sessions, &rates, cli.demo_now, &mut std::io::stdout().lock());
        return ExitCode::SUCCESS;
    }
    let claude_dir = cli.claude_code.as_ref().map(|d| d.clone().unwrap_or_else(claude::default_dir));
    let codex_dir = cli.codex.as_ref().map(|d| d.clone().unwrap_or_else(codex::default_dir));
    // The real path, as the OS reports it in events. A relative or symlinked path matches no event otherwise.
    // A missing db keeps its path, so the watch prints its one clear line.
    let hermes_db = cli.hermes.as_ref().map(|d| {
        let p = d.clone().unwrap_or_else(hermes::default_db);
        std::fs::canonicalize(&p).unwrap_or(p)
    });
    let sources: Vec<(&str, PathBuf)> = claude_dir
        .iter()
        .map(|d| ("Claude Code", d.clone()))
        .chain(codex_dir.iter().map(|d| ("Codex", d.clone())))
        .collect();
    if sources.is_empty() && hermes_db.is_none() {
        eprintln!("loopview: --watch needs --claude-code, --codex or --hermes");
        return ExitCode::from(2);
    }
    // Source of the first watched folder, the same order as `sources` (Claude, then Codex, then Hermes db). The disk_low event names it.
    let disk_src = if claude_dir.is_some() {
        claude::Source::Claude
    } else if codex_dir.is_some() {
        claude::Source::Codex
    } else {
        claude::Source::Hermes
    };
    // Parse state per file lives as long as the watch: a change reads only the new bytes.
    let (mut claude_cache, mut codex_cache) = (claude::Cache::default(), codex::Cache::default());
    // The last Hermes read that worked. A read that fails (a locked db) keeps these, so a lock never ends sessions.
    let mut hermes_last: Vec<loopview::claude::Session> = Vec::new();
    // Set while the db cannot be read: its warning prints once per ok-to-fail change, not on every write.
    let mut hermes_failing = false;
    // A file append does not start or end a process: reuse one `ps` read for PS_TTL. A new session id gets a fresh read,
    // so its process is seen at once. Cost: a process that ends without a hook line shows up to PS_TTL late.
    const PS_TTL: Duration = Duration::from_secs(5);
    let mut snap: Option<(ProcSnap, std::collections::HashSet<String>)> = None;
    let watch_db = hermes_db.clone();
    // The hook events file: None in a demo, so no run reads or creates it.
    let events = events_file(cli.demo);
    let events_read = events.clone();
    let read = move || {
        let mut all = Vec::new();
        let mut rates = Rates::new();
        let claude = claude_dir.iter().map(|d| claude_cache.refresh(d)).collect::<Vec<_>>();
        for i in claude.into_iter().chain(codex_dir.iter().map(|d| codex_cache.refresh(d))) {
            all.extend(i.sessions);
            rates.extend(i.rate_limits);
        }
        if let Some(db) = &hermes_db {
            match hermes::read_db(db) {
                Ok(i) => {
                    hermes_last = i.sessions;
                    hermes_failing = false;
                }
                Err(e) => {
                    if !hermes_failing {
                        eprintln!("loopview: {e}");
                    }
                    hermes_failing = true;
                }
            }
            all.extend(hermes_last.iter().cloned());
        }
        let fresh =
            snap.as_ref().is_some_and(|(s, ids)| s.at.elapsed() < PS_TTL && all.iter().all(|x| ids.contains(&x.id)));
        if !fresh {
            snap = Some((ProcSnap::take(), all.iter().map(|x| x.id.clone()).collect()));
        }
        apply_health(
            &mut all,
            &snap.as_ref().expect("set above").0,
            loopview::ratelimit::codex_hold(&rates, now_epoch()),
            now_epoch(),
            events_read.as_deref(),
        );
        join_statusline(cli.claude_code.is_some(), events_read.as_deref(), &mut all, &mut rates);
        (all, rates)
    };
    // Free space of the disk that holds the first watched folder (the Hermes db folder when only --hermes is set).
    let disk_path = sources
        .first()
        .map(|s| s.1.clone())
        .or_else(|| watch_db.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf())));
    let rules = rules::load(&actions::config_path(), cli.demo);
    // The env var wins over `[rules]`, as before. Unset, the rules value (default 10 GiB, 10 minutes) gives the same result.
    let disk_gb = std::env::var(disk::ENV_DISK_LOW_GB).ok().unwrap_or_else(|| rules.disk_low_gb.to_string());
    let disk = watch::Disk {
        threshold: disk::threshold_bytes(Some(&disk_gb)),
        source: disk_src,
        free: move || disk_path.as_deref().and_then(disk::free_bytes),
    };
    // The hook sink folder too: a SessionEnd line gives `session_gone` at once. Made here, so the first hook line
    // after the start is seen. If it cannot be made, the watch runs on the transcripts alone.
    let events_dir = events
        .as_deref()
        .and_then(std::path::Path::parent)
        .filter(|d| !d.as_os_str().is_empty())
        .map(PathBuf::from)
        .filter(|d| std::fs::create_dir_all(d).is_ok());
    let waiting = std::env::var("LOOPVIEW_WAITING_MINUTES").ok().unwrap_or_else(|| rules.waiting_minutes.to_string());
    let deadline = watch::waiting_deadline(Some(&waiting));
    // Alert commands come from `[alerts]` in the actions config. None unless the user wrote that table.
    let alerts = if cli.demo { actions::Alerts::default() } else { actions::alerts_from(&actions::config_path()) };

    match watch::run(
        &sources,
        events_dir.as_deref(),
        events.as_deref(),
        watch_db.as_deref(),
        &alerts,
        read,
        now_epoch,
        disk,
        deadline,
        &rules.usage_thresholds,
        &mut std::io::stdout().lock(),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("loopview: {e}");
            ExitCode::from(1)
        }
    }
}

/// The hook events file for this run. None in a demo: a demo reads no hook events and creates no events folder.
fn events_file(demo: bool) -> Option<PathBuf> {
    (!demo).then(hooks::events_path)
}

/// Sets session health from the live process list and the agent cwds. `codex_hold` is `ratelimit::codex_hold`.
fn set_health(
    sessions: &mut [loopview::claude::Session],
    codex_hold: Option<i64>,
    now: i64,
    events: Option<&std::path::Path>,
) {
    apply_health(sessions, &ProcSnap::take(), codex_hold, now, events);
}

/// One `ps` (and agent cwd) read, with the time it was taken.
struct ProcSnap {
    list: Option<Vec<procs::Proc>>,
    cwds: std::collections::HashMap<u32, String>,
    at: Instant,
}

impl ProcSnap {
    fn take() -> Self {
        let list = procs::list();
        let cwds = list.as_deref().map(|p| procs::cwds(&procs::agent_pids(p))).unwrap_or_default();
        Self { list, cwds, at: Instant::now() }
    }
}

fn apply_health(
    sessions: &mut [loopview::claude::Session],
    snap: &ProcSnap,
    codex_hold: Option<i64>,
    now: i64,
    events: Option<&std::path::Path>,
) {
    procs::set_health(sessions, snap.list.as_deref(), &snap.cwds, codex_hold, now);
    // A demo reads no hook events: `events` is None there (see events_file).
    if let Some(events) = events {
        hooks::apply(sessions, &hooks::read(events));
    }
}

#[cfg(test)]
mod events_gate_tests {
    use super::events_file;

    #[test]
    fn demo_has_no_events_file() {
        assert_eq!(events_file(true), None);
    }

    #[test]
    fn a_real_run_uses_the_events_file() {
        assert_eq!(events_file(false), Some(loopview::hooks::events_path()));
    }
}

#[cfg(test)]
mod sweep_tests {
    use super::*;

    const OLD: Duration = Duration::from_secs(25 * 3600);
    const YOUNG: Duration = Duration::from_secs(60);

    fn name(pid: &str) -> String {
        format!("loopview-demo-{pid}-1")
    }

    #[test]
    fn dead_pid_is_swept_and_live_pid_is_kept() {
        let live = [100u32, 200];
        assert!(sweep_decision(Some(&live), &name("300"), YOUNG, 1));
        assert!(!sweep_decision(Some(&live), &name("100"), OLD, 1));
    }

    #[test]
    fn own_pid_is_never_swept() {
        assert!(!sweep_decision(Some(&[100]), &name("1"), OLD, 1));
        assert!(!sweep_decision(None, &name("1"), OLD, 1));
    }

    #[test]
    fn empty_list_is_no_list_so_age_decides() {
        assert!(!sweep_decision(Some(&[]), &name("300"), YOUNG, 1));
        assert!(sweep_decision(Some(&[]), &name("300"), OLD, 1));
    }

    #[test]
    fn no_list_uses_age() {
        assert!(sweep_decision(None, &name("300"), OLD, 1));
        assert!(!sweep_decision(None, &name("300"), YOUNG, 1));
    }

    #[test]
    fn bad_names_are_never_swept() {
        assert!(!sweep_decision(Some(&[100]), "loopview-demo-+12-+5", OLD, 1));
        assert!(!sweep_decision(None, "loopview-demo--1", OLD, 1));
        assert!(!sweep_decision(None, "loopview-demo-12- 5", OLD, 1));
        assert!(!sweep_decision(None, "other-12-5", OLD, 1));
    }
}
