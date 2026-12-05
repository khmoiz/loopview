//! `--demo --mcp` removes its temp folder however the process ends. Each test has its own temp folder.
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const DEADLINE: Duration = Duration::from_secs(15);

/// Starts `--demo --mcp` with its temp folder set to `tmp`, so no other run can leave entries there.
fn spawn_mcp(tmp: &Path) -> Child {
    Command::new(BIN)
        .args(["--demo", "--mcp"])
        .env("TMPDIR", tmp)
        .env("TMP", tmp)
        .env("TEMP", tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// A fresh, empty temp folder for one test.
fn temp_for(name: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("demo-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Polls `try_wait` until the child exits. Fails when the deadline passes first.
fn wait_exit(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + DEADLINE;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "loopview did not exit within {DEADLINE:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Every entry left in the temp folder. The folder must be empty after the process exits.
fn leftovers(tmp: &Path) -> Vec<String> {
    std::fs::read_dir(tmp).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

/// Polls until the demo folder exists. It is created after the signal handler is set, so a signal sent now is handled.
#[cfg(unix)]
fn wait_for_demo_folder(tmp: &Path) {
    let deadline = Instant::now() + DEADLINE;
    while !leftovers(tmp).iter().any(|n| n.starts_with("loopview-demo-")) {
        assert!(Instant::now() < deadline, "no demo folder appeared in {}", tmp.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn mcp_removes_its_temp_folder_when_stdin_closes() {
    let tmp = temp_for("stdin");
    let mut child = spawn_mcp(&tmp);
    drop(child.stdin.take());
    let status = wait_exit(&mut child);
    assert!(status.success(), "{status:?}");
    assert_eq!(leftovers(&tmp), Vec::<String>::new());
}

#[cfg(unix)]
fn signal_then_check(sig: &str, expected: i32) {
    use std::os::unix::process::ExitStatusExt;
    let tmp = temp_for(&format!("signal{expected}"));
    let mut child = spawn_mcp(&tmp);
    wait_for_demo_folder(&tmp);
    let sent = Command::new("kill").args([sig, &child.id().to_string()]).status().unwrap();
    assert!(sent.success());
    let status = wait_exit(&mut child);
    // The exit status stays the one the signal gives, so a parent sees the same result as before.
    assert_eq!(status.signal(), Some(expected), "{status:?}");
    assert_eq!(leftovers(&tmp), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn mcp_removes_its_temp_folder_on_sigterm() {
    signal_then_check("-TERM", 15);
}

#[cfg(unix)]
#[test]
fn mcp_removes_its_temp_folder_on_sigint() {
    signal_then_check("-INT", 2);
}
