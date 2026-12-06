//! `[rules]` in `actions.toml`: the thresholds `--watch` uses. A missing key keeps its default. A bad key gives one
//! line (file, key, reason) and keeps its default; the other keys still apply. `[alerts]` stays in `actions.rs`.
use std::path::Path;

use toml::Value;

use crate::disk::DEFAULT_DISK_LOW_GB;
use crate::watch::{THRESHOLDS, WAITING_MINUTES};

/// Largest `waiting_minutes` (one day).
const MAX_WAITING_MINUTES: i64 = 1440;
/// Largest `disk_low_gb` (GiB).
const MAX_DISK_LOW_GB: i64 = 100_000;

/// The resolved `[rules]` values. Each field holds the default when the key is missing or bad.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// Minutes a session may wait for a human before `waiting_on_human`.
    pub waiting_minutes: i64,
    /// Free space in GiB below which `disk_low` fires.
    pub disk_low_gb: u64,
    /// Usage percents that fire `usage_threshold`, ascending.
    pub usage_thresholds: Vec<u32>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            waiting_minutes: WAITING_MINUTES,
            disk_low_gb: DEFAULT_DISK_LOW_GB,
            usage_thresholds: THRESHOLDS.to_vec(),
        }
    }
}

/// Parses `[rules]` from the config text. Returns the rules and one `file: [rules] key: reason` line per bad key.
/// A file that is not TOML gives one line and the defaults.
pub fn parse(file: &str, text: &str) -> (Rules, Vec<String>) {
    let mut rules = Rules::default();
    let root: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            let first = e.to_string();
            return (rules, vec![format!("{file}: not valid TOML: {}", first.lines().next().unwrap_or(""))]);
        }
    };
    let Some(section) = root.get("rules") else { return (rules, Vec::new()) };
    let Some(table) = section.as_table() else {
        return (rules, vec![format!("{file}: [rules] must be a table")]);
    };
    let mut errs = Vec::new();
    for (key, v) in table {
        let at = |why: &str| format!("{file}: [rules] {key}: {why}");
        match key.as_str() {
            "waiting_minutes" => match v.as_integer().filter(|m| (1..=MAX_WAITING_MINUTES).contains(m)) {
                Some(m) => rules.waiting_minutes = m,
                None => errs.push(at(&format!("must be a whole number of minutes from 1 to {MAX_WAITING_MINUTES}"))),
            },
            "disk_low_gb" => match v.as_integer().filter(|g| (1..=MAX_DISK_LOW_GB).contains(g)) {
                Some(g) => rules.disk_low_gb = g as u64,
                None => errs.push(at(&format!("must be a whole number of GiB from 1 to {MAX_DISK_LOW_GB}"))),
            },
            "usage_thresholds" => match percents(v) {
                Ok(p) => rules.usage_thresholds = p,
                Err(why) => errs.push(at(why)),
            },
            _ => errs.push(at("unknown key")),
        }
    }
    (rules, errs)
}

/// A non-empty, strictly ascending list of whole percents from 1 to 100.
fn percents(v: &Value) -> Result<Vec<u32>, &'static str> {
    let items = v.as_array().ok_or("must be a list of whole percents")?;
    let mut out = Vec::new();
    for item in items {
        let p = item.as_integer().filter(|p| (1..=100).contains(p)).ok_or("takes whole percents from 1 to 100 only")?;
        out.push(p as u32);
    }
    if out.is_empty() {
        return Err("is empty");
    }
    if !out.windows(2).all(|w| w[0] < w[1]) {
        return Err("must be in ascending order with no repeats");
    }
    Ok(out)
}

/// The one stderr line for a `[rules]` file that exists but cannot be read. The reason is the error kind.
pub fn read_error_line(path: &Path, kind: std::io::ErrorKind) -> String {
    let why = match kind {
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        other => format!("{other:?}"),
    };
    format!("loopview: {}: cannot read: {why}; using the default", path.display())
}

