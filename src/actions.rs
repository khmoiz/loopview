//! Actions: opt-in commands from the user's config file. Argv only, no shell, placeholders checked, timeout, one log line per run.
//! Off unless `~/.config/loopview/actions.toml` names the action. Nothing in the data files ever reaches argv.
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::data;

/// Env var that replaces the config path (tests use it).
pub const ENV_CONFIG: &str = "LOOPVIEW_ACTIONS_CONFIG";
/// Env var that replaces the log path (tests use it).
pub const ENV_LOG: &str = "LOOPVIEW_ACTIONS_LOG";
const DEFAULT_TIMEOUT_S: i64 = 30;
const MAX_TIMEOUT_S: i64 = 600;
const TYPED_CONFIRM: &str = "type the card code";
const KEYS: [&str; 5] = ["command", "cost", "confirm", "timeout_s", "states"];
/// Flow states an action may run on when the config does not list `states`.
const DEFAULT_STATES: [&str; 2] = ["stuck", "blocked"];
/// Default states for `stop`: a running card can be stopped too.
const STOP_STATES: [&str; 2] = ["run", "stuck"];
/// The action that always needs the card code typed, whatever the config says.
const STOP: &str = "stop";

/// One action as written in the config.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    /// Argv template. Placeholders are checked when the file is parsed.
    pub argv: Vec<String>,
    /// Cost note shown on the confirm line.
    pub cost: String,
    /// True when the user must type the card code before the action runs.
    pub typed: bool,
    pub timeout: Duration,
    /// Flow states the card must be in for the action to show and run.
    pub states: Vec<String>,
}

impl Action {
    pub fn allows(&self, state: &str) -> bool {
        self.states.iter().any(|s| s == state)
    }
}

/// The parsed config: action name to action, and `--watch` event name to alert argv.
#[derive(Debug, Default, PartialEq)]
pub struct Config {
    pub actions: BTreeMap<String, Action>,
    pub alerts: BTreeMap<String, Vec<String>>,
}

/// Alert commands for `--watch`: event name to argv, and the log they are logged to. Empty unless `[alerts]` exists.
#[derive(Debug, Default, PartialEq)]
pub struct Alerts {
    pub commands: BTreeMap<String, Vec<String>>,
    pub log: PathBuf,
}

/// Loads the alerts for `--watch`. A missing file or no `[alerts]` gives none. A broken file gives one line on stderr and none.
pub fn alerts_from(path: &Path) -> Alerts {
    match load(path) {
        Load::Loaded(c) => Alerts { commands: c.alerts, log: log_path() },
        Load::Invalid(msg) => {
            // rules::load already prints a file that cannot be read or is not TOML. Print it here only once.
            if !file_level_error(path) {
                eprintln!("loopview: {msg}");
            }
            Alerts::default()
        }
        Load::Off => Alerts::default(),
    }
}

/// True when the file cannot be read or is not TOML. `rules::load` reports these, so `--watch` prints them once.
fn file_level_error(path: &Path) -> bool {
    match std::fs::read_to_string(path) {
        Ok(text) => text.parse::<toml::Table>().is_err(),
        Err(_) => true,
    }
}

/// What loading the config file found.
#[derive(Debug, PartialEq)]
pub enum Load {
    /// No file: no action exists.
    Off,
    Loaded(Config),
    /// The file exists and is wrong: one message, and actions stay off.
    Invalid(String),
}

/// How one run ended. Never holds command output.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Refused(String),
    Exited(Option<i32>),
    Killed,
    /// The app quit while the command ran; the child was killed.
    Stopped,
    Failed(String),
}

/// A key pressed on the confirm overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key {
    Enter,
    Char(char),
    Backspace,
    Other,
}

/// What the confirm overlay does after a key.
#[derive(Debug, PartialEq)]
pub enum Decision {
    Run,
    Cancel,
    Wait,
}

/// `$ENV_CONFIG`, else `~/.config/loopview/actions.toml`.
pub fn config_path() -> PathBuf {
    std::env::var_os(ENV_CONFIG).map(PathBuf::from).unwrap_or_else(|| home().join(".config/loopview/actions.toml"))
}

