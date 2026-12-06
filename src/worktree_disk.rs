//! Dry run (`--dry-clean`): the build folders (`target/`) of git worktrees that are safe to clean.
//! The dry run is read only: it runs `git`, and `lsof` for the process check. It prints a confirm code (a hash
//! of the list). `--clean --confirm <code>` deletes the listed `target/` folders only when the code still matches.
//! Safe means all three hold: the branch is merged into the default branch, the worktree is clean (the build
//! folder itself does not count), and no live process has the worktree folder (or a folder inside it) as cwd.
//! Windows: no process check (no cwd lookup in std), so nothing is listed as safe there.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde_json::{json, Value};

use crate::check::visible;

/// The build folder name in each worktree (Cargo's default).
pub const BUILD_DIR: &str = "target";

/// One worktree from `git worktree list --porcelain`.
#[derive(Debug, Clone, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    /// Short branch name; None for a detached HEAD.
    pub branch: Option<String>,
    pub bare: bool,
    pub prunable: bool,
}

/// A worktree whose build folder is safe to clean.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub branch: Option<String>,
    /// Size of the build folder in bytes. None when it cannot be read fully (no data).
    pub bytes: Option<u64>,
    /// The merge rule that matched.
    pub merged_by: Merge,
}

/// The rule that shows a branch as merged. Checked in this order: the first match wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    /// The branch tip is an ancestor of the default branch (merge or fast-forward).
    Ancestor,
    /// The branch change has the same patch id as one commit on the default branch (squash merge).
    Squash,
    /// The upstream is gone and the branch tip tree equals a tree on the default branch (rebase merge).
    SameTree,
}

impl Merge {
    pub fn name(self) -> &'static str {
        match self {
            Merge::Ancestor => "ancestor",
            Merge::Squash => "squash",
            Merge::SameTree => "same_tree",
        }
    }
}

/// Result of the merge check for one branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Merged(Merge),
    NotMerged,
    /// The walk hit the commit cap and no rule matched, so loopview cannot tell.
    NoData,
}

/// The most default-branch commits that the squash and tree checks read.
pub const WALK_CAP: usize = 500;

/// The result of one dry run.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// Default branch name used for the merge test (None when it cannot be found).
    pub default_branch: Option<String>,
    pub safe: Vec<Entry>,
    /// Worktrees with a build folder that failed a check (not merged, dirty, or in use).
    pub skipped: usize,
    /// Worktrees the check could not decide (process check failed, or merge walk past the cap), with the reason.
    pub no_data: Vec<NoData>,
}

/// A worktree with a build folder that has no data for a check. `reason` says which check and why.
#[derive(Debug, Clone, PartialEq)]
pub struct NoData {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub reason: String,
}

/// Parses `git worktree list --porcelain`: blocks separated by blank lines, one `worktree <path>` line each.
pub fn parse_worktrees(text: &str) -> Vec<Worktree> {
    let mut out = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in text.split('\0').chain(std::iter::once("")) {
        if line.is_empty() {
            if let Some(w) = cur.take() {
                out.push(w);
            }
        } else if let Some(p) = line.strip_prefix("worktree ") {
            cur = Some(Worktree { path: PathBuf::from(p), branch: None, bare: false, prunable: false });
        } else if let Some(w) = cur.as_mut() {
            if let Some(b) = line.strip_prefix("branch refs/heads/") {
                w.branch = Some(b.to_string());
            } else if line == "bare" {
                w.bare = true;
            } else if line.starts_with("prunable") {
                w.prunable = true;
            }
        }
    }
    out
}

/// Total size in bytes of a folder tree. Symlinks are not followed. None when any entry cannot be read.
pub fn dir_bytes(path: &Path) -> Option<u64> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(path).ok()? {
        let entry = entry.ok()?;
        let meta = std::fs::symlink_metadata(entry.path()).ok()?;
        if meta.is_dir() {
            total = total.checked_add(dir_bytes(&entry.path())?)?;
        } else if meta.is_file() {
            total = total.checked_add(meta.len())?;
        }
    }
    Some(total)
}

