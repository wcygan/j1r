//! Reproducible five-reader search test. All files live in a temporary folder.
//! No network reads. The concurrent writer uses the real publication path.
use anyhow::{Context, Result, ensure};
use j1r::{
    DAY,
    catalog::CATALOG,
    model::{Event, Page, Posting},
    publish::Fetch,
    search::{Criteria, Results},
    store::Store,
};
use rusqlite::{Connection, params};
use std::{
    path::Path,
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

const N: usize = 1_000_000;
const READERS: usize = 5;
const ROUNDS: usize = 6;
const BATCH: usize = 50;
const NOW: i64 = 1_800_000_000_000;
const WRITER: &str = "ashby:amplitude";

struct Case {
    name: &'static str,
    criteria: Criteria,
    total: usize,
    ids: Vec<i64>,
}

fn cases() -> Vec<Case> {
    [
        "browse",
        "engineer",
        "e",
        "er",
        "rust",
        "absent-xyz",
        "suggested",
        "company",
        "collection",
    ]
    .into_iter()
    .map(|name| {
        let mut criteria = Criteria::default();
        match name {
            "browse" => (),
            "company" => {
                criteria.companies.insert("ashby:linear".into());
            }
            "collection" => {
                criteria.collections.insert("mid-size-startups".into());
                criteria.title = "engineer".into();
            }
            "suggested" => criteria = Criteria::suggested(),
            title => criteria.title = title.into(),
        }
        Case {
            name,
            criteria,
            total: 0,
            ids: vec![],
        }
    })
    .collect()
}

fn seed(path: &Path, cases: &mut [Case]) -> Result<()> {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/titles.json"))?;
    let titles: Vec<_> = fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let title = c["title"].as_str().unwrap();
            (title, title.to_lowercase(), c["role"].as_str())
        })
        .collect();
    let sources: Vec<_> = CATALOG.sources.iter().filter(|s| s.id != WRITER).collect();
    let members: std::collections::HashSet<_> = CATALOG
        .collections
        .iter()
        .find(|c| c.id == "mid-size-startups")
        .unwrap()
        .members
        .iter()
        .map(String::as_str)
        .collect();
    let mut db = Connection::open(path)?;
    // Loading is outside the timed interval.
    db.execute_batch("PRAGMA cache_size=-262144; PRAGMA synchronous=NORMAL;")?;
    let tx = db.transaction()?;
    let mut insert = tx.prepare(
        "INSERT INTO jobs (id,source,external,digest,title,title_key,location,role,
        arrangement,us,internship,posted,first_seen,closed)
        VALUES (?1,?2,cast(?1 AS text),zeroblob(32),?3,?4,'Chicago, IL',?5,'hybrid',?6,0,?7,?8,?9)",
    )?;
    // Precompute an independent order and predicate oracle in Rust. Each
    // timestamp is shared by up to ten IDs and some postings are undated.
    let mut order = Vec::with_capacity(N);
    for id in 1..=(N - BATCH) {
        let at = NOW - ((id * 130_103 % N) / 10) as i64 * 90_000;
        let title_idx = (id * 683) % titles.len();
        let source = sources[(id * 47 + id / sources.len()) % sources.len()]
            .id
            .as_str();
        let (title, key, role) = &titles[title_idx];
        let us = id % 3 != 0;
        let open = id % 17 != 0;
        insert.execute(params![
            id,
            source,
            title,
            key,
            role,
            us,
            (id % 13 != 0).then_some(at),
            at,
            (!open).then_some(NOW)
        ])?;
        order.push((at, id, title_idx, source, us, open));
    }
    drop(insert);
    tx.execute(
        "INSERT INTO details(job,body) SELECT id,? FROM jobs",
        [serde_json::to_string(&j1r::model::Detail::default())?],
    )?;
    tx.execute("UPDATE sources SET listed=(SELECT count(*) FROM jobs WHERE source=sources.id AND closed IS NULL)",[])?;
    tx.commit()?;
    order.sort_unstable_by_key(|j| std::cmp::Reverse((j.0, j.1)));
    for (_, id, index, source, us, open) in order {
        let (_, key, role) = &titles[index];
        for case in cases.iter_mut() {
            let q = &case.criteria;
            if (q.open && !open)
                || (q.us && !us)
                || (!q.roles.is_empty() && !role.is_some_and(|r| q.roles.contains(r)))
                || (!q.companies.is_empty() && !q.companies.contains(source))
                || (!q.collections.is_empty() && !members.contains(source))
                || !key.contains(&q.title)
            {
                continue;
            }
            case.total += 1;
            if case.ids.len() < 100 {
                case.ids.push(id as i64);
            }
        }
    }
    // The writer adds the oldest 50 "HR" jobs. Only browse matches these.
    cases[0].total += BATCH;
    for case in cases {
        ensure!(
            if case.name == "absent-xyz" {
                case.total == 0
            } else {
                case.total >= 100
            },
            "Invalid sample for {}",
            case.name
        );
    }
    Ok(())
}

