//! Agent process health from `ps`. Keeps pid, parent, CPU, memory, run time and the binary name only.
use crate::claude::Session;

/// A session with no record for this long is stalled.
// shortcut: fixed 10 minutes, make it a flag when users ask for another value.
pub const STALLED_SECS: i64 = 600;

/// Only a session with a record this recent gets a health state; older ones show `-` (finished).
// shortcut: fixed 2 hours, make it a flag or match by cwd when sessions run longer idle.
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

/// Sets `health` on each session: `no data` when `procs` is None, None (`-`) when not recent.
// shortcut: matches by process name `claude`, so one live process marks every session; match by cwd (lsof) later.
pub fn set_health(sessions: &mut [Session], procs: Option<&[Proc]>, now: i64) {
    let alive = procs.map(|p| p.iter().any(|p| p.name == "claude"));
    for s in sessions {
        let age = s.last_record.map(|t| now - t).filter(|a| *a <= RECENT_SECS);
        s.health = match (alive, age) {
            (None, _) => Some("no data"),
            (_, None) => None,
            (Some(false), _) => Some("gone"),
            (Some(true), Some(a)) if a <= STALLED_SECS => Some("alive"),
            (Some(true), _) => Some("stalled"),
        };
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
        set_health(&mut s, Some(&procs), now);
        assert_eq!(s.iter().map(|s| s.health).collect::<Vec<_>>(), [Some("alive"), Some("stalled"), None]);
        set_health(&mut s, Some(&[]), now);
        assert_eq!(s.iter().map(|s| s.health).collect::<Vec<_>>(), [Some("gone"), Some("gone"), None]);
        set_health(&mut s, None, now);
        assert!(s.iter().all(|s| s.health == Some("no data")));
    }

    #[test]
    fn old_session_is_finished_while_claude_runs() {
        let now = 100_000;
        let mut s = vec![
            Session { last_record: Some(now - RECENT_SECS - 1), ..Default::default() },
            Session { last_record: Some(now - 30), ..Default::default() },
        ];
        set_health(&mut s, Some(&parse_ps("1 0 0.0 10 1:00 claude")), now);
        assert_eq!(s[0].health, None);
        assert_eq!(s[1].health, Some("alive"));
    }
}