/// Human size: B, KB, MB, GB, TB (1024 steps, one decimal from KB up). Used by plain output only.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Runs git in `dir` and returns stdout when it exits 0.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The default branch as a ref name: `origin/HEAD` when set, else `main`, else `master`. None when none exists.
pub fn default_branch(repo: &Path) -> Option<String> {
    if let Some(s) = git(repo, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]) {
        let s = s.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    ["main", "master"]
        .into_iter()
        .find(|b| git(repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{b}")]).is_some())
        .map(str::to_string)
}

/// True when `branch` is an ancestor of (merged into) `default`. None when git cannot tell.
pub fn is_merged(repo: &Path, branch: &str, default: &str) -> Option<bool> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["merge-base", "--is-ancestor", &format!("refs/heads/{branch}"), default])
        .output()
        .ok()?;
    match out.status.code()? {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

/// Runs git in `dir` with `input` on stdin. Returns stdout when git exits 0. The input is written from a thread,
/// so a large input cannot block on a full pipe.
fn git_in(dir: &Path, args: &[&str], input: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let data = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let out = child.wait_with_output().ok()?;
    let _ = writer.join();
    out.status.success().then_some(out.stdout)
}

/// Patch ids from `git patch-id --stable` output: the first field of each line, with its commit id (may be empty).
fn patch_ids(out: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(out)
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            Some((f.next()?.to_string(), f.next().unwrap_or("").to_string()))
        })
        .collect()
}

/// Commit ids on `range` (`base..default`). None when there are more than WALK_CAP, or git fails.
fn capped_commits(repo: &Path, range: &str) -> Option<Vec<String>> {
    let out = git(repo, &["log", "--format=%H", &format!("--max-count={}", WALK_CAP + 1), range])?;
    let ids: Vec<String> = out.lines().map(str::to_string).collect();
    (ids.len() <= WALK_CAP).then_some(ids)
}

/// The upstream of `branch` is gone (its remote branch was deleted or pruned).
pub fn upstream_gone(repo: &Path, branch: &str) -> bool {
    git(repo, &["for-each-ref", "--format=%(upstream:track)", &format!("refs/heads/{branch}")])
        .is_some_and(|t| t.contains("[gone]"))
}

/// Merge check for `branch` against `default`, in the order: ancestor, squash (patch id), same tree (only when
/// the upstream is gone). `upstream_gone` is passed in so the caller decides it once.
pub fn check_merged(repo: &Path, branch: &str, default: &str, upstream_gone: bool) -> Check {
    if is_merged(repo, branch, default) == Some(true) {
        return Check::Merged(Merge::Ancestor);
    }
    let branch_ref = format!("refs/heads/{branch}");
    let Some(base) = git(repo, &["merge-base", default, &branch_ref]).map(|s| s.trim().to_string()) else {
        return Check::NotMerged;
    };
    let range = format!("{base}..{default}");
    let capped = capped_commits(repo, &range).is_none();
    if !capped {
        // Squash: the branch change since base has the same patch id as one default-branch commit since base.
        if let Some(diff) =
            git(repo, &["diff", "--no-color", &base, &branch_ref, "--", ".", &format!(":(exclude){BUILD_DIR}")])
                .filter(|d| !d.is_empty())
        {
            if let Some(branch_pid) = git_in(repo, &["patch-id", "--stable"], diff.as_bytes())
                .and_then(|o| patch_ids(&o).into_iter().next())
                .map(|(pid, _)| pid)
            {
                let exclude = format!(":(exclude){BUILD_DIR}");
                let log = git(
                    repo,
                    &["log", "-p", "--no-color", &format!("--max-count={WALK_CAP}"), &range, "--", ".", &exclude],
                );
                let commits = log.and_then(|l| git_in(repo, &["patch-id", "--stable"], l.as_bytes()));
                let found = commits.is_some_and(|o| patch_ids(&o).iter().any(|(pid, _)| *pid == branch_pid));
                if found {
                    return Check::Merged(Merge::Squash);
                }
            }
        }
        // Same tree: upstream gone and the tip tree equals a tree on the default branch since base.
        if upstream_gone {
            if let Some(tree) =
                git(repo, &["rev-parse", &format!("{branch_ref}^{{tree}}")]).map(|t| t.trim().to_string())
            {
                let trees = git(repo, &["log", "--format=%T", &format!("--max-count={WALK_CAP}"), &range]);
                if trees.is_some_and(|t| t.lines().any(|x| x == tree)) {
                    return Check::Merged(Merge::SameTree);
                }
            }
        }
        return Check::NotMerged;
    }
    Check::NoData
}

