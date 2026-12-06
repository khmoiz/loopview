//! The last monk snapshot of each session, read from the repo's `refs/monk/*`. Read only: `git for-each-ref` and the
//! commit trailers (`Monk-Session`, `Monk-Event`). The monk binary is never run, so this works without monk.
//! Snapshots are commits under `refs/monk/<task>/<n>`. `<task>` is the branch, %-encoded (`feat%2Fx` is `feat/x`).
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::claude::{title_text, Session};

/// Newest refs read per repo. Older snapshots are not looked at.
pub const REF_LIMIT: usize = 200;

/// One record per ref: refname, object type, creator time, the trailer block, then `\x01` as the record end.
/// Two `key=` trailer atoms in one format print every trailer in git 2.37 (both fields), so the whole block is read
/// and the two keys are picked in Rust. Trailer text can hold several lines, so records end with `\x01`, not a newline.
const FORMAT: &str = "%(refname)%00%(objecttype)%00%(creatordate:unix)%00%(contents:trailers)%01";

/// Git variables that point git at another repo or index. A caller's values are removed, so the cwd's repo is read.
const ISOLATED_ENV: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
];

/// A snapshot dated more than this many seconds after now is skipped. A forged future date must not win.
pub const FUTURE_SLACK: i64 = 300;

/// Most characters a JSON `ref` keeps. A longer one ends in `…`.
pub const REF_CAP: usize = 200;

/// `s` capped at `REF_CAP` chars. A cut value ends in `…`.
pub fn cap_ref(s: &str) -> String {
    if s.chars().count() <= REF_CAP {
        return s.to_string();
    }
    let mut out: String = s.chars().take(REF_CAP - 1).collect();
    out.push('…');
    out
}

/// The newest snapshot of one session. Every text field is cleaned with the title escaper.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// The full ref name, as git prints it (`refs/monk/feat%2Fx/3`).
    pub ref_name: String,
    /// The task (branch) decoded from the ref name, cleaned for display.
    pub branch: String,
    /// Seconds from the snapshot's commit time to now. Never negative.
    pub age_secs: i64,
    /// The `Monk-Event` trailer, cleaned for display. Empty when the trailer is missing.
    pub event: String,
}

/// One parsed ref. The session ids and the event come from the trailers, before cleaning.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    ref_name: String,
    time: i64,
    sessions: Vec<String>,
    event: String,
}

/// The `Monk-Session` values and the first `Monk-Event` value of a trailer block (`Key: value` lines).
fn monk_trailers(block: &str) -> (Vec<String>, String) {
    let mut sessions = Vec::new();
    let mut event = String::new();
    for line in block.lines() {
        if let Some(v) = line.strip_prefix("Monk-Session:") {
            sessions.push(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("Monk-Event:") {
            if event.is_empty() {
                event = v.trim().to_string();
            }
        }
    }
    (sessions, event)
}

/// Sets `last_snapshot` on each session that has a snapshot for its id. A session's refs are its cwd's repo plus each
/// repo in `repos` (from `--monk` and `[monk] repos`), and the newest snapshot wins across all of them.
/// Sessions without one keep None. Each cwd and each named repo is read once per call.
pub fn fill(sessions: &mut [Session], now: i64, repos: &[PathBuf]) {
    let named: Vec<Vec<Found>> = repos.iter().map(|r| read_refs(r)).collect();
    let mut cache: HashMap<String, Vec<Found>> = HashMap::new();
    for s in sessions.iter_mut() {
        if s.id.is_empty() {
            continue;
        }
        let cwd = s.cwd.clone().unwrap_or_default();
        let refs = cache.entry(cwd.clone()).or_insert_with(|| {
            let mut all = if cwd.is_empty() { Vec::new() } else { read_refs(Path::new(&cwd)) };
            for r in &named {
                all.extend(r.iter().cloned());
            }
            // Newest first across all repos. The sort is stable, so ties keep the cwd's order.
            all.sort_by_key(|r| std::cmp::Reverse(r.time));
            all
        });
        s.last_snapshot = newest(refs, &s.id, now);
    }
}

/// The git common dir of `dir`, absolute and canonical. Worktrees of one repo give the same one. None when `dir` is
/// not a repo (or cannot be read).
fn common_dir(dir: &Path) -> Option<PathBuf> {
    let mut cmd = Command::new("git");
    cmd.args(["-c", "core.longpaths=true", "-C"]).arg(dir).args(["rev-parse", "--git-common-dir"]);
    for var in ISOLATED_ENV {
        cmd.env_remove(var);
    }
    let out = cmd.stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    let p = Path::new(&text);
    let abs = if p.is_absolute() { p.to_path_buf() } else { dir.join(p) };
    abs.canonicalize().ok()
}

/// `~` or `~/...` expanded with HOME. Other paths are kept as they are.
pub fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/").or((path == "~").then_some("")) {
        Some(rest) => match std::env::var_os("HOME").map(PathBuf::from) {
            Some(home) => home.join(rest),
            None => PathBuf::from(path),
        },
        None => PathBuf::from(path),
    }
}

