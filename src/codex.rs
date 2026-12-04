//! Reads Codex CLI transcripts (`<dir>/**/*.jsonl`, one session per file) into the shared session model.
//! Read only. Keeps counts, token numbers and tool names; never prompt, code or command text.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use crate::claude::{for_each_object, Ingest, Request, Session, Source};
use crate::ratelimit::{self, RateLimits};

/// The key of this source's rate-limit snapshot in `Ingest::rate_limits` and the JSON output.
pub const SOURCE: &str = "codex";

pub fn default_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".codex/sessions")
}

/// `YYYY/MM/DD` is three levels; one more allows a little slack.
const MAX_DEPTH: u32 = 4;
/// Open tool calls kept per session to name a failed command by its call_id. Past this the map starts over.
const OPEN_MAX: usize = 256;

/// Collects `*.jsonl` files under `dir`. Symlinks are skipped, so a link cannot pull in files from outside.
fn files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() && depth < MAX_DEPTH {
            files(&p, depth + 1, out);
        } else if t.is_file() && p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

/// Reads every transcript under `dir`. A missing or unreadable dir gives an empty result, never an error.
pub fn read_dir(dir: &Path) -> Ingest {
    let mut paths = Vec::new();
    files(dir, 0, &mut paths);
    paths.sort();
    let mut out = Ingest::default();
    // The newest rate-limit snapshot over all files: one per source.
    let mut newest: Option<RateLimits> = None;
    for path in paths {
        let Ok(file) = std::fs::File::open(&path) else { continue };
        out.files += 1;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let (s, bad, rate) = parse_file(std::io::BufReader::new(file), &stem);
        out.malformed += bad;
        if let Some(r) = rate {
            if newest.as_ref().is_none_or(|n| n.time <= r.time) {
                newest = Some(r);
            }
        }
        if s.turns > 0 || s.tool_calls > 0 {
            out.sessions.push(s);
        }
    }
    if let Some(r) = newest {
        out.rate_limits.insert(SOURCE.to_string(), r);
    }
    out.sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
    out
}

/// Reads one transcript into one session. Returns it and the count of malformed lines.
pub fn read_file(r: impl std::io::BufRead, stem: &str) -> (Session, u64) {
    let (s, bad, _) = parse_file(r, stem);
    (s, bad)
}

