//! Subagent sessions (#147) on synthetic fixtures: a Claude Code parent with two children, a Codex spawn.
use std::path::Path;

use loopview::claude::{self, Session};

const DIR: &str = "tests/fixtures/claude_subagents";
const PARENT: &str = "e0000147-0000-4000-8000-000000000147";

fn get<'a>(all: &'a [Session], id: &str) -> &'a Session {
    all.iter().find(|s| s.id == id).expect("session in fixture")
}

#[test]
fn children_are_their_own_sessions_with_parent_id() {
    let i = claude::read_dir(Path::new(DIR));
    assert_eq!((i.files, i.sessions.len()), (3, 3));
    assert_eq!(get(&i.sessions, PARENT).parent_id, None);
    for c in ["agent-c1000001", "agent-c2000002"] {
        assert_eq!(get(&i.sessions, c).parent_id.as_deref(), Some(PARENT));
    }
    let c1 = get(&i.sessions, "agent-c1000001");
    assert_eq!((c1.turns, c1.tokens_in, c1.tokens_out, c1.tool_calls), (2, 70, 7, 2));
}

#[test]
fn parent_usage_is_not_changed_and_a_shared_request_counts_once() {
    let i = claude::read_dir(Path::new(DIR));
    let p = get(&i.sessions, PARENT);
    // req_p1 is split over two records; req_shared is also in child c2 and stays with the parent.
    assert_eq!((p.turns, p.tokens_in, p.tokens_out), (3, 350, 35));
    let c2 = get(&i.sessions, "agent-c2000002");
    assert_eq!((c2.turns, c2.tokens_in, c2.tokens_out), (1, 60, 6));
    let total: u64 = i.sessions.iter().map(|s| s.tokens_in).sum();
    assert_eq!(total, 350 + 70 + 60);
}

#[test]
fn parent_health_does_not_change_because_of_children() {
    let i = claude::read_dir(Path::new(DIR));
    let now = loopview::data::parse_iso("2026-01-03T10:06:30Z").unwrap();
    let procs = loopview::procs::parse_ps(include_str!("fixtures/ps.txt"));
    let cwds = std::collections::HashMap::new();
    let mut all = i.sessions.clone();
    loopview::procs::set_health(&mut all, Some(&procs), &cwds, None, now);
    let mut alone: Vec<Session> = i.sessions.iter().filter(|s| s.parent_id.is_none()).cloned().collect();
    loopview::procs::set_health(&mut alone, Some(&procs), &cwds, None, now);
    assert_eq!(get(&all, PARENT).health, alone[0].health);
}

#[test]
fn nest_puts_children_under_the_parent() {
    let i = claude::read_dir(Path::new(DIR));
    let refs: Vec<&Session> = i.sessions.iter().collect();
    let n = claude::nest(&refs);
    assert_eq!(n[0].0.id, PARENT);
    assert!(!n[0].1 && n[1].1 && n[2].1);
    assert_eq!(claude::tree(&refs).counts[PARENT], 2);
}

#[test]
fn plain_names_the_parent_and_counts_children() {
    let i = claude::read_dir(Path::new(DIR));
    let text = loopview::plain::sessions(&i.sessions);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[1].starts_with(PARENT) && lines[1].ends_with(" children 2"), "{text}");
    assert!(lines[2].ends_with(&format!(" parent {PARENT}")), "{text}");
}

#[test]
fn codex_spawned_thread_gets_parent_id() {
    let i = loopview::codex::read_dir(Path::new("tests/fixtures/codex_subagents"));
    let child = get(&i.sessions, "c0dex147-0000-4000-8000-000000000002");
    assert_eq!(child.parent_id.as_deref(), Some("c0dex147-0000-4000-8000-000000000001"));
    assert_eq!(get(&i.sessions, "c0dex147-0000-4000-8000-000000000001").parent_id, None);
}

