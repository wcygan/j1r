#![cfg(feature = "models")]
use anyhow::{Result, ensure};
use j1r::{
    DAY, HOUR,
    daily::{Mark, Plan, Trigger, schedule::Schedule},
    model::{Arrangement, Event, Page, Posting},
    profile::{Draft, SAMPLE, Step},
    publish::{Failure, Fetch, Outcome},
    search::Criteria,
    store::Store,
};
use rusqlite::Connection;
use std::path::Path;

const BOARD: &str = "ashby:sample-daily";
const AT: i64 = 1_800_000_000_000;
fn job(n: i64, topic: &str) -> Posting {
    let mut j = Posting {
        key: n.to_string(),
        title: format!("Senior Software Engineer, {topic}"),
        posted: Some(AT - HOUR),
        us: Some(true),
        arrangement: Arrangement::Remote,
        ..Default::default()
    };
    j.detail.description = format!("Build {topic} in Rust with PostgreSQL. Work on scalable APIs.");
    j.detail.locations = vec!["Chicago, IL, United States".to_owned()];
    j.detail.url = format!("https://example.org/job/{n}");
    j
}
fn publish(db: &mut Store, jobs: Vec<Posting>, at: i64) -> Result<()> {
    db.control(BOARD, Event::Request, at)?;
    let claim = db.claim(Some(BOARD), at)?.unwrap();
    let report = db.finish(
        &claim,
        Fetch::Read {
            page: Page {
                jobs,
                ..Default::default()
            },
            etag: None,
        },
        at + 1,
    )?;
    ensure!(
        matches!(report.outcome, Outcome::Complete),
        "{:?}",
        report.error
    );
    Ok(())
}
fn fixture(path: &Path, jobs: Vec<Posting>) -> Result<Store> {
    let mut db = Store::open(path)?;
    db.add(BOARD, "Sample Co", AT)?;
    publish(&mut db, jobs, AT)?;
    Ok(db)
}
fn plan() -> Plan {
    Plan::from_filters(Criteria {
        days: Some(7),
        ..Default::default()
    })
}
fn confirm(db: &mut Store) -> Result<i64> {
    let w = db.workspace()?;
    let mut d = Draft {
        text: SAMPLE.into(),
        base: w.current.map(|r| r.id),
        ..Default::default()
    };
    d.local_review();
    d.profile.goals.roles = "Backend Software Engineer".into();
    d.profile.goals.level = 4;
    d.step = Step::Confirm;
    db.save_draft(w.version, Some(&d))?;
    db.confirm(w.version + 1, true)?;
    Ok(db.workspace()?.current.unwrap().id)
}
#[test]
fn strict_constraints_apply_before_learning_even_without_profile() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut jobs = vec![];
    for n in 0..13 {
        let mut j = job(n, "Payments");
        match n {
            0 => j.title = "Sr. Software Engineer, Payments".into(),
            1 => j.us = Some(false),
            2 => j.us = None,
            3 => j.posted = None,
            4 => j.posted = Some(AT + 1),
            5 => j.posted = Some(AT - 7 * DAY - 1),
            6 => j.arrangement = Arrangement::Unknown,
            7 => j.arrangement = Arrangement::Hybrid,
            8 => j.title = "Staff Engineer".into(),
            9 => j.title = "Senior Manager, Payments".into(),
            10 => j.detail.description = "Write a little JavaScript and TypeScript".into(),
            11 => j.detail.locations = vec!["San Francisco, California".into()],
            _ => j.detail.description.clear(),
        }
        jobs.push(j);
    }
    let db = fixture(&temp.path().join("jobs"), jobs)?;
    let mut p = plan();
    p.title_any = vec!["Senior".into()];
    p.criteria.remote = true;
    p.required = vec!["Rust".into(), "PostgreSQL".into()];
    p.exclude_title = vec!["manager".into()];
    p.locations = vec!["Chicago".into()];
    let report = db.preview_daily(None, &p, AT)?;
    assert_eq!(report.picks.len(), 1);
    assert_eq!(report.picks[0].job.id, 1);
    assert_eq!(
        (report.inspected, report.described, report.qualified),
        (3, 2, 1)
    );
    assert!(db.daily_inbox(None, AT)?.searches.is_empty());
    for field in 0..8 {
        let mut bad = p.clone();
        match field {
            0 => bad.criteria.us = false,
            1 => bad.criteria.unknown = true,
            2 => bad.criteria.open = false,
            3 => bad.criteria.days = Some(31),
            4 => bad.size = 26,
            5 => bad.minute = Some(1440),
            6 => bad.preferred = vec!["A".into(); 13],
            _ => bad.name.clear(),
        }
        assert!(db.preview_daily(None, &bad, AT).is_err());
    }
    Ok(())
}

