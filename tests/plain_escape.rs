//! `--plain` escapes control characters from file data, as `--check` does. Demo output is unchanged.
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const GOOD: &str = "tests/fixtures/metrics_good.json";
const QUEUE: &str = "tests/fixtures/queue_fixture.json";

// A JSON file with a raw ESC (\u001b) and BEL (\u0007) in a metric name, a card title and a stage name.
fn write_tainted(name: &str, src: &str, from: &str, to: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(name);
    let text = std::fs::read_to_string(src).unwrap();
    assert!(text.contains(from), "fixture {src} lacks {from}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
    path
}

#[test]
fn plain_escapes_esc_and_bel_in_metric_name_card_title_and_stage() {
    let metrics = write_tainted("loopview_esc_metrics.json", GOOD, "\"pass_at_1\": {", "\"pass_at\\u001b1\\u0007\": {");
    let queue = write_tainted(
        "loopview_esc_queue.json",
        QUEUE,
        "\"title\": \"Invented card that waits on the owner\", \"queue\": \"orchestrator\"",
        "\"title\": \"Invented\\u0007 card\\u001b[31m\", \"queue\": \"orch\\u001bestrator\"",
    );
    let out = Command::new(BIN)
        .args(["--plain", "--file", metrics.to_str().unwrap(), "--queue", queue.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let raw = out.stdout;
    assert!(!raw.iter().any(|&b| b == 0x1b || b == 0x07), "raw control byte in --plain output");
    let text = String::from_utf8(raw).unwrap();
    assert!(text.contains("pass_at\\u{1b}1\\u{7}"), "{text}");
    assert!(text.contains("Invented\\u{7} card\\u{1b}[31m"), "{text}");
    assert!(text.contains("orch\\u{1b}estrator"), "{text}");
    assert!(text.contains("\n") && text.lines().count() > 3, "newlines must survive\n{text}");
    let _ = std::fs::remove_file(metrics);
    let _ = std::fs::remove_file(queue);
}

#[test]
fn demo_plain_has_no_escapes_and_no_control_bytes() {
    let out = Command::new(BIN).args(["--demo", "--plain"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(!out.stdout.iter().any(|&b| b < 0x20 && b != b'\n'), "control byte in demo output");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("\\u{"), "demo output must be unchanged");
}
