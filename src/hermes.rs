//! Reads Hermes sessions from its state DB (`~/.hermes/state.db`) through the sqlite3 command. Read only: the db
//! opens with `mode=ro`, and the query selects ids, numbers, timestamps, the provider, the model and the title (`display_name`). No other text column.
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::claude::{Ingest, Session, Source};

pub fn default_db() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".hermes/state.db")
}

/// One row per session. Tokens come from `session_model_usage` (summed per session), never from the session's
/// own totals, so a subagent's counts are not added to its parent. Prompt is input plus cache read plus cache write;
/// the four kinds are also selected on their own (`fresh`, `cache_read`, `cache_write`, `output_tokens`, NULL without usage rows).
/// Hermes `display_name` is the one text column read: the session title, nothing else from the text.
const QUERY: &str = "SELECT s.id AS id, s.parent_session_id AS parent, s.started_at AS started, s.ended_at AS ended, \
s.model AS model, s.billing_provider AS provider, s.tool_call_count AS tools, s.display_name AS title, \
COALESCE(SUM(u.input_tokens + u.cache_read_tokens + u.cache_write_tokens), 0) AS prompt, \
COALESCE(SUM(u.output_tokens), 0) AS output, \
SUM(u.input_tokens) AS fresh, SUM(u.cache_read_tokens) AS cache_read, SUM(u.cache_write_tokens) AS cache_write, \
SUM(u.output_tokens) AS output_tokens \
FROM sessions s LEFT JOIN session_model_usage u ON u.session_id = s.id GROUP BY s.id";

/// Fixed model-prefix table (owner decision on #222), used only when `billing_provider` is blank.
const PREFIXES: [(&str, &str); 3] = [("claude-", "anthropic"), ("gpt-", "openai"), ("codex", "openai")];

#[derive(Deserialize)]
struct Row {
    id: String,
    parent: Option<String>,
    started: Option<f64>,
    ended: Option<f64>,
    model: Option<String>,
    provider: Option<String>,
    tools: Option<u64>,
    title: Option<String>,
    prompt: u64,
    output: u64,
    fresh: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    output_tokens: Option<u64>,
}

/// Reads every session in the db at `db`. A missing db, a missing sqlite3 or a locked db gives one line, never a panic.
pub fn read_db(db: &Path) -> Result<Ingest, String> {
    read_db_kind(db).map_err(|(_, message)| message)
}

/// `read_db` for MCP text: a fixed reason and no path, no sqlite3 stderr (either may hold a path).
pub fn read_db_reason(db: &Path) -> Result<Ingest, &'static str> {
    read_db_kind(db).map_err(|(reason, _)| reason)
}

