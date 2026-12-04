//! Repo and branch of a session, read from the project folder's git files. Read only.
//! No `git` process starts: the functions read `.git/HEAD` and a worktree's `gitdir` file as text.
//! Only those files are read, at most 4 KiB each. A `gitdir` path is taken as written; nothing else under it is read.
use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::claude::Session;

/// Folders walked up from a cwd before giving up.
const MAX_UP: usize = 32;

/// The repo name and the branch for a folder inside a git checkout. The branch is the short sha when HEAD is
/// detached. None when no `.git` is found at or above `cwd`, or when HEAD cannot be read.
pub fn repo_branch(cwd: &Path) -> Option<(String, Option<String>)> {
    let mut dir = Some(cwd);
    for _ in 0..MAX_UP {
        let d = dir?;
        let dotgit = d.join(".git");
        if dotgit.is_dir() {
            return Some((folder_name(d)?, head(&dotgit)));
        }
        if dotgit.is_file() {
            // A linked worktree: `.git` is a file with `gitdir: <path>`, and that folder's HEAD is the worktree's.
            let git_dir = gitdir_file(d, &dotgit)?;
            let main = if git_dir.parent().and_then(Path::file_name) == Some(OsStr::new("worktrees")) {
                // `<main>/.git/worktrees/<name>`: the main worktree is the folder above `.git`.
                git_dir.parent()?.parent()?.parent()?
            } else {
                d
            };
            return Some((folder_name(main)?, head(&git_dir)));
        }
        dir = d.parent();
    }
    None
}

/// Sets `repo` and `branch` on every session that has a cwd. Each cwd is read once.
pub fn fill(sessions: &mut [Session]) {
    let mut seen: HashMap<String, Option<(String, Option<String>)>> = HashMap::new();
    for s in sessions.iter_mut() {
        let Some(cwd) = s.cwd.clone() else { continue };
        let hit = seen.entry(cwd.clone()).or_insert_with(|| repo_branch(Path::new(&cwd))).clone();
        if let Some((repo, branch)) = hit {
            s.repo = Some(repo);
            s.branch = branch;
        }
    }
}

fn folder_name(dir: &Path) -> Option<String> {
    let name: String = dir.file_name()?.to_str()?.chars().filter(|c| !c.is_control()).collect();
    Some(name)
}

/// The git dir named by a `.git` file. A relative path is taken from the folder that holds the file.
fn gitdir_file(base: &Path, dotgit: &Path) -> Option<PathBuf> {
    let text = read_small(dotgit)?;
    let path = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let p = PathBuf::from(path);
    Some(if p.is_relative() { base.join(p) } else { p })
}

/// At most 4 KiB of a file, as text. None when it cannot be read.
fn read_small(p: &Path) -> Option<String> {
    let mut buf = String::new();
    std::fs::File::open(p).ok()?.take(4096).read_to_string(&mut buf).ok()?;
    Some(buf)
}

/// `ref: refs/heads/<branch>` gives the branch. A bare sha (detached HEAD) gives its first 7 characters.
fn head(git_dir: &Path) -> Option<String> {
    let text = read_small(&git_dir.join("HEAD"))?;
    // Control characters never reach the screen or the JSON.
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    let line = text.trim();
    if let Some(r) = line.strip_prefix("ref:") {
        let r = r.trim();
        return Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string());
    }
    let hex = line.len() >= 40 && line.chars().all(|c| c.is_ascii_hexdigit());
    hex.then(|| line[..7].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder for one test. Each test name gets its own folder, so parallel tests never share files.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("loopview-gitinfo-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("scratch dir");
        d
    }

    #[test]
    fn branch_from_head_ref() {
        let root = scratch("ref");
        let repo = root.join("demo-api");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/rate-headroom\n").unwrap();
        let sub = repo.join("src/deep");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(repo_branch(&sub), Some(("demo-api".into(), Some("feat/rate-headroom".into()))));
    }

    #[test]
    fn detached_head_gives_short_sha() {
        let root = scratch("detached");
        let repo = root.join("demo-web");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let sha = "4e1c9a2b7d0f3c58e6a1b9d24f7c0e5a8b3d6f10";
        std::fs::write(repo.join(".git/HEAD"), format!("{sha}\n")).unwrap();
        assert_eq!(repo_branch(&repo), Some(("demo-web".into(), Some("4e1c9a2".into()))));
    }

    #[test]
    fn linked_worktree_reports_main_folder_name() {
        let root = scratch("worktree");
        let main = root.join("demo-infra");
        let admin = main.join(".git/worktrees/t9");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(admin.join("HEAD"), "ref: refs/heads/fix/retry\n").unwrap();
        let wt = root.join("demo-infra-wt/t9");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        assert_eq!(repo_branch(&wt), Some(("demo-infra".into(), Some("fix/retry".into()))));
    }

    #[test]
    fn folder_without_git_gives_none() {
        let root = scratch("none");
        assert_eq!(repo_branch(&root), None);
    }

    #[test]
    fn fill_sets_repo_and_skips_sessions_without_cwd() {
        let root = scratch("fill");
        let repo = root.join("demo-api");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let cwd = repo.to_string_lossy().into_owned();
        let mut list = vec![
            Session { cwd: Some(cwd.clone()), ..Default::default() },
            Session { cwd: Some(cwd), ..Default::default() },
            Session::default(),
        ];
        fill(&mut list);
        assert_eq!(list[1].repo.as_deref(), Some("demo-api"));
        assert_eq!(list[1].branch.as_deref(), Some("main"));
        assert_eq!(list[2].repo, None);
    }

    /// The module must not start a process. It reads files only, so `Command` never appears in this source.
    /// The needle is built at run time so this test's own text does not match it.
    #[test]
    fn no_process_is_started() {
        let src = include_str!("gitinfo.rs");
        let needle = format!("{}{}", "process::", "Command");
        assert!(!src.contains(&needle), "gitinfo must not start a process");
    }
}
