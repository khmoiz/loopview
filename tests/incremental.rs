//! #174: `Cache::refresh` keeps parse state per file. After each change it must give the same result as a fresh
//! full read. Every transcript here is invented and written to its own temp folder.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use loopview::{claude, codex};

/// A copy of fixture `name` in a temp folder of its own.
fn copy_fixture(name: &str, tag: &str) -> PathBuf {
    let dst = std::env::temp_dir().join(format!("loopview-incr-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dst);
    copy_tree(&Path::new("tests/fixtures").join(name), &dst);
    dst
}

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().flatten() {
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

fn append(path: &Path, text: &str) {
    OpenOptions::new().create(true).append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
}

/// An assistant record of request `req` in session `sid`, with one tool call `tool` (id `tid`).
fn rec(sid: &str, req: &str, tid: &str, tool: &str, input: u64) -> String {
    format!(
        r#"{{"type":"assistant","sessionId":"{sid}","requestId":"{req}","timestamp":"2026-12-04T10:00:0{}Z","message":{{"model":"demo-model","content":[{{"type":"tool_use","id":"{tid}","name":"{tool}"}}],"usage":{{"input_tokens":{input},"output_tokens":3}}}}}}"#,
        input % 10
    )
}

/// A failed result of tool call `tid`.
fn fail(sid: &str, tid: &str) -> String {
    format!(
        r#"{{"type":"user","sessionId":"{sid}","timestamp":"2026-12-04T10:00:09Z","message":{{"content":[{{"type":"tool_result","tool_use_id":"{tid}","is_error":true}}]}}}}"#
    )
}

#[track_caller]
fn same(cache: &mut claude::Cache, dir: &Path, step: &str) {
    let incr = cache.refresh(dir);
    let full = claude::read_dir(dir);
    assert_eq!(incr, full, "refresh differs from a full read after: {step}");
}

#[test]
fn claude_refresh_matches_full_read_after_each_change() {
    let dir = copy_fixture("claude_subagents", "claude");
    copy_tree(Path::new("tests/fixtures/claude_code"), &dir);
    let mut cache = claude::Cache::default();
    same(&mut cache, &dir, "first read");
    same(&mut cache, &dir, "no change");

    let main = dir.join("proj-new/b0000334-0000-4000-8000-000000000334.jsonl");
    let sid = "b0000334-0000-4000-8000-000000000334";
    // Append 1: whole lines, a tool call and its failed result.
    append(&main, &format!("{}\n{}\n", rec(sid, "rq-a1", "tu-a1", "Bash", 11), fail(sid, "tu-a1")));
    same(&mut cache, &dir, "append 1");
    // Append 2: ends in the middle of a line.
    let next = rec(sid, "rq-a2", "tu-a2", "Bash", 12);
    let (head, rest) = next.split_at(next.len() / 2);
    append(&main, &format!("{}\n{head}", fail(sid, "tu-a1")));
    same(&mut cache, &dir, "append 2 (partial last line)");
    // Append 3: completes that line, then more.
    append(&main, &format!("{rest}\n{}\n", rec(sid, "rq-a2", "tu-a3", "Read", 40)));
    same(&mut cache, &dir, "append 3 (line completed)");

    // A truncate: the file is shorter than the saved offset.
    let text = fs::read_to_string(&main).unwrap();
    fs::write(&main, &text[..text.len() / 3]).unwrap();
    same(&mut cache, &dir, "truncate");

    // A new file, and a second file with the same sessionId as an existing one.
    let fresh = dir.join("proj-new/f0000174-0000-4000-8000-000000000174.jsonl");
    append(&fresh, &format!("{}\nnot json\n", rec("f0000174", "rq-n1", "tu-n1", "Edit", 7)));
    same(&mut cache, &dir, "new file");
    let twin = dir.join("proj-old/f0000175-0000-4000-8000-000000000175.jsonl");
    append(&twin, &format!("{}\n", rec("f0000174", "rq-n2", "tu-n2", "Edit", 8)));
    same(&mut cache, &dir, "second file with the same sessionId");
    append(&fresh, &format!("{}\n", rec("f0000174", "rq-n3", "tu-n3", "Edit", 9)));
    same(&mut cache, &dir, "append to a shared session");
    // `read_dir` runs the same merge, so check the shared session by hand: all three requests.
    let shared = cache.refresh(&dir).sessions.into_iter().find(|s| s.id == "f0000174").unwrap();
    assert_eq!((shared.turns, shared.tokens_in), (3, 7 + 9 + 8));

    // A subagent file grows: its request ids are deduped against the parent the same way.
    let parent = "e0000147-0000-4000-8000-000000000147";
    let sub = dir.join(format!("proj-tree/{parent}/subagents/agent-c2000002.jsonl"));
    append(&sub, &format!("{}\n", rec(parent, "rq-s1", "tu-s1", "Grep", 5)));
    same(&mut cache, &dir, "subagent append");
    let parent_file = dir.join(format!("proj-tree/{parent}.jsonl"));
    append(&parent_file, &format!("{}\n", rec(parent, "rq-s1", "tu-s2", "Grep", 6)));
    same(&mut cache, &dir, "parent takes the subagent's request id");

    // A removed file.
    fs::remove_file(&fresh).unwrap();
    same(&mut cache, &dir, "removed file");
    fs::remove_file(&sub).unwrap();
    same(&mut cache, &dir, "removed subagent file");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn codex_refresh_matches_full_read_after_each_change() {
    let dir = copy_fixture("codex", "codex");
    let mut cache = codex::Cache::default();
    let mut same = |step: &str| assert_eq!(cache.refresh(&dir), codex::read_dir(&dir), "after: {step}");
    same("first read");
    let file = dir.join("2026/01/02/rollout-base.jsonl");
    append(
        &file,
        "{\"type\":\"event_msg\",\"timestamp\":\"2026-01-02T10:00:00Z\",\"payload\":{\"type\":\"token_count\"}}\n",
    );
    same("append");
    append(&file, "{\"type\":\"event_msg\"");
    same("partial line");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, &text[..text.len() / 2]).unwrap();
    same("truncate");
    fs::remove_file(dir.join("2026/01/02/rollout-nogit.jsonl")).unwrap();
    same("removed file");
    let _ = fs::remove_dir_all(&dir);
}

/// Refresh, check it equals a fresh read, and return the one session's (turns, tool counts).
#[track_caller]
fn counts(cache: &mut claude::Cache, dir: &Path) -> (u64, Vec<(String, u64)>) {
    let i = cache.refresh(dir);
    assert_eq!(i, claude::read_dir(dir));
    assert_eq!(i.sessions.len(), 1);
    let s = &i.sessions[0];
    (s.turns, s.tools.iter().map(|(k, v)| (k.clone(), *v)).collect())
}

fn tools(list: &[(&str, u64)]) -> Vec<(String, u64)> {
    list.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

#[test]
fn rewritten_or_replaced_file_reads_again_from_zero() {
    let dir = std::env::temp_dir().join(format!("loopview-incr-replace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("proj")).unwrap();
    let path = dir.join("proj/s1.jsonl");
    // Every line has the same length: rec() pads nothing, so the ids and tool names keep one width.
    let line = |req: &str, tool: &str| format!("{}\n", rec("s1", req, &format!("t{req}"), tool, 1));
    fs::write(&path, line("rq-1", "Bash") + &line("rq-2", "Bash")).unwrap();
    let mut cache = claude::Cache::default();
    assert_eq!(counts(&mut cache, &dir), (2, tools(&[("Bash", 2)])));

    // In place, bigger, other early lines: the bytes before the saved offset differ.
    fs::write(&path, line("rq-x", "Read") + &line("rq-y", "Read") + &line("rq-z", "Read")).unwrap();
    assert_eq!(counts(&mut cache, &dir), (3, tools(&[("Read", 3)])));

    // Replaced by a new file (new inode), bigger, first line other, the bytes before the old offset the same.
    let new = dir.join("s1.new");
    fs::write(&new, line("rq-a", "Edit") + &line("rq-y", "Read") + &line("rq-z", "Read") + &line("rq-w", "Edit"))
        .unwrap();
    fs::rename(&new, &path).unwrap();
    #[cfg(unix)]
    assert_eq!(counts(&mut cache, &dir), (4, tools(&[("Edit", 2), ("Read", 2)])));
    #[cfg(not(unix))]
    let _ = cache.refresh(&dir);

    // In place, bigger, first line other, the bytes before the offset the same, mtime set back: read from 0.
    let old = fs::metadata(&path).unwrap().modified().unwrap() - std::time::Duration::from_secs(3600);
    fs::write(
        &path,
        line("rq-b", "Grep")
            + &line("rq-y", "Read")
            + &line("rq-z", "Read")
            + &line("rq-w", "Edit")
            + &line("rq-v", "Grep"),
    )
    .unwrap();
    fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
    assert_eq!(counts(&mut cache, &dir), (5, tools(&[("Edit", 1), ("Grep", 2), ("Read", 2)])));
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn codex_file_replaced_with_same_size_and_mtime_parses_again() {
    let dir = copy_fixture("codex", "codex-replace");
    let path = dir.join("2026/01/02/rollout-base.jsonl");
    let mut cache = codex::Cache::default();
    let shell = |i: &claude::Ingest| i.sessions.iter().map(|s| s.tools.get("shell").copied().unwrap_or(0)).sum::<u64>();
    assert_eq!(shell(&cache.refresh(&dir)), 2);
    // Same bytes count, one tool renamed, same mtime, new inode.
    let text = fs::read_to_string(&path).unwrap().replace("\"name\": \"shell\"", "\"name\": \"shelx\"");
    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let new = dir.join("base.new");
    fs::write(&new, &text).unwrap();
    fs::File::options().write(true).open(&new).unwrap().set_modified(mtime).unwrap();
    fs::rename(&new, &path).unwrap();
    let i = cache.refresh(&dir);
    assert_eq!(i, codex::read_dir(&dir));
    assert_eq!(shell(&i), 0);
    let _ = fs::remove_dir_all(&dir);
}