/// `$ENV_LOG`, else `$XDG_STATE_HOME/loopview/actions.log` when that is absolute, else `~/.local/state/loopview/actions.log`.
pub fn log_path() -> PathBuf {
    if let Some(path) = std::env::var_os(ENV_LOG) {
        return PathBuf::from(path);
    }
    match std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(state) => state.join("loopview/actions.log"),
        None => home().join(".local/state/loopview/actions.log"),
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// The config for this run. With `demo` the file is never opened: a demo shows no action or alert of the user's.
pub fn load_config(path: &Path, demo: bool) -> Load {
    if demo {
        return Load::Off;
    }
    load(path)
}

/// Reads and parses the config. A missing file is `Off`, not an error.
pub fn load(path: &Path) -> Load {
    match std::fs::read_to_string(path) {
        Ok(text) => match parse(&text) {
            Ok(config) => Load::Loaded(config),
            Err(e) => Load::Invalid(e),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Load::Off,
        Err(e) => Load::Invalid(format!("cannot read {}: {e}", path.display())),
    }
}

/// Parses the config text. Every error names the action and the key that is wrong.
pub fn parse(text: &str) -> Result<Config, String> {
    let root: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("actions.toml: {}", e.to_string().lines().next().unwrap_or("")))?;
    let mut config = Config::default();
    for (key, value) in &root {
        match key.as_str() {
            "actions" => {
                let table = value.as_table().ok_or("actions.toml: `actions` must be a table")?;
                for (name, body) in table {
                    if !valid_id(name) {
                        return Err(format!("actions.toml: action name `{name}` must be letters, digits, '-' or '_'"));
                    }
                    config.actions.insert(name.clone(), parse_action(name, body)?);
                }
            }
            "alerts" => config.alerts = parse_alerts(value)?,
            // Read by `rules.rs`, which keeps a bad rule to its own line.
            "rules" => {}
            // Read by `monk.rs` (`[monk] repos`), which keeps a bad value to its own line.
            "monk" => {}
            _ => return Err(format!("actions.toml: unknown key `{key}`")),
        }
    }
    Ok(config)
}

/// `[alerts]`: each key is a `--watch` event name, each value an argv list. The event goes to stdin, so no placeholder.
fn parse_alerts(value: &toml::Value) -> Result<BTreeMap<String, Vec<String>>, String> {
    let table = value.as_table().ok_or("actions.toml: `alerts` must be a table")?;
    let mut out = BTreeMap::new();
    for (event, body) in table {
        if !crate::watch::EVENTS.contains(&event.as_str()) {
            return Err(format!("actions.toml: [alerts] unknown event name `{event}`"));
        }
        let at = format!("actions.toml: [alerts] {event}");
        let items = body.as_array().ok_or_else(|| format!("{at} must be a list of strings"))?;
        let mut argv = Vec::new();
        for item in items {
            let s = item.as_str().ok_or_else(|| format!("{at} takes strings only"))?;
            if s.contains(['{', '}']) {
                return Err(format!("{at} has a placeholder: the event goes to stdin, not argv"));
            }
            argv.push(s.to_string());
        }
        if argv.first().is_none_or(|p| p.is_empty()) {
            return Err(format!("{at} is empty"));
        }
        out.insert(event.clone(), argv);
    }
    Ok(out)
}

fn parse_action(name: &str, body: &toml::Value) -> Result<Action, String> {
    let at = format!("actions.toml: [actions.{name}]");
    let table = body.as_table().ok_or_else(|| format!("{at} must be a table"))?;
    if let Some(k) = table.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!("{at} unknown key `{k}`"));
    }
    let items =
        table.get("command").and_then(|v| v.as_array()).ok_or_else(|| format!("{at} needs `command` as a list"))?;
    let mut argv = Vec::new();
    for item in items {
        argv.push(item.as_str().ok_or_else(|| format!("{at} `command` takes strings only"))?.to_string());
    }
    if argv.first().is_none_or(|p| p.is_empty()) {
        return Err(format!("{at} `command` is empty"));
    }
    // Syntax check only: the real values are checked when the action runs.
    substitute(&argv, &[("card", "x"), ("code", "x"), ("board", "x")]).map_err(|e| format!("{at} {e}"))?;
    let cost = match table.get("cost") {
        None => String::new(),
        Some(v) => v.as_str().ok_or_else(|| format!("{at} `cost` must be a string"))?.to_string(),
    };
    let typed = match table.get("confirm") {
        None => name == STOP,
        Some(v) if v.as_str() == Some(TYPED_CONFIRM) => true,
        Some(_) => return Err(format!("{at} `confirm` must be \"{TYPED_CONFIRM}\" or left out")),
    };
    let secs = match table.get("timeout_s") {
        None => DEFAULT_TIMEOUT_S,
        Some(v) => v
            .as_integer()
            .filter(|s| (1..=MAX_TIMEOUT_S).contains(s))
            .ok_or_else(|| format!("{at} `timeout_s` must be a whole number from 1 to {MAX_TIMEOUT_S}"))?,
    };
    let secs = u64::try_from(secs).unwrap_or(DEFAULT_TIMEOUT_S as u64);
    let states = match table.get("states") {
        None if name == STOP => STOP_STATES.iter().map(|s| s.to_string()).collect(),
        None => DEFAULT_STATES.iter().map(|s| s.to_string()).collect(),
        Some(v) => {
            let items = v.as_array().ok_or_else(|| format!("{at} `states` must be a list of strings"))?;
            let mut out = Vec::new();
            for item in items {
                let s = item
                    .as_str()
                    .filter(|s| valid_id(s))
                    .ok_or_else(|| format!("{at} `states` takes state names only"))?;
                out.push(s.to_string());
            }
            if out.is_empty() {
                return Err(format!("{at} `states` is empty"));
            }
            out
        }
    };
    Ok(Action { argv, cost, typed, timeout: Duration::from_secs(secs), states })
}

