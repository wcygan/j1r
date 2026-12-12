//! Bounded workers use independent WAL connections. Database intent and
//! outcome are the only durable state, so closing the app mid-page is safe.
use crate::{
    HOUR, MINUTE, SECOND,
    boards::Reader,
    model::Event,
    now,
    publish::{Fetch, Outcome, Report},
    store::{Claim, Store},
};
use anyhow::{Context, Result, bail};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::Duration,
};

const WORKERS: usize = 4;

enum Signal {
    Ready(usize),
    Changed,
    Stop,
}

pub struct Indexer {
    signals: mpsc::Sender<Signal>,
    auto: Arc<AtomicBool>,
    pub events: Receiver<Result<Report>>,
}

impl Drop for Indexer {
    fn drop(&mut self) {
        let _ = self.signals.send(Signal::Stop);
    }
}

impl Indexer {
    pub fn automatic(&self) -> bool {
        self.auto.load(Ordering::Relaxed)
    }
    pub fn set_automatic(&self, enabled: bool) {
        self.auto.store(enabled, Ordering::Relaxed);
        self.wake();
    }

    pub fn wake(&self) {
        let _ = self.signals.send(Signal::Changed);
    }

    pub fn start(path: &Path, automatic: bool) -> Result<Self> {
        let reader = Reader::new()?;
        Self::with_fetch(path, automatic, move |claim| reader.fetch(claim))
    }

    fn with_fetch(
        path: &Path,
        automatic: bool,
        fetch: impl Fn(&Claim) -> Fetch + Clone + Send + 'static,
    ) -> Result<Self> {
        let auto = Arc::new(AtomicBool::new(automatic));
        let (send, events) = mpsc::channel();
        let (signals, inbox) = mpsc::channel();
        let store = Store::connect(path)?;
        let mut workers = Vec::new();
        for worker in 0..WORKERS {
            let (assign, jobs) = mpsc::sync_channel::<Claim>(1);
            workers.push(assign);
            let mut db = Store::connect(path)?;
            let (ready, send, fetch) = (signals.clone(), send.clone(), fetch.clone());
            thread::Builder::new()
                .name(format!("index-{worker}"))
                .spawn(move || {
                    while let Ok(claim) = jobs.recv() {
                        let result = fetch(&claim);
                        let report = db.finish(&claim, result, now());
                        let failed = report.is_err();
                        if send.send(report).is_err() {
                            break;
                        }
                        if failed {
                            thread::sleep(Duration::from_secs(3));
                        }
                        if ready.send(Signal::Ready(worker)).is_err() {
                            break;
                        }
                    }
                })?;
        }
        let mode = auto.clone();
        thread::Builder::new()
            .name("schedule".into())
            .spawn(move || {
                dispatch(store, workers, inbox, mode, send);
            })?;
        Ok(Self {
            auto,
            signals,
            events,
        })
    }
}

