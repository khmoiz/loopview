//! #318: the Sessions live tick at 10,000 synthetic transcripts: `stamp` (the fingerprint) and a no-change read.
//! Ignored by default. Run it on an empty folder that the test fills:
//! `TICK_BENCH_DIR=<folder> cargo test --release --locked --test tick_bench -- --ignored --nocapture`.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use loopview::session_source::{self, Paths, Readers};

const FILES: usize = 10_000;
const PROJECTS: usize = 100;
const RUNS: usize = 5;

/// One invented assistant record for session `sid`.
fn record(sid: &str, n: usize) -> String {
    format!(
        r#"{{"type":"assistant","sessionId":"{sid}","requestId":"req-{n}","timestamp":"2026-12-04T10:{:02}:{:02}Z","message":{{"model":"demo-model","content":[{{"type":"tool_use","id":"t{n}","name":"Bash"}}],"usage":{{"input_tokens":5,"output_tokens":3}}}}}}"#,
        (n / 60) % 60,
        n % 60
    )
}

/// Writes `FILES` transcripts in `PROJECTS` project folders, one session each.
fn generate(dir: &Path) {
    for p in 0..PROJECTS {
        let project = dir.join(format!("project-{p:03}"));
        fs::create_dir_all(&project).unwrap();
        for i in 0..FILES / PROJECTS {
            let n = p * (FILES / PROJECTS) + i;
            let sid = format!("sid-{n:05}");
            fs::write(project.join(format!("{sid}.jsonl")), record(&sid, n) + "\n").unwrap();
        }
    }
}

fn median_ms(mut runs: Vec<f64>) -> f64 {
    runs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    runs[runs.len() / 2]
}

#[test]
#[ignore]
fn tick_at_10k_transcripts() {
    let dir = PathBuf::from(std::env::var("TICK_BENCH_DIR").expect("set TICK_BENCH_DIR to an empty folder"));
    fs::create_dir_all(&dir).unwrap();
    generate(&dir);
    let paths = Paths { claude: Some(dir.clone()), codex: None, hermes: None };
    let events = dir.join("no-events.jsonl");

    let mut stamp_runs = Vec::new();
    for _ in 0..RUNS {
        let t = Instant::now();
        let _ = session_source::stamp(&paths, &events);
        stamp_runs.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let mut readers = Readers::default();
    let mut warn = |_: &str| {};
    let first = session_source::read(&paths, &mut readers, &mut warn);
    let sessions: usize = first.iter().map(|(_, i)| i.sessions.len()).sum();
    assert_eq!(sessions, FILES, "every synthetic transcript is one session");

    let mut read_runs = Vec::new();
    for _ in 0..RUNS {
        let t = Instant::now();
        let _ = session_source::read(&paths, &mut readers, &mut warn);
        read_runs.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    println!(
        "tick10k files={FILES} stamp_median_ms={:.2} no_change_read_median_ms={:.2}",
        median_ms(stamp_runs),
        median_ms(read_runs)
    );
}
