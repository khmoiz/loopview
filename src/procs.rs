//! Agent process health from `ps`. Keeps pid, parent, CPU, memory, run time and the binary name only.
use std::collections::HashMap;

use crate::claude::{Session, Source};

/// A session with no record for this long is stalled.
// shortcut: fixed 10 minutes, make it a flag when users ask for another value.
pub const STALLED_SECS: i64 = 600;

/// Only a session with a record this recent gets a health state; older ones show `-` (finished).
// shortcut: fixed 2 hours, make it a flag when sessions run longer idle.
pub const RECENT_SECS: i64 = 2 * 60 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub cpu: f32,
    pub rss_kb: u64,
    pub etime: String,
    /// Binary name, without its directory.
    pub name: String,
}

/// Parses `ps -axo pid,ppid,pcpu,rss,etime,comm` output. Skips the header and bad lines.
pub fn parse_ps(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let pid = f.next()?.parse().ok()?;
            let ppid = f.next()?.parse().ok()?;
            let cpu = f.next()?.parse().ok()?;
            let rss_kb = f.next()?.parse().ok()?;
            let etime = f.next()?.to_string();
            // comm can hold spaces (a full path on macOS); keep the rest and take the base name.
            let comm = f.collect::<Vec<_>>().join(" ");
            let name = comm.rsplit('/').next().filter(|n| !n.is_empty())?.to_string();
            Some(Proc { pid, ppid, cpu, rss_kb, etime, name })
        })
        .collect()
}

/// The live process list. None on Windows or when `ps` fails.
pub fn list() -> Option<Vec<Proc>> {
    if cfg!(windows) {
        return None;
    }
    let out = std::process::Command::new("ps").args(["-axo", "pid,ppid,pcpu,rss,etime,comm"]).output().ok()?;
    out.status.success().then(|| parse_ps(&String::from_utf8_lossy(&out.stdout)))
}

/// Parses `lsof -Fn` output: a `p<pid>` line, then `n<path>` lines. Keeps the first path per pid.
pub fn parse_lsof(text: &str) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let mut pid = None;
    for l in text.lines() {
        if let Some(p) = l.strip_prefix('p') {
            pid = p.parse().ok();
        } else if let (Some(n), Some(p)) = (l.strip_prefix('n'), pid) {
            out.entry(p).or_insert_with(|| n.to_string());
        }
    }
    out
}

