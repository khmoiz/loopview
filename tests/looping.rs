//! `looping` health (#148): the same tool fails LOOP_THRESHOLD times in a row at the end of a transcript.
//! Every transcript here is invented and written to its own temp folder.
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use loopview::claude::{self, LOOP_THRESHOLD};
use loopview::codex;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Epoch seconds as `YYYY-MM-DDTHH:MM:SSZ` (civil-from-days).
fn iso(t: i64) -> String {
    let (days, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// One request per call: a tool_use of `name`, then its result (`err` = is_error).
fn claude_lines(calls: &[(&str, bool)], t: i64) -> String {
    let mut out = String::new();
    for (n, (name, err)) in calls.iter().enumerate() {
        let ts = iso(t + n as i64);
        out += &format!(
            r#"{{"type":"assistant","sessionId":"loop0001","timestamp":"{ts}","cwd":"/work/none","requestId":"r{n}","message":{{"model":"model-a","content":[{{"type":"tool_use","id":"tu{n}","name":"{name}","input":{{}}}}],"usage":{{"input_tokens":1,"output_tokens":1}}}}}}"#
        );
        out.push('\n');
        out += &format!(
            r#"{{"type":"user","sessionId":"loop0001","timestamp":"{ts}","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu{n}","is_error":{err}}}]}}}}"#
        );
        out.push('\n');
    }
    out
}

fn claude_dir(tag: &str, calls: &[(&str, bool)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loopview-loop-{tag}-{}", std::process::id()));
    let proj = dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("loop0001.jsonl"), claude_lines(calls, now() - 30)).unwrap();
    dir
}

fn read_claude(tag: &str, calls: &[(&str, bool)]) -> claude::Session {
    let dir = claude_dir(tag, calls);
    let s = claude::read_dir(&dir).sessions.remove(0);
    std::fs::remove_dir_all(&dir).unwrap();
    s
}

#[test]
fn threshold_is_three() {
    assert_eq!(LOOP_THRESHOLD, 3);
}

#[test]
fn same_tool_failing_three_times_loops_and_marks_its_rows() {
    let s = read_claude("same", &[("Read", false), ("Bash", true), ("Bash", true), ("Bash", true)]);
    assert!(s.looping);
    assert_eq!(s.requests.iter().map(|r| r.repeat).collect::<Vec<_>>(), [false, true, true, true]);
}

#[test]
fn three_errors_from_three_tools_do_not_loop() {
    let s = read_claude("diff", &[("Bash", true), ("Edit", true), ("Write", true)]);
    assert!(!s.looping);
    assert_eq!(s.tool_errors, 3);
    assert!(s.requests.iter().all(|r| !r.repeat));
}

#[test]
fn a_success_ends_the_run_and_two_fails_are_not_enough() {
    assert!(!read_claude("ok", &[("Bash", true), ("Bash", true), ("Bash", false), ("Bash", true)]).looping);
    assert!(!read_claude("two", &[("Bash", true), ("Bash", true)]).looping);
}

fn codex_text(codes: &[i64]) -> String {
    let mut out =
        r#"{"timestamp":"2026-01-02T10:00:00Z","type":"session_meta","payload":{"id":"cx-loop","cwd":"/work/none"}}"#
            .to_string();
    out.push('\n');
    for (n, c) in codes.iter().enumerate() {
        out += &format!(
            r#"{{"timestamp":"2026-01-02T10:01:00Z","type":"response_item","payload":{{"type":"function_call","name":"shell"}}}}
{{"timestamp":"2026-01-02T10:01:01Z","type":"event_msg","payload":{{"type":"item_completed","item":{{"type":"CommandExecution","exit_code":{c}}}}}}}
{{"timestamp":"2026-01-02T10:01:02Z","type":"token_usage_record","payload":{{"response_id":"r{n}","usage":{{"input_tokens":1,"output_tokens":1}}}}}}
"#
        );
    }
    out
}

#[test]
fn codex_three_failed_commands_loop_and_a_success_resets() {
    let (s, _) = codex::read_file(std::io::Cursor::new(codex_text(&[0, 2, 2, 2])), "x");
    assert!(s.looping);
    assert_eq!(s.requests.iter().map(|r| r.repeat).collect::<Vec<_>>(), [false, true, true, true]);
    let (s, _) = codex::read_file(std::io::Cursor::new(codex_text(&[2, 2, 0, 2])), "x");
    assert!(!s.looping);
}

fn run(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_loopview")).args(args).output().unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn check_exits_non_zero_with_one_looping_line() {
    let dir = claude_dir("check", &[("Bash", true), ("Bash", true), ("Bash", true)]);
    let (code, out) = run(&["--check", "--claude-code", dir.to_str().unwrap()]);
    let other = claude_dir("checkok", &[("Bash", true), ("Edit", true), ("Write", true)]);
    let (ok_code, ok_out) = run(&["--check", "--claude-code", other.to_str().unwrap()]);
    for d in [&dir, &other] {
        std::fs::remove_dir_all(d).unwrap();
    }
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("session loop0001: looping"), "{out}");
    assert_eq!(out.lines().filter(|l| l.starts_with("error sessions (looping)")).count(), 1, "{out}");
    assert_eq!(ok_code, Some(0), "{ok_out}");
    assert!(!ok_out.contains("looping"), "{ok_out}");
}

#[test]
fn json_carries_looping_health() {
    let dir = claude_dir("json", &[("Bash", true), ("Bash", true), ("Bash", true)]);
    let (code, out) = run(&["--json", "--claude-code", dir.to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(code, Some(0), "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["sessions"][0]["health"], "looping", "{out}");
    let demo = run(&["--demo", "--json"]).1;
    let v: serde_json::Value = serde_json::from_str(&demo).unwrap();
    let n = v["sessions"].as_array().unwrap().iter().filter(|s| s["health"] == "looping").count();
    assert_eq!(n, 1);
}
