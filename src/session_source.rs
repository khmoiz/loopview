//! The session sources (Claude Code, Codex, Hermes) as one reader. Start, `r` and the live refresh all call it.
//! Each folder keeps its parse state, so a read after a change parses only the bytes that changed.
//! `stamp` is a cheap fingerprint of the source files (paths, sizes, times): a changed stamp means read again.
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::claude::{self, Session};
use crate::{codex, hermes, ratelimit};

/// Rate limits per source, the same map `Metrics` keeps.
pub type Rates = BTreeMap<String, ratelimit::RateLimits>;

/// The folders and db the session flags name. None: that source is off.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paths {
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub hermes: Option<PathBuf>,
}

impl Paths {
    /// True when at least one source is on.
    pub fn any(&self) -> bool {
        self.claude.is_some() || self.codex.is_some() || self.hermes.is_some()
    }
}

/// Parse state per source folder, kept between reads.
#[derive(Default)]
pub struct Readers {
    claude: claude::Cache,
    codex: codex::Cache,
}

/// Reads each source the paths name, in the order Claude Code, Codex, Hermes. A Hermes read error goes to `warn`
/// and that source reads as empty. A later read keeps no stale Hermes sessions.
pub fn read(paths: &Paths, readers: &mut Readers, warn: &mut dyn FnMut(&str)) -> Vec<(&'static str, claude::Ingest)> {
    let mut out = Vec::new();
    if let Some(d) = &paths.claude {
        out.push(("claude-code", readers.claude.refresh(d)));
    }
    if let Some(d) = &paths.codex {
        out.push(("codex", readers.codex.refresh(d)));
    }
    if let Some(db) = &paths.hermes {
        let ingest = hermes::read_db(db).unwrap_or_else(|e| {
            warn(&e);
            claude::Ingest::default()
        });
        out.push(("hermes", ingest));
    }
    out
}

/// The sessions (newest first) and rate limits of the parts `read` gave.
pub fn combine(parts: &[(&str, claude::Ingest)]) -> (Vec<Session>, Rates) {
    let mut all: Vec<Session> = parts.iter().flat_map(|(_, i)| i.sessions.clone()).collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.last_record));
    let rates = parts.iter().flat_map(|(_, i)| i.rate_limits.clone()).collect();
    (all, rates)
}

/// A fingerprint of every source file and the hook events file. It changes on a new, changed or removed file.
pub fn stamp(paths: &Paths, events: &Path) -> u64 {
    let mut files: Vec<PathBuf> = Vec::new();
    if let Some(d) = &paths.claude {
        files.extend(claude::list_files(d).into_iter().map(|(p, _)| p));
    }
    if let Some(d) = &paths.codex {
        codex::files(d, 0, &mut files);
    }
    if let Some(db) = &paths.hermes {
        files.push(db.clone());
        files.push(PathBuf::from(format!("{}-wal", db.display())));
    }
    files.push(events.to_path_buf());
    let mut h = DefaultHasher::new();
    for f in &files {
        f.hash(&mut h);
        if let Ok(m) = std::fs::metadata(f) {
            m.len().hash(&mut h);
            m.modified().ok().hash(&mut h);
        }
    }
    h.finish()
}

/// A session source for the App: `read` gives the sessions and rate limits now, `stamp` tells when a read is due.
pub struct Source {
    pub read: Box<dyn FnMut() -> (Vec<Session>, Rates)>,
    pub stamp: Box<dyn Fn() -> u64>,
}

/// A source over `paths`. `finish` runs after each read (health, statusline). `warn` gets each read problem.
pub fn source(
    paths: Paths,
    events: PathBuf,
    mut warn: Box<dyn FnMut(&str)>,
    mut finish: impl FnMut(Vec<Session>, Rates) -> (Vec<Session>, Rates) + 'static,
) -> Source {
    let mut readers = Readers::default();
    let stamp_paths = paths.clone();
    let stamp_events = events.clone();
    Source {
        read: Box::new(move || {
            let parts = read(&paths, &mut readers, &mut *warn);
            let (sessions, rates) = combine(&parts);
            finish(sessions, rates)
        }),
        stamp: Box::new(move || stamp(&stamp_paths, &stamp_events)),
    }
}
