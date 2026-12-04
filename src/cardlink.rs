//! Links an agent session to a board card. Read only: nothing is written and no file is read here.
//!
//! The rule: a session's card is a card id that occurs in the worktree folder name (the last part of `cwd`),
//! else in the branch. An id counts only as a whole token: the characters around it must not be letters or
//! digits. A card id is used only when a loaded card has it, so `feat/rate-headroom-2` links nothing unless a
//! card is named `2`. The id `t143` also matches `t-143`. When more ids match, the longest wins.
use std::collections::BTreeSet;

use crate::app::App;
use crate::claude::Session;
use crate::data::{Card, Flow};

/// Card ids the loaded data knows: the Flow cards and the metrics cards. Sorted and unique.
pub fn known_ids(app: &App) -> Vec<String> {
    ids_of(app.flow.as_ref(), &app.metrics.cards)
}

/// The same ids from loaded data: the Flow cards and the metrics cards.
pub fn ids_of(flow: Option<&Flow>, cards: &[Card]) -> Vec<String> {
    let mut ids: BTreeSet<String> = cards.iter().map(|c| c.id.clone()).collect();
    if let Some(flow) = flow {
        ids.extend(flow.cards.iter().map(|c| c.card.clone()));
    }
    ids.into_iter().filter(|id| !id.is_empty()).collect()
}

/// The card id of a session, or None. Order: the hook sink's card (`LOOPVIEW_CARD`) when a known id, then the folder
/// name, then the branch. A sink card that no loaded card has is ignored.
pub fn card_of(s: &Session, ids: &[String]) -> Option<String> {
    if let Some(hint) = s.card_hint.as_ref().filter(|h| ids.contains(h)) {
        return Some(hint.clone());
    }
    let folder = s.cwd.as_deref().and_then(|c| c.trim_end_matches('/').rsplit('/').next());
    for name in [folder, s.branch.as_deref()].into_iter().flatten() {
        if let Some(id) = ids.iter().filter(|id| mentions(name, id)).max_by_key(|id| id.len()) {
            return Some(id.clone());
        }
    }
    None
}

/// True when `id` occurs in `name` as a whole token (case-insensitive), or as `letters-digits` for an id of
/// letters then digits (`t143` in `t-143`).
fn mentions(name: &str, id: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let id = id.to_ascii_lowercase();
    if id.is_empty() {
        return false;
    }
    let mut needles = vec![id.clone()];
    let letters = id.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if letters > 0 && letters < id.len() {
        needles.push(format!("{}-{}", &id[..letters], &id[letters..]));
    }
    needles.iter().any(|needle| {
        name.match_indices(needle.as_str()).any(|(i, _)| {
            let before = name[..i].chars().next_back();
            let after = name[i + needle.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn sess(cwd: Option<&str>, branch: Option<&str>) -> Session {
        Session { cwd: cwd.map(str::to_string), branch: branch.map(str::to_string), ..Default::default() }
    }

    #[test]
    fn worktree_folder_or_branch_links_a_known_card() {
        let known = ids(&["t143", "t_api1"]);
        assert_eq!(card_of(&sess(Some("/w/loopview-wt/t143"), None), &known).as_deref(), Some("t143"));
        assert_eq!(card_of(&sess(Some("/w/x"), Some("feat/t_api1-rate")), &known).as_deref(), Some("t_api1"));
        assert_eq!(card_of(&sess(Some("/w/x"), Some("feat/rate-t-143")), &known).as_deref(), Some("t143"));
        assert_eq!(card_of(&sess(Some("/w/x"), Some("feat/rate-143")), &ids(&["143"])).as_deref(), Some("143"));
    }

    #[test]
    fn a_number_that_is_not_a_card_id_does_not_match() {
        let known = ids(&["t14", "t143"]);
        assert_eq!(card_of(&sess(Some("/w/feat-2"), Some("feat/rate-2")), &known), None);
        assert_eq!(card_of(&sess(Some("/w/t1430"), None), &known), None);
        assert_eq!(card_of(&sess(Some("/w/x"), Some("feat/t14x")), &known), None);
        assert_eq!(card_of(&sess(None, None), &known), None);
    }

    #[test]
    fn a_known_sink_card_wins_over_the_folder() {
        let known = ids(&["t143", "t144"]);
        let mut s = sess(Some("/w/loopview-wt/t143"), Some("feat/t143"));
        s.card_hint = Some("t144".into());
        assert_eq!(card_of(&s, &known).as_deref(), Some("t144"));
    }

    #[test]
    fn an_unknown_sink_card_falls_back_to_the_folder() {
        let known = ids(&["t143"]);
        let mut s = sess(Some("/w/loopview-wt/t143"), None);
        s.card_hint = Some("t999".into());
        assert_eq!(card_of(&s, &known).as_deref(), Some("t143"));
        let bare = Session { card_hint: Some("t999".into()), ..sess(None, None) };
        assert_eq!(card_of(&bare, &known), None);
    }

    #[test]
    fn non_ascii_names_do_not_panic_and_do_not_false_match() {
        let known = ids(&["t143"]);
        // A letter next to the id, in any script, makes it a different token.
        assert_eq!(card_of(&sess(Some("/w/ét143"), Some("feat/ü-t143é")), &known), None);
        assert_eq!(card_of(&sess(Some("/w/x"), Some("feat/日本語-t143")), &known).as_deref(), Some("t143"));
        // Multi-byte text with no id at all: no panic, no match.
        assert_eq!(card_of(&sess(Some("/w/данные"), Some("ветка/🚀")), &known), None);
    }
}
