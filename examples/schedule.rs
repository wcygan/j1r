//! Offline schedule pressure test. No reader, clock sleeps or network requests.
use anyhow::{Result, ensure};
use j1r::{
    HOUR,
    model::{Event, Page},
    publish::Fetch,
    store::Store,
};
use rusqlite::Connection;
use std::time::Instant;

fn main() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("schedule.sqlite3");
    let mut store = Store::open(&file)?;
    let db = Connection::open(&file)?;
    let now = j1r::now();
    let n = db.execute("UPDATE sources SET due=? WHERE enabled=1", [now])?;
    let mut pending = Vec::new();
    for (kind, manual) in [("backlog", false), ("manual", true)] {
        let start = Instant::now();
        let mut latencies = Vec::new();
        for i in 0..n {
            let t = now + ((i as i64) * 3000);
            if manual {
                store.control("ashby:linear", Event::Request, t)?;
            }
            let begin = Instant::now();
            let Some(claim) = store.claim_mode(None, t, manual)? else {
                break;
            };
            latencies.push(begin.elapsed().as_secs_f64() * 1e6);
            if !manual {
                pending.push(claim.id.clone());
            }
            store.finish(
                &claim,
                Fetch::Read {
                    page: Page::default(),
                    etag: None,
                },
                t,
            )?;
            db.execute(
                "UPDATE sources SET due=? WHERE id=?",
                rusqlite::params![now + 2 * HOUR, claim.id],
            )?;
        }
        latencies.sort_by(f64::total_cmp);
        ensure!(
            latencies.len() == n,
            "expected {n}, got {}",
            latencies.len()
        );
        println!(
            "{kind}: {n} claims, p50 {:.1} us, p95 {:.1} us, cycle {:.1} ms",
            latencies[n / 2],
            latencies[(n * 95).div_ceil(100) - 1],
            start.elapsed().as_secs_f64() * 1000.
        );
    }
    pending.sort();
    pending.dedup();
    ensure!(pending.len() == n);
    db.execute("UPDATE sources SET due=? WHERE enabled=1", [now])?;
    let start = Instant::now();
    for _ in 0..1000 {
        ensure!(store.claim_mode(None, now, true)?.is_none());
    }
    println!(
        "paused, backlog: {:.1} us per check",
        start.elapsed().as_secs_f64() * 1000.
    );
    Ok(())
}
