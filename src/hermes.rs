//! Reads Hermes sessions from its state DB (`~/.hermes/state.db`) through the sqlite3 command. Read only: the db
//! opens with `mode=ro`. The query selects ids, numbers, timestamps, the provider, the model, the title (`title`, else `display_name`)
//! and the path metadata (`cwd`, `git_branch`, `git_repo_root`). No other text column. Health comes from the db, not
//! from processes (`set_health`).
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::claude::{Ingest, Session, Source};
use crate::procs::{RECENT_SECS, STALLED_SECS};

pub fn default_db() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".hermes/state.db")
}

/// Columns an older Hermes db may lack. A missing one reads as NULL, so the session still loads.
const OPTIONAL: [&str; 8] =
    ["title", "display_name", "message_count", "cwd", "git_branch", "git_repo_root", "last_activity_at", "end_reason"];

/// Failed tool results per session, from one aggregate pass over `messages` joined to `sessions` (no per-session
/// subquery). A result is failed when it is a JSON object with a non-null `error`, `success` false, or `status`
/// blocked. Other text results are not counted. Without a `messages` table the column is NULL and there is no join.
fn errors_col(present: &HashSet<String>) -> (String, String) {
    if !present.contains("messages") {
        return ("NULL AS errors".to_string(), String::new());
    }
    let join = "LEFT JOIN (SELECT session_id, COUNT(*) AS errors FROM messages m WHERE m.role = 'tool' AND CASE WHEN \
                json_valid(m.content) AND json_type(m.content) = 'object' THEN ((json_type(m.content, '$.error') IS NOT NULL \
                AND json_type(m.content, '$.error') <> 'null') OR json_type(m.content, '$.success') = 'false' \
                OR json_extract(m.content, '$.status') = 'blocked') END GROUP BY session_id) e ON e.session_id = s.id";
    ("COALESCE(MAX(e.errors), 0) AS errors".to_string(), join.to_string())
}

/// Tool calls per session from one aggregate pass over the tool rows (`role = 'tool'`) of `messages` joined to
/// `sessions` (no per-session subquery). `tools` is the total of all tool rows, NULL names included (0 without rows).
/// `tools_json` is the per-name count as one JSON object, named rows only. Without a `messages` table, or without
/// its `tool_name` column (older dbs), `tools` is `tool_call_count` and `tools_json` is NULL, with no join.
fn tools_col(present: &HashSet<String>) -> (String, String) {
    if !present.contains("messages.tool_name") {
        return ("s.tool_call_count AS tools, NULL AS tools_json".to_string(), String::new());
    }
    let join = "LEFT JOIN (SELECT session_id, SUM(calls) AS tool_rows, json_group_object(tool_name, calls) \
                FILTER (WHERE tool_name IS NOT NULL) AS tools_json FROM (SELECT session_id, tool_name, COUNT(*) AS calls \
                FROM messages WHERE role = 'tool' GROUP BY session_id, tool_name) GROUP BY session_id) t ON t.session_id = s.id";
    ("COALESCE(t.tool_rows, 0) AS tools, t.tools_json AS tools_json".to_string(), join.to_string())
}

/// The title: Hermes `title`, else `display_name`, the first one that is not empty. With only one of the two columns,
/// that one. With neither, NULL. Same query, no extra read.
fn title_col(present: &HashSet<String>) -> String {
    match (present.contains("title"), present.contains("display_name")) {
        (true, true) => "COALESCE(NULLIF(s.title, ''), NULLIF(s.display_name, '')) AS title".to_string(),
        (true, false) => "NULLIF(s.title, '') AS title".to_string(),
        (false, true) => "NULLIF(s.display_name, '') AS title".to_string(),
        (false, false) => "NULL AS title".to_string(),
    }
}

