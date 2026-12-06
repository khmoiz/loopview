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

/// A `[rules]` file the process cannot read gives exactly one stderr line before `--watch` is ready.
#[cfg(unix)]
#[test]
fn unreadable_rules_file_gives_one_stderr_line() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;

    let dir = std::env::temp_dir().join(format!("loopview-rules-unread-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("cc")).unwrap();
    let cfg = dir.join("actions.toml");
    std::fs::write(&cfg, "[rules]\nwaiting_minutes = 5\n").unwrap();
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_to_string(&cfg).is_ok() {
        // Some runners read a mode 000 file (root). The test cannot make the file unreadable there.
        eprintln!("note: mode 000 file still readable here; test skipped");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let mut child = Command::new(BIN)
        .args(["--json", "--watch", "--claude-code"])
        .arg(dir.join("cc"))
        .env("LOOPVIEW_ACTIONS_CONFIG", &cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Lines up to the `ready` line. The rules load runs before the baseline, so its lines come first.
    let (tx, rx) = std::sync::mpsc::channel();
    let stderr = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let ready = line.contains("ready:");
            let _ = tx.send(line);
            if ready {
                break;
            }
        }
    });
    let mut lines = Vec::new();
    while let Ok(line) = rx.recv_timeout(std::time::Duration::from_secs(10)) {
        let ready = line.contains("ready:");
        lines.push(line);
        if ready {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o600));
    let _ = std::fs::remove_dir_all(&dir);
    let before_ready: Vec<&String> = lines.iter().filter(|l| !l.contains("ready:")).collect();
    assert_eq!(before_ready.len(), 1, "{lines:?}");
    assert!(before_ready[0].contains("cannot read") && before_ready[0].contains("permission denied"), "{lines:?}");
}

#[cfg(not(unix))]
#[test]
fn unreadable_rules_file_gives_one_stderr_line() {
    // Windows has no chmod 000. The Unix test covers this line.
    eprintln!("note: the unreadable-file stderr test is Unix only; skipped");
}
