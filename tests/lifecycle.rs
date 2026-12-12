use j1r::{
    DAY, HOUR, MINUTE,
    model::{Arrangement, Event, LEASE, Page, Posting},
    publish::{Failure, Fetch, Outcome, Report},
    search::Criteria,
    store::{Claim, Store},
};
use std::path::Path;
const A: &str = "ashby:amplitude";
const B: &str = "ashby:context";
const T: i64 = 1_800_000_000_000;
fn db() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}
fn job(key: &str, title: &str) -> Posting {
    let mut j = Posting {
        key: key.into(),
        title: title.into(),
        ..Default::default()
    };
    j.detail.url = format!("https://example.org/job/{key}");
    j.detail.description = "Unsearchable prose".into();
    j
}
fn claim(db: &mut Store, id: &str, t: i64) -> Claim {
    db.control(id, Event::Request, t).unwrap();
    db.claim(Some(id), t).unwrap().unwrap()
}
fn read(jobs: Vec<Posting>) -> Fetch {
    Fetch::Read {
        page: Page {
            jobs,
            ..Default::default()
        },
        etag: Some("v1".into()),
    }
}
fn publish(db: &mut Store, id: &str, t: i64, jobs: Vec<Posting>) -> Report {
    let c = claim(db, id, t);
    db.finish(&c, read(jobs), t + 1).unwrap()
}
fn count(db: &Store, c: &Criteria) -> usize {
    db.search(c, None, 50, T).unwrap().total.unwrap()
}
fn page(
    db: &mut Store,
    id: &str,
    t: i64,
    jobs: Vec<Posting>,
    next: Option<u32>,
    total: u32,
) -> Report {
    let c = claim(db, id, t);
    db.finish(
        &c,
        Fetch::Read {
            page: Page {
                jobs,
                next,
                total: Some(total),
                carry: Some("cursor data".into()),
            },
            etag: None,
        },
        t + 1,
    )
    .unwrap()
}
#[test]
fn revision_close_and_reopen_without_duplicate_or_new_first_seen() {
    let mut db = db();
    let j = job("1", "Software Engineer");
    assert_eq!(publish(&mut db, A, T, vec![j.clone()]).inserted, 1);
    assert_eq!(publish(&mut db, A, T + 2, vec![j.clone()]).changes(), 0);
    assert_eq!(db.generation().unwrap(), 1);
    let c = claim(&mut db, A, T + 4);
    assert_eq!(c.etag.as_deref(), Some("v1"));
    assert_eq!(
        db.finish(&c, Fetch::Unchanged, T + 5).unwrap().outcome,
        Outcome::Unchanged
    );
    let first = db
        .search(&Criteria::default(), None, 10, T)
        .unwrap()
        .jobs
        .remove(0);
    assert_eq!(publish(&mut db, A, T + 6, vec![]).closed, 1);
    assert_eq!(
        count(
            &db,
            &Criteria {
                open: true,
                ..Default::default()
            }
        ),
        0
    );
    assert_eq!(count(&db, &Criteria::default()), 1);
    assert_eq!(publish(&mut db, A, T + 8, vec![j]).reopened, 1);
    let mut change = job("1", "Senior Software Engineer");
    change.detail.description = "Second revision".into();
    assert_eq!(publish(&mut db, A, T + 10, vec![change]).updated, 1);
    let last = db
        .search(&Criteria::default(), None, 10, T)
        .unwrap()
        .jobs
        .remove(0);
    assert_eq!(
        (last.first_seen, last.id, last.revision),
        (first.first_seen, first.id, 2)
    );
    assert!(db.detail(first.id, Some(1)).is_err());
    assert_eq!(
        db.detail(first.id, Some(2)).unwrap().body.description,
        "Second revision"
    );
}
#[test]
fn one_bad_or_duplicate_listing_rejects_entire_board() {
    let mut db = db();
    let j = job("1", "Hello");
    publish(&mut db, A, T, vec![j.clone()]);
    let mut broken = j.clone();
    broken.detail.url = "file:///tmp/unsafe".into();
    for (i, bad) in [vec![j.clone(), j], vec![job("other", "Good"), broken]]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            publish(&mut db, A, T + 2 + i as i64 * 2, bad).outcome,
            Outcome::Failed
        );
    }
    assert_eq!(count(&db, &Criteria::default()), 1);
    assert_eq!(db.generation().unwrap(), 1);
}
#[test]
fn crash_recovery_fences_late_or_duplicate_completion_on_disk() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("jobs.db");
    let mut db = Store::open(&path).unwrap();
    let old = claim(&mut db, A, T);
    drop(db);
    let mut reopened = Store::open(&path).unwrap();
    assert!(reopened.claim(Some(A), T + LEASE - 1).unwrap().is_none());
    let new = reopened.claim(Some(A), T + LEASE).unwrap().unwrap();
    assert_ne!(old.attempt, new.attempt);
    assert_eq!(
        reopened
            .finish(&old, read(vec![job("stale", "Stale")]), T + LEASE)
            .unwrap()
            .outcome,
        Outcome::Superseded
    );
    assert_eq!(
        reopened
            .finish(&new, read(vec![job("live", "Live")]), T + LEASE + 1)
            .unwrap()
            .inserted,
        1
    );
    assert_eq!(
        reopened
            .finish(&new, read(vec![]), T + LEASE + 2)
            .unwrap()
            .outcome,
        Outcome::Superseded
    );
    assert_eq!(count(&reopened, &Criteria::default()), 1);
    let observer = rusqlite::Connection::open(&path).unwrap();
    let history: String = observer
        .query_row(
            "SELECT group_concat(outcome,',') FROM (SELECT outcome FROM attempts ORDER BY id)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(history, "interrupted,complete");
}
#[test]
fn drifts_short_reads_and_failed_pages_do_not_close_jobs() {
    let mut db = db();
    let (a, b, c) = (job("a", "a"), job("b", "b"), job("c", "c"));
    let open = Criteria {
        open: true,
        ..Default::default()
    };
    publish(&mut db, A, T, vec![a.clone(), b.clone(), c.clone()]);
    assert_eq!(
        page(&mut db, A, T + 2, vec![a.clone()], Some(1), 5).outcome,
        Outcome::More
    );
    let interrupted = claim(&mut db, A, T + 4);
    assert_eq!(interrupted.cursor, 1);
    assert_eq!(interrupted.carry.as_deref(), Some("cursor data"));
    db.finish(&interrupted, Fetch::Failed(Failure::new("bad page")), T + 5)
        .unwrap();
    let retry = claim(&mut db, A, T + 6);
    assert_eq!(retry.cursor, 1);
    assert_eq!(
        db.finish(
            &retry,
            Fetch::Read {
                page: Page {
                    jobs: vec![a.clone()],
                    total: Some(5),
                    ..Default::default()
                },
                etag: None
            },
            T + 7
        )
        .unwrap()
        .outcome,
        Outcome::Short
    );
    assert_eq!(count(&db, &open), 3);
    for i in 0..2 {
        page(&mut db, A, T + 8 + 4 * i, vec![a.clone()], Some(1), 2);
        let end = page(&mut db, A, T + 10 + 4 * i, vec![b.clone()], None, 2);
        assert_eq!(end.closed, i as usize);
    }
    assert_eq!(count(&db, &open), 2);
    assert_eq!(publish(&mut db, A, T + 20, vec![a, b, c]).reopened, 1);
}
#[test]
fn cooldown_and_pause_survive_manual_requests() {
    let mut db = db();
    let c = claim(&mut db, A, T);
    db.finish(
        &c,
        Fetch::Failed(Failure {
            status: Some(429),
            message: "HTTP 429".into(),
            retry_after: 2 * HOUR,
        }),
        T + 1,
    )
    .unwrap();
    assert!(
        db.control(A, Event::Request, T + 5)
            .unwrap()
            .starts_with("deferred")
    );
    assert!(db.claim(Some(A), T + HOUR).unwrap().is_none());
    db.control(B, Event::Request, T + 5).unwrap();
    assert!(db.claim(Some(B), T + MINUTE).unwrap().is_none());
    let c = db.claim(Some(A), T + 2 * HOUR + 1).unwrap().unwrap();
    db.control(A, Event::Disable, T + 2 * HOUR + 2).unwrap();
    assert_eq!(
        db.finish(&c, read(vec![job("1", "a")]), T + 2 * HOUR + 3)
            .unwrap()
            .outcome,
        Outcome::Superseded
    );
    assert!(db.control(A, Event::Request, T + 3 * HOUR).is_err());
    db.control(A, Event::Enable, T + 3 * HOUR).unwrap();
    assert!(db.claim(Some(A), T + 3 * HOUR).unwrap().is_some());
}
#[test]
fn retention_uses_posted_date_or_first_seen_and_requires_a_live_board() {
    let mut db = db();
    let mut old = job("1", "Expired");
    old.posted = Some(T - 366 * DAY);
    let mut listed = job("2", "Listed");
    listed.posted = Some(T - 130 * DAY);
    let mut closing = job("3", "Closing");
    closing.posted = Some(T - 130 * DAY);
    let unknown = job("4", "Undated");
    let r = publish(
        &mut db,
        A,
        T,
        vec![old, listed.clone(), closing, unknown.clone()],
    );
    assert_eq!((r.inserted, r.ignored), (3, 1));
    publish(&mut db, A, T + 2, vec![listed, unknown]);
    assert_eq!(db.sweep(T + 4).unwrap(), 1);
    assert_eq!(db.sweep(T + 8 * DAY).unwrap(), 1);
    assert_eq!(db.sweep(T + 121 * DAY).unwrap(), 1);
    assert_eq!(count(&db, &Criteria::default()), 0);
}
#[test]
fn literal_titles_exact_counts_filters_and_tie_breaks() {
    let mut db = db();
    let mut j = job("x", "100%_ Rust Éngineer Intern");
    j.us = Some(true);
    j.arrangement = Arrangement::Remote;
    j.internship = true;
    publish(
        &mut db,
        A,
        T,
        vec![j, job("y", "Software Engineer"), job("z", "100ab Rust")],
    );
    let group = &j1r::catalog::CATALOG.collections[0];
    let other = group.members.iter().find(|id| id.as_str() != A).unwrap();
    publish(
        &mut db,
        other,
        T,
        vec![job("z", "Software Engineer, Backend")],
    );
    for (text, n) in [
        (" 100%_ ", 1),
        ("éNG", 1),
        ("ne", 3),
        ("Unsearchable prose", 0),
        ("Amplitude", 0),
        ("' OR 1=1", 0),
        ("", 4),
    ] {
        assert_eq!(
            count(
                &db,
                &Criteria {
                    title: text.into(),
                    ..Default::default()
                }
            ),
            n,
            "{text}"
        );
    }
    let mut criteria = Criteria {
        us: true,
        remote: true,
        ..Default::default()
    };
    assert_eq!(count(&db, &criteria), 1);
    criteria.unknown = true;
    assert_eq!(count(&db, &criteria), 4);
    criteria.internship = true;
    assert_eq!(count(&db, &criteria), 1);
    criteria = Criteria::default();
    criteria.companies.insert(A.to_string());
    assert_eq!(count(&db, &criteria), 3);
    criteria.collections.insert(group.id.clone());
    assert_eq!(count(&db, &criteria), 4);
    criteria.roles.insert("Backend Software Engineer".into());
    assert_eq!(count(&db, &criteria), 1);
}
#[test]
fn insertion_does_not_move_a_keyset_cursor() {
    let mut db = db();
    publish(
        &mut db,
        A,
        T,
        (0..8).map(|i| job(&i.to_string(), "Role")).collect(),
    );
    let criteria = Criteria::default();
    let first = db.search(&criteria, None, 4, T).unwrap();
    assert_eq!(first.total, Some(8));
    let mut older = job("late", "Older job discovered after page one");
    older.posted = Some(T - 1);
    publish(&mut db, B, T + 100, vec![job("new", "Newest"), older]);
    let second = db
        .search(&criteria, first.next.as_ref(), 4, T + 101)
        .unwrap();
    assert_eq!(second.jobs.len(), 4);
    assert!(second.next.is_none());
    assert_eq!(count(&db, &criteria), 10);
    assert!(first.jobs.last().unwrap().id > second.jobs.first().unwrap().id);
    assert!(
        db.search(&Criteria::suggested(), first.next.as_ref(), 4, T)
            .is_err()
    );
}

