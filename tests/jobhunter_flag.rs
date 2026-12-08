//! `--jobhunter`: the job-hunter pages (CVs, Apps) and job fields are hidden unless the flag is on. Invented fixtures only.
use loopview::app::{App, Page};
use std::path::PathBuf;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

fn app(jobhunter: bool) -> App {
    let mut metrics = loopview::data::parse(include_str!("../demo/metrics.json")).expect("demo metrics parse");
    let job: serde_json::Value = serde_json::from_str(include_str!("fixtures/job_areas.json")).expect("job fixture");
    metrics.areas = job.get("areas").cloned();
    let mut app = App::new(metrics, PathBuf::from("demo.json"), "demo".to_string(), 0);
    app.jobhunter = jobhunter;
    app
}

#[test]
fn page_list_has_no_job_pages_without_the_flag() {
    let pages = app(false).pages();
    assert!(!pages.contains(&Page::Resumes) && !pages.contains(&Page::Applications), "{pages:?}");
}

#[test]
fn page_list_has_job_pages_with_the_flag() {
    let pages = app(true).pages();
    assert!(pages.contains(&Page::Resumes) && pages.contains(&Page::Applications), "{pages:?}");
}

#[test]
fn demo_json_has_no_job_keys_without_the_flag() {
    let out = Command::new(BIN).args(["--demo", "--json"]).env_remove("LOOPVIEW_JOBHUNTER").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    for key in ["top_jobs", "per_job", "per_step", "\"resume\"", "\"fill\"", "\"mail\"", "\"account\""] {
        assert!(!text.contains(key), "{key} in --json without --jobhunter");
    }
}