/// An id that may go into argv: letters, digits, '-' and '_' only, so no space, ';', '/' or '..'.
pub fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Replaces `{card}`, `{code}` and `{board}` in one argv element. Any other brace is an error.
fn substitute(arg_list: &[String], values: &[(&str, &str)]) -> Result<Vec<String>, String> {
    arg_list.iter().map(|arg| substitute_one(arg, values)).collect()
}

fn substitute_one(arg: &str, values: &[(&str, &str)]) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = arg;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        if rest.as_bytes()[i] == b'}' {
            return Err(format!("has a stray `}}` in {arg:?}"));
        }
        let end = rest[i..].find('}').ok_or_else(|| format!("has an unclosed `{{` in {arg:?}"))? + i;
        let name = &rest[i + 1..end];
        let value = values
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| *v)
            .ok_or_else(|| format!("has unknown placeholder {{{name}}}"))?;
        out.push_str(value);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Fills the argv template. Each value must be an id, or the whole run is refused.
pub fn fill(argv: &[String], values: &[(&str, &str)]) -> Result<Vec<String>, String> {
    for (name, value) in values {
        if !valid_id(value) {
            return Err(format!("{name} value {value:?} is not an id (letters, digits, '-' and '_' only)"));
        }
    }
    substitute(argv, values)
}

/// Runs argv with no shell, no stdin and no output shown. Kills the child at the timeout.
pub fn run(argv: &[String], timeout: Duration) -> Outcome {
    run_until(argv, timeout, &AtomicBool::new(false))
}

/// Like `run`, and also kills the child at once when `stop` is set (the app is quitting).
pub fn run_until(argv: &[String], timeout: Duration, stop: &AtomicBool) -> Outcome {
    run_with_input(argv, timeout, stop, None)
}

/// Runs argv with no shell. `input` (if any) is written to stdin, then stdin is closed. Output is discarded.
fn run_with_input(argv: &[String], timeout: Duration, stop: &AtomicBool, input: Option<&str>) -> Outcome {
    let spawned = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    // The clock starts before the write: a child that never reads stdin must not block past the timeout.
    let deadline = Instant::now() + timeout;
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        // A thread does the write. A full pipe blocks it, and the loop below kills the child at the deadline,
        // which ends the write with an error we ignore. Dropping the pipe closes stdin.
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Outcome::Exited(status.code()),
            Ok(None) if stop.load(Ordering::SeqCst) => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Stopped;
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Killed;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Failed(e.to_string());
            }
        }
    }
}

