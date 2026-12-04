//! `loopview --demo --json`: each session names its card (or null). Demo data is invented.
use std::process::Command;

#[test]
fn demo_sessions_link_their_cards_in_json() {
    let out = Command::new(env!("CARGO_BIN_EXE_loopview")).args(["--demo", "--json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let card = |id: &str| {
        doc["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|s| s["id"].as_str().unwrap().starts_with(id))
            .expect(id)["card"]
            .clone()
    };
    // Two demo sessions sit in worktrees named after a card; the rest match nothing.
    assert_eq!(card("7f3a9c21"), serde_json::json!("t_api12"));
    assert_eq!(card("5e2d7a90"), serde_json::json!("t_api18"));
    let linked = doc["sessions"].as_array().unwrap().iter().filter(|s| !s["card"].is_null()).count();
    assert_eq!(linked, 2, "only the two worktree sessions link a card");
}
