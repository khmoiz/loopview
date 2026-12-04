//! Time budgets: `--plain`, `--json` and one `--mcp` call on ~500 invented transcripts.
//! A run fails only past 3x its budget, a wide margin for slow CI runners. Invented data only.
//! Budgets are for the binary `cargo test` builds (debug unless `--release`).
//! Full bench with a table: `scripts/bench.sh`.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const FILES: usize = 500;
const RECORDS: usize = 20;
/// Fail at this many times the budget.
const MARGIN: u32 = 3;

// Budgets from `cargo test --test budget` (debug build) on an Apple Silicon Mac, Dec 2026.
// Whole test: 3.1-3.8 s, under 5 s, so it runs in the normal `cargo test` CI step (not #[ignore]).
/// Measured 0.31-0.50 s (best of 2, three test runs).
const PLAIN: Duration = Duration::from_millis(350);
/// Measured 0.34-0.44 s.
const JSON: Duration = Duration::from_millis(350);
/// Measured 0.32-0.53 s, start + one list_sessions call.
const MCP: Duration = Duration::from_millis(350);

/// Invented tree: fake ids, paths under /work/demo, filler text.
fn tree() -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("budget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let filler = "lorem ipsum \\\"quoted\\\" text\\\\n with escapes ".repeat(10);
    for i in 0..FILES {
        let p = d.join(format!("-work-demo-proj{}", i % 20));
        std::fs::create_dir_all(&p).unwrap();
        let sid = format!("0000{i:04x}-demo-0000-0000-{i:012}");
        let mut s = String::new();
        for k in 0..RECORDS {
            let ts = format!("2026-12-01T10:00:{:02}.000Z", k % 60);
            if k % 2 == 0 {
                s += &format!(
                    r#"{{"type":"user","sessionId":"{sid}","cwd":"/work/demo","timestamp":"{ts}","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t{k}","content":"{filler}"}}]}}}}"#
                );
            } else {
                s += &format!(
                    r#"{{"type":"assistant","sessionId":"{sid}","cwd":"/work/demo","timestamp":"{ts}","requestId":"r{i}_{k}","message":{{"model":"demo-model","id":"m{i}_{k}","content":[{{"type":"text","text":"{filler}"}},{{"type":"tool_use","id":"t{}","name":"Read","input":{{}}}}],"usage":{{"input_tokens":10,"cache_read_input_tokens":100,"output_tokens":50}}}}}}"#,
                    k + 1
                );
            }
            s.push('\n');
        }
        std::fs::write(p.join(format!("{sid}.jsonl")), s).unwrap();
    }
    d
}

/// Runs the binary once and returns its wall time; the run must exit 0.
fn time(args: &[&str], dir: &Path, stdin: Option<&str>) -> Duration {
    let t0 = Instant::now();
    let mut child = Command::new(BIN)
        .args(args)
        .arg("--claude-code")
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut w = child.stdin.take().unwrap();
        if let Some(s) = stdin {
            w.write_all(s.as_bytes()).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let dt = t0.elapsed();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    assert!(!out.stdout.is_empty(), "{args:?}: no output");
    dt
}

#[test]
fn runs_stay_within_three_times_budget() {
    let d = tree();
    let mcp = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_sessions","arguments":{}}}"#;
    let mcp = format!("{mcp}\n");
    let cases: [(&str, &[&str], Option<&str>, Duration); 3] = [
        ("--plain", &["--plain"], None, PLAIN),
        ("--json", &["--json"], None, JSON),
        ("--mcp", &["--mcp"], Some(&mcp), MCP),
    ];
    let _ = time(&["--json"], &d, None); // warm the file cache, not counted
    let mut over = Vec::new();
    for (name, args, stdin, budget) in cases {
        // Best of 2, so one slow scheduler tick does not fail the run.
        let t = time(args, &d, stdin).min(time(args, &d, stdin));
        eprintln!(
            "{name}: {:.3} s (budget {:.3} s, limit {:.3} s)",
            t.as_secs_f64(),
            budget.as_secs_f64(),
            (budget * MARGIN).as_secs_f64()
        );
        if t > budget * MARGIN {
            over.push(format!("{name} took {:.3} s, limit {:.3} s", t.as_secs_f64(), (budget * MARGIN).as_secs_f64()));
        }
    }
    let _ = std::fs::remove_dir_all(&d);
    assert!(over.is_empty(), "over budget: {over:?}");
}