/// Fills, runs and logs one action. `values` must hold `card`, `code` and `board`.
pub fn execute(name: &str, action: &Action, values: &[(&str, &str)], log: &Path, now: i64) -> Outcome {
    execute_until(name, action, values, log, now, &AtomicBool::new(false))
}

/// Like `execute`, and stops the child when `stop` is set.
pub fn execute_until(
    name: &str,
    action: &Action,
    values: &[(&str, &str)],
    log: &Path,
    now: i64,
    stop: &AtomicBool,
) -> Outcome {
    let card = values.iter().find(|(k, _)| *k == "card").map_or("", |(_, v)| *v);
    let (argv, outcome) = match fill(&action.argv, values) {
        Ok(argv) => {
            let outcome = run_until(&argv, action.timeout, stop);
            (argv, outcome)
        }
        Err(e) => (action.argv.clone(), Outcome::Refused(e)),
    };
    let _ = append_log(log, &log_line(now, card, name, &argv, &outcome));
    outcome
}

/// Short result for the card row and the footer, e.g. `exit 0`. Never holds command output.
pub fn outcome_label(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Refused(_) => "refused".to_string(),
        Outcome::Exited(Some(code)) => format!("exit {code}"),
        Outcome::Exited(None) => "exit by signal".to_string(),
        Outcome::Killed => "timeout".to_string(),
        Outcome::Stopped => "stopped".to_string(),
        Outcome::Failed(_) => "failed to start".to_string(),
    }
}

/// One log line: time, card, action, argv, result. Control characters become '?'.
pub fn log_line(now: i64, card: &str, name: &str, argv: &[String], outcome: &Outcome) -> String {
    format!("{}\t{}\t{}\t{:?}\t{}\n", data::iso_utc(now), clean(card), clean(name), argv, clean(&result_text(outcome)))
}

/// The result as one short line, with no command output. Refusal and start errors give their message.
fn result_text(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Refused(e) => format!("refused: {e}"),
        Outcome::Exited(Some(code)) => format!("exit {code}"),
        Outcome::Exited(None) => "exit by signal".to_string(),
        Outcome::Killed => "timeout, killed".to_string(),
        Outcome::Stopped => "app quit, killed".to_string(),
        Outcome::Failed(e) => format!("failed to start: {e}"),
    }
}

/// Runs one alert: argv as configured (no placeholders, no shell), `line` on stdin, output discarded, killed at
/// `timeout`. Appends one log line with the event name, the result and the run time in ms. Never logs output.
pub fn run_alert_with(name: &str, argv: &[String], line: &str, log: &Path, now: i64, timeout: Duration) -> Outcome {
    let start = Instant::now();
    // One line on stdin, ending in a newline, as a line-reading command expects.
    let input = format!("{line}\n");
    let outcome = run_with_input(argv, timeout, &AtomicBool::new(false), Some(&input));
    let ms = start.elapsed().as_millis();
    let _ = append_log(
        log,
        &format!("{}\talert\t{}\t{}\t{ms} ms\n", data::iso_utc(now), clean(name), clean(&result_text(&outcome))),
    );
    outcome
}

/// Total time for all alerts of one `--watch` read. Alerts left when it is spent are skipped.
pub const ALERT_BUDGET: Duration = Duration::from_secs(DEFAULT_TIMEOUT_S as u64);

