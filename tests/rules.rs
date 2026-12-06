//! `--check` reports each bad `[rules]` key on its own line and exits 1. A good file keeps the normal check. Synthetic config only.
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

fn check_with(name: &str, text: &str) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!("loopview-rules-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("actions.toml");
    std::fs::write(&cfg, text).unwrap();
    // The rules check returns before any data is read. --file is a missing path, so a good file reads nothing real.
    let out = Command::new(BIN)
        .args(["--check", "--file"])
        .arg(dir.join("missing.json"))
        .env("LOOPVIEW_ACTIONS_CONFIG", &cfg)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn bad_rule_fails_check_with_one_line_per_key() {
    let (code, out) = check_with("bad", "[rules]\nwaiting_minutes = 0\nusage_thresholds = [95, 80]\ncolour = 1\n");
    assert_eq!(code, 1, "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines.iter().any(|l| l.contains("waiting_minutes") && l.contains("minutes")), "{out}");
    assert!(lines.iter().any(|l| l.contains("usage_thresholds") && l.contains("ascending")), "{out}");
    assert!(lines.iter().any(|l| l.contains("colour") && l.contains("unknown key")), "{out}");
}

#[test]
fn good_rules_pass_check() {
    let (_, out) = check_with("good", "[rules]\nwaiting_minutes = 5\ndisk_low_gb = 20\nusage_thresholds = [70, 90]\n");
    assert!(!out.contains("[rules]"), "{out}");
}