#[test]
fn json_children_carry_the_parent_id_and_the_parent_has_null() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--json", "--claude-code", DIR])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let list = v["sessions"].as_array().expect("sessions array");
    let by = |id: &str| list.iter().find(|s| s["id"] == id).expect("session in --json").clone();
    assert!(by(PARENT)["parent_id"].is_null());
    for c in ["agent-c1000001", "agent-c2000002"] {
        assert_eq!(by(c)["parent_id"], PARENT);
    }
}

/// A link named `subagents` and a linked child file both point outside the transcript dir: neither is read.
#[cfg(unix)]
#[test]
fn linked_subagents_folder_and_files_are_not_read() {
    use std::os::unix::fs::symlink;
    let root = std::env::temp_dir().join(format!("loopview-subagents-link-{}", std::process::id()));
    let outside = root.join("outside");
    let proj = root.join("projects/proj");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(proj.join("p1")).unwrap();
    std::fs::create_dir_all(proj.join("p2/subagents")).unwrap();
    let rec =
        r#"{"type":"assistant","sessionId":"x","requestId":"r9","message":{"model":"m","usage":{"input_tokens":7}}}"#;
    std::fs::write(outside.join("agent-out.jsonl"), format!("{rec}\n")).unwrap();
    symlink(&outside, proj.join("p1/subagents")).unwrap();
    symlink(outside.join("agent-out.jsonl"), proj.join("p2/subagents/agent-link.jsonl")).unwrap();
    let i = claude::read_dir(&root.join("projects"));
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!((i.files, i.sessions.len()), (0, 0), "{:?}", i.sessions.iter().map(|s| &s.id).collect::<Vec<_>>());
}

fn sess(id: &str, parent: Option<&str>) -> Session {
    Session { id: id.to_string(), parent_id: parent.map(str::to_string), ..Session::default() }
}

/// Three levels plus an orphan child (its parent is not in the list). Each child follows its parent at any depth.
#[test]
fn nest_keeps_order_for_three_levels_and_an_orphan() {
    let list = [
        sess("top", None),
        sess("orphan", Some("gone")),
        sess("kid", Some("top")),
        sess("grandkid", Some("kid")),
        sess("kid2", Some("top")),
        sess("other", None),
    ];
    let refs: Vec<&Session> = list.iter().collect();
    let got: Vec<(&str, bool)> = claude::nest(&refs).into_iter().map(|(s, c)| (s.id.as_str(), c)).collect();
    assert_eq!(
        got,
        [("top", false), ("kid", true), ("grandkid", true), ("kid2", true), ("orphan", false), ("other", false)]
    );
}

/// A parent cycle (a -> b -> a) and a self-parent: neither hangs nor drops; each is listed once.
#[test]
fn nest_two_node_cycle_is_listed_once_and_does_not_hang() {
    let list = [sess("a", Some("b")), sess("b", Some("a")), sess("self", Some("self"))];
    let refs: Vec<&Session> = list.iter().collect();
    let got: Vec<(&str, bool)> = claude::nest(&refs).into_iter().map(|(s, c)| (s.id.as_str(), c)).collect();
    assert_eq!(got, [("self", false), ("a", false), ("b", true)]);
}

/// 11,000 invented sessions: a tenth are children of an earlier session, the rest top level.
/// Budget: 10 ms in a release build, 200 ms in a debug test build.
#[test]
fn nest_11000_sessions_is_within_budget() {
    let list: Vec<Session> = (0..11_000)
        .map(|i| {
            let parent = if i % 10 == 9 { Some(format!("s{}", i / 2)) } else { None };
            Session { id: format!("s{i}"), parent_id: parent, ..Session::default() }
        })
        .collect();
    let refs: Vec<&Session> = list.iter().collect();
    let budget_ms = if cfg!(debug_assertions) { 200 } else { 10 };
    let mut best = std::time::Duration::MAX;
    for _ in 0..5 {
        let t = std::time::Instant::now();
        let n = claude::nest(&refs);
        best = best.min(t.elapsed());
        assert_eq!(n.len(), 11_000);
    }
    eprintln!("nest 11000: best {:?} (budget {budget_ms} ms, debug={})", best, cfg!(debug_assertions));
    assert!(best.as_millis() < budget_ms, "nest took {best:?}");
}