#[test]
fn changes_survive_restart_and_missed_days_never_repeat() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("index");
    let mut jobs = vec![job(1, "APIs"), job(2, "Services"), job(3, "Cloud")];
    let mut db = fixture(&path, jobs.clone())?;
    let mut p = plan();
    p.size = 1;
    let id = db.save_search(None, None, &p, AT)?;
    let inbox = db.daily_inbox(None, AT)?;
    assert_eq!(inbox.history.len(), 1);
    assert_eq!(inbox.history[0].report.new, 3);
    let next = inbox.search().unwrap().schedule.next()?.unwrap();
    assert_eq!(db.run_due(next - 1)?, 0);
    drop(db);
    let mut db = Store::open(&path)?;
    assert_eq!(db.run_due(next)?, 1);
    assert_eq!(db.run_due(next)?, 0);
    let inbox = db.daily_inbox(Some(id), next)?;
    assert!(
        inbox.history[0].report.picks.is_empty(),
        "lower-ranked candidates must not resurface as new"
    );
    assert_eq!(inbox.unread(), 0);
    let late = next + 3 * DAY;
    jobs[0]
        .detail
        .description
        .push_str(" Now hiring two more people.");
    jobs.push(job(4, "Billing"));
    publish(&mut db, jobs, late - 1000)?;
    assert_eq!(db.run_due(late)?, 1);
    assert_eq!(db.run_due(late)?, 0);
    let inbox = db.daily_inbox(None, late)?;
    assert_eq!(inbox.history.len(), 3);
    let latest = &inbox.history[0];
    assert_eq!((latest.report.new, latest.report.changed), (1, 1));
    assert_eq!(inbox.unread(), 1);
    db.open_delivery(None, latest.id)?;
    assert_eq!(db.daily_inbox(None, late)?.unread(), 0);
    assert!(db.activity()?.is_empty());
    Ok(())
}

#[test]
fn feedback_moves_similar_unseen_roles_and_undo_is_exact() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("db");
    let mut jobs = vec![job(1, "Payments")];
    let mut db = fixture(&path, jobs.clone())?;
    let p = plan();
    db.save_search(None, None, &p, AT)?;
    let next = db
        .daily_inbox(None, AT)?
        .search()
        .unwrap()
        .schedule
        .next()?
        .unwrap();
    db.rate_job(None, (1, 1), Some(Mark::Saved), AT + 1)?;
    jobs.extend([job(2, "Payments APIs"), job(3, "Mobile UI")]);
    publish(&mut db, jobs, next + 1000)?;
    let time = next + 2000;
    assert_eq!(db.run_due(time)?, 1);
    let inbox = db.daily_inbox(None, time)?;
    let report = &inbox.history[0].report;
    assert_eq!(report.picks.len(), 2);
    assert_eq!(report.picks[0].job.id, 2);
    assert!(report.picks[0].adjustment > report.picks[1].adjustment);
    assert_eq!(report.signals, 1);
    drop(db);
    let mut db = Store::open(&path)?;
    db.rate_job(None, (1, 1), Some(Mark::Dismissed), time)?;
    let negative = db.preview_daily(None, &p, time)?;
    assert_eq!(negative.picks[0].job.id, 3);
    assert!(negative.picks[1].adjustment < 0);
    assert_eq!(db.daily_inbox(None, time)?.feedback.len(), 1);
    db.rate_job(None, (1, 1), None, time)?;
    let original = db.preview_daily(None, &p, time)?;
    assert_eq!(original.picks.len(), 3);
    assert_eq!(original.picks[0].job.id, 3);
    assert!(original.picks.iter().all(|j| j.adjustment == 0));
    Ok(())
}

#[test]
fn controls_are_fenced_and_confirmation_preserves_personalization() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("db");
    let mut db = fixture(&path, vec![job(1, "Finance"), job(2, "Data")])?;
    let mut p = plan();
    let id = db.save_search(None, None, &p, AT)?;
    let s = db.daily_inbox(None, AT)?.searches.remove(0);
    db.pause_search(None, s.key, true, AT)?;
    assert!(!db.daily_active()?);
    assert!(db.delete_search(None, s.key).is_err());
    assert_eq!(db.run_due(AT + DAY)?, 0);
    let paused = db.daily_inbox(None, AT)?.searches.remove(0);
    assert!(matches!(paused.schedule, Schedule::Paused { .. }));
    db.pause_search(None, paused.key, false, AT + DAY)?;
    assert!(db.daily_active()?);
    db.rate_job(None, (1, 1), Some(Mark::More), AT)?;
    let a = confirm(&mut db)?;
    let first = db.daily_inbox(Some(id), AT)?;
    assert_eq!(first.marks[&1], Mark::More);
    assert_eq!(first.searches.len(), 1);
    let b = confirm(&mut db)?;
    assert!(db.rate_job(Some(a), (2, 1), Some(Mark::Less), AT).is_err());
    assert!(db.preview_daily(Some(a), &p, AT).is_err());
    let key = db.daily_inbox(None, AT)?.search().unwrap().key;
    assert_eq!(
        db.run_search(Some(b), key, Trigger::Rerank, AT)?
            .unwrap()
            .picks
            .len(),
        1
    );
    let key = db.daily_inbox(None, AT)?.search().unwrap().key;
    p.minute = None;
    p.criteria.title = "Data".into();
    db.save_search(Some(b), Some(key), &p, AT)?;
    assert!(!db.daily_active()?);
    let edited = db.daily_inbox(None, AT)?;
    assert_eq!(edited.history.len(), 3);
    assert!(!edited.history[0].earlier);
    assert!(edited.history[1..].iter().all(|r| r.earlier && !r.unread));
    assert_eq!(edited.history[0].report.picks.len(), 1);
    db.delete_profile(db.workspace()?.version)?;
    let after = db.daily_inbox(None, AT)?;
    assert!(after.searches.is_empty() && after.marks.is_empty());
    Ok(())
}