/// The SELECT for the columns the db has. The other columns (id, parent, started, ended, model, billing_provider,
/// tool_call_count) are required and always read.
///
/// Turns rule: `message_count`. The sessions table has no role column, so user messages cannot be told apart from the
/// rest. The rule counts every message the session recorded.
///
/// Tokens come from `session_model_usage` (summed per session), never from the session's own totals, so a subagent's
/// counts are not added to its parent. Prompt is input plus cache read plus cache write; the four kinds are also
/// selected on their own (`fresh`, `cache_read`, `cache_write`, `output_tokens`, NULL without usage rows).
fn query_for(present: &HashSet<String>) -> String {
    let col = |name: &str, alias: &str| {
        if present.contains(name) {
            format!("s.{name} AS {alias}")
        } else {
            format!("NULL AS {alias}")
        }
    };
    let (errors_sel, errors_join) = errors_col(present);
    let (tools_sel, tools_join) = tools_col(present);
    let select = [
        "s.id AS id".to_string(),
        "s.parent_session_id AS parent".to_string(),
        "s.started_at AS started".to_string(),
        "s.ended_at AS ended".to_string(),
        "s.model AS model".to_string(),
        "s.billing_provider AS provider".to_string(),
        title_col(present),
        col("message_count", "turns"),
        col("cwd", "cwd"),
        col("git_branch", "branch"),
        col("git_repo_root", "repo_root"),
        col("last_activity_at", "activity"),
        col("end_reason", "end_reason"),
        "COALESCE(SUM(u.input_tokens + u.cache_read_tokens + u.cache_write_tokens), 0) AS prompt".to_string(),
        "COALESCE(SUM(u.output_tokens), 0) AS output".to_string(),
        "SUM(u.input_tokens) AS fresh".to_string(),
        "SUM(u.cache_read_tokens) AS cache_read".to_string(),
        "SUM(u.cache_write_tokens) AS cache_write".to_string(),
        "SUM(u.output_tokens) AS output_tokens".to_string(),
        errors_sel,
        tools_sel,
    ];
    format!(
        "SELECT {} FROM sessions s LEFT JOIN session_model_usage u ON u.session_id = s.id {errors_join} {tools_join} GROUP BY s.id",
        select.join(", ")
    )
}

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
    turns: Option<u64>,
    cwd: Option<String>,
    branch: Option<String>,
    repo_root: Option<String>,
    activity: Option<f64>,
    end_reason: Option<String>,
    prompt: u64,
    output: u64,
    fresh: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    output_tokens: Option<u64>,
    errors: Option<u64>,
    tools_json: Option<String>,
}

/// The per-session tool counts from `tools_json`. Names are untrusted text: cleaned as the other sources are
/// (`title_text`), and names that clean to the same text add up. Empty or unreadable gives no tools.
fn tool_counts(raw: Option<&str>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let Some(map) = raw.and_then(|r| serde_json::from_str::<BTreeMap<String, u64>>(r).ok()) else {
        return out;
    };
    for (name, n) in map {
        if let Some(clean) = crate::claude::title_text(&name) {
            *out.entry(clean).or_default() += n;
        }
    }
    out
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
    // An older db lacks some columns: they read as NULL (see `query_for`).
    let query = query_for(&present_columns(&uri));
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
        .map(|r| {
            let started = r.started.map(|t| t as i64);
            let ended_at = r.ended.map(|t| t as i64);
            let activity = r.activity.map(|t| t as i64);
            Session {
                id: r.id,
                parent_id: r.parent.filter(|p| !p.is_empty()),
                source: Source::Hermes,
                provider: provider_for(r.provider.as_deref(), r.model.as_deref()),
                model: r.model,
                turns: r.turns.unwrap_or(0),
                tool_calls: r.tools.unwrap_or(0),
                title: r.title.as_deref().and_then(crate::claude::title_text),
                cwd: r.cwd.filter(|c| !c.trim().is_empty()),
                branch: r.branch.filter(|b| !b.trim().is_empty()),
                repo: r.repo_root.as_deref().and_then(repo_name),
                // Hermes stores no per-call prompt size, so its peak is unknown (never 0).
                peak_prompt_tokens: None,
                // No messages table gives None: unknown, never a false 0.
                tool_errors: r.errors,
                tools: tool_counts(r.tools_json.as_deref()),
                tokens_in: r.prompt,
                tokens_out: r.output,
                input_tokens: r.fresh,
                cache_read_tokens: r.cache_read,
                cache_write_tokens: r.cache_write,
                output_tokens: r.output_tokens,
                first_record: started,
                // The newest of the times the db gives for the session.
                last_record: [activity, ended_at, started].into_iter().flatten().max(),
                last_activity: activity,
                ended_at,
                end_reason: end_reason_code(r.end_reason.as_deref()),
                ..Default::default()
            }
        })
        .collect();
    sessions.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Ingest { sessions, files: 1, ..Default::default() })
}

/// The sqlite3 arguments for one read. A writer holds the db for a moment: wait up to 2 s (`.timeout`) before failing.
/// Each argument is its own element, never a shell string.
pub fn sqlite_args(uri: &str) -> Vec<String> {
    let all: HashSet<String> = OPTIONAL.iter().map(|c| c.to_string()).chain(["messages".to_string()]).collect();
    query_args(uri, &query_for(&all))
}

/// `sqlite_args` for any query (the read picks the columns by the db's schema).
fn query_args(uri: &str, query: &str) -> Vec<String> {
    ["-readonly", "-json", "-cmd", ".timeout 2000", uri]
        .map(String::from)
        .into_iter()
        .chain([query.to_string()])
        .collect()
}