/// True when the worktree has no change. The build folder is left out of the check.
/// None when git status fails.
pub fn is_clean(worktree: &Path) -> Option<bool> {
    let text = git(worktree, &["status", "--porcelain", "--", ".", &format!(":(exclude){BUILD_DIR}")])?;
    Some(text.trim().is_empty())
}

/// Why a worktree has no data for the process check.
pub const REASON_PROCESS_FAILED: &str = "process check failed";
pub const REASON_NO_WINDOWS_CHECK: &str = "process check not available on Windows";

/// The cwd of each live process, from `lsof` on Unix. Fails closed: `Err` when lsof cannot run, exits non-zero,
/// or on Windows (no check). The caller then lists nothing.
pub fn live_cwds() -> Result<Vec<PathBuf>, &'static str> {
    if cfg!(windows) {
        return Err(REASON_NO_WINDOWS_CHECK);
    }
    let out = Command::new("lsof")
        .args(["-a", "-d", "cwd", "-Fn"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|_| REASON_PROCESS_FAILED)?;
    if !out.status.success() {
        return Err(REASON_PROCESS_FAILED);
    }
    // lsof -F: a `n` line holds a name (here the cwd path).
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.strip_prefix('n')).map(PathBuf::from).collect())
}

/// True when a live cwd is the worktree folder or inside it. Paths are compared canonical (macOS /var vs /private/var).
pub fn in_use(worktree: &Path, cwds: &[PathBuf]) -> bool {
    let wt = std::fs::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
    cwds.iter().any(|c| {
        let c = std::fs::canonicalize(c).unwrap_or_else(|_| c.clone());
        c.starts_with(&wt)
    })
}

/// Runs the dry run for the repo at `repo`. Errors when `repo` is not a git repo.
pub fn scan(repo: &Path) -> Result<Report, String> {
    let list = git(repo, &["worktree", "list", "--porcelain", "-z"]).ok_or_else(|| {
        format!(
            "not a git repo: {}. pass a repo, not a folder of worktrees: loopview --dry-clean <repo>",
            repo.display()
        )
    })?;
    let default = default_branch(repo);
    // Fails closed: when the process check cannot run, no worktree is listed.
    let cwds = live_cwds();
    let mut report = Report { default_branch: default.clone(), ..Report::default() };
    for wt in parse_worktrees(&list) {
        let build = wt.path.join(BUILD_DIR);
        // No build folder means nothing to free, so it is not counted at all.
        let Ok(meta) = std::fs::symlink_metadata(&build) else { continue };
        if wt.bare || wt.prunable || !meta.is_dir() {
            continue;
        }
        let live = match &cwds {
            Ok(list) => in_use(&wt.path, list),
            Err(reason) => {
                report.no_data.push(NoData {
                    path: wt.path.clone(),
                    branch: wt.branch.clone(),
                    reason: reason.to_string(),
                });
                continue;
            }
        };
        let merge = match (&wt.branch, &default) {
            (Some(b), Some(d)) => check_merged(repo, b, d, upstream_gone(repo, b)),
            _ => Check::NotMerged,
        };
        let clean = is_clean(&wt.path);
        match merge {
            Check::NoData => report.no_data.push(NoData {
                path: wt.path.clone(),
                branch: wt.branch.clone(),
                reason: format!("merge check stopped at {WALK_CAP} commits"),
            }),
            Check::Merged(by) if clean == Some(true) && !live => {
                report.safe.push(Entry {
                    path: wt.path.clone(),
                    branch: wt.branch.clone(),
                    bytes: dir_bytes(&build),
                    merged_by: by,
                });
            }
            _ => report.skipped += 1,
        }
    }
    report.safe.sort_by(|a, b| a.path.cmp(&b.path));
    report.no_data.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(report)
}

