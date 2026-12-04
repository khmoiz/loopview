//! Reads Claude Code transcripts (`<dir>/*/*.jsonl`). Read only. Keeps counts, token numbers and tool names;
//! never prompt, code or error text.
use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// One transcript session. Usage is counted once per request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// The last model seen in the session.
    pub model: Option<String>,
    /// Model responses: one per requestId (else message.id), so a response split over records counts once.
    pub turns: u64,
    pub tool_calls: u64,
    pub tool_errors: u64,
    /// Tool name to call count.
    pub tools: BTreeMap<String, u64>,
    /// Max over requests of input plus cache read plus cache write.
    pub peak_prompt_tokens: u64,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// Epoch seconds of the newest record timestamp.
    pub last_record: Option<i64>,
    /// alive, stalled or gone; None when there is no process data (Windows).
    pub health: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ingest {
    /// Sorted by session id.
    pub sessions: Vec<Session>,
    pub files: u64,
    /// Lines that are not a JSON object. Skipped.
    pub malformed: u64,
}

pub fn default_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".claude/projects")
}

/// Per-session state while reading: usage per request key, max of each field over the request's records.
#[derive(Default)]
struct Acc {
    s: Session,
    usage: HashMap<String, [u64; 4]>,
}

/// Reads every `<dir>/*/*.jsonl`, line by line. A missing or unreadable dir gives an empty result, never an error.
pub fn read_dir(dir: &Path) -> Ingest {
    let mut acc: BTreeMap<String, Acc> = BTreeMap::new();
    let mut out = Ingest::default();
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl") && p.is_file())
        .collect();
    files.sort();
    for path in files {
        let Ok(file) = std::fs::File::open(&path) else { continue };
        out.files += 1;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        out.malformed += read_lines(std::io::BufReader::new(file), &stem, &mut acc);
    }
    out.sessions = acc.into_values().map(finish).collect();
    out
}

/// Reads one transcript. Returns the count of malformed lines.
fn read_lines(r: impl BufRead, stem: &str, acc: &mut BTreeMap<String, Acc>) -> u64 {
    let mut bad = 0;
    for line in r.split(b'\n') {
        let Ok(line) = line else {
            bad += 1;
            continue;
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Some(v) = serde_json::from_slice::<Value>(&line).ok().filter(Value::is_object) else {
            bad += 1;
            continue;
        };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        if !matches!(kind, "user" | "assistant" | "system") {
            continue;
        }
        let msg = v.get("message");
        let model = msg.and_then(|m| m.get("model")).and_then(Value::as_str);
        if model == Some("<synthetic>") {
            continue;
        }
        let id = v.get("sessionId").and_then(Value::as_str).unwrap_or(stem).to_string();
        let a = acc.entry(id.clone()).or_default();
        a.s.id = id;
        if let Some(t) = v.get("timestamp").and_then(Value::as_str).and_then(crate::data::parse_iso) {
            a.s.last_record = a.s.last_record.max(Some(t));
        }
        let blocks = msg.and_then(|m| m.get("content")).and_then(Value::as_array).into_iter().flatten();
        for b in blocks {
            match b.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    a.s.tool_calls += 1;
                    let name = b.get("name").and_then(Value::as_str).unwrap_or("?");
                    *a.s.tools.entry(name.to_string()).or_default() += 1;
                }
                Some("tool_result") if b.get("is_error").and_then(Value::as_bool) == Some(true) => a.s.tool_errors += 1,
                _ => {}
            }
        }
        if kind != "assistant" {
            continue;
        }
        if let Some(m) = model {
            a.s.model = Some(m.to_string());
        }
        let key = v
            .get("requestId")
            .and_then(Value::as_str)
            .or_else(|| msg.and_then(|m| m.get("id")).and_then(Value::as_str))
            .map_or_else(|| format!("line-{}", a.usage.len()), str::to_string);
        let u = msg.and_then(|m| m.get("usage"));
        let get = |k: &str| u.and_then(|u| u.get(k)).and_then(Value::as_u64).unwrap_or(0);
        let now = [
            get("input_tokens"),
            get("cache_read_input_tokens"),
            get("cache_creation_input_tokens"),
            get("output_tokens"),
        ];
        let seen = a.usage.entry(key).or_default();
        for (s, n) in seen.iter_mut().zip(now) {
            *s = (*s).max(n);
        }
    }
    bad
}

fn finish(a: Acc) -> Session {
    let mut s = a.s;
    s.turns = a.usage.len() as u64;
    for [i, cr, cw, o] in a.usage.into_values() {
        s.peak_prompt_tokens = s.peak_prompt_tokens.max(i + cr + cw);
        s.tokens_in += i + cr + cw;
        s.tokens_out += o;
    }
    s
}