/// Turns the named paths into the repos to read. Each path is `~`-expanded. A path that is not a git repo gives one
/// line through `warn` and is dropped; it is not a failure. Paths that share a git common dir (worktrees) keep the
/// first one only. Order is kept.
pub fn resolve_repos(paths: &[PathBuf], warn: &mut dyn FnMut(&str)) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        let p = expand_home(&p.to_string_lossy());
        match common_dir(&p) {
            Some(common) => {
                if seen.insert(common) {
                    out.push(p);
                }
            }
            None => {
                // The path is a user input and may hold control bytes: clean and cap it, as the snapshot text is.
                let shown = cap_ref(&title_text(&p.display().to_string()).unwrap_or_default());
                warn(&format!("monk repo {shown} is not a git repo; skipped"));
            }
        }
    }
    out
}

/// `[monk] repos` from the config text: the paths as written. A bad value gives one line and no repos.
/// A file that is not TOML gives nothing here: `actions.rs` and `rules.rs` report that line.
pub fn parse_config(file: &str, text: &str) -> (Vec<PathBuf>, Vec<String>) {
    let Ok(root) = text.parse::<toml::Table>() else { return (Vec::new(), Vec::new()) };
    let Some(section) = root.get("monk") else { return (Vec::new(), Vec::new()) };
    let bad = |why: &str| (Vec::new(), vec![format!("{file}: [monk] repos {why}; skipped")]);
    let Some(table) = section.as_table() else { return bad("needs [monk] to be a table") };
    let Some(value) = table.get("repos") else { return (Vec::new(), Vec::new()) };
    let Some(items) = value.as_array() else { return bad("must be a list of paths") };
    let mut out = Vec::new();
    for item in items {
        match item.as_str().filter(|s| !s.is_empty()) {
            Some(s) => out.push(PathBuf::from(s)),
            None => return bad("takes non-empty path strings only"),
        }
    }
    (out, Vec::new())
}

/// The `[monk] repos` of the config file at `path`. A missing file gives none.
pub fn config_repos(path: &Path) -> (Vec<PathBuf>, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_config(&path.display().to_string(), &text),
        Err(_) => (Vec::new(), Vec::new()),
    }
}

