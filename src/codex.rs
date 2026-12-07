//! Reads Codex CLI transcripts (`<dir>/**/*.jsonl`, one session per file) into the shared session model.
//! Read only. Keeps counts, token numbers and tool names; never prompt, code or command text.
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use std::borrow::Cow;

use serde::Deserialize;
use serde_json::Value;

use crate::claude::{for_each_object, sum_known, Ingest, Line, Request, Session, Source};
use crate::lax::{Lax, Obj};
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
pub fn files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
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
    Cache::default().refresh(dir)
}

/// The parsed result per file, kept between reads by `--watch` and `--mcp`: (size, mtime, session, bad, rates).
/// shortcut: a changed Codex file is parsed again whole (one session per file, so one file); resume from an
/// offset like `claude::Cache` if Codex transcripts get large.
#[derive(Default)]
pub struct Cache {
    files: std::collections::BTreeMap<PathBuf, FileState>,
    /// The index file's (size, mtime) and its thread names, read again only when the file changed.
    index: Option<(IndexKey, HashMap<String, String>)>,
}

/// The index file's size and mtime: the key that says it changed.
type IndexKey = (u64, Option<std::time::SystemTime>);

/// Codex's thread-name index, next to the `sessions` folder: one JSON object per line.
const INDEX: &str = "session_index.jsonl";

/// The thread name per session id. The newest line per id wins (file order); a blank name is skipped.
/// A missing or unreadable file gives an empty map.
pub fn read_index(path: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let Ok(bytes) = std::fs::read(path) else { return names };
    for line in bytes.split(|b| *b == b'\n') {
        // A line that is not UTF-8 is skipped alone: the other lines still give their names.
        let Ok(text) = std::str::from_utf8(line) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(text) else { continue };
        let (Some(id), Some(name)) =
            (v.get("id").and_then(Value::as_str), v.get("thread_name").and_then(Value::as_str))
        else {
            continue;
        };
        match crate::claude::title_text(name) {
            Some(t) => names.insert(id.to_string(), t),
            None => continue,
        };
    }
    names
}

impl Cache {
    /// The thread names for the index beside `dir` (`<codex home>/session_index.jsonl`), read again only on change.
    fn thread_names(&mut self, dir: &Path) -> HashMap<String, String> {
        let path = dir.parent().unwrap_or(dir).join(INDEX);
        let Ok(meta) = std::fs::metadata(&path) else {
            self.index = None;
            return HashMap::new();
        };
        let key = (meta.len(), meta.modified().ok());
        if let Some((k, names)) = &self.index {
            if *k == key {
                return names.clone();
            }
        }
        let names = read_index(&path);
        self.index = Some((key, names.clone()));
        names
    }
}

/// (size, mtime, file identity, session, bad lines, every rate-limit snapshot in file order).
type FileState = (u64, Option<std::time::SystemTime>, Option<(u64, u64)>, Session, u64, Vec<RateLimits>);

impl Cache {
    /// Parses the files that changed under `dir` since the last call; same result as a full `read_dir`.
    pub fn refresh(&mut self, dir: &Path) -> Ingest {
        self.refresh_with(dir, crate::par::threads())
    }