/// JSON shape. Sizes in bytes. A missing value is null. `bytes_total` is null when any size is unknown.
pub fn to_json(report: &Report, repo: &Path) -> Value {
    let total: Option<u64> = report.safe.iter().try_fold(0u64, |acc, e| e.bytes.and_then(|b| acc.checked_add(b)));
    let safe: Vec<Value> = report
        .safe
        .iter()
        .map(|e| json!({ "path": e.path.display().to_string(), "branch": e.branch, "bytes": e.bytes, "merged_by": e.merged_by.name() }))
        .collect();
    let no_data: Vec<Value> = report
        .no_data
        .iter()
        .map(|n| json!({ "path": n.path.display().to_string(), "branch": n.branch, "reason": n.reason }))
        .collect();
    json!({
        "schema_version": 1,
        "dry_run": true,
        "repo": repo.display().to_string(),
        "default_branch": report.default_branch,
        "safe": safe,
        "bytes_total": if report.safe.is_empty() { json!(0) } else { json!(total) },
        "skipped": report.skipped,
        "no_data": no_data,
    })
}

/// Plain text: one line per safe folder, then a total and the skipped count. No escape codes.
pub fn to_plain(report: &Report) -> String {
    let mut out = String::new();
    let n = report.safe.len();
    let total: Option<u64> = report.safe.iter().try_fold(0u64, |acc, e| e.bytes.and_then(|b| acc.checked_add(b)));
    let total_text = match total {
        _ if n == 0 => "0 B".to_string(),
        Some(t) => human_bytes(t),
        None => "no data".to_string(),
    };
    out.push_str(&format!("Dry clean: {n} safe build folder(s), {total_text}. Nothing was deleted.\n"));
    for e in &report.safe {
        let size = e.bytes.map(human_bytes).unwrap_or_else(|| "no data".to_string());
        let branch = visible(e.branch.as_deref().unwrap_or("no data"));
        out.push_str(&format!("{}  {branch}  {size}\n", visible(&e.path.display().to_string())));
    }
    for d in &report.no_data {
        let branch = visible(d.branch.as_deref().unwrap_or("no data"));
        out.push_str(&format!(
            "no data: {}  {branch}  {}\n",
            visible(&d.path.display().to_string()),
            visible(&d.reason)
        ));
    }
    out.push_str(&format!(
        "Skipped: {} (not merged, not clean, or in use). No data: {}.\n",
        report.skipped,
        report.no_data.len()
    ));
    out
}

/// Runs the dry run for `--dry-clean [DIR]` and prints JSON or plain text. Exit 1 when DIR is not a git repo.
pub fn run(repo: &Path, json_out: bool) -> ExitCode {
    match scan(repo) {
        Ok(report) => {
            print_dry(&report, repo, json_out);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("loopview: {}", visible(&e));
            ExitCode::from(1)
        }
    }
}

/// Skip reason when the audit line cannot be written before a delete.
pub const REASON_NO_LOG: &str = "cannot write the actions log";

/// Exit code of `--clean` when the confirm code does not match the list now.
pub const EXIT_CODE_MISMATCH: u8 = 4;

/// The confirm code: 8 hex digits, a hash (FNV-1a 64) of the exact candidate list. Each entry gives its path,
/// branch, merge rule and size in whole KB (rounded up; null size is `-`). A changed list gives a new code.
pub fn confirm_code(report: &Report) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for e in &report.safe {
        let kb = e.bytes.map(|b| b.div_ceil(1024).to_string()).unwrap_or_else(|| "-".into());
        let line =
            format!("{}\0{}\0{}\0{kb}\n", e.path.display(), e.branch.as_deref().unwrap_or(""), e.merged_by.name());
        for b in line.bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{:08x}", (h >> 32) ^ (h & 0xffff_ffff))
}

