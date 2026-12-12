//! Exercise the WAL at a real process boundary. Only the child spawned by
//! this test can receive SIGKILL. Advance the logical clock for lease expiry.
#![cfg(unix)]
use anyhow::{Context, Result, ensure};
use j1r::{
    model::{Event, LEASE, Page, Posting},
    publish::{Fetch, Outcome},
    search::Criteria,
    store::Store,
};
use std::{
    env, fs,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

const BOARD: &str = "ashby:linear";
const T: i64 = 1_800_000_000_000;
fn page(key: &str, next: Option<u32>) -> Fetch {
    let mut job = Posting {
        key: key.to_owned(),
        title: format!("Engineer {key}"),
        ..Default::default()
    };
    job.detail.url = format!("https://example.org/{key}");
    Fetch::Read {
        page: Page {
            jobs: vec![job],
            next,
            total: Some(2),
            carry: Some("stable plan".into()),
        },
        etag: None,
    }
}

fn child(dir: &Path) -> Result<()> {
    let path = dir.join("jobs.sqlite");
    let mut db = Store::open(&path)?;
    db.control(BOARD, Event::Request, T)?;
    let first = db.claim(Some(BOARD), T)?.context("Missing first claim")?;
    ensure!(db.finish(&first, page("first", Some(1)), T + 1)?.outcome == Outcome::More);
    let second = db
        .claim(Some(BOARD), T + 2)?
        .context("Missing second claim")?;
    ensure!(second.cursor == 1);
    // Simulate dying after a partial write, before the transaction commits.
    let conn = rusqlite::Connection::open(path)?;
    conn.execute_batch(
        "BEGIN IMMEDIATE; UPDATE jobs SET title='partial write'; DELETE FROM observed;",
    )?;
    fs::write(dir.join("ready"), "")?;
    thread::sleep(Duration::from_secs(15));
    anyhow::bail!("Parent did not terminate child")
}

#[test]
fn resume_after_sigkill() -> Result<()> {
    const CHILD_DIR: &str = "J1R_TEST_KILL_CHILD_DIR";
    if let Some(dir) = env::var_os(CHILD_DIR) {
        return child(Path::new(&dir));
    }
    let dir = tempfile::tempdir()?;
    let mut process = Command::new(env::current_exe()?)
        .args(["--exact", "resume_after_sigkill"])
        .env(CHILD_DIR, dir.path())
        .spawn()?;
    let start = Instant::now();
    while !dir.path().join("ready").exists() {
        ensure!(process.try_wait()?.is_none(), "Child stopped early");
        if start.elapsed() > Duration::from_secs(10) {
            process.kill()?;
            process.wait()?;
            anyhow::bail!("Child did not reach the second page");
        }
        thread::sleep(Duration::from_millis(10));
    }
    process.kill()?;
    ensure!(process.wait()?.signal() == Some(9));
    let path = dir.path().join("jobs.sqlite");
    let mut db = Store::open(&path)?;
    let restored = db.search(&Criteria::default(), None, 10, T + 3)?;
    ensure!(restored.total == Some(1) && restored.jobs[0].title == "Engineer first");
    ensure!(db.claim(Some(BOARD), T + LEASE + 1)?.is_none());
    let claim = db
        .claim(Some(BOARD), T + LEASE + 2)?
        .context("Lease was not reclaimed")?;
    ensure!(claim.cursor == 1 && claim.carry.as_deref() == Some("stable plan"));
    let report = db.finish(&claim, page("second", None), T + LEASE + 3)?;
    ensure!(report.outcome == Outcome::Complete && report.inserted == 1 && report.seen == 2);
    let conn = rusqlite::Connection::open(&path)?;
    let q = |sql| conn.query_row::<String, _, _>(sql, [], |r| r.get(0));
    ensure!(q("PRAGMA integrity_check")? == "ok");
    ensure!(
        q("SELECT group_concat(outcome) FROM (SELECT outcome FROM attempts ORDER BY id)")?
            == "more,interrupted,complete"
    );
    ensure!(
        db.search(&Criteria::default(), None, 10, T + LEASE + 4)?
            .total
            == Some(2)
    );
    Ok(())
}