#[test]
fn concurrent_workers_and_fault_during_commit_do_not_duplicate_or_lose_a_day() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("db");
    let mut db = fixture(&path, vec![job(1, "Backend")])?;
    db.save_search(None, None, &plan(), AT)?;
    let next = db
        .daily_inbox(None, AT)?
        .search()
        .unwrap()
        .schedule
        .next()?
        .unwrap();
    publish(
        &mut db,
        vec![job(1, "Backend"), job(2, "Data")],
        next + 1000,
    )?;
    let sql = Connection::open(&path)?;
    sql.execute_batch("CREATE TRIGGER fail_delivery BEFORE INSERT ON daily_runs BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;")?;
    assert!(db.run_due(next + 2000).is_err());
    assert_eq!(db.daily_inbox(None, next)?.history.len(), 1);
    sql.execute_batch("DROP TRIGGER fail_delivery")?;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(5));
    let workers: Vec<_> = (0..5)
        .map(|_| {
            let path = path.clone();
            let b = barrier.clone();
            std::thread::spawn(move || {
                let mut db = Store::connect(&path).unwrap();
                b.wait();
                db.run_due(next + 2000).unwrap()
            })
        })
        .collect();
    assert_eq!(
        workers
            .into_iter()
            .map(|w| w.join().unwrap())
            .sum::<usize>(),
        1
    );
    let inbox = db.daily_inbox(None, next)?;
    assert_eq!(inbox.history.len(), 2);
    assert_eq!(inbox.history[0].report.new, 1);
    assert_eq!(inbox.history[0].report.picks[0].job.id, 2);
    db.delete_search(None, inbox.search().unwrap().key)?;
    assert!(db.daily_inbox(None, next)?.searches.is_empty());
    for table in ["daily_runs", "daily_cursor"] {
        assert_eq!(
            sql.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))?,
            0
        );
    }
    Ok(())
}