    /// `refresh` on at most `threads` threads. Tests use it to compare 1 thread with N.
    #[doc(hidden)]
    pub fn refresh_with(&mut self, dir: &Path, threads: usize) -> Ingest {
        let mut paths = Vec::new();
        files(dir, 0, &mut paths);
        paths.sort();
        let mut out = Ingest::default();
        let names = self.thread_names(dir);
        // The newest rate-limit snapshot over all files: one per source.
        let mut newest: Option<RateLimits> = None;
        // Every snapshot of every file: the burn rate needs the oldest one of each window.
        let mut history: Vec<RateLimits> = Vec::new();
        // Per-file parse on a few threads: old state in, new state out, no shared state touched (see `par`).
        // Work across files (the newest rate limits) runs after the merge.
        let jobs: Vec<_> = paths
            .into_iter()
            .map(|p| {
                let old = self.files.remove(&p);
                (p, old)
            })
            .collect();
        let done = crate::par::par_map(jobs, threads, |(path, old)| {
            let Ok(file) = std::fs::File::open(&path) else { return None };
            let meta = file.metadata().ok();
            let (len, mtime) = meta.as_ref().map_or((0, None), |m| (m.len(), m.modified().ok()));
            let id = meta.as_ref().and_then(crate::claude::file_id);
            let st = match old {
                // A replaced file (new inode) parses again even with the same size and mtime.
                Some(f) if f.0 == len && f.1 == mtime && f.2 == id => f,
                _ => {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let (s, bad, rate) = parse_file(std::io::BufReader::new(file.take(len)), &stem);
                    (len, mtime, id, s, bad, rate)
                }
            };
            Some((path, st))
        });
        let seen: std::collections::BTreeMap<_, _> = done.into_iter().flatten().collect();
        out.files = seen.len() as u64;
        self.files = seen;
        for (_, _, _, s, bad, rate) in self.files.values() {
            out.malformed += bad;
            for r in rate {
                if newest.as_ref().is_none_or(|n| n.time <= r.time) {
                    newest = Some(r.clone());
                }
                history.push(r.clone());
            }
            // A session that stopped at a usage limit before any token count is still a session.
            if s.turns > 0 || s.tool_calls > 0 || s.limit_stop.is_some() {
                let mut s = s.clone();
                s.title = names.get(&s.id).cloned();
                out.sessions.push(s);
            }
        }
        if let Some(mut r) = newest {
            ratelimit::with_prior(&mut r, &history);
            ratelimit::with_gate(&mut r, &history);
            ratelimit::tag(&mut r, "openai", "codex");
            out.rate_limits.insert(SOURCE.to_string(), r);
        }
        out.sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
        out
    }
}

/// The fields `parse_file` reads from one Codex line. serde skips every other field.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Rec<'a> {
    #[serde(rename = "type", borrow)]
    kind: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    timestamp: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    payload: Lax<Obj<Payload<'a>>>,
}

impl Line for Rec<'_> {
    type Of<'a> = Rec<'a>;
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Payload<'a> {
    #[serde(rename = "type", borrow)]
    kind: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    id: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    cwd: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    model: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    name: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    call_id: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    response_id: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    source: Lax<Obj<Src<'a>>>,
    #[serde(borrow)]
    item: Lax<Obj<Item<'a>>>,
    usage: Lax<Obj<Usage>>,
    info: Lax<Obj<Info>>,
    /// `task_complete` carries the error of a turn that stopped (`codex_error_info`).
    #[serde(borrow)]
    error: Lax<Obj<ErrInfo<'a>>>,
    /// Kept whole (any JSON type, `null` too) for `ratelimit::from_payload`. Small, and only on `token_count`.
    #[serde(deserialize_with = "any_value")]
    rate_limits: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ErrInfo<'a> {
    #[serde(borrow)]
    codex_error_info: Lax<Cow<'a, str>>,
}