/// The rules for `--watch`. `demo` never reads the file, so a demo shows the defaults. Bad keys go to stderr.
pub fn load(path: &Path, demo: bool) -> Rules {
    if demo {
        return Rules::default();
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Rules::default(),
        Err(e) => {
            eprintln!("{}", read_error_line(path, e.kind()));
            return Rules::default();
        }
    };
    let (rules, errs) = parse(&path.display().to_string(), &text);
    for e in errs {
        eprintln!("loopview: {e}; using the default");
    }
    rules
}

/// The findings for `--check`: one line per bad rule. A missing file gives none.
pub fn check(path: &Path) -> Vec<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&path.display().to_string(), &text).1,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => vec![format!("{}: cannot read: {e}", path.display())],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_rules_section_gives_the_defaults() {
        assert_eq!(parse("f", "[alerts]\n"), (Rules::default(), Vec::new()));
        assert_eq!(Rules::default().usage_thresholds, vec![80, 95]);
        assert_eq!((Rules::default().waiting_minutes, Rules::default().disk_low_gb), (10, 10));
    }

    #[test]
    fn good_values_apply() {
        let (r, errs) = parse("f", "[rules]\nwaiting_minutes = 3\ndisk_low_gb = 25\nusage_thresholds = [70, 90, 99]\n");
        assert!(errs.is_empty());
        assert_eq!((r.waiting_minutes, r.disk_low_gb, r.usage_thresholds), (3, 25, vec![70, 90, 99]));
    }

    #[test]
    fn each_bad_value_gives_one_line_and_keeps_its_default() {
        let cases = [
            ("waiting_minutes = 0", "waiting_minutes: must be"),
            ("waiting_minutes = \"soon\"", "waiting_minutes: must be"),
            ("disk_low_gb = 1.5", "disk_low_gb: must be"),
            ("usage_thresholds = []", "usage_thresholds: is empty"),
            ("usage_thresholds = [95, 80]", "usage_thresholds: must be in ascending"),
            ("usage_thresholds = [80, 80]", "usage_thresholds: must be in ascending"),
            ("usage_thresholds = [0]", "usage_thresholds: takes whole percents"),
            ("usage_thresholds = [101]", "usage_thresholds: takes whole percents"),
            ("usage_thresholds = 80", "usage_thresholds: must be a list"),
            ("colour = 1", "colour: unknown key"),
        ];
        for (line, want) in cases {
            let (r, errs) = parse("cfg.toml", &format!("[rules]\n{line}\n"));
            assert_eq!(errs.len(), 1, "{line}");
            assert!(errs[0].starts_with("cfg.toml: [rules] ") && errs[0].contains(want), "{line}: {errs:?}");
            assert_eq!(r, Rules::default(), "{line} must keep the default");
        }
    }

    #[test]
    fn a_bad_key_does_not_drop_the_good_ones() {
        let (r, errs) = parse("f", "[rules]\nwaiting_minutes = 0\ndisk_low_gb = 2\n");
        assert_eq!((errs.len(), r.waiting_minutes, r.disk_low_gb), (1, 10, 2));
    }

    #[test]
    fn broken_toml_and_bad_table_give_one_line() {
        assert_eq!(parse("f", "[rules\n").1.len(), 1);
        let (r, errs) = parse("f", "rules = 3\n");
        assert_eq!((errs.len(), r), (1, Rules::default()));
    }

    #[test]
    fn duplicate_key_gives_one_line() {
        let (r, errs) = parse("cfg.toml", "[rules]\nwaiting_minutes = 2\nwaiting_minutes = 3\n");
        assert_eq!((errs.len(), r), (1, Rules::default()));
        assert!(errs[0].starts_with("cfg.toml: not valid TOML"), "{errs:?}");
    }

    #[test]
    fn read_error_line_names_the_reason() {
        let p = Path::new("/cfg/actions.toml");
        assert_eq!(
            read_error_line(p, std::io::ErrorKind::PermissionDenied),
            "loopview: /cfg/actions.toml: cannot read: permission denied; using the default"
        );
        assert_eq!(
            read_error_line(p, std::io::ErrorKind::IsADirectory),
            "loopview: /cfg/actions.toml: cannot read: IsADirectory; using the default"
        );
    }

    #[test]
    fn demo_never_reads_the_file() {
        assert_eq!(load(Path::new("/nonexistent/none.toml"), true), Rules::default());
    }
}
