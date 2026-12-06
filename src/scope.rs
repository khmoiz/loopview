//! `--scope` and `--as`: which sessions an agent may see. The host sets the scope at start, so the agent cannot widen it.
//! `--as <ID>` is the caller's own session id (exact match). It is not `--session`, which picks request rows.
//! Fail closed: an unknown caller id is an error at start, and at call time the caller sees no session.
use std::collections::HashMap;

use crate::claude::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The caller's own session only.
    Own,
    /// The caller and every session whose parent chain leads to it.
    Children,
    /// Every session. The default for a human at the terminal.
    All,
}

/// `--scope` value: `self`, `children` or `all`.
pub fn parse(text: &str) -> Result<Scope, String> {
    match text {
        "self" => Ok(Scope::Own),
        "children" => Ok(Scope::Children),
        "all" => Ok(Scope::All),
        _ => Err(format!("invalid --scope '{text}': use self, children or all")),
    }
}

/// Checks the two flags together. `self` and `children` need `--as`. `--as` needs `self` or `children`.
/// No flag at all means `all`.
pub fn check(scope: Option<Scope>, caller: Option<&str>) -> Result<Scope, String> {
    let scope = scope.unwrap_or(Scope::All);
    match (scope, caller) {
        (Scope::All, None) => Ok(scope),
        (Scope::All, Some(_)) => Err("--as needs --scope self or --scope children".to_string()),
        (Scope::Own, None) => Err("--scope self needs --as <ID>: the caller's session id".to_string()),
        (Scope::Children, None) => Err("--scope children needs --as <ID>: the caller's session id".to_string()),
        (_, Some(_)) => Ok(scope),
    }
}

/// Keeps the sessions in scope for `caller`. A caller id that matches no session is an error: without it there is
/// no scope, so nothing is shown. `All` and no caller keep every session.
pub fn apply(sessions: &mut Vec<Session>, scope: Scope, caller: Option<&str>) -> Result<(), String> {
    let (Scope::Own | Scope::Children, Some(caller)) = (scope, caller) else {
        return Ok(());
    };
    if !sessions.iter().any(|s| s.id == caller) {
        return Err(format!("--as {caller} matches no session id"));
    }
    let parents: HashMap<&str, Option<&str>> =
        sessions.iter().map(|s| (s.id.as_str(), s.parent_id.as_deref().filter(|p| *p != s.id))).collect();
    let keep: Vec<bool> = sessions
        .iter()
        .map(|s| match scope {
            Scope::Own => s.id == caller,
            _ => reaches(&s.id, caller, &parents),
        })
        .collect();
    let mut keep = keep.into_iter();
    sessions.retain(|_| keep.next().unwrap_or(false));
    Ok(())
}

/// True when walking the parent chain from `start` reaches `caller`. A cycle that does not pass the caller stops
/// at the repeated id, so the walk always ends.
fn reaches(start: &str, caller: &str, parents: &HashMap<&str, Option<&str>>) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    let mut cur = start;
    loop {
        if cur == caller {
            return true;
        }
        if seen.contains(&cur) {
            return false;
        }
        seen.push(cur);
        match parents.get(cur).copied().flatten() {
            Some(p) => cur = p,
            None => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, parent: Option<&str>) -> Session {
        Session { id: id.to_string(), parent_id: parent.map(str::to_string), ..Default::default() }
    }

    /// parent -> two children (c1, c2); c1 -> grandchild g1; `other` is unrelated; `x` and `y` form a parent cycle.
    fn tree() -> Vec<Session> {
        vec![
            s("parent", None),
            s("c1", Some("parent")),
            s("c2", Some("parent")),
            s("g1", Some("c1")),
            s("other", None),
            s("x", Some("y")),
            s("y", Some("x")),
        ]
    }

    fn ids(list: &[Session]) -> Vec<&str> {
        list.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn children_is_the_caller_and_all_descendants() {
        let mut v = tree();
        apply(&mut v, Scope::Children, Some("parent")).unwrap();
        assert_eq!(ids(&v), ["parent", "c1", "c2", "g1"]);
    }

    #[test]
    fn children_of_a_middle_node_skips_siblings_and_ancestors() {
        let mut v = tree();
        apply(&mut v, Scope::Children, Some("c1")).unwrap();
        assert_eq!(ids(&v), ["c1", "g1"]);
    }

    #[test]
    fn self_is_only_the_caller() {
        let mut v = tree();
        apply(&mut v, Scope::Own, Some("c2")).unwrap();
        assert_eq!(ids(&v), ["c2"]);
    }

    #[test]
    fn cycle_members_see_only_their_own_chain() {
        let mut v = tree();
        apply(&mut v, Scope::Children, Some("x")).unwrap();
        assert_eq!(ids(&v), ["x", "y"]);
        let mut v = tree();
        apply(&mut v, Scope::Children, Some("parent")).unwrap();
        assert!(!ids(&v).contains(&"x"), "a cycle outside the caller's chain stays out");
    }

    #[test]
    fn all_and_no_caller_keep_everything() {
        let mut v = tree();
        apply(&mut v, Scope::All, None).unwrap();
        assert_eq!(v.len(), 7);
    }

    #[test]
    fn unknown_caller_is_an_error_not_an_empty_list_of_hits() {
        let mut v = tree();
        assert!(apply(&mut v, Scope::Children, Some("nope")).is_err());
        assert!(apply(&mut v, Scope::Own, Some("nope")).is_err());
    }

    #[test]
    fn check_needs_as_for_self_and_children_and_refuses_it_for_all() {
        assert_eq!(check(None, None), Ok(Scope::All));
        assert!(check(Some(Scope::Own), None).is_err());
        assert!(check(Some(Scope::Children), None).is_err());
        assert!(check(Some(Scope::All), Some("p")).is_err());
        assert!(check(None, Some("p")).is_err());
        assert_eq!(check(Some(Scope::Children), Some("p")), Ok(Scope::Children));
    }

    #[test]
    fn parse_takes_the_three_names_only() {
        assert_eq!(parse("self"), Ok(Scope::Own));
        assert_eq!(parse("children"), Ok(Scope::Children));
        assert_eq!(parse("all"), Ok(Scope::All));
        assert!(parse("repo").is_err());
    }
}
