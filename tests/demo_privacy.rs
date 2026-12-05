//! `--demo` never reads real agent data. HOME points at a fake folder with a fake real Codex session whose cwd
//! holds a marker. No `--demo` mode may print the marker, and `--demo --check --usage` prints only the demo line.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const MARKER: &str = "/fake-real-marker-7d2e";
const DEMO_USAGE: &str = "usage check: no demo data\n";

/// A fake home with one fake real Codex session (cwd = MARKER) and an empty Claude Code folder.
fn fake_home(name: &str) -> PathBuf {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("privacy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let day = home.join(".codex/sessions/2026/12/05");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::create_dir_all(home.join(".claude/projects")).unwrap();
    let session = format!(
        "{{\"timestamp\": \"2026-12-05T10:00:00.000Z\", \"type\": \"session_meta\", \"payload\": {{\"id\": \"fake-real-0001\", \"cwd\": \"{MARKER}\", \"source\": \"cli\"}}}}\n\
         {{\"timestamp\": \"2026-12-05T10:00:01.000Z\", \"type\": \"turn_context\", \"payload\": {{\"model\": \"model-x\", \"cwd\": \"{MARKER}\"}}}}\n\
         {{\"timestamp\": \"2026-12-05T10:00:02.000Z\", \"type\": \"token_usage_record\", \"payload\": {{\"response_id\": \"resp-fake\", \"usage\": {{\"input_tokens\": 20, \"output_tokens\": 2}}}}}}\n"
    );
    std::fs::write(day.join("rollout-fake.jsonl"), session).unwrap();
    home
}

/// Runs loopview with HOME and the XDG folders under `home`, feeds `stdin`, and returns stdout + stderr and the exit success.
fn run(home: &Path, args: &[&str], stdin: &str) -> (String, bool) {
    let tmp = home.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let mut child = Command::new(BIN)
        .args(args)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("TMPDIR", &tmp)
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (text, out.status.success())
}

#[test]
fn demo_check_usage_prints_only_the_demo_line() {
    let home = fake_home("usage");
    let (text, ok) = run(&home, &["--demo", "--check", "--usage"], "");
    assert!(ok, "exit must be 0: {text}");
    assert_eq!(text, DEMO_USAGE, "the usage check must not read the fake real session");
}

#[test]
fn real_usage_check_reads_the_fake_session() {
    // Control: without --demo the fake session is read, so the test above proves something.
    let home = fake_home("control");
    let (text, _) = run(&home, &["--check", "--usage"], "");
    assert_ne!(text, DEMO_USAGE, "control must read the fake session");
}

#[test]
fn every_demo_mode_leaves_the_fake_real_session_out() {
    let home = fake_home("modes");
    let call = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"list_sessions\",\"arguments\":{}}}\n";
    let modes: [(&[&str], &str); 6] = [
        (&["--demo", "--json"], ""),
        (&["--demo", "--plain"], ""),
        (&["--demo", "--check"], ""),
        (&["--demo", "--mcp"], call),
        (&["--demo", "--watch", "--json"], ""),
        (&["--demo", "--check", "--usage"], ""),
    ];
    for (args, stdin) in modes {
        let (text, _) = run(&home, args, stdin);
        assert!(!text.contains(MARKER), "{args:?} printed the fake real session: {text}");
    }
}
