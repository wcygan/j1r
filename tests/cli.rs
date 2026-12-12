use anyhow::{Result, ensure};
use j1r::{
    model::{Page, Posting},
    now,
    publish::Fetch,
    store::Store,
};
use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Output},
};

fn run(db: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_j1r"))
        .arg("--db")
        .arg(db)
        .args(args)
        .output()?)
}

#[test]
fn add_pause_search_and_resume_across_processes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.sqlite");
    let run = |args: &[&str]| -> Result<String> {
        let out = run(&path, args)?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    };
    let board = "ashby:example-labs";
    run(&["add", board, "Example Labs"])?;
    run(&["pause", board])?;
    let status: Value = serde_json::from_str(&run(&["sources", board, "--json"])?)?;
    assert_eq!(status[0]["enabled"], false);
    run(&["enable", board])?;
    let mut db = Store::open(&path)?;
    let c = db.claim(Some(board), now())?.unwrap();
    let jobs = (0..3)
        .map(|i| {
            let mut job = Posting {
                key: i.to_string(),
                title: format!("Engineer {i}"),
                ..Default::default()
            };
            job.detail.url = format!("https://example.org/{i}");
            job
        })
        .collect();
    db.finish(
        &c,
        Fetch::Read {
            page: Page {
                jobs,
                ..Default::default()
            },
            etag: None,
        },
        now(),
    )?;
    drop(db);
    let search = [
        "search",
        "eng",
        "--limit",
        "2",
        "--company",
        "Example Labs",
        "--open",
        "--json",
    ];
    let first: Value = serde_json::from_str(&run(&search)?)?;
    assert_eq!(first["total"], 3);
    let cursor = first["next"].to_string();
    let mut args = search.to_vec();
    args.extend(["--after", &cursor]);
    let last: Value = serde_json::from_str(&run(&args)?)?;
    assert_eq!(last["jobs"][0]["title"], "Engineer 0");
    assert!(last["next"].is_null());
    let job: Value = serde_json::from_str(&run(&["show", &last["jobs"][0]["id"].to_string()])?)?;
    assert_eq!(job["body"]["url"], "https://example.org/0");
    ensure!(run(&["status"])?.contains("3 jobs · 3 listed"));
    Ok(())
}

#[test]
fn rejects_invalid_requests_before_network_io() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("test.sqlite");
    for args in [
        vec!["--offline", "scan", "ashby:linear"],
        vec!["--offline", "watch"],
        vec!["add", "workday:other", "Invalid"],
        vec!["add", "ashby:../other", "Invalid"],
        vec!["search", "--company", "no-such-board"],
        vec!["search", "--days", "0"],
        vec!["search", "--limit", "0"],
        vec!["search", "--role", "invalid"],
        vec!["search", "--collection", "invalid"],
        vec!["search", "--after", "{}"],
    ] {
        let result = run(&db, &args)?;
        ensure!(
            !result.status.success() && !result.stderr.is_empty(),
            "{args:?}"
        );
    }
    Ok(())
}