#[test]
#[ignore = "Local trial profile and recent public jobs on a disposable copy. No network or model use."]
fn trial_daily_on_copy() -> Result<()> {
    use std::time::Instant;
    ensure!(
        std::env::var("J1R_DAILY_COPY").as_deref() == Ok("yes"),
        "Opt-in only"
    );
    let dir = tempfile::Builder::new().prefix("daily-test-").tempdir()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
    }
    let path = dir.path().join("jobs.sqlite");
    let src = Connection::open_with_flags(
        j1r::store::default_path()?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    src.execute("VACUUM INTO ?", [path.to_str().unwrap()])?;
    drop(src);
    let mut db = Store::open(&path)?;
    let profile = db.workspace()?.current.unwrap();
    ensure!(profile.profile.trial, "Expected a trial profile");
    let owner = Some(profile.id);
    let criteria: Criteria = serde_json::from_str(&db.preference("us_search")?.unwrap())?;
    let mut p = Plan::from_filters(criteria);
    p.name = "Senior backend engineering".into();
    p.title_any = vec!["Senior".into()];
    p.exclude_title = vec![
        "Manager".into(),
        "frontend".into(),
        "mobile".into(),
        "iOS".into(),
        "Android".into(),
    ];
    p.preferred = vec![
        "backend".into(),
        "distributed systems".into(),
        "APIs".into(),
        "payments".into(),
        "Kafka".into(),
    ];
    let at = j1r::now();
    for plan in [&p, &plan()] {
        let before = Instant::now();
        let initial = db.preview_daily(owner, plan, at)?;
        println!(
            "preview {:?} elapsed {} ms, eligible {} inspected {} described {} scored {} returned {}",
            plan.name,
            before.elapsed().as_millis(),
            initial.eligible,
            initial.inspected,
            initial.described,
            initial.reviewed,
            initial.picks.len()
        );
        for row in &initial.picks {
            let j = &row.job;
            ensure!(
                j.us == Some(true)
                    && j.closed.is_none()
                    && j.posted.is_some_and(|v| (at - 7 * DAY..=at).contains(&v)),
                "Invalid posting"
            );
            println!(
                "  {} | {} | {}h | {:?} | body {}",
                j.company,
                j.title,
                (at - j.date()) / HOUR,
                row.review,
                !row.title_only
            );
        }
        let id = db.save_search(owner, None, plan, at)?;
        let inbox = db.daily_inbox(Some(id), at)?;
        assert_eq!(
            inbox.history[0]
                .report
                .picks
                .iter()
                .map(|j| j.job.id)
                .collect::<Vec<_>>(),
            initial.picks.iter().map(|j| j.job.id).collect::<Vec<_>>()
        );
        let search = inbox.search().unwrap();
        let start = Instant::now();
        let again = db
            .run_search(owner, search.key, Trigger::Check, at)?
            .unwrap();
        println!(
            "incremental: {} new {} changed, {} ms",
            again.new,
            again.changed,
            start.elapsed().as_millis()
        );
        ensure!(again.picks.is_empty());
        db.delete_search(owner, db.daily_inbox(Some(id), at)?.search().unwrap().key)?;
    }
    let before = db.preview_daily(owner, &p, at)?;
    let keys = |r: &j1r::daily::Report| r.picks.iter().map(|j| j.job.id).collect::<Vec<_>>();
    let (saved, dismissed) = (&before.picks[0].job, &before.picks[1].job);
    db.rate_job(owner, (saved.id, saved.revision), Some(Mark::Saved), at)?;
    db.rate_job(
        owner,
        (dismissed.id, dismissed.revision),
        Some(Mark::Dismissed),
        at,
    )?;
    let after = db.preview_daily(owner, &p, at)?;
    let changed = keys(&after);
    ensure!(!changed.contains(&saved.id) && !changed.contains(&dismissed.id));
    println!(
        "after feedback: {} rated, {} of {} received a nonzero adjustment",
        after.signals,
        after.picks.iter().filter(|j| j.adjustment != 0).count(),
        after.picks.len()
    );
    db.rate_job(owner, (saved.id, saved.revision), None, at)?;
    db.rate_job(owner, (dismissed.id, dismissed.revision), None, at)?;
    assert_eq!(keys(&db.preview_daily(owner, &p, at)?), keys(&before));
    println!("Undo restored the original ordering.");
    // Check how a single real bookmark affects a larger held-out pool.
    // Hold out the rated role from both orderings so a removal by itself
    // can't masquerade as a change in the relative rank of unseen roles.
    let mut starter = Plan::from_profile(&profile.profile);
    starter.size = 25;
    let before = db.preview_daily(owner, &starter, at)?;
    let favorite = &before.picks[0].job;
    db.rate_job(
        owner,
        (favorite.id, favorite.revision),
        Some(Mark::Saved),
        at,
    )?;
    let after = db.preview_daily(owner, &starter, at)?;
    let rated = keys(&after);
    assert!(!rated.contains(&favorite.id));
    let shifted = before
        .picks
        .iter()
        .skip(1)
        .zip(&after.picks)
        .filter(|(a, b)| a.job.id != b.job.id)
        .count();
    let adjustments: Vec<_> = after.picks.iter().map(|p| p.adjustment).collect();
    println!(
        "One bookmark, {shifted} changed positions excluding the rated job, adjustments {adjustments:?}"
    );
    // Flip the same item so both queries rank an identical candidate set.
    db.rate_job(
        owner,
        (favorite.id, favorite.revision),
        Some(Mark::Less),
        at,
    )?;
    let negative = db.preview_daily(owner, &starter, at)?;
    assert_eq!(after.qualified, negative.qualified);
    let reordered = after
        .picks
        .iter()
        .zip(&negative.picks)
        .filter(|(a, b)| a.job.id != b.job.id)
        .count();
    let overlap = negative
        .picks
        .iter()
        .filter(|p| rated.contains(&p.job.id))
        .count();
    let changed_top = negative
        .picks
        .iter()
        .take(5)
        .filter(|p| !rated.iter().take(5).any(|id| *id == p.job.id))
        .count();
    println!(
        "Same {} candidates · Save vs Less changed {reordered} positions · {overlap} in common · {changed_top} replacements in top 5",
        after.qualified
    );
    for (a, b) in after.picks.iter().filter_map(|a| {
        negative
            .picks
            .iter()
            .find(|b| a.job.id == b.job.id)
            .map(|b| (a, b))
    }) {
        assert_eq!(a.adjustment, -b.adjustment);
    }
    db.rate_job(owner, (favorite.id, favorite.revision), None, at)?;
    assert_eq!(keys(&db.preview_daily(owner, &starter, at)?), keys(&before));
    Ok(())
}

