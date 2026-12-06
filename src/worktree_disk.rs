//! Dry run (`--dry-clean`): the build folders (`target/`) of git worktrees that are safe to clean.
//! Read only: runs `git`, and `ps` or `lsof` for the process check. It never deletes or writes anything.
//! Safe means all three hold: the branch is merged into the default branch, the worktree is clean (the build
//! folder itself does not count), and no live process has the worktree folder (or a folder inside it) as cwd.
//! Windows: no process check (no cwd lookup in std), so nothing is listed as safe there.
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde_json::{json, Value};

use crate::procs;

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
}

/// The result of one dry run.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// Default branch name used for the merge test (None when it cannot be found).
    pub default_branch: Option<String>,
    pub safe: Vec<Entry>,
    /// Worktrees with a build folder that failed a check (not merged, dirty, in use, or no data).
    pub skipped: usize,
}

/// Parses `git worktree list --porcelain`: blocks separated by blank lines, one `worktree <path>` line each.
pub fn parse_worktrees(text: &str) -> Vec<Worktree> {
    let mut out = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in text.lines().chain(std::iter::once("")) {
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

/// True when the worktree has no change. The build folder is left out of the check.
/// None when git status fails.
pub fn is_clean(worktree: &Path) -> Option<bool> {
    let text = git(worktree, &["status", "--porcelain", "--", ".", &format!(":(exclude){BUILD_DIR}")])?;
    Some(text.trim().is_empty())
}

/// The cwd of each live process, from `ps` and `lsof` (Linux: /proc). None when no process list exists
/// (Windows) or ps fails. An empty list means no process has a cwd we can read.
pub fn live_cwds() -> Option<Vec<PathBuf>> {
    let procs = procs::list()?;
    let pids: Vec<u32> = procs.iter().map(|p| p.pid).collect();
    let cwds = procs::cwds(&pids);
    Some(cwds.values().map(PathBuf::from).collect())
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
    let list = git(repo, &["worktree", "list", "--porcelain"]).ok_or_else(|| "not a git repo".to_string())?;
    let default = default_branch(repo);
    // None on Windows or when ps fails: then no worktree can pass the process check.
    let cwds = live_cwds();
    let mut report = Report { default_branch: default.clone(), ..Report::default() };
    for wt in parse_worktrees(&list) {
        let build = wt.path.join(BUILD_DIR);
        // No build folder means nothing to free, so it is not counted at all.
        let Ok(meta) = std::fs::symlink_metadata(&build) else { continue };
        if wt.bare || wt.prunable || !meta.is_dir() {
            continue;
        }
        let merged = match (&wt.branch, &default) {
            (Some(b), Some(d)) => is_merged(repo, b, d),
            _ => None,
        };
        let clean = is_clean(&wt.path);
        let live = cwds.as_ref().map(|c| in_use(&wt.path, c));
        if merged == Some(true) && clean == Some(true) && live == Some(false) {
            report.safe.push(Entry { path: wt.path.clone(), branch: wt.branch.clone(), bytes: dir_bytes(&build) });
        } else {
            report.skipped += 1;
        }
    }
    report.safe.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(report)
}

/// JSON shape. Sizes in bytes. A missing value is null. `bytes_total` is null when any size is unknown.
pub fn to_json(report: &Report, repo: &Path) -> Value {
    let total: Option<u64> = report.safe.iter().try_fold(0u64, |acc, e| e.bytes.and_then(|b| acc.checked_add(b)));
    let safe: Vec<Value> = report
        .safe
        .iter()
        .map(|e| json!({ "path": e.path.display().to_string(), "branch": e.branch, "bytes": e.bytes }))
        .collect();
    json!({
        "schema_version": 1,
        "dry_run": true,
        "repo": repo.display().to_string(),
        "default_branch": report.default_branch,
        "safe": safe,
        "bytes_total": if report.safe.is_empty() { json!(0) } else { json!(total) },
        "skipped": report.skipped,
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
        let branch = e.branch.as_deref().unwrap_or("no data");
        out.push_str(&format!("{}  {branch}  {size}\n", e.path.display()));
    }
    out.push_str(&format!("Skipped: {} (not merged, not clean, in use, or no data).\n", report.skipped));
    out
}

/// Runs the dry run for `--dry-clean [DIR]` and prints JSON or plain text. Exit 1 when DIR is not a git repo.
pub fn run(repo: &Path, json_out: bool) -> ExitCode {
    match scan(repo) {
        Ok(report) => {
            if json_out {
                println!("{}", to_json(&report, repo));
            } else {
                print!("{}", to_plain(&report));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("loopview: {e}: {}", repo.display());
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_worktree_blocks() {
        let text = "worktree /r\nHEAD aaa\nbranch refs/heads/main\n\nworktree /r-wt\nHEAD bbb\ndetached\nprunable gitdir gone\n\nworktree /bare\nbare\n";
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
            safe: vec![Entry { path: "/a".into(), branch: Some("f".into()), bytes: None }],
            skipped: 2,
        };
        let j = to_json(&r, Path::new("/r"));
        assert_eq!(j["safe"][0]["bytes"], Value::Null);
        assert_eq!(j["bytes_total"], Value::Null);
        assert_eq!(j["skipped"], 2);
        assert!(to_plain(&r).contains("no data"));
    }
}