/// Each error: (fixed reason, the message for stderr).
fn read_db_kind(db: &Path) -> Result<Ingest, (&'static str, String)> {
    // The file: URI below needs UTF-8. A lossy copy of the path would open another file, so refuse it here.
    let Some(path) = db.to_str() else {
        return Err((
            "not a valid path",
            "the Hermes db path is not valid UTF-8: rename the file or pass another path to --hermes".to_string(),
        ));
    };
    if !db.is_file() {
        return Err(("not found", format!("no Hermes db at {}: pass --hermes DB", db.display())));
    }
    // A file: URI: escape the characters that would end or change the path.
    let path = path.replace('%', "%25").replace('?', "%3F").replace('#', "%23").replace(' ', "%20");
    let uri = format!("file:{path}?mode=ro");
    // An older Hermes db has no `display_name` column: its title is NULL, and its sessions still load.
    let query = if has_display_name(&uri) {
        QUERY.to_string()
    } else {
        QUERY.replace("s.display_name AS title", "NULL AS title")
    };
    let out = Command::new("sqlite3").args(query_args(&uri, &query)).output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            ("sqlite3 not on PATH", "--hermes needs the sqlite3 command on PATH".to_string())
        }
        _ => ("cannot run sqlite3", format!("cannot run sqlite3: {e}")),
    })?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let first = why.lines().next().unwrap_or("").trim();
        let reason = if first.contains("locked") || first.contains("busy") {
            "locked"
        } else if first.contains("not a database") {
            "not a sqlite db"
        } else {
            "cannot open"
        };
        return Err((reason, format!("cannot read Hermes db {} ({first}); is it locked?", db.display())));
    }
    // sqlite3 prints nothing for zero rows.
    let rows: Vec<Row> = if out.stdout.iter().all(u8::is_ascii_whitespace) {
        Vec::new()
    } else {
        serde_json::from_slice(&out.stdout).map_err(|e| ("unreadable rows", format!("unreadable Hermes rows: {e}")))?
    };
    let mut sessions: Vec<Session> = rows
        .into_iter()
        .map(|r| Session {
            id: r.id,
            parent_id: r.parent.filter(|p| !p.is_empty()),
            source: Source::Hermes,
            provider: provider_for(r.provider.as_deref(), r.model.as_deref()),
            model: r.model,
            tool_calls: r.tools.unwrap_or(0),
            title: r.title.as_deref().and_then(crate::claude::title_text),
            tokens_in: r.prompt,
            tokens_out: r.output,
            input_tokens: r.fresh,
            cache_read_tokens: r.cache_read,
            cache_write_tokens: r.cache_write,
            output_tokens: r.output_tokens,
            first_record: r.started.map(|t| t as i64),
            last_record: r.ended.or(r.started).map(|t| t as i64),
            ..Default::default()
        })
        .collect();
    sessions.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Ingest { sessions, files: 1, ..Default::default() })
}

/// The sqlite3 arguments for one read. A writer holds the db for a moment: wait up to 2 s (`.timeout`) before failing.
/// Each argument is its own element, never a shell string.
pub fn sqlite_args(uri: &str) -> Vec<String> {
    query_args(uri, QUERY)
}

/// `sqlite_args` for any query (the read picks the title column by the db's schema).
fn query_args(uri: &str, query: &str) -> Vec<String> {
    ["-readonly", "-json", "-cmd", ".timeout 2000", uri]
        .map(String::from)
        .into_iter()
        .chain([query.to_string()])
        .collect()
}

/// True when the `sessions` table has a `display_name` column (PRAGMA table_info). A failed check counts as no column;
/// the read then reports its own error.
fn has_display_name(uri: &str) -> bool {
    let args = [
        "-readonly",
        "-cmd",
        ".timeout 2000",
        uri,
        "SELECT name FROM pragma_table_info('sessions') WHERE name = 'display_name';",
    ];
    match Command::new("sqlite3").args(args).output() {
        Ok(o) => o.status.success() && !o.stdout.is_empty(),
        Err(_) => false,
    }
}

/// The provider of a Hermes session: `billing_provider` when set, else the model prefix. None when neither gives one.
pub fn provider_for(billing: Option<&str>, model: Option<&str>) -> Option<String> {
    if let Some(b) = billing.map(str::trim).filter(|b| !b.is_empty()) {
        return Some(b.to_string());
    }
    let m = model?;
    PREFIXES.iter().find(|(p, _)| m.starts_with(p)).map(|(_, v)| (*v).to_string())
}

#[cfg(test)]
mod tests {
    use super::{provider_for, sqlite_args};

    #[test]
    fn sqlite_args_set_a_busy_timeout_as_one_argument() {
        let a = sqlite_args("file:x?mode=ro");
        let i = a.iter().position(|s| s == "-cmd").expect("-cmd");
        assert_eq!(a[i + 1], ".timeout 2000");
        assert_eq!(a[a.len() - 2], "file:x?mode=ro");
    }

    #[test]
    fn provider_comes_from_billing_then_the_model_prefix() {
        assert_eq!(provider_for(Some(""), Some("claude-x")).as_deref(), Some("anthropic"));
        assert_eq!(provider_for(None, Some("gpt-5")).as_deref(), Some("openai"));
        assert_eq!(provider_for(Some("acme"), Some("claude-x")).as_deref(), Some("acme"));
        assert_eq!(provider_for(None, Some("mystery")), None);
        assert_eq!(provider_for(Some(" "), None), None);
    }
}