#[test]
fn packaged_worker_obeys_offline_index_pause_and_foreground_lock() -> Result<()> {
    use j1r::daily::worker;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("index.sqlite3");
    let mut db = Store::open(&path)?;
    let lock = worker::foreground(&path)?;
    assert!(worker::desktop_open(&path)?);
    drop(lock);
    assert!(!worker::desktop_open(&path)?);
    let active = now_ms() - 2 * DAY;
    let id = db.save_search(None, None, &plan(), active)?;
    let t = now_ms();
    let mut role = job(1, "Cloud");
    role.posted = Some(t - HOUR);
    db.add(BOARD, "Sample", t)?;
    publish(&mut db, vec![role], t)?;
    let sql = Connection::open(&path)?;
    let attempts = || {
        sql.query_row("SELECT count(*) FROM attempts", [], |r| {
            r.get::<_, usize>(0)
        })
    };
    let n = attempts()?;
    for offline in [true, false] {
        if !offline {
            db.save_preference("automatic", "off")?;
        }
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_j1r"));
        if offline {
            cmd.arg("--offline");
        }
        let result = cmd.arg("--db").arg(&path).arg("daily-worker").output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(attempts()?, n);
    }
    let inbox = db.daily_inbox(Some(id), now_ms())?;
    assert_eq!(inbox.history.len(), 2);
    assert_eq!(inbox.history[0].report.picks.len(), 1);
    assert_eq!(inbox.unread(), 1);
    Ok(())
}

fn now_ms() -> i64 {
    j1r::now()
}

#[test]
fn rate_limited_provider_stays_paused_while_a_shortlist_is_delivered() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("cooldown.db");
    let mut db = Store::open(&path)?;
    let sql = Connection::open(&path)?;
    sql.execute("UPDATE sources SET enabled=0", [])?;
    let t = now_ms() - 10_000;
    let id = db.save_search(None, None, &plan(), t - 2 * DAY)?;
    db.add(BOARD, "Sample Co", t)?;
    let mut role = job(1, "Payments");
    role.posted = Some(t - HOUR);
    publish(&mut db, vec![role], t)?;
    db.control(BOARD, Event::Request, t + 5_000)?;
    let claim = db.claim(Some(BOARD), t + 5_000)?.unwrap();
    let failed = db.finish(
        &claim,
        Fetch::Failed(Failure {
            status: Some(429),
            message: "HTTP 429".into(),
            retry_after: HOUR,
        }),
        t + 5_001,
    )?;
    assert_eq!(failed.outcome, Outcome::Failed);
    // An unrelated board at the same provider has no individual cooldown.
    db.add("ashby:sample-sibling", "Sibling", t + 6_000)?;
    let active = db
        .boards()?
        .into_iter()
        .filter(|b| b.enabled)
        .collect::<Vec<_>>();
    assert_eq!(active.len(), 2);
    assert!(active.iter().all(|b| b.blocked_until > now_ms()));
    let output = std::process::Command::new(
        std::env::var_os("J1R_WORKER_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_j1r").into()),
    )
    .arg("--db")
    .arg(&path)
    .arg("daily-worker")
    .output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stats = String::from_utf8_lossy(&output.stdout);
    assert!(stats.contains("0 board pages · 1 daily search"), "{stats}");
    let attempts: usize = sql.query_row("SELECT count(*) FROM attempts", [], |r| r.get(0))?;
    assert_eq!(attempts, 2);
    let inbox = db.daily_inbox(Some(id), now_ms())?;
    assert_eq!((inbox.history.len(), inbox.unread()), (2, 1));
    assert_eq!(inbox.history[0].report.picks.len(), 1);
    assert_eq!(
        inbox.history[0].report.picks[0].job.title,
        "Senior Software Engineer, Payments"
    );
    assert_eq!(db.run_due(now_ms())?, 0);
    assert!(db.activity()?.is_empty());
    Ok(())
}

#[test]
#[ignore = "Refresh two public boards into a disposable index. No accounts or models."]
fn public_boards_to_daily_shortlist() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("public.db");
    let mut db = Store::open(&path)?;
    let sql = Connection::open(&path)?;
    let t = now_ms();
    sql.execute(
        "UPDATE sources SET enabled=0 WHERE id NOT IN ('ashby:openai','ashby:snowflake')",
        [],
    )?;
    sql.execute("UPDATE sources SET due=? WHERE enabled=1", [t - 1000])?;
    let mut p = plan();
    p.name = "Recent US engineering".into();
    p.criteria.roles = j1r::roles::ROLES.into_iter().map(str::to_string).collect();
    p.preferred = vec!["Backend".into(), "Distributed systems".into()];
    let id = db.save_search(None, None, &p, t - 2 * DAY)?;
    let output = std::process::Command::new(
        std::env::var_os("J1R_WORKER_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_j1r").into()),
    )
    .arg("--db")
    .arg(&path)
    .arg("daily-worker")
    .output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    println!("{}", String::from_utf8_lossy(&output.stdout));
    let inbox = db.daily_inbox(Some(id), now_ms())?;
    let report = &inbox.history[0].report;
    let total: usize = sql.query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))?;
    for b in db.boards()?.iter().filter(|b| b.enabled) {
        println!("{} · {} postings · {:?}", b.id, b.listed, b.error);
    }
    println!(
        "{} total postings, {} recent open US engineering jobs, {} items",
        total,
        report.eligible,
        report.picks.len()
    );
    assert_eq!(inbox.history.len(), 2);
    assert_eq!(inbox.unread(), 1);
    ensure!(total > 0 && report.inspected > 0 && !report.picks.is_empty());
    assert!(report.picks.iter().all(|j| {
        j.job.us == Some(true)
            && j.job.closed.is_none()
            && j.job
                .posted
                .is_some_and(|d| (t - 7 * DAY..=now_ms()).contains(&d))
    }));
    assert!(db.activity()?.is_empty());
    assert_eq!(db.run_due(now_ms())?, 0);
    Ok(())
}