/// Deletes `<worktree>/target` only. The worktree must be in `roots` (the `git worktree list` paths). Refuses a
/// symlink `target` (not followed), a canonical parent that is not the worktree root, and a name that is not
/// `target`. `remove_dir_all` removes a symlink inside the folder as a link and does not follow it.
/// Returns the bytes freed (None when the size cannot be read).
pub fn remove_build_dir(worktree: &Path, roots: &[PathBuf]) -> Result<Option<u64>, String> {
    let wt = std::fs::canonicalize(worktree).map_err(|_| "worktree not found".to_string())?;
    if !roots.iter().any(|r| std::fs::canonicalize(r).is_ok_and(|r| r == wt)) {
        return Err("not a listed worktree".into());
    }
    let build = wt.join(BUILD_DIR);
    let meta = std::fs::symlink_metadata(&build).map_err(|_| "no build folder".to_string())?;
    if meta.file_type().is_symlink() {
        return Err("build folder is a symlink".into());
    }
    if !meta.is_dir() {
        return Err("build folder is not a folder".into());
    }
    let real = std::fs::canonicalize(&build).map_err(|_| "build folder not found".to_string())?;
    if real.parent() != Some(wt.as_path()) || real.file_name() != Some(std::ffi::OsStr::new(BUILD_DIR)) {
        return Err("build folder is not <worktree>/target".into());
    }
    let bytes = dir_bytes(&real);
    std::fs::remove_dir_all(&real).map_err(|e| format!("delete failed: {}", e.kind()))?;
    Ok(bytes)
}

/// Re-checks one candidate just before its delete: still a listed worktree on the same branch, still merged,
/// clean, and no live process cwd in it. Fails closed. Returns the reason when it changed.
fn recheck(repo: &Path, e: &Entry, default: &str) -> Result<Vec<PathBuf>, String> {
    let list = git(repo, &["worktree", "list", "--porcelain", "-z"]).ok_or("worktree list failed")?;
    let wts = parse_worktrees(&list);
    if !wts.iter().any(|w| w.path == e.path && w.branch == e.branch && !w.prunable) {
        return Err("worktree changed".into());
    }
    let branch = e.branch.as_deref().ok_or("no branch")?;
    if !matches!(check_merged(repo, branch, default, upstream_gone(repo, branch)), Check::Merged(_)) {
        return Err("not merged".into());
    }
    if is_clean(&e.path) != Some(true) {
        return Err("not clean".into());
    }
    let cwds = live_cwds().map_err(str::to_string)?;
    if in_use(&e.path, &cwds) {
        return Err("in use".into());
    }
    Ok(wts.into_iter().map(|w| w.path).collect())
}

/// One deleted folder, or one skipped with its reason.
#[derive(Debug, Default, PartialEq)]
pub struct CleanResult {
    pub freed: Vec<(Entry, Option<u64>)>,
    pub skipped: Vec<(Entry, String)>,
    /// Folders whose result line could not be written to the actions log.
    pub result_lost: Vec<PathBuf>,
}

/// Name of the clean lock. It sits next to the actions log.
pub const LOCK_FILE: &str = "clean.lock";
/// Printed (on stderr) when a second `--clean` finds the lock held.
pub const LOCK_HELD_MSG: &str = "another clean is running";
/// Windows has no pid check here: a lock older than this is stale.
const LOCK_STALE_WINDOWS: std::time::Duration = std::time::Duration::from_secs(3600);

/// The clean lock path: the actions log's folder, file `clean.lock`.
pub fn lock_path() -> PathBuf {
    crate::actions::log_path().with_file_name(LOCK_FILE)
}

/// Exclusive lock for one `--clean` run. The file holds the pid. Removed on drop, on every exit path.
#[derive(Debug)]
pub struct CleanLock {
    path: PathBuf,
}

