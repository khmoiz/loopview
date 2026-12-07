//! The session title: each tool's newest title field, on synthetic fixtures with invented titles.
//! Claude `customTitle` / `agentName` / `aiTitle`, Codex `thread_name`, Hermes `display_name` (unix: drives sqlite3).
use std::path::Path;

use loopview::claude::{self, Session};
use loopview::codex;

const DIR: &str = "tests/fixtures/session_title";

fn session<'a>(all: &'a [Session], tail: &str) -> &'a Session {
    all.iter().find(|s| s.id.ends_with(tail)).expect("session in fixture")
}

#[test]
fn claude_newest_title_line_in_file_order_wins() {
    let i = claude::read_dir(Path::new(DIR).join("claude").as_path());
    let s = session(&i.sessions, "sess-title-0001");
    // ai-title, ai-title, agent-name, custom-title: the last line of any type in the file is the title.
    assert_eq!(s.title.as_deref(), Some("Invented custom newest"));
}

#[test]
fn claude_each_title_type_alone_gives_its_title() {
    let i = claude::read_dir(Path::new(DIR).join("claude").as_path());
    assert_eq!(session(&i.sessions, "sess-custom-0004").title.as_deref(), Some("Invented custom only"));
    assert_eq!(session(&i.sessions, "sess-agent-0005").title.as_deref(), Some("Invented agent only"));
    assert_eq!(session(&i.sessions, "sess-ai-0006").title.as_deref(), Some("Invented ai only"));
}

#[test]
fn claude_blank_value_does_not_replace_an_earlier_title() {
    let i = claude::read_dir(Path::new(DIR).join("claude").as_path());
    assert_eq!(session(&i.sessions, "sess-blank-0007").title.as_deref(), Some("Invented before blank"));
}