#[test]
fn broad_search_cannot_bury_a_new_lower_priority_job_or_repeat_old_revisions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut jobs: Vec<_> = (1..=800).map(|n| job(n, &format!("Backend {n}"))).collect();
    let mut db = fixture(&tmp.path().join("scale"), jobs.clone())?;
    let profile = Some(confirm(&mut db)?);
    db.save_search(profile, None, &plan(), AT)?;
    let first = db.daily_inbox(None, AT)?;
    assert_eq!(first.history[0].report.inspected, 500);
    let next = first.search().unwrap().schedule.next()?.unwrap();
    jobs.push(job(801, "Storage"));
    let mut changed = job(1, "Backend 1");
    changed.detail.description.push_str(" Newly revised.");
    jobs[0] = changed;
    publish(&mut db, jobs, next + 500)?;
    assert_eq!(db.run_due(next + 1000)?, 1);
    let second = db.daily_inbox(None, next + 1000)?;
    let r = &second.history[0].report;
    assert_eq!((r.new, r.changed, r.inspected, r.picks.len()), (1, 1, 2, 2));
    assert!(r.picks.iter().any(|p| p.changed && p.job.revision == 2));
    assert!(r.picks.iter().any(|p| p.job.id > 800 && !p.changed));
    Ok(())
}

#[test]
fn bookmarks_survive_relevance_feedback_without_double_counting() -> Result<()> {
    use Mark::*;
    for (thumb, combined) in [(More, SavedMore), (Less, SavedLess)] {
        assert_eq!(Mark::toggle(Some(Saved), thumb), Some(combined));
        assert_eq!(Mark::toggle(Some(thumb), Saved), Some(combined));
        assert_eq!(Mark::toggle(Some(combined), thumb), Some(Saved));
        assert_eq!(Mark::toggle(Some(combined), Saved), Some(thumb));
        assert!(combined.saved() && combined.selected(thumb) && combined.selected(Saved));
    }
    let mut db = fixture(
        Path::new(":memory:"),
        vec![job(1, "Payments"), job(2, "Payments systems")],
    )?;
    for mark in [SavedMore, SavedLess] {
        db.rate_job(None, (1, 1), Some(mark), AT)?;
        let inbox = db.daily_inbox(None, AT)?;
        assert!(inbox.marks[&1].saved());
        let report = db.preview_daily(None, &plan(), AT)?;
        assert_eq!(report.signals, 1);
        assert_eq!(
            report.picks[0].adjustment.signum(),
            if mark == SavedMore { 1 } else { -1 }
        );
    }
    Ok(())
}

#[test]
fn time_zones_skip_a_missing_hour_and_do_not_repeat_a_fold() -> Result<()> {
    const CHILD: &str = "J1R_TEST_CHICAGO_TIME";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe()?)
            .env(CHILD, "yes")
            .env("TZ", "America/Chicago")
            .args([
                "--exact",
                "time_zones_skip_a_missing_hour_and_do_not_repeat_a_fold",
            ])
            .status()?;
        ensure!(status.success());
        return Ok(());
    }
    let time = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .timestamp_millis()
    };
    let missed = Schedule::start(Some(480), time("2026-02-01T09:00:00-06:00"));
    let early = time("2026-02-04T07:59:00-06:00");
    let caught_up = missed
        .transition(j1r::daily::schedule::Event::Due, early)?
        .unwrap();
    assert_eq!(caught_up.next()?, Some(time("2026-02-05T08:00:00-06:00")));
    assert!(
        caught_up
            .transition(j1r::daily::schedule::Event::Due, early + 60_000)?
            .is_none()
    );
    let spring = Schedule::start(Some(150), time("2026-03-08T00:00:00-06:00"));
    assert_eq!(spring.next()?, Some(time("2026-03-08T03:00:00-05:00")));
    let fall = Schedule::start(Some(90), time("2026-11-01T00:00:00-05:00"));
    let first = time("2026-11-01T01:30:00-05:00");
    assert_eq!(fall.next()?, Some(first));
    let after = fall
        .transition(j1r::daily::schedule::Event::Due, first)?
        .unwrap();
    assert_eq!(after.next()?, Some(time("2026-11-02T01:30:00-06:00")));
    Ok(())
}

