//! `--demo` temp folders: removed at a normal exit, and swept when a dead run left one behind.
//! Each test uses its own temp folder, set as TMPDIR, TMP and TEMP for the child.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const DEADLINE: Duration = Duration::from_secs(15);
#[cfg(unix)]
const PREFIX: &str = "loopview-demo-";

/// A fresh temp folder for one test. Names carry this test process id, so runs do not collide.
fn temp_for(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("demo-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Starts `--demo <extra>` with the temp folder set to `tmp`.
fn spawn_demo(tmp: &Path, extra: &[&str]) -> Child {
    let mut args = vec!["--demo"];
    args.extend_from_slice(extra);
    Command::new(BIN)
        .args(&args)
        .env("TMPDIR", tmp)
        .env("TMP", tmp)
        .env("TEMP", tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// Runs `--demo <extra>` to the end and returns its status.
fn run_demo(tmp: &Path, extra: &[&str]) -> ExitStatus {
    wait_exit(&mut spawn_demo(tmp, extra))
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

/// Every entry name in the temp folder.
fn entries(tmp: &Path) -> Vec<String> {
    std::fs::read_dir(tmp).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

/// The pid of a process that has exited and been reaped, so no live process has it.
#[cfg(unix)]
fn dead_pid() -> u32 {
    let mut child = Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

#[test]
fn mcp_removes_its_temp_folder_when_stdin_closes() {
    let tmp = temp_for("stdin");
    let mut child = spawn_demo(&tmp, &["--mcp"]);
    drop(child.stdin.take());
    let status = wait_exit(&mut child);
    assert!(status.success(), "{status:?}");
    assert_eq!(entries(&tmp), Vec::<String>::new());
}

// Needs a process list; Windows has none, so age decides and a new folder stays (#268).
#[cfg(unix)]
#[test]
fn sweep_removes_the_folder_of_a_dead_run_and_keeps_a_live_one() {
    let tmp = temp_for("sweep");
    let dead_dir = tmp.join(format!("{PREFIX}{}-1", dead_pid()));
    let live_dir = tmp.join(format!("{PREFIX}{}-1", std::process::id()));
    std::fs::create_dir_all(&dead_dir).unwrap();
    std::fs::create_dir_all(&live_dir).unwrap();
    assert!(run_demo(&tmp, &["--plain"]).success());
    assert!(!dead_dir.exists(), "folder of a dead pid stayed");
    assert!(live_dir.exists(), "folder of a live pid was removed");
}

#[cfg(unix)]
#[test]
fn sweep_never_follows_a_symlink() {
    let tmp = temp_for("symlink");
    let target = tmp.join("target-dir");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("keep.txt"), b"keep").unwrap();
    let link = tmp.join(format!("{PREFIX}{}-1", dead_pid()));
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(run_demo(&tmp, &["--plain"]).success());
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "symlink was removed");
    assert_eq!(std::fs::read(target.join("keep.txt")).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn kill_9_leaves_a_folder_that_the_next_run_sweeps() {
    let tmp = temp_for("kill9");
    let mut child = spawn_demo(&tmp, &["--mcp"]);
    let killed = child.id();
    let prefix = format!("{PREFIX}{killed}-");
    // The folder appears after startup, so the kill hits a run that has made its folder.
    let deadline = Instant::now() + DEADLINE;
    while !entries(&tmp).iter().any(|n| n.starts_with(&prefix)) {
        assert!(Instant::now() < deadline, "no demo folder appeared");
        std::thread::sleep(Duration::from_millis(10));
    }
    let sent = Command::new("kill").args(["-9", &killed.to_string()]).status().unwrap();
    assert!(sent.success());
    wait_exit(&mut child);
    assert!(run_demo(&tmp, &["--plain"]).success());
    let left: Vec<_> = entries(&tmp).into_iter().filter(|n| n.starts_with(&prefix)).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn sweep_keeps_names_that_are_not_exact_demo_names() {
    let tmp = temp_for("badnames");
    let odd = tmp.join("loopview-demo-+12-+5");
    std::fs::create_dir_all(&odd).unwrap();
    assert!(run_demo(&tmp, &["--plain"]).success());
    assert!(odd.exists(), "a name with a sign was swept");
}