#[test]
fn codex_bad_utf8_line_is_skipped_alone() {
    let dir = std::env::temp_dir().join(format!("loopview-title-idx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("session_index.jsonl");
    let mut bytes = b"{\"id\":\"ok-1\",\"thread_name\":\"Invented good name\"}\n".to_vec();
    bytes.extend_from_slice(b"{\"id\":\"bad-1\",\"thread_name\":\"Invented \xff\xfe bytes\"}\n");
    bytes.extend_from_slice(b"{\"id\":\"ok-2\",\"thread_name\":\"Invented second name\"}\n");
    std::fs::write(&path, &bytes).unwrap();
    let names = codex::read_index(&path);
    assert_eq!(names.get("ok-1").map(String::as_str), Some("Invented good name"));
    assert_eq!(names.get("ok-2").map(String::as_str), Some("Invented second name"));
    assert!(!names.contains_key("bad-1"), "the bad line gives no name");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn hermes_old_schema_without_display_name_loads_with_null_titles() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("loopview-title-old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    let sql = "CREATE TABLE sessions (id TEXT PRIMARY KEY, parent_session_id TEXT, started_at REAL, ended_at REAL, \
model TEXT, billing_provider TEXT, tool_call_count INTEGER);\
CREATE TABLE session_model_usage (session_id TEXT, input_tokens INTEGER, cache_read_tokens INTEGER, \
cache_write_tokens INTEGER, output_tokens INTEGER);\
INSERT INTO sessions VALUES ('old-1', NULL, 1000, 1100, 'model-h', 'acme', 2);\
INSERT INTO sessions VALUES ('old-2', NULL, 1000, 1100, 'model-h', 'acme', 3);\
INSERT INTO session_model_usage VALUES ('old-1', 10, 0, 0, 5);";
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let i = loopview::hermes::read_db(&db).expect("an old schema still reads");
    assert_eq!(i.sessions.len(), 2, "every session loads");
    assert_eq!(session(&i.sessions, "old-1").tool_calls, 2);
    assert!(i.sessions.iter().all(|s| s.title.is_none()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn claude_session_without_a_title_line_is_null() {
    let i = claude::read_dir(Path::new(DIR).join("claude").as_path());
    assert_eq!(session(&i.sessions, "sess-title-0002").title, None);
}

#[test]
fn claude_title_only_file_is_not_a_session() {
    let i = claude::read_dir(Path::new(DIR).join("claude").as_path());
    assert!(i.sessions.iter().all(|s| !s.id.ends_with("sess-title-0003")));
}

#[test]
fn codex_newest_index_line_per_id_wins() {
    let i = codex::read_dir(&Path::new(DIR).join("codex-home/sessions"));
    let s = session(&i.sessions, "t1tle001-0000-4000-8000-000000000001");
    assert_eq!(s.title.as_deref(), Some("Invented codex newest"));
}

#[test]
fn codex_missing_index_file_gives_null_titles() {
    // tests/fixtures/codex has no session_index.jsonl beside its sessions folder.
    let i = codex::read_dir(Path::new("tests/fixtures/codex"));
    assert!(!i.sessions.is_empty());
    assert!(i.sessions.iter().all(|s| s.title.is_none()));
}

#[test]
fn codex_blank_or_absent_index_name_is_null() {
    let i = codex::read_dir(&Path::new(DIR).join("codex-home/sessions"));
    assert_eq!(session(&i.sessions, "t1tle002-0000-4000-8000-000000000002").title, None);
}

#[cfg(unix)]
#[test]
fn hermes_display_name_is_the_title_and_blank_or_null_is_null() {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    let dir: PathBuf = std::env::temp_dir().join(format!("loopview-title-hermes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    let sql = "CREATE TABLE sessions (id TEXT PRIMARY KEY, parent_session_id TEXT, started_at REAL, ended_at REAL, \
model TEXT, billing_provider TEXT, tool_call_count INTEGER, display_name TEXT);\
CREATE TABLE session_model_usage (session_id TEXT, input_tokens INTEGER, cache_read_tokens INTEGER, \
cache_write_tokens INTEGER, output_tokens INTEGER);\
INSERT INTO sessions VALUES ('h-titled', NULL, 1000, 1100, 'model-h', 'acme', 2, 'Invented hermes title');\
INSERT INTO sessions VALUES ('h-blank', NULL, 1000, 1100, 'model-h', 'acme', 2, '  ');\
INSERT INTO sessions VALUES ('h-null', NULL, 1000, 1100, 'model-h', 'acme', 2, NULL);\
INSERT INTO session_model_usage VALUES ('h-titled', 10, 0, 0, 5);";
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let i = loopview::hermes::read_db(&db).expect("read");
    assert_eq!(session(&i.sessions, "h-titled").title.as_deref(), Some("Invented hermes title"));
    assert_eq!(session(&i.sessions, "h-blank").title, None);
    assert_eq!(session(&i.sessions, "h-null").title, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A synthetic Hermes db with the given `sessions` columns (invented values), read through `read_db`.
#[cfg(unix)]
fn hermes_title_read(tag: &str, columns: &str, insert: &str) -> Vec<Session> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("loopview-title-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    let sql = format!(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, parent_session_id TEXT, started_at REAL, ended_at REAL, \
model TEXT, billing_provider TEXT, tool_call_count INTEGER, {columns});\
CREATE TABLE session_model_usage (session_id TEXT, input_tokens INTEGER, cache_read_tokens INTEGER, \
cache_write_tokens INTEGER, output_tokens INTEGER);\
{insert}"
    );
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let i = loopview::hermes::read_db(&db).expect("db reads");
    let _ = std::fs::remove_dir_all(&dir);
    i.sessions
}

#[cfg(unix)]
#[test]
fn hermes_title_column_is_read_when_display_name_is_empty() {
    let all = hermes_title_read(
        "titlecol",
        "title TEXT, display_name TEXT",
        "INSERT INTO sessions VALUES ('t-1', NULL, 1000, 1100, 'model-h', 'acme', 2, 'Invented title', '');\
         INSERT INTO sessions VALUES ('t-2', NULL, 1000, 1100, 'model-h', 'acme', 2, '', 'Invented name');\
         INSERT INTO sessions VALUES ('t-3', NULL, 1000, 1100, 'model-h', 'acme', 2, NULL, NULL);",
    );
    assert_eq!(session(&all, "t-1").title.as_deref(), Some("Invented title"));
    assert_eq!(session(&all, "t-2").title.as_deref(), Some("Invented name"));
    assert_eq!(session(&all, "t-3").title, None);
}

#[cfg(unix)]
#[test]
fn hermes_display_name_only_schema_still_gives_its_title() {
    let all = hermes_title_read(
        "dispname",
        "display_name TEXT",
        "INSERT INTO sessions VALUES ('d-1', NULL, 1000, 1100, 'model-h', 'acme', 2, 'Invented name');",
    );
    assert_eq!(session(&all, "d-1").title.as_deref(), Some("Invented name"));
}