fn publish(db: &mut Store, version: usize) -> Result<()> {
    let t = NOW + version as i64;
    db.control(WRITER, Event::Request, t)?;
    let claim = db.claim(Some(WRITER), t)?.context("Writer claim")?;
    let jobs = (0..BATCH)
        .map(|i| {
            let mut job = Posting {
                key: i.to_string(),
                title: "HR".into(),
                posted: Some(NOW - 117 * DAY),
                ..Default::default()
            };
            job.detail.url = format!("https://example.org/jobs/{i}");
            job.detail.description = format!("Revision {version} {}", "a".repeat(4000));
            job
        })
        .collect();
    let report = db.finish(
        &claim,
        Fetch::Read {
            page: Page {
                jobs,
                ..Default::default()
            },
            etag: None,
        },
        t,
    )?;
    ensure!(
        report.changes() == BATCH,
        "Unexpected publication {report:?}"
    );
    Ok(())
}

fn verify(page: &Results, case: &Case, offset: usize) -> Result<()> {
    let expected = &case.ids[offset..(offset + 50).min(case.ids.len())];
    ensure!(
        page.jobs.iter().map(|j| j.id).eq(expected.iter().copied())
            && page.total == (offset == 0).then_some(case.total)
            && page.next.is_some() == (case.total > offset + 50),
        "Wrong page for {} at {offset}",
        case.name
    );
    Ok(())
}

#[derive(Default)]
struct Sample {
    first: Vec<f64>,
    next: Vec<f64>,
}
fn p95(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        0.0
    } else {
        v[(v.len() * 95).div_ceil(100) - 1]
    }
}