fn any_value<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Src<'a> {
    #[serde(borrow)]
    subagent: Lax<Obj<Sub<'a>>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Sub<'a> {
    #[serde(borrow)]
    thread_spawn: Lax<Obj<Spawn<'a>>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Spawn<'a> {
    #[serde(borrow)]
    parent_thread_id: Lax<Cow<'a, str>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Item<'a> {
    #[serde(rename = "type", borrow)]
    kind: Lax<Cow<'a, str>>,
    exit_code: Lax<i64>,
    #[serde(borrow)]
    id: Lax<Cow<'a, str>>,
}

/// The `token_count` event's running total: Codex's own count of the thread so far.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Info {
    total_token_usage: Lax<Obj<Usage>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Usage {
    input_tokens: Lax<u64>,
    /// Part of `input_tokens` (the cache read). Not added to the total again.
    cached_input_tokens: Lax<u64>,
    output_tokens: Lax<u64>,
}

/// Reads one transcript into one session. Returns it and the count of malformed lines.
pub fn read_file(r: impl std::io::BufRead, stem: &str) -> (Session, u64) {
    let (s, bad, _) = parse_file(r, stem);
    (s, bad)
}

/// As `read_file`, and every `rate_limits` snapshot in the transcript, in file order (empty when it has none).
fn parse_file(r: impl std::io::BufRead, stem: &str) -> (Session, u64, Vec<RateLimits>) {
    let mut s = Session {
        id: stem.to_string(),
        source: Source::Codex,
        peak_prompt_tokens: Some(0),
        tool_errors: Some(0),
        ..Default::default()
    };
    let mut has_id = false;
    let mut seen: HashSet<String> = HashSet::new();
    // Tool calls and errors since the last usage record belong to the next request.
    let mut pending: (Vec<Arc<str>>, bool) = (Vec::new(), false);
    let mut rates: Vec<RateLimits> = Vec::new();
    let mut streak = crate::claude::Streak::default();
    // The name of the newest tool call: the fallback when a command result matches no call_id.
    let mut last_tool: Arc<str> = Arc::from("?");
    let mut last_id = String::new();
    // Open calls: call_id to tool name and "a command under it failed". Small: cleared past OPEN_MAX.
    let mut open: HashMap<String, (Arc<str>, bool)> = HashMap::new();
    // The newest running total (input, cached input, output). It replaces the per-response sums at the end.
    let mut total: Option<(u64, Option<u64>, u64)> = None;
    // Responses after the newest total: Codex has not written their total yet, so they add on top of it.
    let mut tail: (u64, Option<u64>, u64) = (0, None, 0);
    // Responses at a compaction: Codex's running total never includes them, so they add on top of it.
    let mut compaction: (u64, Option<u64>, u64) = (0, None, 0);
    // The count of responses in the tail.
    let mut tail_n = 0u64;
    let bad = for_each_object::<Rec>(r, |v| {
        let p = v.payload.get();
        // A text field of the payload; None when it or the payload is missing or not text.
        macro_rules! text {
            ($f:ident) => {
                p.and_then(|p| p.$f.str())
            };
        }
        let time = v.timestamp.str().and_then(crate::data::parse_iso);
        if let Some(t) = time {
            s.last_record = s.last_record.max(Some(t));
            s.first_record = Some(s.first_record.map_or(t, |f| f.min(t)));
        }
        // A turn start or a user/assistant message is a normal turn: it ends an open limit stop.
        let turn = match v.kind.str().unwrap_or("") {
            "turn_context" => true,
            "event_msg" => text!(kind) == Some("task_started"),
            "response_item" => text!(kind) == Some("message"),
            _ => false,
        };
        if let Some(t) = time.filter(|_| turn) {
            s.last_turn = s.last_turn.max(Some(t));
        }
        match v.kind.str().unwrap_or("") {
            // A subagent file can hold its parent's meta too; the first one is this session.
            "session_meta" if !has_id => {
                if let Some(id) = text!(id) {
                    (s.id, has_id) = (id.to_string(), true);
                }
                if let Some(c) = text!(cwd) {
                    s.cwd = Some(c.to_string());
                }
                // A spawned subagent names the thread that started it.
                let spawn =
                    p.and_then(|p| p.source.get()).and_then(|x| x.subagent.get()).and_then(|x| x.thread_spawn.get());
                if let Some(p) = spawn.and_then(|x| x.parent_thread_id.str()) {
                    s.parent_id = Some(p.to_string());
                }
            }
            "turn_context" => {
                if let Some(m) = text!(model) {
                    s.model = Some(m.to_string());
                }
                if let Some(c) = text!(cwd) {
                    s.cwd = Some(c.to_string());
                }
            }
            "response_item" if matches!(text!(kind), Some("function_call" | "custom_tool_call")) => {
                let name = text!(name).unwrap_or("?");
                s.tool_calls += 1;
                *s.tools.entry(name.to_string()).or_default() += 1;
                last_tool = Arc::from(name);
                last_id = text!(call_id).unwrap_or("").to_string();
                if open.len() >= OPEN_MAX {
                    open.clear();
                }
                open.insert(last_id.clone(), (last_tool.clone(), false));
                if !pending.0.iter().any(|t| &**t == name) {
                    pending.0.push(last_tool.clone());
                }
            }
            // A tool output carries no failure flag: it ends the run unless a command under that call failed.
            "response_item" if text!(kind).is_some_and(|t| t.ends_with("_call_output")) => {
                if let Some((_, false)) = text!(call_id).and_then(|id| open.remove(id)) {
                    streak.ok();
                }
            }
            // A turn that ends with a usage limit is a limit stop. Its error text is never read: only the kind.
            "event_msg" if text!(kind) == Some("task_complete") => {
                let code = p.and_then(|p| p.error.get()).and_then(|e| e.codex_error_info.str());
                match (code, time) {
                    (Some("usage_limit_exceeded"), Some(t)) if s.limit_stop.is_none_or(|(old, _)| t >= old) => {
                        s.limit_stop = Some((t, "usage_limit"));
                    }
                    (None, Some(t)) => s.last_turn = s.last_turn.max(Some(t)),
                    _ => {}
                }
            }
            "event_msg" if text!(kind) == Some("item_completed") => {
                let item = p.and_then(|p| p.item.get());
                let is_cmd = item.and_then(|i| i.kind.str()) == Some("CommandExecution");
                let code = item.and_then(|i| i.exit_code.0);
                if is_cmd && code.is_some_and(|c| c != 0) {
                    s.tool_errors = Some(s.tool_errors.unwrap_or(0) + 1);
                    pending.1 = true;
                    // Name the call by its id; the newest call only when no id matches.
                    let id = item.and_then(|i| i.id.str()).filter(|id| open.contains_key(*id));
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
                    let id = item.and_then(|i| i.id.str()).filter(|id| open.contains_key(*id));
                    let id = id.map_or_else(|| last_id.clone(), str::to_string);
                    if !open.get(&id).is_some_and(|(_, failed)| *failed) {
                        streak.ok();
                    }
                }
            }
            // `token_count` carries the account's limit windows (`payload.rate_limits`). Every snapshot is kept.
            "event_msg" if text!(kind) == Some("token_count") => {
                if let Some(tu) = p.and_then(|p| p.info.get()).and_then(|i| i.total_token_usage.get()) {
                    // A total needs both counts: a partial one is not Codex's running total.
                    if let (Some(input), Some(output)) = (tu.input_tokens.0, tu.output_tokens.0) {
                        total = Some((input, tu.cached_input_tokens.0, output));
                        tail = (0, None, 0);
                        tail_n = 0;
                    }
                }
                let snap = p
                    .and_then(|p| p.rate_limits.as_ref())
                    .and_then(|r| time.and_then(|t| ratelimit::from_payload(r, t)));
                if let Some(snap) = snap {
                    rates.push(snap);
                }
            }
            // Codex writes the compaction response before this record. The responses since the newest running total
            // are that call: no later running total includes them, so they move out of the tail and add on top.
            "compacted" => {
                compaction.0 = compaction.0.saturating_add(tail.0);
                compaction.1 = sum_known(compaction.1, tail.1);
                compaction.2 = compaction.2.saturating_add(tail.2);
                tail = (0, None, 0);
                s.compaction_calls += tail_n;
                tail_n = 0;
            }
            // One record per response; cumulative totals in `token_count` events repeat this, so they are not counted.
            "token_usage_record" => {
                let Some(id) = text!(response_id) else { return };
                if !seen.insert(id.to_string()) {
                    return;
                }
                let u = p.and_then(|p| p.usage.get());
                let n = |k: fn(&Usage) -> &Lax<u64>| u.and_then(|u| k(u).0);
                let (input, output) = (n(|u| &u.input_tokens), n(|u| &u.output_tokens));
                // input_tokens already holds cached input. The cache read is split out of it, so the parts sum to
                // input_tokens and tokens_in stays the same count. Without an input count, no split is made.
                let (fresh, cache_read) = match input {
                    Some(i) => {
                        let c = n(|u| &u.cached_input_tokens).map(|c| c.min(i));
                        (Some(i - c.unwrap_or(0)), c)
                    }
                    None => (None, None),
                };
                let prompt = input.unwrap_or(0);
                let output_n = output.unwrap_or(0);
                let model = s.model.as_deref().map(|m| match s.requests.last().and_then(|r| r.model.clone()) {
                    Some(last) if &*last == m => last,
                    _ => Arc::from(m),
                });
                let (tools, error) = std::mem::take(&mut pending);
                tail.0 = tail.0.saturating_add(prompt);
                tail.1 = sum_known(tail.1, cache_read);
                tail.2 = tail.2.saturating_add(output_n);
                tail_n += 1;
                s.requests.push(Request {
                    time,
                    model,
                    prompt,
                    output: output_n,
                    tools,
                    error,
                    repeat: false,
                    input_tokens: fresh,
                    cache_read_tokens: cache_read,
                    // Codex records no cache write.
                    cache_write_tokens: None,
                });
                s.turns += 1;
                s.peak_prompt_tokens = Some(s.peak_prompt_tokens.unwrap_or(0).max(prompt));
                s.tokens_in = s.tokens_in.saturating_add(prompt);
                s.tokens_out = s.tokens_out.saturating_add(output_n);
                s.input_tokens = sum_known(s.input_tokens, fresh);
                s.cache_read_tokens = sum_known(s.cache_read_tokens, cache_read);
                s.output_tokens = sum_known(s.output_tokens, output);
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
    // Codex's running total is the thread's count, plus the responses at a compaction (in any position: no running
    // total includes them) and the responses after its newest record. The per-response sums miss history before a
    // compaction.
    if let Some((input, cached, output)) = total {
        let cached = cached.map(|c| c.min(input));
        let (tail_in, tail_cache, tail_out) = tail;
        let (cmp_in, cmp_cache, cmp_out) = compaction;
        let tokens_in = input + tail_in + cmp_in;
        let cache_read = sum_known(sum_known(cached, tail_cache), cmp_cache);
        let tokens_out = output + tail_out + cmp_out;
        (s.tokens_in, s.tokens_out) = (tokens_in, tokens_out);
        s.input_tokens = Some(tokens_in - cache_read.unwrap_or(0));
        (s.cache_read_tokens, s.output_tokens) = (cache_read, Some(tokens_out));
    }
    streak.apply(&mut s);
    s.requests.shrink_to_fit();
    // The model-prefix table gives the provider (no billing record in a transcript). Unknown models stay None.
    s.provider = crate::hermes::provider_for(None, s.model.as_deref());
    (s, bad, rates)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Invented lines with unknown fields, a missing payload and a wrong-typed exit code: none is malformed.
    #[test]
    fn typed_read_skips_unknown_fields() {
        let text = [
            r#"{"type":"session_meta","new":[1,{"a":"b"}],"payload":{"id":"c1","cwd":"/w","source":{"subagent":{"thread_spawn":{"parent_thread_id":"p1","depth":1}}}}}"#,
            r#"{"type":"turn_context"}"#,
            r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"k1","arguments":"{\"x\":1}"}}"#,
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"k1","exit_code":"2"}}}"#,
            r#"{"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":9,"output_tokens":4,"extra":1}}}"#,
        ]
        .join("\n");
        let (s, bad) = read_file(std::io::Cursor::new(text), "demo");
        assert_eq!(bad, 0);
        assert_eq!((s.id.as_str(), s.parent_id.as_deref(), s.cwd.as_deref()), ("c1", Some("p1"), Some("/w")));
        assert_eq!((s.tool_calls, s.tool_errors, s.turns, s.tokens_in, s.tokens_out), (1, Some(0), 1, 9, 4));
    }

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
        let (_, _, rates) = parse_file(std::io::Cursor::new(text), "demo");
        assert_eq!(rates.len(), 3, "every snapshot is kept, in file order");
        let rate = rates.iter().max_by_key(|r| r.time).expect("a snapshot");
        assert_eq!(rate.time, crate::data::parse_iso("2026-12-04T11:00:00Z").expect("iso"));
        assert_eq!(rate.primary.as_ref().map(|w| w.used_percent), Some(20.0));
    }

    /// Per-response kinds sum to the session kinds when no running total is written. The cache write is null.
    #[test]
    fn response_kinds_sum_to_the_session_kinds() {
        let text = [
            r#"{"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":9,"cached_input_tokens":4,"output_tokens":4}}}"#,
            r#"{"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":20,"cached_input_tokens":0,"output_tokens":6}}}"#,
        ]
        .join("\n");
        let (s, _) = read_file(std::io::Cursor::new(text), "demo");
        assert_eq!(s.requests.len(), 2);
        let r = &s.requests[0];
        assert_eq!((r.prompt, r.input_tokens, r.cache_read_tokens, r.cache_write_tokens), (9, Some(5), Some(4), None));
        assert_eq!((s.input_tokens, s.cache_read_tokens, s.cache_write_tokens), (Some(25), Some(4), None));
    }
}