#[test]
fn pause_or_stale_resume_starts_a_new_walk_without_closing_listings() {
    let mut db = db();
    page(&mut db, A, T, vec![job("a", "first")], Some(1), 2);
    db.control(A, Event::Disable, T + 2).unwrap();
    db.control(A, Event::Enable, T + 3).unwrap();
    let after_pause = claim(&mut db, A, T + 4);
    assert_eq!((after_pause.cursor, after_pause.carry.as_ref()), (0, None));
    let mut partial = Page {
        jobs: vec![job("b", "second")],
        next: Some(1),
        ..Default::default()
    };
    partial.total = Some(2);
    let r = db
        .finish(
            &after_pause,
            Fetch::Read {
                page: partial,
                etag: None,
            },
            T + 5,
        )
        .unwrap();
    assert_eq!((r.outcome, r.seen), (Outcome::More, 1));
    let after_sleep = claim(&mut db, A, T + 2 * DAY);
    assert_eq!((after_sleep.cursor, after_sleep.carry), (0, None));
    assert_eq!(count(&db, &Criteria::default()), 2);
}

#[test]
fn pacing_allows_one_in_flight_per_paced_provider() {
    let mut db = db();
    let a = "eightfold:jobs.dolby.com/dolby.com";
    let b = "eightfold:v2:explore.jobs.netflix.net/netflix.com";
    let owned = claim(&mut db, a, T);
    db.control(b, Event::Request, T).unwrap();
    assert!(db.claim(Some(b), T + 2999).unwrap().is_none());
    assert!(db.claim(Some(b), T + 4000).unwrap().is_none());
    db.finish(&owned, read(vec![]), T + 5000).unwrap();
    assert!(db.claim(Some(b), T + 5001).unwrap().is_some());
}