fn main() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("scale.sqlite");
    let mut writer = Store::open(&path)?;
    let mut cases = cases();
    let start = Instant::now();
    seed(&path, &mut cases)?;
    publish(&mut writer, 0)?;
    println!(
        "{N} rows, {READERS} readers, {ROUNDS} rounds, {:.1} s setup",
        start.elapsed().as_secs_f64()
    );
    let connections = (0..READERS)
        .map(|_| Store::connect(&path))
        .collect::<Result<Vec<_>>>()?;
    let cases = &cases;
    let barrier = &Barrier::new(READERS + 1);
    let mut results = cases.iter().map(|_| Sample::default()).collect::<Vec<_>>();
    let start = Instant::now();
    let writes = thread::scope(|scope| -> Result<usize> {
        let handles = connections
            .into_iter()
            .enumerate()
            .map(|(i, db)| {
                scope.spawn(move || -> Result<Vec<Sample>> {
                    let mut data = cases.iter().map(|_| Sample::default()).collect::<Vec<_>>();
                    barrier.wait();
                    for k in 0..ROUNDS * cases.len() {
                        let idx = (i * 3 + k) % cases.len();
                        let case = &cases[idx];
                        let timed = Instant::now();
                        let first = db.search(&case.criteria, None, 50, NOW)?;
                        data[idx].first.push(timed.elapsed().as_secs_f64() * 1000.);
                        verify(&first, case, 0)?;
                        if first.next.is_some() {
                            let timed = Instant::now();
                            let second = db.search(&case.criteria, first.next.as_ref(), 50, NOW)?;
                            data[idx].next.push(timed.elapsed().as_secs_f64() * 1000.);
                            verify(&second, case, 50)?;
                        }
                    }
                    Ok(data)
                })
            })
            .collect::<Vec<_>>();
        barrier.wait();
        let mut n = 0;
        while handles.iter().any(|h| !h.is_finished()) {
            n += 1;
            publish(&mut writer, n)?;
            thread::sleep(Duration::from_millis(30));
        }
        for handle in handles {
            for (r, s) in results.iter_mut().zip(handle.join().unwrap()?) {
                r.first.extend(s.first);
                r.next.extend(s.next);
            }
        }
        Ok(n)
    })?;
    ensure!(writes > 0 && writer.generation()? == 1 + writes as i64);
    println!(
        "{writes} concurrent publications of {BATCH} jobs over {:.2} s",
        start.elapsed().as_secs_f64()
    );
    println!("query          matches  first p95 ms   next p95 ms    n first/next");
    let mut pass = true;
    for (case, mut s) in cases.iter().zip(results) {
        let first = p95(&mut s.first);
        let next = p95(&mut s.next);
        println!(
            "{:14} {:7} {:13.2} {:13.2}  {:>5}/{:<5}",
            case.name,
            case.total,
            first,
            next,
            s.first.len(),
            s.next.len()
        );
        pass &= first <= 500. && next <= 200.;
    }
    // Opening a directory row issues an open-only scope. Measure it apart
    // from the five-reader title workload and verify against the jobs table.
    let check = Connection::open(&path)?;
    for (label, collections) in [("open", false), ("collection open", true)] {
        let mut criteria = Criteria {
            open: true,
            ..Default::default()
        };
        let count: usize = if collections {
            let c = CATALOG
                .collections
                .iter()
                .find(|c| c.id == "mid-size-startups")
                .unwrap();
            criteria.collections.insert(c.id.clone());
            check.query_row("SELECT count(*) FROM jobs INDEXED BY title_search WHERE closed IS NULL AND source IN (SELECT value FROM json_each(?))",[serde_json::to_string(&c.members)?],|r|r.get(0))?
        } else {
            check.query_row("SELECT count(*) FROM jobs WHERE closed IS NULL", [], |r| {
                r.get(0)
            })?
        };
        let mut reads = vec![];
        for _ in 0..20 {
            let start = Instant::now();
            let page = writer.search(&criteria, None, 50, NOW)?;
            reads.push(start.elapsed().as_secs_f64() * 1000.);
            ensure!(page.total == Some(count) && page.jobs.len() == 50);
        }
        println!(
            "{label}: {count} matches, single-reader first p95 {:.3} ms",
            p95(&mut reads)
        );
    }
    let expected=check.prepare("SELECT source,count(*) FROM jobs NOT INDEXED WHERE posted>=? AND closed IS NULL GROUP BY source")?
        .query_map([NOW-7*DAY],|r|Ok((r.get::<_,String>(0)?,r.get::<_,usize>(1)?)))?
        .collect::<rusqlite::Result<std::collections::HashMap<_,_>>>()?;
    let mut weekly = vec![];
    for _ in 0..10 {
        let start = Instant::now();
        let counts = writer.weekly_counts(NOW)?;
        weekly.push(start.elapsed().as_secs_f64() * 1000.);
        ensure!(counts == expected && !counts.is_empty());
    }
    println!("weekly: single-reader p95 {:.3} ms", p95(&mut weekly));
    #[cfg(feature = "models")]
    {
        personalized(&mut writer)?;
        daily(&mut writer)?;
    }
    // Expire the entire corpus and exercise five bounded cleanup transactions.
    let mut sweep_ms = vec![];
    for i in 1..=5 {
        let timed = Instant::now();
        ensure!(writer.sweep(NOW + 500 * DAY + i * 1000)? == 500);
        sweep_ms.push(timed.elapsed().as_secs_f64() * 1000.);
    }
    let count = |open| -> Result<usize> {
        Ok(writer
            .search(
                &Criteria {
                    open,
                    ..Default::default()
                },
                None,
                1,
                NOW,
            )?
            .total
            .unwrap())
    };
    ensure!(count(false)? == N - 2500);
    ensure!(count(true)? == writer.boards()?.iter().map(|b| b.listed).sum::<usize>());
    println!("Retention, 500 rows per transaction (ms) {sweep_ms:.2?}");
    ensure!(
        pass,
        "At least one query class exceeded its 500/200 ms budget"
    );
    Ok(())
}