/// Descendants at any depth, not only direct children. A two-node parent cycle terminates with counts below the
/// list length: `a` reaches `b` (1), `b` reaches nothing new (0), and a self-parent counts nothing.
#[test]
fn descendant_count_counts_every_level_and_stops_on_a_cycle() {
    let list = [sess("p", None), sess("a", Some("p")), sess("g", Some("a")), sess("x", Some("g"))];
    let refs: Vec<&Session> = list.iter().collect();
    let c = claude::descendant_counts(&refs);
    assert_eq!((c["p"], c["a"], c["x"]), (3, 2, 0));
    let cycle = [sess("a", Some("b")), sess("b", Some("a")), sess("self", Some("self"))];
    let refs: Vec<&Session> = cycle.iter().collect();
    let c = claude::descendant_counts(&refs);
    assert_eq!((c["a"], c["b"], c["self"]), (1, 0, 0));
}

/// The Codex tree fixture (invented): root, a middle child, and a leaf under the middle. Counts come from the real
/// reader: the root has 2, the middle 1, the leaf 0, and the depths are 0, 1, 2.
#[test]
fn codex_tree_fixture_counts_and_depths() {
    let i = loopview::codex::read_dir(Path::new("tests/fixtures/codex_tree"));
    let refs: Vec<&Session> = i.sessions.iter().collect();
    let t = claude::tree(&refs);
    let id = |n: &str| format!("c0tree0{n}-0000-4000-8000-00000000000{n}");
    assert_eq!((t.counts[id("1").as_str()], t.counts[id("2").as_str()], t.counts[id("3").as_str()]), (2, 1, 0));
    let depth_of = |d: &str| t.rows.iter().zip(&t.depth).find(|((s, _), _)| s.id == d).map(|(_, d)| *d);
    assert_eq!((depth_of(&id("1")), depth_of(&id("2")), depth_of(&id("3"))), (Some(0), Some(1), Some(2)));
}

/// A tree of 11,000 invented sessions, three levels deep: each tenth top-level session has 3 direct children, and
/// the first child has 6 more (grandchildren). Builds rows, depths and counts: the frame's tree work.
/// Budget: 10 ms in a release build, 200 ms in a debug test build.
#[test]
fn tree_counts_and_depths_11000_sessions_within_budget() {
    let list: Vec<Session> = (0..11_000)
        .map(|i| {
            let (top, slot) = (i / 10 * 10, i % 10);
            let parent = match slot {
                0 => None,
                1..=3 => Some(format!("s{top}")),
                _ => Some(format!("s{}", top + 1)),
            };
            Session { id: format!("s{i}"), parent_id: parent, ..Session::default() }
        })
        .collect();
    let refs: Vec<&Session> = list.iter().collect();
    let budget_ms = if cfg!(debug_assertions) { 200 } else { 10 };
    let mut best = std::time::Duration::MAX;
    for _ in 0..5 {
        let t = std::time::Instant::now();
        let tr = claude::tree(&refs);
        best = best.min(t.elapsed());
        assert_eq!(tr.rows.len(), 11_000);
        assert_eq!((tr.counts["s0"], tr.counts["s1"]), (9, 6));
    }
    eprintln!("tree 11000: best {best:?} (budget {budget_ms} ms, debug={})", cfg!(debug_assertions));
    assert!(best.as_millis() < budget_ms, "tree took {best:?}");
}

/// --plain counts all descendants on the root line, as the TUI does: p -> a -> g gives `children 2`.
#[test]
fn plain_counts_grandchildren_on_the_root_line() {
    let list =
        [sess("p0000001", None), sess("agent-a000002", Some("p0000001")), sess("agent-g000003", Some("agent-a000002"))];
    let text = loopview::plain::sessions(&list);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[1].starts_with("p0000001") && lines[1].ends_with(" children 2"), "{text}");
    assert!(lines[2].ends_with(" parent p0000001"), "{text}");
    assert!(lines[3].ends_with(" parent agent-a000002"), "{text}");
}