/// Runs `git -C <dir> for-each-ref` on the newest `REF_LIMIT` monk refs. A folder that is not a repo, or a repo with
/// no `refs/monk`, gives an empty list. No error is shown for either.
fn read_refs(dir: &Path) -> Vec<Found> {
    let mut cmd = Command::new("git");
    // core.longpaths: on Windows a ref whose loose file path is over MAX_PATH makes for-each-ref fail for every ref.
    cmd.args(["-c", "core.longpaths=true", "-C"]).arg(dir).args([
        "for-each-ref",
        "--sort=-creatordate",
        &format!("--count={REF_LIMIT}"),
        &format!("--format={FORMAT}"),
        "refs/monk",
    ]);
    for var in ISOLATED_ENV {
        cmd.env_remove(var);
    }
    let out = cmd.stderr(Stdio::null()).output();
    match out {
        Ok(o) if o.status.success() => parse(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

/// Parses the `for-each-ref` output with `FORMAT`. A record that does not have 3 fields is skipped.
fn parse(text: &str) -> Vec<Found> {
    text.split('\x01')
        .filter_map(|rec| {
            // The newline git prints after the previous record is not part of this one.
            let rec = rec.trim_start_matches('\n');
            let f: Vec<&str> = rec.split('\0').collect();
            // Only commits are snapshots. An annotated tag under refs/monk is skipped, whatever its trailers say.
            if f.len() != 4 || f[0].is_empty() || f[1] != "commit" {
                return None;
            }
            let (sessions, event) = monk_trailers(f[3]);
            Some(Found { ref_name: f[0].to_string(), time: f[2].trim().parse().ok()?, sessions, event })
        })
        .collect()
}

/// The first (newest) ref whose Monk-Session trailer names `id`. `refs` is newest first.
fn newest(refs: &[Found], id: &str, now: i64) -> Option<Snapshot> {
    let hit = refs.iter().find(|r| r.time <= now + FUTURE_SLACK && r.sessions.iter().any(|s| s == id))?;
    Some(Snapshot {
        ref_name: cap_ref(&title_text(&hit.ref_name).unwrap_or_default()),
        branch: title_text(&decode_task(&hit.ref_name)).unwrap_or_default(),
        age_secs: (now - hit.time).max(0),
        event: title_text(&hit.event).unwrap_or_default(),
    })
}

/// The task part of `refs/monk/<task>/<n>`, %-decoded. A name with no `/` after `refs/monk/` is its own task.
fn decode_task(ref_name: &str) -> String {
    let rest = ref_name.strip_prefix("refs/monk/").unwrap_or(ref_name);
    let task = rest.rsplit_once('/').map_or(rest, |(task, _)| task);
    percent_decode(task)
}

/// Decodes `%XX` (two hex digits). Other text is kept. Invalid UTF-8 becomes U+FFFD.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The age as a short text for the detail line: `just now`, `12m ago`, `3h ago`, `2d ago`.
pub fn age_text(secs: i64) -> String {
    match secs {
        s if s < 60 => "just now".to_string(),
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86_400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder for one test, named by test, so parallel tests never share a repo.
    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("loopview-monk-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("scratch dir");
        d
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").arg("-C").arg(dir).args(args).output().expect("git runs");
        assert!(out.status.success(), "git {args:?} failed");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// A synthetic repo with an empty tree. Each snapshot is a commit at time `t` with the given trailers, under `refs/monk/<r>`.
    fn repo_with(name: &str, snaps: &[(&str, &str, &str, i64)]) -> std::path::PathBuf {
        let dir = scratch(name);
        git(&dir, &["init", "-q", "."]);
        let tree = "4b825dc642cb6eb9a060e54bf8d69288fbee4904"; // git's empty tree, always present
        for (r, session, event, t) in snaps {
            let msg = format!("snap\n\nMonk-Session: {session}\nMonk-Event: {event}\n");
            let date = format!("@{t} +0000");
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "commit-tree", tree, "-m", &msg])
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                .output()
                .expect("commit-tree runs");
            assert!(out.status.success(), "commit-tree failed: {}", String::from_utf8_lossy(&out.stderr));
            let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
            git(&dir, &["update-ref", &format!("refs/monk/{r}"), &sha]);
        }
        dir
    }

    fn sess(id: &str, cwd: &Path) -> Session {
        Session { id: id.into(), cwd: Some(cwd.to_string_lossy().into_owned()), ..Default::default() }
    }

    #[test]
    fn each_session_gets_its_own_last_snapshot() {
        let dir = repo_with(
            "two",
            &[
                ("feat%2Fa/1", "sess-a", "pre-old-file", 1_000),
                ("feat%2Fa/2", "sess-a", "pre-merge", 2_000),
                ("feat%2Fb/1", "sess-b", "stop", 1_500),
            ],
        );
        let mut list = vec![sess("sess-a", &dir), sess("sess-b", &dir)];
        fill(&mut list, 2_120, &[]);
        let a = list[0].last_snapshot.clone().expect("a has a snapshot");
        assert_eq!(a.ref_name, "refs/monk/feat%2Fa/2");
        assert_eq!(a.branch, "feat/a");
        assert_eq!(a.event, "pre-merge");
        assert_eq!(a.age_secs, 120);
        let b = list[1].last_snapshot.clone().expect("b has a snapshot");
        assert_eq!(b.ref_name, "refs/monk/feat%2Fb/1");
        assert_eq!(b.branch, "feat/b");
        assert_eq!(b.event, "stop");
        assert_eq!(b.age_secs, 620);
    }

    #[test]
    fn repo_without_monk_refs_and_plain_folder_give_no_field_and_no_error() {
        let repo = repo_with("none", &[]);
        let plain = scratch("plain-folder");
        let mut list = vec![sess("sess-a", &repo), sess("sess-b", &plain), Session::default()];
        fill(&mut list, 10, &[]);
        assert!(list.iter().all(|s| s.last_snapshot.is_none()));
    }

    #[test]
    fn trailer_text_is_cleaned_before_it_is_shown() {
        let dir = repo_with("escape", &[("feat%2Fe/1", "sess-e", "pre\u{1b}]52;c;eA==\u{7}-edit", 500)]);
        let mut list = vec![sess("sess-e", &dir)];
        fill(&mut list, 600, &[]);
        let snap = list[0].last_snapshot.clone().expect("snapshot");
        assert!(
            !snap.event.contains('\u{1b}') && !snap.event.contains('\u{7}'),
            "escape reached the event: {:?}",
            snap.event
        );
        assert!(snap.event.starts_with("pre") && snap.event.ends_with("-edit"), "event: {:?}", snap.event);
    }

    #[test]
    fn session_id_must_match_the_trailer_exactly() {
        let dir = repo_with("exact", &[("feat%2Fx/1", "sess-1", "stop", 500)]);
        let mut list = vec![sess("sess", &dir)];
        fill(&mut list, 600, &[]);
        assert!(list[0].last_snapshot.is_none());
    }

    #[test]
    fn decode_task_handles_plain_and_encoded_names() {
        assert_eq!(decode_task("refs/monk/feat%2Fx/3"), "feat/x");
        assert_eq!(decode_task("refs/monk/wip"), "wip");
        assert_eq!(decode_task("refs/monk/a%zz/1"), "a%zz");
    }

    #[test]
    fn parse_skips_short_records_and_keeps_multi_value_trailers() {
        let text = "refs/monk/a/1\u{0}commit\u{0}100\u{0}Monk-Session: s1\nMonk-Session: s2\nMonk-Event: stop\n\u{1}\nrefs/monk/bad\u{0}commit\u{0}1\u{1}\nrefs/monk/t/1\u{0}tag\u{0}300\u{0}Monk-Session: s3\nMonk-Event: forged\n\u{1}\nrefs/monk/b/2\u{0}commit\u{0}200\u{0}Monk-Session: s3\nMonk-Event: pre-merge\n\u{1}";
        let got = parse(text);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].sessions, vec!["s1", "s2"]);
        assert_eq!(got[0].event, "stop");
        assert_eq!(got[1].ref_name, "refs/monk/b/2", "the annotated tag is not a snapshot");
    }

    #[test]
    fn cap_ref_keeps_200_chars_and_ends_a_cut_with_an_ellipsis() {
        assert_eq!(cap_ref("refs/monk/a/1"), "refs/monk/a/1");
        let long: String = "x".repeat(300);
        let capped = cap_ref(&long);
        assert_eq!(capped.chars().count(), REF_CAP);
        assert!(capped.ends_with('…'));
    }

    #[test]
    fn age_text_is_short() {
        assert_eq!(age_text(59), "just now");
        assert_eq!(age_text(720), "12m ago");
        assert_eq!(age_text(7_300), "2h ago");
        assert_eq!(age_text(3 * 86_400), "3d ago");
    }

    #[test]
    fn config_repos_read_the_list_and_refuse_a_bad_value() {
        let (repos, errs) = parse_config("f", "[monk]\nrepos = [\"~/a\", \"/b\"]\n");
        assert!(errs.is_empty());
        assert_eq!(repos, vec![PathBuf::from("~/a"), PathBuf::from("/b")]);
        let (repos, errs) = parse_config("f", "[monk]\nrepos = \"not a list\"\n");
        assert!(repos.is_empty());
        assert_eq!(errs, vec!["f: [monk] repos must be a list of paths; skipped".to_string()]);
        assert_eq!(parse_config("f", "[alerts]\n"), (Vec::new(), Vec::new()));
    }

    #[test]
    fn tilde_is_expanded_and_other_paths_are_kept() {
        assert_eq!(expand_home("/x/y"), PathBuf::from("/x/y"));
        assert_eq!(expand_home("rel/z"), PathBuf::from("rel/z"));
        if let Some(home) = std::env::var_os("HOME") {
            assert_eq!(expand_home("~/repo"), PathBuf::from(home).join("repo"));
        }
    }
}