impl Drop for CleanLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Debug, PartialEq)]
pub enum LockError {
    Held,
    Io(String),
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // Signal 0 sends nothing. 0 = alive; EPERM (1) = alive, owned by another user.
    // SAFETY: kill with signal 0 has no effect on the target.
    let r = unsafe { kill(pid as i32, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(1)
}

#[cfg(not(unix))]
fn pid_alive(pid: u32) -> bool {
    let _ = pid;
    true
}

fn lock_pid(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Stale when the pid in the lock is not alive (Unix). A lock with no readable pid is held: it may be
/// mid-write. On Windows: stale when older than one hour by mtime.
fn lock_is_stale(path: &Path) -> bool {
    if cfg!(unix) {
        return lock_pid(path).is_some_and(|pid| !pid_alive(pid));
    }
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > LOCK_STALE_WINDOWS)
}

/// Takes the lock with create_new. A stale lock is taken over, with one log line. A live one gives `Held`.
pub fn take_lock(path: &Path, log: &Path, now: i64) -> Result<CleanLock, LockError> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| LockError::Io(e.to_string()))?;
    }
    for _ in 0..2 {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut file) => {
                if let Err(e) = writeln!(file, "{}", std::process::id()) {
                    let _ = std::fs::remove_file(path);
                    return Err(LockError::Io(e.to_string()));
                }
                return Ok(CleanLock { path: path.to_path_buf() });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !lock_is_stale(path) {
                    return Err(LockError::Held);
                }
                let old = lock_pid(path).map_or_else(|| "unknown".to_string(), |p| p.to_string());
                if std::fs::remove_file(path).is_err() {
                    return Err(LockError::Held);
                }
                let at = crate::data::iso_utc(now);
                let _ = crate::actions::append_log(log, &format!("{at}\tclean\tlock\ttaken over from pid {old}\t-\n"));
            }
            Err(e) => return Err(LockError::Io(e.to_string())),
        }
    }
    Err(LockError::Held)
}