#[test]
fn stale_listings_invalidate_conditional_reads_and_counts_stay_exact() {
    let mut db = db();
    let mut old = job("1", "A");
    old.posted = Some(T - 125 * DAY);
    let closed = job("2", "B");
    publish(&mut db, A, T, vec![old.clone(), closed]);
    publish(&mut db, A, T + 2, vec![old.clone()]);
    let listed = |db: &Store| {
        db.boards()
            .unwrap()
            .into_iter()
            .find(|b| b.id == A)
            .unwrap()
            .listed
    };
    assert_eq!(listed(&db), 1);
    assert_eq!(db.sweep(T + 8 * DAY).unwrap(), 1);
    assert_eq!(listed(&db), 0);
    let c = claim(&mut db, A, T + 9 * DAY);
    assert!(c.etag.is_none());
    assert_eq!(
        db.finish(&c, read(vec![old]), T + 9 * DAY + 1)
            .unwrap()
            .inserted,
        1
    );
    assert_eq!(listed(&db), 1);
}

#[test]
fn custom_database_path_never_converts_another_applications_file() {
    for v in [0, 1, 2] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("other.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE users(id INTEGER PRIMARY KEY); INSERT INTO users VALUES(17);",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", v).unwrap();
        drop(conn);
        let original = std::fs::read(&path).unwrap();
        assert!(Store::open(&path).is_err());
        assert_eq!(original, std::fs::read(&path).unwrap());
    }
}