// Only the dispatcher looks for work. A worker owns at most one lease,
// including the time spent publishing. No network work waits in a backlog.
fn dispatch(
    mut store: Store,
    workers: Vec<mpsc::SyncSender<Claim>>,
    inbox: Receiver<Signal>,
    auto: Arc<AtomicBool>,
    reports: mpsc::Sender<Result<Report>>,
) {
    let mut idle: Vec<_> = (0..workers.len()).collect();
    let mut sweep = 0;
    let mut next = 0;
    let mut version = 0;
    let mut manual = false;
    loop {
        let result = (|| -> Result<()> {
            let t = now();
            if t >= sweep {
                sweep = store.next_sweep()?;
                if t >= sweep {
                    store.sweep(t)?;
                    sweep = store.next_sweep()?;
                }
            }
            let paused = !auto.load(Ordering::Relaxed);
            if idle.is_empty() {
                return Ok(());
            }
            // Read *before* planning. An external commit racing the query
            // will then invalidate the deadline on the next heartbeat.
            let current = store.data_version()?;
            if t < next && version == current && paused == manual {
                return Ok(());
            }
            version = current;
            manual = paused;
            while let Some(&worker) = idle.last() {
                let Some(claim) = store.claim_mode(None, now(), manual)? else {
                    next = store.next_read(manual)?.unwrap_or(i64::MAX);
                    break;
                };
                idle.pop();
                workers[worker]
                    .send(claim)
                    .context("Index worker stopped")?;
            }
            Ok(())
        })();
        let timeout = match result {
            Ok(()) => {
                let deadline = if idle.is_empty() {
                    sweep
                } else {
                    sweep.min(next)
                };
                // Local changes wake immediately. Other processes have their
                // own connections, so check SQLite's version once a second.
                Duration::from_millis(deadline.saturating_sub(now()).clamp(1, SECOND) as u64)
            }
            Err(error) => {
                if reports.send(Err(error)).is_err() {
                    break;
                }
                Duration::from_secs(3)
            }
        };
        match inbox.recv_timeout(timeout) {
            Ok(Signal::Ready(worker)) => {
                idle.push(worker);
                next = 0;
            }
            Ok(Signal::Changed) => next = 0,
            Ok(Signal::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
    }
}

/// One explicit command follows every page until the first terminal result.
/// Wait for normal pacing but report cooldowns instead of overriding them.
pub fn scan(
    store: &mut Store,
    reader: &Reader,
    id: &str,
    mut observe: impl FnMut(&Report),
) -> Result<()> {
    let requested = store.control(id, Event::Request, now())?;
    if requested != "queued" {
        bail!("{id}: {requested}");
    }
    loop {
        let t = now();
        let Some(c) = store.claim(Some(id), t)? else {
            let b = store.board(id)?;
            if !b.enabled || b.blocked_until > t || b.reading(t) || !b.requested {
                bail!("{id}: {}", b.status(t));
            }
            // Once the gap elapses, another process may still hold
            // this provider's slot. Avoid retrying a write every 20 ms.
            let delay = if b.due > t {
                (b.due - t).min(SECOND)
            } else {
                SECOND
            };
            thread::sleep(Duration::from_millis(delay as u64));
            continue;
        };
        let fetch = reader.fetch(&c);
        let report = store.finish(&c, fetch, now())?;
        observe(&report);
        match report.outcome {
            Outcome::More => (),
            Outcome::Complete | Outcome::Unchanged => return Ok(()),
            Outcome::Failed | Outcome::Short | Outcome::Superseded => {
                bail!("{id}: {}", report.error.as_deref().unwrap_or("superseded"))
            }
        }
    }
}

impl Store {
    /// Only a detail that the user opened can cause this read. A revision,
    /// another app instance or a provider pause fences the result.
    pub fn fetch_description(&mut self, reader: &Reader, id: i64, revision: i64) -> Result<()> {
        let t = now();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let job = tx
            .query_row(
                "SELECT source,external,json_extract(body,'$.url') FROM jobs j JOIN details d ON j.id=d.job
            JOIN sources s ON s.id=j.source JOIN providers p ON p.id=s.provider
            WHERE j.id=?1 AND j.revision=?2 AND j.closed IS NULL
              AND s.enabled=1 AND p.blocked_until<=?3 AND s.blocked_until<=?3
              AND d.extra IS NULL AND coalesce(d.fetch_until,0)<=?3
              AND json_extract(body,'$.description')=''",
                params![id, revision, t],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?,r.get::<_,String>(2)?)),
            )
            .optional()?;
        let Some((source, external, posting)) =
            job.filter(|(s, _, _)| crate::boards::has_detail(s))
        else {
            return Ok(());
        };
        let until = t + 60 * SECOND;
        tx.execute(
            "UPDATE details SET fetch_until=?,fetch_error=NULL WHERE job=?",
            params![until, id],
        )?;
        tx.commit()?;
        let (provider, board) = source.split_once(':').context("Malformed source")?;
        let result = reader.description(provider, board, &external, &posting);
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (description, error, retry) = match result {
            Ok(text) => (Some(text), None, 0),
            Err(e) => {
                let delay = if e.status == Some(429) {
                    e.retry_after.max(5 * MINUTE)
                } else {
                    e.retry_after.max(HOUR)
                };
                let retry = now().saturating_add(delay);
                if e.status == Some(429) {
                    tx.execute(
                        "UPDATE providers SET blocked_until=max(blocked_until,?) WHERE id=?",
                        params![retry, provider],
                    )?;
                }
                (None, Some(e.message), retry)
            }
        };
        tx.execute(
            "UPDATE details SET extra=?,fetch_error=?,fetch_until=? WHERE job=? AND fetch_until=?
            AND EXISTS(SELECT 1 FROM jobs WHERE id=? AND revision=?)",
            params![description, error, retry, id, until, id, revision],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LEASE, Page};
    use rusqlite::Connection;
    use std::time::Instant;

    fn empty() -> Fetch {
        Fetch::Read {
            page: Page::default(),
            etag: None,
        }
    }

    #[test]
    fn deadline_respects_pacing_manual_mode_and_active_lease() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        let t = now();
        let a = "eightfold:jobs.dolby.com/dolby.com";
        let b = "eightfold:v2:explore.jobs.netflix.net/netflix.com";
        db.db.execute("UPDATE sources SET due=?", [t + HOUR])?;
        assert_eq!(db.next_read(false)?, Some(t + HOUR));
        assert_eq!(db.next_read(true)?, None);
        db.db
            .execute("UPDATE sources SET due=? WHERE id=?", params![t, a])?;
        let c = db.claim(None, t)?.unwrap();
        assert_eq!(c.id, a);
        db.control(b, Event::Request, t)?;
        assert_eq!(db.next_read(true)?, Some(t + LEASE));
        db.finish(&c, empty(), t + 20)?;
        assert_eq!(db.next_read(true)?, Some(t + 3 * SECOND));
        db.db.execute(
            "UPDATE providers SET blocked_until=? WHERE id='eightfold'",
            [t + HOUR],
        )?;
        assert_eq!(db.next_read(true)?, Some(t + HOUR));
        db.db.execute(
            "UPDATE sources SET blocked_until=? WHERE id=?",
            params![t + 2 * HOUR, b],
        )?;
        assert_eq!(db.next_read(true)?, Some(t + 2 * HOUR));
        db.control(b, Event::Disable, t + 50)?;
        assert_eq!(db.next_read(true)?, None);
        Ok(())
    }

    #[test]
    fn idle_check_does_not_need_the_writer_lock() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.db");
        let mut store = Store::open(&path)?;
        store.db.busy_timeout(Duration::ZERO)?;
        let db = Connection::open(&path)?;
        db.execute_batch("BEGIN IMMEDIATE")?;
        assert!(store.claim_mode(None, now() + HOUR, true)?.is_none());
        assert_eq!(store.next_read(true)?, None);
        Ok(())
    }

    #[test]
    fn local_manual_request_wakes_paused_dispatcher_and_resume_drains_backlog() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.db");
        let mut store = Store::open(&path)?;
        let t = now();
        store.db.execute("UPDATE sources SET due=?", [t + HOUR])?;
        store
            .db
            .execute("UPDATE sources SET due=? WHERE id='ashby:amplitude'", [t])?;
        let index = Indexer::with_fetch(&path, false, |_| empty())?;
        assert!(matches!(
            index.events.recv_timeout(Duration::from_millis(60)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let start = Instant::now();
        store.control("ashby:linear", Event::Request, now())?;
        index.wake();
        let report = index.events.recv_timeout(Duration::from_secs(1))??;
        assert_eq!(report.source, "ashby:linear");
        eprintln!("Manual enqueue through publication: {:?}", start.elapsed());
        index.set_automatic(true);
        let report = index.events.recv_timeout(Duration::from_secs(1))??;
        assert_eq!(report.source, "ashby:amplitude");
        Ok(())
    }

    #[test]
    fn detects_work_committed_by_another_process_without_local_notification() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.db");
        let mut store = Store::open(&path)?;
        let index = Indexer::with_fetch(&path, false, |_| empty())?;
        assert!(matches!(
            index.events.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        store.control("ashby:linear", Event::Request, now())?;
        let report = index.events.recv_timeout(Duration::from_secs(3))??;
        assert_eq!(report.source, "ashby:linear");
        Ok(())
    }
    #[test]
    fn full_pool_reserves_no_extra_leases_and_next_slot_goes_to_manual_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.db");
        let mut store = Store::open(&path)?;
        let t = now();
        let manual = "ashby:linear";
        store.db.execute("UPDATE sources SET due=?", [t + HOUR])?;
        store.db.execute(
            "UPDATE sources SET due=? WHERE id IN
            (SELECT id FROM sources WHERE provider='ashby' AND id<>? ORDER BY id LIMIT 6)",
            params![t, manual],
        )?;
        let (begin, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = Arc::new(std::sync::Mutex::new(wait));
        let index = Indexer::with_fetch(&path, true, move |c| {
            let _ = begin.send(c.id.clone());
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(3));
            empty()
        })?;
        let mut ids = std::collections::HashSet::new();
        for _ in 0..WORKERS {
            assert!(ids.insert(started.recv_timeout(Duration::from_secs(2))?));
        }
        store.control(manual, Event::Request, now())?;
        index.wake();
        let leases: usize = store.db.query_row(
            "SELECT count(*) FROM attempts WHERE ended IS NULL",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(leases, WORKERS);
        release.send(())?;
        assert_eq!(started.recv_timeout(Duration::from_secs(2))?, manual);
        index.set_automatic(false);
        drop(release);
        for _ in 0..=WORKERS {
            assert_eq!(
                index.events.recv_timeout(Duration::from_secs(2))??.outcome,
                Outcome::Complete
            );
        }
        assert!(started.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn competing_dispatchers_grant_only_one_lease() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.db");
        let mut store = Store::open(&path)?;
        let t = now();
        store.control("ashby:linear", Event::Request, t)?;
        let barrier = std::sync::Barrier::new(4);
        let claims = thread::scope(|scope| {
            let readers = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        let mut db = Store::connect(&path).unwrap();
                        barrier.wait();
                        db.claim_mode(None, t, true).unwrap()
                    })
                })
                .collect::<Vec<_>>();
            readers
                .into_iter()
                .filter_map(|h| h.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].id, "ashby:linear");
        Ok(())
    }
}