/// The cwd of each pid we can read. Empty on Windows or when every lookup fails.
pub fn cwds(pids: &[u32]) -> HashMap<u32, String> {
    if pids.is_empty() {
        return HashMap::new();
    }
    #[cfg(target_os = "linux")]
    {
        pids.iter()
            .filter_map(|p| {
                Some((*p, std::fs::read_link(format!("/proc/{p}/cwd")).ok()?.to_string_lossy().into_owned()))
            })
            .collect()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let list = pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        // lsof exits 1 when a pid is gone; its output for the others is still good.
        std::process::Command::new("lsof")
            .args(["-a", "-d", "cwd", "-Fn", "-p", &list])
            .output()
            .map(|o| parse_lsof(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }
    #[cfg(not(unix))]
    {
        HashMap::new()
    }
}

/// The pids of agent processes: Claude Code and Codex CLI.
pub fn agent_pids(procs: &[Proc]) -> Vec<u32> {
    procs.iter().filter(|p| p.name == "claude" || p.name == "codex").map(|p| p.pid).collect()
}

/// Sets `health` on each session: `no data` when `procs` is None, None (`-`) when not recent.
/// Hermes sessions take theirs from `hermes::set_health`: an ended one is `gone` at any age.
/// A recent session is alive or stalled only when an agent process has its cwd; else it is gone.
/// `codex_hold` is the hold-until time of Codex's window at 100% (last snapshot) (`ratelimit::codex_hold`). None where the caller
/// has no rate limits. It holds only an open Codex `usage_limit` stop: that stop stays `limit_stopped` until then.
pub fn set_health(
    sessions: &mut [Session],
    procs: Option<&[Proc]>,
    cwds: &HashMap<u32, String>,
    codex_hold: Option<i64>,
    now: i64,
) {
    let agents = procs.map(agent_pids);
    let live: Vec<&str> = agents.iter().flatten().filter_map(|p| cwds.get(p).map(String::as_str)).collect();
    // shortcut: when no agent cwd can be read, any agent process marks every recent session; fix if lsof or /proc is often blocked.
    let by_name = live.is_empty();
    for s in sessions {
        // Hermes health comes from its db (`hermes::set_health`), never from processes: the one place this branch lives.
        if s.source == Source::Hermes {
            crate::hermes::set_health(s, now);
            continue;
        }
        // A record time in the future (clock skew) counts as now.
        let age = s.last_record.map(|t| (now - t).max(0)).filter(|a| *a <= RECENT_SECS);
        let alive = agents.as_ref().map(|a| {
            if by_name {
                !a.is_empty()
            } else {
                s.cwd.as_deref().is_some_and(|c| live.contains(&c))
            }
        });
        // An open limit stop: the newest limit stop, with no normal turn at or after it (a later turn means it resumed).
        let open = s.limit_stop.filter(|(t, _)| s.last_turn.is_none_or(|u| u <= *t)).map(|(_, r)| r);
        // A Codex usage limit holds until its window resets; a Claude 429 has no reset time, so it never holds.
        s.limit_until = match (open, s.source) {
            (Some("usage_limit"), Source::Codex) => codex_hold.filter(|h| *h > now),
            _ => None,
        };
        s.health = match (alive, age) {
            // A loop in an old transcript is history, not a state: it needs a record within RECENT_SECS.
            (_, Some(_)) if s.looping => Some("looping"),
            (_, Some(_)) if open.is_some() => Some("limit_stopped"),
            // An old Codex usage-limit stop is still held until its window resets.
            (_, None) if s.limit_until.is_some() => Some("limit_stopped"),
            (None, _) => Some("no data"),
            (_, None) => None,
            (Some(false), _) => Some("gone"),
            (Some(true), Some(a)) if a <= STALLED_SECS => Some("alive"),
            (Some(true), _) => Some("stalled"),
        };
        s.limit_reason = if s.health == Some("limit_stopped") { open } else { None };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ps_fixture() {
        let p = parse_ps(include_str!("../tests/fixtures/ps.txt"));
        assert_eq!(p.len(), 3);
        assert_eq!(
            p[1],
            Proc { pid: 4242, ppid: 1, cpu: 3.5, rss_kb: 204800, etime: "01:02:03".into(), name: "claude".into() }
        );
        assert_eq!(p[2].name, "Helper App");
    }

    #[test]
    fn health_from_injected_list() {
        let now = 10_000;
        let mut s = vec![
            Session { last_record: Some(now - 60), ..Default::default() },
            Session { last_record: Some(now - STALLED_SECS - 1), ..Default::default() },
            Session::default(),
        ];
        let procs = parse_ps("1 0 0.0 10 1:00 /usr/local/bin/claude");
        set_health(&mut s, Some(&procs), &HashMap::new(), None, now);
        assert_eq!(s.iter().map(|s| s.health).collect::<Vec<_>>(), [Some("alive"), Some("stalled"), None]);
        set_health(&mut s, Some(&[]), &HashMap::new(), None, now);
        assert_eq!(s.iter().map(|s| s.health).collect::<Vec<_>>(), [Some("gone"), Some("gone"), None]);
        set_health(&mut s, None, &HashMap::new(), None, now);
        assert!(s.iter().all(|s| s.health == Some("no data")));
    }

    #[test]
    fn looping_wins_over_alive_stalled_and_gone_but_not_old() {
        let now = 10_000;
        let l = |t| Session { last_record: Some(t), looping: true, ..Default::default() };
        let mut s = vec![l(now - 60), l(now - STALLED_SECS - 1), l(now - RECENT_SECS - 1)];
        let procs = parse_ps("1 0 0.0 10 1:00 /usr/local/bin/claude");
        set_health(&mut s, Some(&procs), &HashMap::new(), None, now);
        assert_eq!(s.iter().map(|s| s.health).collect::<Vec<_>>(), [Some("looping"), Some("looping"), None]);
        set_health(&mut s, Some(&[]), &HashMap::new(), None, now);
        assert_eq!(s[0].health, Some("looping"));
    }

    #[test]
    fn old_session_is_finished_while_claude_runs() {
        let now = 100_000;
        let mut s = vec![
            Session { last_record: Some(now - RECENT_SECS - 1), ..Default::default() },
            Session { last_record: Some(now - 30), ..Default::default() },
        ];
        set_health(&mut s, Some(&parse_ps("1 0 0.0 10 1:00 claude")), &HashMap::new(), None, now);
        assert_eq!(s[0].health, None);
        assert_eq!(s[1].health, Some("alive"));
    }

    #[test]
    fn matches_process_to_session_by_cwd() {
        let now = 10_000;
        let sess = |cwd: &str, t: i64| Session { cwd: Some(cwd.into()), last_record: Some(t), ..Default::default() };
        let mut s = vec![sess("/w/a", now - 60), sess("/w/b", now - 60), sess("/w/c", now + 500)];
        let procs = parse_ps("7 1 0.0 10 1:00 claude\n8 1 0.0 10 1:00 codex\n9 1 0.0 10 1:00 zsh");
        let cwds = parse_lsof("p7\nfcwd\nn/w/a\np8\nfcwd\nn/w/c\np9\nn/w/b\n");
        assert_eq!(cwds.len(), 3);
        set_health(&mut s, Some(&procs), &cwds, None, now);
        // Only a non-agent process is in /w/b. /w/c has a future time, so it counts as now.
        assert_eq!(s.iter().map(|s| s.health).collect::<Vec<_>>(), [Some("alive"), Some("gone"), Some("alive")]);
    }
}