#[test]
fn checkpoints_capture_future_dates_reopens_and_successive_revisions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rev");
    let mut j = job(1, "Developer");
    let mut later = job(2, "Payments");
    later.posted = Some(AT + HOUR);
    let mut db = fixture(&path, vec![j.clone(), later.clone()])?;
    let a = db.save_search(None, None, &plan(), AT)?;
    let mut restricted = plan();
    restricted.title_any = vec!["Senior".into()];
    let b = db.save_search(None, None, &restricted, AT)?;
    let check = |db: &mut Store, id, at| -> Result<j1r::daily::Report> {
        let key = db.daily_inbox(Some(id), at)?.search().unwrap().key;
        Ok(db.run_search(None, key, Trigger::Check, at)?.unwrap())
    };
    for id in [a, b] {
        let first = check(&mut db, id, AT + HOUR)?;
        assert_eq!((first.new, first.changed), (1, 0));
    }
    for n in 2..6 {
        let at = AT + n * HOUR;
        j.detail.description.push_str(" updated");
        publish(&mut db, vec![j.clone(), later.clone()], at)?;
        for id in [a, b] {
            let r = check(&mut db, id, at)?;
            assert_eq!((r.new, r.changed, r.picks.len()), (0, 1, 1));
            assert!(r.picks[0].changed);
            assert_eq!(r.picks[0].job.revision, n);
            assert!(check(&mut db, id, at)?.picks.is_empty());
        }
    }
    let sql = Connection::open(&path)?;
    sql.execute("UPDATE jobs SET closed=? WHERE id=1", [AT + 7 * HOUR])?;
    assert!(
        db.daily_inbox(Some(a), AT + 7 * HOUR)?.history[0]
            .report
            .picks[0]
            .stale
    );
    assert!(
        db.rate_job(None, (1, 5), Some(Mark::Saved), AT + 7 * HOUR)
            .is_err()
    );
    sql.execute("UPDATE jobs SET closed=NULL WHERE id=1", [])?;
    let reopened = check(&mut db, a, AT + 8 * HOUR)?;
    assert_eq!((reopened.changed, reopened.picks.len()), (1, 1));
    assert_eq!(
        sql.query_row("SELECT count(*) FROM daily_changes", [], |r| r
            .get::<_, usize>(0))?,
        1
    );
    Ok(())
}

#[test]
fn new_cached_evidence_unlocks_only_the_search_that_required_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("text");
    let mut j = job(1, "APIs");
    j.detail.description.clear();
    let mut db = fixture(&path, vec![j])?;
    let a = db.save_search(None, None, &plan(), AT)?;
    let mut p = plan();
    p.required = vec!["Kafka".into()];
    let b = db.save_search(None, None, &p, AT)?;
    assert_eq!(db.daily_inbox(Some(b), AT)?.history[0].report.qualified, 0);
    Connection::open(&path)?.execute(
        "UPDATE details SET extra='Responsible for Kafka streams.' WHERE job=1",
        [],
    )?;
    for (id, expected) in [(a, 0), (b, 1)] {
        let key = db.daily_inbox(Some(id), AT)?.search().unwrap().key;
        let r = db
            .run_search(None, key, Trigger::Check, AT + HOUR)?
            .unwrap();
        assert_eq!(r.picks.len(), expected);
    }
    Ok(())
}

#[test]
fn profile_starter_uses_recognized_labels_and_preserves_exact_requirements() -> Result<()> {
    let mut profile = j1r::profile::Profile::default();
    profile.facts.skills = "Rust, Kafka, InternalSecret, user@example.org".into();
    profile.goals.roles = "Senior Backend Engineer, InternalSecret".into();
    profile.goals.level = 4;
    profile.goals.style = j1r::profile::Style::Remote;
    let p = Plan::from_profile(&profile);
    p.validate()?;
    let raw = serde_json::to_string(&p)?;
    assert!(!raw.contains("InternalSecret") && !raw.contains("example.org"));
    assert_eq!(p.title_any, ["Senior"]);
    assert!(p.criteria.remote && p.criteria.us && p.criteria.open);
    assert!(p.preferred.iter().any(|s| s == "Kafka"));
    let mut sr = job(1, "APIs");
    sr.title = "Sr. Back-end Engineer".into();
    let mut local = job(2, "Payments");
    local.arrangement = Arrangement::Onsite;
    local
        .detail
        .description
        .push_str(" Build backend infrastructure.");
    let mut messaging = job(4, "Messaging");
    messaging
        .detail
        .description
        .push_str(" Own server-side systems.");
    let mut mobile = job(3, "Mobile");
    mobile
        .detail
        .description
        .push_str(" Collaborate with backend teams.");
    let db = fixture(
        Path::new(":memory:"),
        vec![sr, local, mobile, messaging, job(5, "Observability")],
    )?;
    let r = db.preview_daily(None, &p, AT)?;
    let ids = r
        .picks
        .iter()
        .map(|p| p.job.id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids, [1, 4].into_iter().collect());
    Ok(())
}