/// Runs the alerts of one read in order, one at a time. Each gets its timeout, cut to the time left in `budget`.
/// An alert that starts after the budget is spent is not run: it logs `skipped` with its event name.
/// `runs` holds (event name, argv, event line).
pub fn run_alerts(runs: &[(&str, &[String], &str)], log: &Path, now: i64, budget: Duration) {
    let start = Instant::now();
    let timeout = Duration::from_secs(DEFAULT_TIMEOUT_S as u64);
    for (name, argv, line) in runs {
        let left = budget.saturating_sub(start.elapsed());
        if left.is_zero() {
            let _ = append_log(log, &format!("{}\talert\t{}\tskipped\t0 ms\n", data::iso_utc(now), clean(name)));
            continue;
        }
        run_alert_with(name, argv, line, log, now, timeout.min(left));
    }
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

pub(crate) fn append_log(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

/// One action waiting for the user's answer on the confirm overlay.
#[derive(Debug)]
pub struct Pending {
    pub name: String,
    pub action: Action,
    pub card: String,
    pub code: String,
    pub board: String,
    typed: String,
}

impl Pending {
    pub fn new(name: &str, action: &Action, card: &str, code: &str, board: &str) -> Pending {
        Pending {
            name: name.to_string(),
            action: action.clone(),
            card: card.to_string(),
            code: code.to_string(),
            board: board.to_string(),
            typed: String::new(),
        }
    }

    fn values(&self) -> [(&str, &str); 3] {
        [("card", &self.card), ("code", &self.code), ("board", &self.board)]
    }

    /// The line the overlay shows: the exact argv and the cost note.
    pub fn confirm_line(&self) -> String {
        match fill(&self.action.argv, &self.values()) {
            Ok(argv) => {
                let cost = match self.action.cost.trim() {
                    "" => "not given",
                    c => c,
                };
                let mut line = format!("Run {} with argv {:?}. Cost: {}.", self.name, argv, cost);
                if self.action.typed {
                    line += &format!(" Type {} and press Enter.", self.code);
                } else {
                    line += " Enter runs, any other key cancels.";
                }
                line
            }
            Err(e) => format!("Refused: {e}"),
        }
    }

    /// Applies one key. Enter runs; for a typed confirm, Enter runs only once the code matches.
    pub fn press(&mut self, key: Key) -> Decision {
        if !self.action.typed {
            return if key == Key::Enter { Decision::Run } else { Decision::Cancel };
        }
        match key {
            Key::Char(c) => {
                self.typed.push(c);
                Decision::Wait
            }
            Key::Backspace => {
                self.typed.pop();
                Decision::Wait
            }
            Key::Enter if self.typed == self.code => Decision::Run,
            Key::Enter => Decision::Wait,
            Key::Other => Decision::Cancel,
        }
    }

    /// What the user has typed so far (typed confirm only).
    pub fn typed_text(&self) -> &str {
        &self.typed
    }

    /// Runs the action and logs it. Call only after `press` returned `Run`.
    pub fn run(&self, log: &Path, now: i64) -> Outcome {
        execute(&self.name, &self.action, &self.values(), log, now)
    }
}

/// A run on a background thread. The result arrives on `rx`. Dropping it stops the child and waits for the thread.
#[derive(Debug)]
pub struct Job {
    pub name: String,
    pub card: String,
    pub rx: mpsc::Receiver<Outcome>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Job {
    /// Starts the action on a thread. The caller keeps the UI loop running and polls `rx`.
    pub fn start(pending: Pending, log: PathBuf, now: i64) -> Job {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let (name, card) = (pending.name.clone(), pending.card.clone());
        let handle = thread::spawn(move || {
            let outcome = execute_until(&pending.name, &pending.action, &pending.values(), &log, now, &flag);
            let _ = tx.send(outcome);
        });
        Job { name, card, rx, stop, handle: Some(handle) }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod load_message_tests {
    use super::*;

    #[test]
    fn file_level_errors_are_left_to_rules() {
        let dir = std::env::temp_dir().join(format!("loopview-load-msg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dup = dir.join("dup.toml");
        std::fs::write(&dup, "[rules]\nwaiting_minutes = 1\nwaiting_minutes = 2\n").unwrap();
        assert!(file_level_error(&dup), "a duplicate key is not TOML");
        assert!(file_level_error(&dir.join("missing.toml")), "a read error is file-level");
        let bad_action = dir.join("bad.toml");
        std::fs::write(&bad_action, "[actions]\nbad.name = { command = [\"x\"] }\n").unwrap();
        assert!(!file_level_error(&bad_action), "an action error is printed by actions");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