#[cfg(feature = "models")]
fn personalized(db: &mut Store) -> Result<()> {
    use j1r::{
        matching::{PAGE_LIMIT, Scope},
        models::Classifier,
        profile::{Draft, SAMPLE, Step},
    };
    let mut draft = Draft {
        text: SAMPLE.into(),
        ..Default::default()
    };
    draft.local_review();
    draft.profile.goals.roles = "Backend Software Engineer, Platform Engineer".into();
    draft.profile.goals.level = 4;
    draft.step = Step::Confirm;
    db.save_draft(0, Some(&draft))?;
    db.confirm(1, true)?;
    let scope = Scope {
        profile: 1,
        model: Classifier::Jev,
        reviewed_only: false,
    };
    for (label, criteria) in [
        (
            "default",
            Criteria {
                days: Some(7),
                ..Criteria::suggested()
            },
        ),
        (
            "7 days",
            Criteria {
                days: Some(7),
                us: true,
                open: true,
                ..Default::default()
            },
        ),
        (
            "all dates",
            Criteria {
                us: true,
                open: true,
                ..Default::default()
            },
        ),
    ] {
        let expected = db.search(&criteria, None, 1, NOW)?.total.unwrap();
        let mut samples = vec![];
        let mut ids = None;
        for _ in 0..20 {
            let at = Instant::now();
            let page = db
                .matches(&criteria, scope, NOW, || false)?
                .context("Cancelled")?;
            samples.push(at.elapsed().as_secs_f64() * 1000.);
            ensure!(page.results.total == Some(expected));
            ensure!(page.results.jobs.len() == expected.min(PAGE_LIMIT));
            ensure!(
                page.results
                    .jobs
                    .iter()
                    .all(|j| j.us == Some(true) && j.closed.is_none())
            );
            let next = page.results.jobs.iter().map(|j| j.id).collect::<Vec<_>>();
            if let Some(prior) = &ids {
                ensure!(*prior == next);
            }
            ids = Some(next);
        }
        let tail = p95(&mut samples);
        println!(
            "Profile {label} ({expected} jobs, n=20) median {:.1} ms p95 {tail:.1} ms max {:.1} ms",
            (samples[9] + samples[10]) / 2.,
            samples[19]
        );
    }
    Ok(())
}

#[cfg(feature = "models")]
fn daily(db: &mut Store) -> Result<()> {
    use j1r::daily::{Plan, Trigger};
    let profile = db.workspace()?.current.map(|p| p.id);
    for days in [7, 30] {
        let plan = Plan::from_filters(Criteria {
            days: Some(days),
            ..Default::default()
        });
        let expected = db.search(&plan.criteria, None, 1, NOW)?.total.unwrap();
        let t = Instant::now();
        let id = db.save_search(profile, None, &plan, NOW)?;
        let saved = t.elapsed().as_secs_f64() * 1000.;
        let inbox = db.daily_inbox(Some(id), NOW)?;
        let first = &inbox.history[0].report;
        ensure!(first.eligible == expected && first.inspected == 500 && first.picks.len() == 5);
        let mut times = vec![];
        for _ in 0..10 {
            let key = db.daily_inbox(Some(id), NOW)?.search().unwrap().key;
            let start = Instant::now();
            let r = db.run_search(profile, key, Trigger::Check, NOW)?.unwrap();
            times.push(start.elapsed().as_secs_f64() * 1000.);
            ensure!(
                r.eligible == expected
                    && r.new == 0
                    && r.changed == 0
                    && r.inspected == 0
                    && r.picks.is_empty()
            );
        }
        let tail = p95(&mut times);
        println!(
            "Daily {days}d ({expected} jobs) first save {saved:.1} ms, unchanged median {:.1} ms p95 {tail:.1} ms (n=10)",
            (times[4] + times[5]) / 2.
        );
    }
    Ok(())
}