#[test]
fn large_board_bindings_and_open_totals_follow_the_snapshot() {
    let mut db = db();
    publish(
        &mut db,
        A,
        T,
        vec![job("1", "Engineer"), job("2", "Developer")],
    );
    publish(
        &mut db,
        B,
        T,
        vec![job("a", "Engineer"), job("b", "Engineer")],
    );
    let mut q = Criteria {
        open: true,
        companies: (0..45).map(|i| format!("ashby:other-{i}")).collect(),
        ..Default::default()
    };
    assert_eq!(count(&db, &q), 0);
    q.companies.insert(A.into());
    assert_eq!(count(&db, &q), 2);
    q.title = "Engineer".into();
    assert_eq!(count(&db, &q), 1);
    q.companies.remove(A);
    q.companies.insert(B.into());
    assert_eq!(count(&db, &q), 2);
    publish(&mut db, B, T + 10, vec![job("b", "Engineer")]);
    assert_eq!(count(&db, &q), 1);
    q.title.clear();
    assert_eq!(count(&db, &q), 1);
    q.companies.insert(A.into());
    assert_eq!(count(&db, &q), 3);
    q.companies = [B.into()].into();
    assert_eq!(count(&db, &q), 1);
    q.companies.insert(A.into());
    assert_eq!(count(&db, &q), 3);
    q.open = false;
    assert_eq!(count(&db, &q), 4);
}

