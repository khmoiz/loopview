//! `loopview --demo --json`: each session names its card (or null). Demo data is invented.
use std::process::Command;

#[test]
fn demo_sessions_link_their_cards_in_json() {
    let out = Command::new(env!("CARGO_BIN_EXE_loopview")).args(["--demo", "--json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let cards: Vec<serde_json::Value> =
        doc["sessions"].as_array().expect("sessions").iter().map(|s| s["card"].clone()).collect();
    // The first two demo sessions sit in worktrees named after a card; the rest match nothing.
    assert_eq!(cards[0], serde_json::json!("t_api12"));
    assert_eq!(cards[1], serde_json::json!("t_api18"));
    assert!(cards[2..].iter().all(|c| c.is_null()), "{cards:?}");
}
