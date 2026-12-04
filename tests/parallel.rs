//! #200: `refresh` parses files on several threads. 1 thread and N threads must give the same result, on every
//! fixture dir and on an invented tree of about 200 files. Each test writes to its own temp folder.
use std::fs;
use std::path::{Path, PathBuf};

use loopview::{claude, codex};

const CLAUDE: &[&str] = &["claude_code", "claude_subagents"];
const CODEX: &[&str] = &["codex", "codex_limits", "codex_subagents", "codex_tree"];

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

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("loopview-par-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[track_caller]
fn same_claude(dir: &Path) {
    let one = claude::Cache::default().refresh_with(dir, 1);
    assert!(one.files > 0, "no files read in {}", dir.display());
    for n in [2, 3, 8] {
        assert_eq!(claude::Cache::default().refresh_with(dir, n), one, "{} threads: {}", n, dir.display());
    }
}

#[track_caller]
fn same_codex(dir: &Path) {
    let one = codex::Cache::default().refresh_with(dir, 1);
    assert!(one.files > 0, "no files read in {}", dir.display());
    for n in [2, 3, 8] {
        assert_eq!(codex::Cache::default().refresh_with(dir, n), one, "{} threads: {}", n, dir.display());
    }
}

#[test]
fn one_thread_equals_n_on_fixtures() {
    for name in CLAUDE {
        same_claude(&Path::new("tests/fixtures").join(name));
    }
    for name in CODEX {
        same_codex(&Path::new("tests/fixtures").join(name));
    }
}

/// An invented Claude record: session `sid`, request `req`, one tool call.
fn rec(sid: &str, req: usize) -> String {
    format!(
        r#"{{"type":"assistant","sessionId":"{sid}","requestId":"r{req}","timestamp":"2026-12-04T10:{:02}:00Z","message":{{"model":"demo-model","content":[{{"type":"tool_use","id":"t{req}","name":"Bash"}}],"usage":{{"input_tokens":{},"output_tokens":3}}}}}}"#,
        req % 60,
        100 + req
    )
}

#[test]
fn one_thread_equals_n_on_invented_tree() {
    // Claude: fixture copies (same ids in several files, so the cross-file step runs) plus new sessions.
    let cl = temp("claude");
    for k in 0..8 {
        for name in CLAUDE {
            for proj in fs::read_dir(Path::new("tests/fixtures").join(name)).unwrap().flatten() {
                if proj.path().is_dir() {
                    copy_tree(&proj.path(), &cl.join(format!("{name}-{}-{k}", proj.file_name().to_string_lossy())));
                }
            }
        }
    }
    for k in 0..12 {
        let proj = cl.join(format!("proj-gen-{k}"));
        fs::create_dir_all(&proj).unwrap();
        for s in 0..6 {
            let sid = format!("e{k:03}{s:04}-0000-4000-8000-000000000000");
            let body: String = (0..s + 1).map(|r| rec(&sid, k * 100 + r) + "\n").collect();
            fs::write(proj.join(format!("{sid}.jsonl")), body).unwrap();
        }
    }
    // Codex: each fixture tree copied under its own folder.
    let cx = temp("codex");
    for k in 0..10 {
        for name in CODEX {
            copy_tree(&Path::new("tests/fixtures").join(name), &cx.join(format!("{name}-{k}")));
        }
    }
    let count = |d: &Path| -> usize {
        fn walk(d: &Path) -> usize {
            fs::read_dir(d).unwrap().flatten().map(|e| if e.path().is_dir() { walk(&e.path()) } else { 1 }).sum()
        }
        walk(d)
    };
    let total = count(&cl) + count(&cx);
    assert!(total >= 200, "tree has {total} files");
    same_claude(&cl);
    same_codex(&cx);
    let _ = fs::remove_dir_all(&cl);
    let _ = fs::remove_dir_all(&cx);
}