/// As `read_file`, and the newest `rate_limits` snapshot in the transcript (None when it has none).
fn parse_file(r: impl std::io::BufRead, stem: &str) -> (Session, u64, Option<RateLimits>) {
    let mut s = Session { id: stem.to_string(), source: Source::Codex, ..Default::default() };
    let mut has_id = false;
    let mut seen: HashSet<String> = HashSet::new();
    // Tool calls and errors since the last usage record belong to the next request.
    let mut pending: (Vec<Arc<str>>, bool) = (Vec::new(), false);
    let mut rate: Option<RateLimits> = None;
    let mut streak = crate::claude::Streak::default();
    // The name of the newest tool call: the fallback when a command result matches no call_id.
    let mut last_tool: Arc<str> = Arc::from("?");
    let mut last_id = String::new();
    // Open calls: call_id to tool name and "a command under it failed". Small: cleared past OPEN_MAX.
    let mut open: HashMap<String, (Arc<str>, bool)> = HashMap::new();
    let bad = for_each_object(r, |v| {
        let p = v.get("payload");
        let get = |k: &str| p.and_then(|p| p.get(k));
        let text = |k: &str| get(k).and_then(Value::as_str);
        let time = v.get("timestamp").and_then(Value::as_str).and_then(crate::data::parse_iso);
        if let Some(t) = time {
            s.last_record = s.last_record.max(Some(t));
            s.first_record = Some(s.first_record.map_or(t, |f| f.min(t)));
        }
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            // A subagent file can hold its parent's meta too; the first one is this session.
            "session_meta" if !has_id => {
                if let Some(id) = text("id") {
                    (s.id, has_id) = (id.to_string(), true);
                }
                if let Some(c) = text("cwd") {
                    s.cwd = Some(c.to_string());
                }
                // A spawned subagent names the thread that started it.
                let spawn = get("source").and_then(|x| x.get("subagent")).and_then(|x| x.get("thread_spawn"));
                if let Some(p) = spawn.and_then(|x| x.get("parent_thread_id")).and_then(Value::as_str) {
                    s.parent_id = Some(p.to_string());
                }
            }
            "turn_context" => {
                if let Some(m) = text("model") {
                    s.model = Some(m.to_string());
                }
                if let Some(c) = text("cwd") {
                    s.cwd = Some(c.to_string());
                }
            }
            "response_item" if matches!(text("type"), Some("function_call" | "custom_tool_call")) => {
                let name = text("name").unwrap_or("?");
                s.tool_calls += 1;
                *s.tools.entry(name.to_string()).or_default() += 1;
                last_tool = Arc::from(name);
                last_id = text("call_id").unwrap_or("").to_string();
                if open.len() >= OPEN_MAX {
                    open.clear();
                }
                open.insert(last_id.clone(), (last_tool.clone(), false));
                if !pending.0.iter().any(|t| &**t == name) {
                    pending.0.push(last_tool.clone());
                }
            }
            // A tool output carries no failure flag: it ends the run unless a command under that call failed.
            "response_item" if text("type").is_some_and(|t| t.ends_with("_call_output")) => {
                if let Some((_, false)) = text("call_id").and_then(|id| open.remove(id)) {
                    streak.ok();
                }
            }
            "event_msg" if text("type") == Some("item_completed") => {
                let item = get("item");
                let is_cmd = item.and_then(|i| i.get("type")).and_then(Value::as_str) == Some("CommandExecution");
                let code = item.and_then(|i| i.get("exit_code")).and_then(Value::as_i64);
                if is_cmd && code.is_some_and(|c| c != 0) {
                    s.tool_errors += 1;
                    pending.1 = true;
                    // Name the call by its id; the newest call only when no id matches.
                    let id = item.and_then(|i| i.get("id")).and_then(Value::as_str).filter(|id| open.contains_key(*id));
                    let id = id.map_or_else(|| last_id.clone(), str::to_string);
                    let name = match open.get_mut(&id) {
                        Some((n, failed)) => {
                            *failed = true;
                            n.clone()
                        }
                        None => last_tool.clone(),
                    };
                    // The request this call belongs to is pushed at the next usage record.
                    streak.fail(&name, Some(s.requests.len()));
                } else if is_cmd && code.is_some() {
                    // A command that succeeds next to a failed one in the same call does not end the run.
                    let id = item.and_then(|i| i.get("id")).and_then(Value::as_str).filter(|id| open.contains_key(*id));
                    let id = id.map_or_else(|| last_id.clone(), str::to_string);
                    if !open.get(&id).is_some_and(|(_, failed)| *failed) {
                        streak.ok();
                    }
                }
            }
            // `token_count` carries the account's limit windows (`payload.rate_limits`). Only the newest is kept.
            "event_msg" if text("type") == Some("token_count") => {
                let snap = get("rate_limits").and_then(|r| time.and_then(|t| ratelimit::from_payload(r, t)));
                if let (Some(snap), Some(t)) = (snap, time) {
                    if rate.as_ref().is_none_or(|old| old.time <= t) {
                        rate = Some(snap);
                    }
                }
            }
            // One record per response; cumulative totals in `token_count` events repeat this, so they are not counted.
            "token_usage_record" => {
                let Some(id) = text("response_id") else { return };
                if !seen.insert(id.to_string()) {
                    return;
                }
                let u = get("usage");
                let n = |k: &str| u.and_then(|u| u.get(k)).and_then(Value::as_u64).unwrap_or(0);
                // input_tokens already holds cached input; adding cached_input_tokens would count it twice.
                let (prompt, output) = (n("input_tokens"), n("output_tokens"));
                let model = s.model.as_deref().map(|m| match s.requests.last().and_then(|r| r.model.clone()) {
                    Some(last) if &*last == m => last,
                    _ => Arc::from(m),
                });
                let (tools, error) = std::mem::take(&mut pending);
                s.requests.push(Request { time, model, prompt, output, tools, error, repeat: false });
                s.turns += 1;
                s.peak_prompt_tokens = s.peak_prompt_tokens.max(prompt);
                s.tokens_in = s.tokens_in.saturating_add(prompt);
                s.tokens_out = s.tokens_out.saturating_add(output);
            }
            _ => {}
        }
    });
    // Tool calls after the last usage record (a cut-off session) go to the last request.
    if let Some(r) = s.requests.last_mut() {
        for t in pending.0 {
            if !r.tools.contains(&t) {
                r.tools.push(t);
            }
        }
        r.error |= pending.1;
    }
    streak.apply(&mut s);
    s.requests.shrink_to_fit();
    (s, bad, rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Invented `token_count` records: the newest by record time wins, even when it is not the last line.
    #[test]
    fn newest_rate_limit_snapshot_wins_by_record_time() {
        let line = |ts: &str, used: f64| {
            format!(
                r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"plan_type":"plus","rate_limit_reached_type":null,"primary":{{"used_percent":{used},"window_minutes":300,"resets_at":1764862800}},"secondary":null}}}}}}"#
            )
        };
        let text = [
            line("2026-12-04T10:00:00Z", 10.0),
            line("2026-12-04T11:00:00Z", 20.0),
            line("2026-12-04T10:30:00Z", 15.0),
            r#"{"timestamp":"2026-12-04T11:30:00Z","type":"event_msg","payload":{"type":"token_count"}}"#.to_string(),
        ]
        .join("\n");
        let (_, _, rate) = parse_file(std::io::Cursor::new(text), "demo");
        let rate = rate.expect("a snapshot");
        assert_eq!(rate.time, crate::data::parse_iso("2026-12-04T11:00:00Z").expect("iso"));
        assert_eq!(rate.primary.map(|w| w.used_percent), Some(20.0));
    }
}
