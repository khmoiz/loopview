//! Data age, stale sources and unconfirmed cards (#409). Synthetic metrics file, invented rows.
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const FLOW: &str = include_str!("../demo/flow.json");

fn iso(epoch: i64) -> String {
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = epoch.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let s = epoch.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s % 3600 / 60, s % 60)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Three confirmed cards and two done without ack, closed on 2026-11-20 and 2026-11-25.
/// `generated` is `gen` and the newest card close time is `closed`.
fn metrics(tag: &str, gen: &str, closed: &str) -> PathBuf {
    let card = |id: &str, acked: bool, tries: u64, first: &str, at: &str| {
        format!(
            r#"{{"card":"{id}","code":"{id}","title":"synthetic {id}","done":true,"acked":{acked},"tracked":true,"tries":{tries},"verdicts":["pass"],"first_pass":"{first}","escalations":0,"closed_at":"{at}"}}"#
        )
    };
    let cards = [
        card("c1", true, 1, "yes", closed),
        card("c2", true, 1, "yes", closed),
        card("c3", true, 2, "no", closed),
        card("u1", false, 1, "yes", "2026-11-20T10:00:00Z"),
        card("u2", false, 1, "yes", "2026-11-25T10:00:00Z"),
    ]
    .join(",");
    let body = format!(
        r#"{{"generated":"{gen}","scope":"live","health":{{"overall":"green","generated":"{gen}","metrics":{{}}}},"cards":[{cards}],"executors":[{{"name":"worker-haiku","cards":5,"first_pass":0.6}}]}}"#
    );
    let dir = std::env::temp_dir().join(format!("loopview-stale-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("metrics.json");
    std::fs::write(&path, body).unwrap();
    std::fs::write(dir.join("flow.json"), FLOW).unwrap();
    path
}

fn run(args: &[&str], file: &PathBuf) -> String {
    let flow = file.parent().unwrap().join("flow.json");
    let out =
        Command::new(BIN).args(args).arg("--file").arg(file).arg("--flow").arg(&flow).output().expect("run loopview");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn plain_shows_unconfirmed_line_with_oldest_date() {
    let f = metrics("plain-fresh", &iso(now()), &iso(now() - 3600));
    let text = run(&["--plain"], &f);
    assert!(text.contains("unconfirmed: 2 (oldest 2026-11-20)"), "no unconfirmed line: {text}");
    assert!(!text.contains("stale"), "fresh file marked stale: {text}");
}

#[test]
fn plain_marks_source_stale_when_newest_record_is_old() {
    let old = "2026-11-25T10:00:00Z";
    let f = metrics("plain-stale", old, old);
    let text = run(&["--plain"], &f);
    assert!(text.contains("stale"), "old source not stale in --plain: {text}");
}

#[test]
fn json_has_stale_flag_and_unconfirmed_count() {
    let old = "2026-11-25T10:00:00Z";
    let f = metrics("json-stale", old, old);
    let text = run(&["--json"], &f);
    let v: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(v["data"]["stale"], serde_json::json!(true), "{text}");
    assert_eq!(v["data"]["unconfirmed"]["count"], serde_json::json!(2), "{text}");
    assert_eq!(v["data"]["unconfirmed"]["oldest"], serde_json::json!("2026-11-20"), "{text}");
}

#[test]
fn stale_after_hours_from_file_is_used() {
    let t = now();
    let f = metrics("config", &iso(t - 3 * 3600), &iso(t - 3 * 3600));
    let text = run(&["--plain"], &f);
    assert!(!text.contains("stale"), "3 h old is not stale at the default 24 h: {text}");
    let body = std::fs::read_to_string(&f).unwrap().replacen('{', "{\"stale_after_hours\":2,", 1);
    std::fs::write(&f, body).unwrap();
    let text = run(&["--plain"], &f);
    assert!(text.contains("stale"), "3 h old is stale at 2 h: {text}");
}