#[test]
fn seven_day_counts_exclude_undated_and_closed_rows() {
    let mut db = db();
    let mut boundary = job("one", "A");
    boundary.posted = Some(T - 7 * DAY);
    let mut removed = job("two", "B");
    removed.posted = Some(T);
    let undated = job("three", "C");
    publish(
        &mut db,
        A,
        T,
        vec![boundary.clone(), removed, undated.clone()],
    );
    assert_eq!(db.weekly_counts(T).unwrap()[A], 2);
    publish(&mut db, A, T + 1, vec![boundary, undated]);
    assert_eq!(db.weekly_counts(T).unwrap()[A], 1);
    assert!(db.weekly_counts(T + 1).unwrap().is_empty());
}

#[cfg(feature = "desktop")]
#[test]
fn superseded_search_interrupts_the_scan_and_releases_the_connection() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let mut db = db();
    publish(
        &mut db,
        A,
        T,
        (0..2500).map(|i| job(&i.to_string(), "Engineer")).collect(),
    );
    let probes = Arc::new(AtomicUsize::new(0));
    let marker = probes.clone();
    let q = Criteria {
        title: "engineer".into(),
        ..Default::default()
    };
    let old = db
        .search_while_current(&q, None, 50, T, move || {
            marker.fetch_add(1, Ordering::Relaxed) > 0
        })
        .unwrap();
    assert!(old.is_none());
    assert!(probes.load(Ordering::Relaxed) >= 3); // start, SQLite callback, end
    assert_eq!(count(&db, &q), 2500);
    db.control(A, Event::Request, T + 1).unwrap();
}

#[test]
fn recent_us_results_use_posting_dates_and_surface_a_us_location() {
    let mut db = db();
    let mut jobs = Vec::new();
    for (id, country, posted) in [
        ("match", Some(true), Some(T - 7 * DAY)),
        ("old", Some(true), Some(T - 7 * DAY - 1)),
        ("future", Some(true), Some(T + 1)),
        ("undated", Some(true), None),
        ("unknown", None, Some(T)),
        ("abroad", Some(false), Some(T)),
    ] {
        let mut j = job(id, "Engineer");
        j.us = country;
        j.posted = posted;
        if id == "match" {
            j.detail.locations = vec!["Remote Canada".into(), "Remote US".into()];
        }
        jobs.push(j);
    }
    publish(&mut db, A, T, jobs);
    let mut q = Criteria {
        us: true,
        open: true,
        days: Some(7),
        ..Default::default()
    };
    let results = db.search(&q, None, 50, T).unwrap();
    assert_eq!(results.total, Some(1));
    assert_eq!(results.jobs[0].location, "Remote US");
    assert_eq!(db.weekly_counts_for(T, true).unwrap()[A], 1);
    q.days = None;
    assert_eq!(count(&db, &q), 4);
    assert_eq!(db.us_open_counts().unwrap()[A], 4);
}