/// Test hook. `LOOPVIEW_CLEAN_TEST_PAUSE_MS` sleeps at two points of a run, so a test can act in between.
/// Unset in real use.
fn test_pause() {
    if let Some(ms) = std::env::var("LOOPVIEW_CLEAN_TEST_PAUSE_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Writes one result line. On failure prints one warning that names the folder, and returns false.
fn result_written(log: &Path, line: &str, folder: &Path) -> bool {
    let ok = crate::actions::append_log(log, line).is_ok();
    if !ok {
        eprintln!("loopview: result not written for {}", visible(&folder.display().to_string()));
    }
    ok
}

/// Deletes the build folder of each candidate in `report`, re-checked one by one. Logs each delete to `log`.
pub fn clean(repo: &Path, report: &Report, log: &Path, now: i64) -> CleanResult {
    let mut res = CleanResult::default();
    for e in &report.safe {
        let checked = match &report.default_branch {
            Some(d) => recheck(repo, e, d),
            None => Err("no default branch".into()),
        };
        let roots = match checked {
            Ok(r) => r,
            Err(r) => {
                res.skipped.push((e.clone(), r));
                continue;
            }
        };
        let name = visible(&e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let at = crate::data::iso_utc(now);
        let by = e.merged_by.name();
        // The audit line goes first. No log line, no delete.
        if crate::actions::append_log(log, &format!("{at}\tclean\t{name}\tremoving\t{by}\n")).is_err() {
            res.skipped.push((e.clone(), REASON_NO_LOG.into()));
            continue;
        }
        test_pause();
        match remove_build_dir(&e.path, &roots) {
            Ok(bytes) => {
                let size = bytes.map(|b| b.to_string()).unwrap_or_else(|| "no data".into());
                if !result_written(log, &format!("{at}\tclean\t{name}\t{size} bytes\t{by}\n"), &e.path) {
                    res.result_lost.push(e.path.clone());
                }
                res.freed.push((e.clone(), bytes));
            }
            Err(r) => {
                if !result_written(log, &format!("{at}\tclean\t{name}\t{}\t{by}\n", visible(&r)), &e.path) {
                    res.result_lost.push(e.path.clone());
                }
                res.skipped.push((e.clone(), r));
            }
        }
    }
    res
}

/// JSON of a clean run: freed bytes per folder and in total, and the skipped list with reasons.
pub fn clean_json(res: &CleanResult, repo: &Path) -> Value {
    let total: u64 = res.freed.iter().filter_map(|(_, b)| *b).sum();
    let freed: Vec<Value> = res
        .freed
        .iter()
        .map(|(e, b)| json!({ "path": e.path.display().to_string(), "branch": e.branch, "bytes_freed": b, "merged_by": e.merged_by.name() }))
        .collect();
    let skipped: Vec<Value> = res
        .skipped
        .iter()
        .map(|(e, r)| json!({ "path": e.path.display().to_string(), "branch": e.branch, "reason": r }))
        .collect();
    let mut v = json!({ "schema_version": 1, "dry_run": false, "repo": repo.display().to_string(), "freed": freed, "bytes_freed_total": total, "skipped": skipped });
    if !res.result_lost.is_empty() {
        v["log"] = json!("result not written");
    }
    v
}

/// Plain text of a clean run. Paths and reasons are escaped.
pub fn clean_plain(res: &CleanResult) -> String {
    let total: u64 = res.freed.iter().filter_map(|(_, b)| *b).sum();
    let mut out = format!("Clean: {} build folder(s) deleted, {} freed.\n", res.freed.len(), human_bytes(total));
    for (e, b) in &res.freed {
        let size = b.map(human_bytes).unwrap_or_else(|| "no data".into());
        out.push_str(&format!("deleted: {}/{BUILD_DIR}  {size}\n", visible(&e.path.display().to_string())));
    }
    for (e, r) in &res.skipped {
        out.push_str(&format!("skipped: {}  {}\n", visible(&e.path.display().to_string()), visible(r)));
    }
    out
}

/// Runs `--clean [DIR] --confirm <code>`. Exit 4 and the new list when the code does not match; deletes nothing.
pub fn run_clean(repo: &Path, code: &str, json_out: bool) -> ExitCode {
    let log = crate::actions::log_path();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    // One clean at a time. The lock is held to the end of this function, on every path.
    let _lock = match take_lock(&lock_path(), &log, now) {
        Ok(lock) => lock,
        Err(LockError::Held) => {
            eprintln!("loopview: {LOCK_HELD_MSG}. Nothing was deleted.");
            return ExitCode::from(EXIT_CODE_MISMATCH);
        }
        Err(LockError::Io(e)) => {
            eprintln!("loopview: cannot take the clean lock: {}", visible(&e));
            return ExitCode::from(1);
        }
    };
    test_pause();
    let report = match scan(repo) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("loopview: {}", visible(&e));
            return ExitCode::from(1);
        }
    };
    if confirm_code(&report) != code {
        eprintln!("loopview: confirm code does not match the list now. Nothing was deleted. Check the new list.");
        print_dry(&report, repo, json_out);
        return ExitCode::from(EXIT_CODE_MISMATCH);
    }
    let res = clean(repo, &report, &log, now);
    if json_out {
        println!("{}", clean_json(&res, repo));
    } else {
        print!("{}", clean_plain(&res));
    }
    ExitCode::SUCCESS
}

fn print_dry(report: &Report, repo: &Path, json_out: bool) {
    let code = confirm_code(report);
    if json_out {
        let mut v = to_json(report, repo);
        v["confirm"] = json!(code);
        println!("{v}");
    } else {
        print!("{}", to_plain(report));
        println!("Confirm code: {code}. To delete: loopview --clean <DIR> --confirm {code}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_worktree_blocks() {
        // `-z` output: fields end with NUL, and a record ends with an extra NUL.
        let text = "worktree /r\0HEAD aaa\0branch refs/heads/main\0\0worktree /r-wt\0HEAD bbb\0detached\0prunable gitdir gone\0\0worktree /bare\0bare\0";
        let w = parse_worktrees(text);
        assert_eq!(w.len(), 3);
        assert_eq!(w[0].branch.as_deref(), Some("main"));
        assert_eq!(w[1].branch, None);
        assert!(w[1].prunable);
        assert!(w[2].bare);
    }

    #[test]
    fn human_bytes_units() {
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn json_and_plain_null_for_unknown_size() {
        let r = Report {
            default_branch: Some("main".into()),
            safe: vec![Entry { path: "/a".into(), branch: Some("f".into()), bytes: None, merged_by: Merge::Squash }],
            skipped: 2,
            no_data: vec![NoData {
                path: "/b".into(),
                branch: None,
                reason: "merge check stopped at 500 commits".into(),
            }],
        };
        let j = to_json(&r, Path::new("/r"));
        assert_eq!(j["safe"][0]["bytes"], Value::Null);
        assert_eq!(j["safe"][0]["merged_by"], "squash");
        assert_eq!(j["bytes_total"], Value::Null);
        assert_eq!(j["skipped"], 2);
        assert_eq!(j["no_data"][0]["reason"], "merge check stopped at 500 commits");
        assert!(to_plain(&r).contains("no data"));
        assert!(to_plain(&r).contains("no data: /b  no data  merge check stopped at 500 commits"));
    }
}