/// The names of the `sessions` columns (PRAGMA table_info), plus `messages` when the db has that table and
/// `messages.tool_name` when that table has the column (older dbs do not). A failed check
/// gives no names; the read then reports its own error.
fn present_columns(uri: &str) -> HashSet<String> {
    let q = "SELECT name FROM pragma_table_info('sessions') UNION ALL SELECT 'messages' FROM sqlite_master \
             WHERE type = 'table' AND name = 'messages' \
             UNION ALL SELECT 'messages.tool_name' FROM pragma_table_info('messages') WHERE name = 'tool_name';";
    let args = ["-readonly", "-cmd", ".timeout 2000", uri, q];
    match Command::new("sqlite3").args(args).output() {
        Ok(o) if o.status.success() => {
            String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
        }
        _ => HashSet::new(),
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

/// The repo name of a Hermes `git_repo_root`: its folder name. None when the path has none.
fn repo_name(root: &str) -> Option<String> {
    let name: String = Path::new(root.trim()).file_name()?.to_str()?.chars().filter(|c| !c.is_control()).collect();
    (!name.is_empty()).then_some(name)
}

/// A Hermes `end_reason` as a short code: closed (agent_close, cli_close, cron_complete), reaped (startup_orphan_reap,
/// ws_orphan_reap: the process died), reset (session_reset); any other text becomes `other`, so the raw text never
/// reaches the output. None when the db gives no reason.
pub fn end_reason_code(raw: Option<&str>) -> Option<&'static str> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(match raw {
        "agent_close" | "cli_close" | "cron_complete" => "closed",
        // The process died and Hermes cleaned it up: an orchestrator must notice this one.
        "startup_orphan_reap" | "ws_orphan_reap" => "reaped",
        "session_reset" => "reset",
        _ => "other",
    })
}

/// Sets `health` on one Hermes session from the db times. Called from `procs::set_health`, the one place health is set.
/// The age is the newest db time (`last_record`, the same time the `--since` window uses). With `ended_at` set it is
/// `gone`, at any age. A session with no end older than RECENT_SECS gets None (`-`, finished), as Claude sessions do,
/// so the default list does not show old crashed sessions as `stalled`. The default 2-hour window keeps only ages up
/// to RECENT_SECS, so it never shows None. A running session with no activity column (old db) or no time at all is
/// `no data`. Otherwise it is `alive` within STALLED_SECS, else `stalled`.
pub fn set_health(s: &mut Session, now: i64) {
    let age = s.last_record.map(|t| (now - t).max(0));
    s.limit_reason = None;
    s.health = match (s.ended_at, age) {
        (Some(_), _) => Some("gone"),
        (None, Some(a)) if a > RECENT_SECS => None,
        (None, _) if s.last_activity.is_none() => Some("no data"),
        (None, Some(a)) if a <= STALLED_SECS => Some("alive"),
        (None, _) => Some("stalled"),
    };
}

#[cfg(test)]
mod tests {
    use super::{end_reason_code, provider_for, query_for, repo_name, sqlite_args};
    use std::collections::HashSet;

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

    /// The query may select only the listed columns. A new text column must be added here on purpose.
    #[test]
    fn the_query_selects_no_text_column_beyond_the_allowed_metadata() {
        const ALLOWED: [&str; 8] = [
            "title",
            "display_name",
            "message_count",
            "cwd",
            "git_branch",
            "git_repo_root",
            "last_activity_at",
            "end_reason",
        ];
        let required =
            ["id", "parent_session_id", "started_at", "ended_at", "model", "billing_provider", "tool_call_count"];
        let all: HashSet<String> = ALLOWED.iter().map(|c| c.to_string()).collect();
        let q = query_for(&all);
        for part in q.split("s.").skip(1) {
            let name: String = part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            assert!(
                required.contains(&name.as_str()) || ALLOWED.contains(&name.as_str()),
                "query selects an unlisted column: {name}"
            );
        }
    }

    #[test]
    fn an_old_schema_query_selects_null_for_the_missing_columns() {
        let q = query_for(&HashSet::new());
        assert!(q.contains("NULL AS cwd") && q.contains("NULL AS branch") && q.contains("NULL AS activity"));
        assert!(!q.contains("s.cwd"));
    }

    #[test]
    fn end_reason_maps_known_values_and_hides_the_rest() {
        assert_eq!(end_reason_code(Some("agent_close")), Some("closed"));
        assert_eq!(end_reason_code(Some("ws_orphan_reap")), Some("reaped"));
        assert_eq!(end_reason_code(Some("session_reset")), Some("reset"));
        assert_eq!(end_reason_code(Some("user typed a secret here")), Some("other"));
        assert_eq!(end_reason_code(Some("  ")), None);
        assert_eq!(end_reason_code(None), None);
    }

    #[test]
    fn repo_is_the_folder_name_of_the_root() {
        assert_eq!(repo_name("/a/b/loopview").as_deref(), Some("loopview"));
        assert_eq!(repo_name("/"), None);
    }
}
