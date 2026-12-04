//! Reads Claude Code transcripts (`<dir>/*/*.jsonl`). Read only. Keeps counts, token numbers and tool names;
//! never prompt, code or error text.
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Read};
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
    /// Project cwd: the newest record `cwd`, else the decoded project dir name. Used to match processes; never shown.
    pub cwd: Option<String>,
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

/// Longer lines are skipped and counted as malformed, so one huge record cannot exhaust memory.
/// shortcut: 16 MiB per line bounds memory, a real record over that is skipped; raise it if usage is lost.
const MAX_LINE: u64 = 16 << 20;

/// Reads every `<dir>/*/*.jsonl`, line by line. A missing or unreadable dir gives an empty result, never an error.
/// Symlinks are skipped, so a link cannot pull in files from outside the transcript dir.
pub fn read_dir(dir: &Path) -> Ingest {
    let mut acc: BTreeMap<String, Acc> = BTreeMap::new();
    let mut out = Ingest::default();
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    files.sort();
    for path in files {
        let Ok(file) = std::fs::File::open(&path) else { continue };
        out.files += 1;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        // Claude Code names the project dir after its cwd with `/` as `-`.
        // shortcut: a `-` inside a dir name decodes as `/`; records with `cwd` avoid this.
        let project = path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().replace('-', "/"));
        out.malformed += read_lines(std::io::BufReader::new(file), &stem, project.as_deref(), &mut acc);
    }
    out.sessions = acc.into_values().map(finish).collect();
    // Newest first; None sorts last because Reverse(None) is the greatest.
    out.sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
    out
}

/// Reads one transcript. Returns the count of malformed lines. An I/O error ends this file and counts once.
fn read_lines(mut r: impl BufRead, stem: &str, project: Option<&str>, acc: &mut BTreeMap<String, Acc>) -> u64 {
    let mut bad = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        match r.by_ref().take(MAX_LINE + 1).read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => {
                bad += 1;
                break;
            }
        }
        if line.len() as u64 > MAX_LINE && line.last() != Some(&b'\n') {
            bad += 1;
            if skip_rest_of_line(&mut r).is_err() {
                bad += 1;
                break;
            }
            continue;
        }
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
        match v.get("cwd").and_then(Value::as_str) {
            Some(c) => a.s.cwd = Some(c.to_string()),
            None if a.s.cwd.is_none() => a.s.cwd = project.map(str::to_string),
            None => {}
        }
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

/// Drops the bytes up to and including the next newline, without holding them.
fn skip_rest_of_line(r: &mut impl BufRead) -> std::io::Result<()> {
    loop {
        let avail = r.fill_buf()?;
        if avail.is_empty() {
            return Ok(());
        }
        match avail.iter().position(|&b| b == b'\n') {
            Some(i) => {
                r.consume(i + 1);
                return Ok(());
            }
            None => {
                let n = avail.len();
                r.consume(n);
            }
        }
    }
}

fn finish(a: Acc) -> Session {
    let mut s = a.s;
    s.turns = a.usage.len() as u64;
    for [i, cr, cw, o] in a.usage.into_values() {
        let prompt = i.saturating_add(cr).saturating_add(cw);
        s.peak_prompt_tokens = s.peak_prompt_tokens.max(prompt);
        s.tokens_in = s.tokens_in.saturating_add(prompt);
        s.tokens_out = s.tokens_out.saturating_add(o);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Yields `data`, then an I/O error.
    struct Broken<'a>(&'a [u8]);
    impl Read for Broken<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                return Err(std::io::Error::other("disk gone"));
            }
            let n = buf.len().min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    const REC: &str =
        r#"{"type":"assistant","sessionId":"s1","requestId":"r1","message":{"model":"m","usage":{"input_tokens":1}}}"#;

    #[test]
    fn overlong_line_is_skipped_and_the_next_line_is_read() {
        let big = vec![b'x'; MAX_LINE as usize + 10];
        let mut data = big;
        data.extend_from_slice(
            format!(
                "
{REC}
"
            )
            .as_bytes(),
        );
        let mut acc = BTreeMap::new();
        assert_eq!(read_lines(std::io::Cursor::new(data), "s1", None, &mut acc), 1);
        assert_eq!(acc["s1"].s.model.as_deref(), Some("m"));
    }

    #[test]
    fn io_error_counts_once_and_ends_the_file() {
        let mut data = format!(
            "{REC}
"
        )
        .into_bytes();
        data.extend_from_slice(br#"{"type":"assistant""#);
        let mut acc = BTreeMap::new();
        let bad = read_lines(std::io::BufReader::new(Broken(&data)), "s1", None, &mut acc);
        assert_eq!(bad, 1);
        assert_eq!(acc["s1"].usage.len(), 1);
    }
}
