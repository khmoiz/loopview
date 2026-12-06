//! Pinned sessions: `pins.toml` in the loopview state folder, next to the actions log. The file holds session ids
//! only, never titles or prompt text. A missing file is no pins. A bad or unreadable file is no pins, one warning
//! line, and `unreadable`: saving stays off so the bad file is never overwritten. Writes are atomic: a temp file
//! with a unique name, then a rename over the old file.
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// The file's shape: `pins = ["id", ...]`. Unknown keys are ignored.
#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    pins: Vec<String>,
}

/// The pins read from one file, the warning to show, and whether the file exists but cannot be used.
#[derive(Debug, Default, PartialEq)]
pub struct Load {
    pub ids: BTreeSet<String>,
    pub warning: Option<String>,
    pub unreadable: bool,
}

/// `pins.toml` beside the actions log (`actions::log_path`), so both follow the same state folder.
pub fn path() -> PathBuf {
    crate::actions::log_path().with_file_name("pins.toml")
}

/// Reads the pins. A missing file gives none and no warning. Any other failure gives none, one warning line and
/// `unreadable`. The message comes first and the path last, so a narrow footer keeps the part that says what to do.
pub fn load(path: &Path) -> Load {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Load::default(),
        Err(_) => return unreadable(path),
    };
    match toml::from_str::<File>(&text) {
        Ok(file) => Load { ids: file.pins.into_iter().collect(), warning: None, unreadable: false },
        Err(_) => unreadable(path),
    }
}

fn unreadable(path: &Path) -> Load {
    Load {
        ids: BTreeSet::new(),
        warning: Some(format!("pins file unreadable; fix or delete it: {}", path.display())),
        unreadable: true,
    }
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Writes the pins with a temp file and a rename, so a crash never leaves a half-written file.
/// The temp name holds the pid and a counter, and the file is made with create_new. That never opens an existing
/// file or a link at the name, so a planted symlink is left alone.
pub fn save(path: &Path, ids: &BTreeSet<String>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File { pins: ids.iter().cloned().collect() };
    let text = toml::to_string(&file).map_err(|e| std::io::Error::other(e.to_string()))?;
    let (tmp, mut out) = create_temp(path)?;
    let written = out.write_all(text.as_bytes()).and_then(|()| out.sync_all());
    drop(out);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn create_temp(path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let mut last = None;
    for _ in 0..16 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!("pins.toml.{}.{seq}.tmp", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free temp name")))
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
        assert!(got.warning.is_none() && !got.unreadable);
        let text = std::fs::read_to_string(&p).expect("read");
        assert!(!text.contains("title"), "titles must never be stored: {text}");
        let leftovers = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp"));
        assert_eq!(leftovers.count(), 0, "temp file must be renamed away");
    }

    #[test]
    fn bad_toml_gives_no_pins_one_warning_and_unreadable() {
        let p = scratch("bad");
        std::fs::write(&p, "pins = [ \"a\"").expect("write");
        let got = load(&p);
        assert!(got.ids.is_empty() && got.unreadable);
        let w = got.warning.expect("warning");
        assert!(w.starts_with("pins file unreadable; fix or delete it"), "{w}");
        assert!(w.ends_with(&p.display().to_string()), "path must come last: {w}");
    }

    #[test]
    fn non_string_entry_gives_no_pins() {
        let p = scratch("types");
        std::fs::write(&p, "pins = [1, 2]\n").expect("write");
        let got = load(&p);
        assert!(got.ids.is_empty());
        assert!(got.unreadable && got.warning.is_some());
    }

    #[test]
    fn directory_in_place_of_file_gives_warning() {
        let p = scratch("dir");
        std::fs::create_dir_all(&p).expect("dir");
        let got = load(&p);
        assert!(got.ids.is_empty());
        assert!(got.unreadable && got.warning.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_at_the_old_fixed_temp_name_is_left_alone() {
        let p = scratch("symlink");
        let outside = p.with_file_name("outside.txt");
        std::fs::write(&outside, "keep me").expect("outside");
        // The name the old code used. A link there must not be followed.
        std::os::unix::fs::symlink(&outside, p.with_extension("toml.tmp")).expect("link");
        let ids: BTreeSet<String> = ["a-1"].iter().map(|s| s.to_string()).collect();
        save(&p, &ids).expect("save");
        assert_eq!(std::fs::read_to_string(&outside).expect("read"), "keep me");
        assert_eq!(load(&p).ids, ids);
    }

    #[test]
    fn path_is_beside_the_actions_log() {
        assert_eq!(path().file_name().and_then(|n| n.to_str()), Some("pins.toml"));
        assert_eq!(path().parent(), crate::actions::log_path().parent());
    }
}