#[test]
fn history_is_bounded_and_an_edit_keeps_earlier_deliveries() -> Result<()> {
    let mut db = fixture(Path::new(":memory:"), vec![job(1, "Runtimes")])?;
    let mut p = plan();
    let id = db.save_search(None, None, &p, AT)?;
    for n in 1..=35 {
        let current = db.daily_inbox(Some(id), AT + n)?;
        db.run_search(None, current.search().unwrap().key, Trigger::Rerank, AT + n)?;
    }
    let inbox = db.daily_inbox(Some(id), AT + 36)?;
    assert_eq!(inbox.history.len(), j1r::daily::HISTORY);
    p.required = vec!["Kafka".into()];
    db.save_search(None, Some(inbox.search().unwrap().key), &p, AT + 37)?;
    let edited = db.daily_inbox(Some(id), AT + 38)?;
    assert_eq!(edited.history.len(), j1r::daily::HISTORY);
    assert_eq!(edited.history[0].report.picks.len(), 0);
    assert!(
        edited.history[1..]
            .iter()
            .all(|r| r.earlier && r.report.picks.len() == 1)
    );
    Ok(())
}

#[test]
fn domain_terms_ignore_sign_on_payments_and_fraud_warnings() -> Result<()> {
    let make = |n, text: &str| {
        let mut j = job(n, &format!("Team {n}"));
        j.detail.description = text.to_owned();
        j
    };
    let mut db = fixture(
        Path::new(":memory:"),
        vec![
            make(1, "Build and maintain the payments API."),
            make(2, "We will never ask for payment during the interview."),
            make(
                3,
                "Your package includes sign-on payments and restricted stock units.",
            ),
        ],
    )?;
    let mut p = plan();
    p.required = vec!["Payments".into()];
    let r = db.preview_daily(None, &p, AT)?;
    assert_eq!(r.qualified, 1);
    assert_eq!(r.picks[0].job.id, 1);
    p.required.clear();
    p.preferred = vec!["Payments".into()];
    let r = db.preview_daily(None, &p, AT)?;
    assert_eq!(r.picks[0].job.id, 1);
    assert!(
        r.picks[1..]
            .iter()
            .all(|p| !p.reasons.join(" ").contains("Payments"))
    );
    db.rate_job(None, (3, 1), Some(Mark::More), AT + 1)?;
    assert!(
        !db.daily_inbox(None, AT + 2)?
            .learned
            .join(" ")
            .contains("Payments")
    );
    Ok(())
}

#[test]
fn feedback_learns_languages_from_descriptions_on_held_out_jobs() -> Result<()> {
    // All metadata, dates, and title structure are balanced. The language in
    // the description is the only distinguishing evidence across days.
    let make = |n| {
        let mut j = job(n, &format!("Team {n}"));
        let tech = if n % 2 == 1 { "Rust" } else { "Java" };
        j.detail.description = format!("Implement product features in {tech}.");
        j
    };
    let mut db = fixture(Path::new(":memory:"), (1..=4).map(make).collect())?;
    let mut p = plan();
    p.size = 5;
    db.save_search(None, None, &p, AT)?;
    for n in 1..=4 {
        let mark = if n % 2 == 1 { Mark::More } else { Mark::Less };
        db.rate_job(None, (n, 1), Some(mark), AT + n)?;
    }
    let due = db
        .daily_inbox(None, AT + 6)?
        .search()
        .unwrap()
        .schedule
        .next()?
        .unwrap();
    publish(&mut db, (1..=24).map(make).collect(), due)?;
    assert_eq!(db.run_due(due + 10)?, 1);
    let inbox = db.daily_inbox(None, due + 10)?;
    let test = &inbox.history[0].report;
    let hits = test.picks.iter().filter(|p| p.job.id % 2 == 1).count();
    println!("Description-only Rust preference · {hits}/5 held-out jobs");
    assert_eq!(test.new, 20);
    assert!(test.picks.iter().all(|p| p.job.id > 4));
    assert_eq!(hits, 5);
    assert!(
        test.picks
            .iter()
            .all(|p| p.reasons.join(" ").contains("Rust"))
    );
    for n in 1..=4 {
        let mark = if n % 2 == 1 { Mark::Less } else { Mark::More };
        db.rate_job(None, (n, 1), Some(mark), due + 10 + n)?;
    }
    let reversed = db.preview_daily(None, &p, due + 20)?;
    assert!(reversed.picks.iter().all(|p| p.job.id % 2 == 0));
    Ok(())
}
