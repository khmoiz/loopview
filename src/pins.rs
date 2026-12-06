//! Pinned sessions: `pins.toml` in the loopview state folder, next to the actions log. The file holds session ids
//! only, never titles or prompt text. A missing file is no pins. A bad or unreadable file is no pins plus one
//! warning line. Writes are atomic: a temp file, then a rename over the old file.
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file's shape: `pins = ["id", ...]`. Unknown keys are ignored.
#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    pins: Vec<String>,
}

/// The pins read from one file, and the warning to show when the file could not be used.
#[derive(Debug, Default, PartialEq)]
pub struct Load {
    pub ids: BTreeSet<String>,
    pub warning: Option<String>,
}

/// `pins.toml` beside the actions log (`actions::log_path`), so both follow the same state folder.
pub fn path() -> PathBuf {
    crate::actions::log_path().with_file_name("pins.toml")
}

/// Reads the pins. A missing file gives none and no warning. Any other failure gives none and one warning line.
pub fn load(path: &Path) -> Load {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Load::default(),
        Err(e) => {
            return Load {
                ids: BTreeSet::new(),
                warning: Some(format!("loopview: {}: cannot read pins: {e}; no pins", path.display())),
            }
        }
    };
    match toml::from_str::<File>(&text) {
        Ok(file) => Load { ids: file.pins.into_iter().collect(), warning: None },
        Err(e) => {
            let first = e.to_string().lines().next().unwrap_or("").to_string();
            Load { ids: BTreeSet::new(), warning: Some(format!("loopview: {}: {first}; no pins", path.display())) }
        }
    }
}

/// Writes the pins with a temp file and a rename, so a crash never leaves a half-written file.
pub fn save(path: &Path, ids: &BTreeSet<String>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File { pins: ids.iter().cloned().collect() };
    let text = toml::to_string(&file).map_err(|e| std::io::Error::other(e.to_string()))?;
    let tmp = path.with_extension("toml.tmp");
    {
        let mut out = std::fs::File::create(&tmp)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("loopview-pins-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir.join("pins.toml")
    }

    #[test]
    fn missing_file_gives_no_pins_and_no_warning() {
        let p = scratch("missing");
        assert_eq!(load(&p), Load::default());
    }

    #[test]
    fn save_then_load_round_trips_ids_only() {
        let p = scratch("round");
        let ids: BTreeSet<String> = ["b-2", "a-1"].iter().map(|s| s.to_string()).collect();
        save(&p, &ids).expect("save");
        let got = load(&p);
        assert_eq!(got.ids, ids);
        assert!(got.warning.is_none());
        let text = std::fs::read_to_string(&p).expect("read");
        assert!(!text.contains("title"), "titles must never be stored: {text}");
        assert!(!p.with_extension("toml.tmp").exists(), "temp file must be renamed away");
    }

    #[test]
    fn bad_toml_gives_no_pins_and_one_warning() {
        let p = scratch("bad");
        std::fs::write(&p, "pins = [ \"a\"").expect("write");
        let got = load(&p);
        assert!(got.ids.is_empty());
        let w = got.warning.expect("warning");
        assert!(w.contains("no pins") && w.contains("pins.toml"), "{w}");
    }

    #[test]
    fn non_string_entry_gives_no_pins() {
        let p = scratch("types");
        std::fs::write(&p, "pins = [1, 2]\n").expect("write");
        let got = load(&p);
        assert!(got.ids.is_empty());
        assert!(got.warning.is_some());
    }

    #[test]
    fn directory_in_place_of_file_gives_warning() {
        let p = scratch("dir");
        std::fs::create_dir_all(&p).expect("dir");
        let got = load(&p);
        assert!(got.ids.is_empty());
        assert!(got.warning.is_some());
    }

    #[test]
    fn path_is_beside_the_actions_log() {
        assert_eq!(path().file_name().and_then(|n| n.to_str()), Some("pins.toml"));
        assert_eq!(path().parent(), crate::actions::log_path().parent());
    }
}
