//! Offline scoring bridge for scripts/rank_bench.py. One JSON object per line.
//! There are no grades, employer IDs, profile IDs or cross-query state in a request.
use anyhow::{Context, Result, ensure};
use j1r::{
    DAY, MINUTE,
    daily::Plan,
    matching::{Local, Scope},
    model::{Arrangement, Event, Page, Posting},
    models::Classifier,
    profile::{Draft, Profile, Step},
    publish::{Fetch, Outcome},
    retrieval::{Document, score},
    roles,
    search::Criteria,
    store::Store,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::{self, BufRead},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Vacancy {
    title: String,
    description: String,
    arrangement: Arrangement,
    role: Option<String>,
    #[serde(default)]
    location: String,
    #[serde(default)]
    salary: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    profiles: Vec<Profile>,
    jobs: Vec<Vacancy>,
    full: bool,
}

const AT: i64 = 1_800_000_000_000;
type Rankings = BTreeMap<&'static str, Vec<usize>>;

fn publish(jobs: &[Vacancy]) -> Result<Store> {
    let mut db = Store::open(Path::new(":memory:"))?;
    // Distinct firms so employer diversity cannot swamp relevance. Reverse
    // insertion makes the normal date/id tie break follow the input order.
    for (i, job) in jobs.iter().enumerate().rev() {
        let at = AT - (i as i64 + 1) * MINUTE;
        let board = format!("ashby:sample-rank-{i}");
        db.add(&board, &format!("Example {i}"), at)?;
        db.control(&board, Event::Request, at)?;
        let claim = db.claim(Some(&board), at)?.context("No fixture claim")?;
        let mut posting = Posting {
            key: i.to_string(),
            title: job.title.clone(),
            arrangement: job.arrangement,
            posted: Some(AT - DAY),
            us: Some(true),
            ..Default::default()
        };
        posting.detail.description = job.description.clone();
        posting.detail.locations = vec![job.location.clone()];
        posting.detail.salary = job.salary.clone();
        posting.detail.url = format!("https://example.org/{i}");
        let result = db.finish(
            &claim,
            Fetch::Read {
                page: Page {
                    jobs: vec![posting],
                    ..Default::default()
                },
                etag: None,
            },
            at + 1,
        )?;
        ensure!(
            result.outcome == Outcome::Complete && result.inserted == 1,
            "Fixture indexing failed"
        );
    }
    Ok(db)
}

fn app_orders(db: &mut Store, profile: &Profile, n: usize, out: &mut Rankings) -> Result<()> {
    let w = db.workspace()?;
    let d = Draft {
        base: w.current.map(|r| r.id),
        profile: profile.clone(),
        step: Step::Confirm,
        ..Default::default()
    };
    db.save_draft(w.version, Some(&d))?;
    db.confirm(w.version + 1, true)?;
    let scope = Scope {
        model: Classifier::Jev,
        profile: db.workspace()?.current.context("Missing fixture")?.id,
        reviewed_only: false,
    };
    let mut plan = Plan::from_filters(Criteria::default());
    plan.size = n.min(25) as u8;
    let page = db
        .matches(&plan.criteria, scope, AT, || false)?
        .context("Interrupted")?;
    ensure!(page.results.jobs.len() == n, "Lost fixture jobs");
    let idx = |id: i64| n - id as usize;
    for j in &page.results.jobs {
        ensure!(
            j.company == format!("Example {}", idx(j.id)),
            "Unexpected fixture ID"
        );
    }
    out.insert(
        "best",
        page.results.jobs.iter().map(|j| idx(j.id)).collect(),
    );
    let review = db.shortlist(scope, &page.matches.candidates)?;
    out.insert(
        "review",
        review.jobs.iter().map(|&(id, _)| idx(id)).collect(),
    );
    let report = db.preview_daily(Some(scope.profile), &plan, AT)?;
    out.insert(
        "daily",
        report.picks.iter().map(|p| idx(p.job.id)).collect(),
    );
    ensure!(db.activity()?.is_empty(), "Benchmark made a model request");
    Ok(())
}

fn run(q: Request) -> Result<Vec<Rankings>> {
    ensure!((1..=500).contains(&q.jobs.len()), "Use 1–500 jobs");
    let mut db = q.full.then(|| publish(&q.jobs)).transpose()?;
    let docs: Vec<_> = q
        .jobs
        .iter()
        .map(|j| Document {
            title: &j.title,
            description: &j.description,
            role: j.role.as_deref().or_else(|| roles::classify(&j.title)),
            style: j.arrangement.as_str(),
        })
        .collect();
    let mut rows = vec![];
    for p in &q.profiles {
        let mut out = BTreeMap::new();
        let local = Local::new(p);
        let weights = score(p, &docs);
        let order = |f: &dyn Fn(usize) -> f64| {
            let values: Vec<f64> = (0..docs.len()).map(f).collect();
            let mut indices = (0..docs.len()).collect::<Vec<_>>();
            indices.sort_by(|&a, &b| values[b].total_cmp(&values[a]));
            indices
        };
        out.insert(
            "local",
            order(&|i| {
                let j = &docs[i];
                f64::from(local.priority(j.title, j.role, j.style))
            }),
        );
        out.insert("bm25f", order(&|i| weights[i].lexical));
        out.insert("rrf", order(&|i| weights[i].fused));
        let ranker = j1r::retrieval::Ranker::new(p);
        let mut fits: Vec<_> = docs
            .iter()
            .zip(&q.jobs)
            .map(|(d, j)| ranker.rank_with(d, std::slice::from_ref(&j.location), &j.salary))
            .collect();
        j1r::retrieval::compare(&mut fits);
        out.insert("specificity", order(&|i| fits[i].distinctive));
        out.insert(
            "no-specific",
            order(&|i| fits[i].points() - 30. * fits[i].distinctive),
        );
        out.insert("fit", order(&|i| fits[i].points()));
        out.insert("equal", order(&|i| fits[i].work + fits[i].evidence));
        out.insert("occupation", order(&|i| fits[i].work));
        out.insert("evidence", order(&|i| fits[i].evidence));
        out.insert(
            "no-focus",
            order(&|i| fits[i].points() - 5. * fits[i].focus),
        );
        out.insert(
            "blend",
            order(&|i| fits[i].points() * 0.5 + 1000. * weights[i].fused),
        );
        out.insert(
            "no-level",
            order(&|i| fits[i].points() - 6. * fits[i].seniority),
        );
        if let Some(db) = &mut db {
            app_orders(db, p, docs.len(), &mut out)?;
        }
        rows.push(out);
    }
    Ok(rows)
}

/// Normalized features only. A fixed preference adjustment is kept outside training.
fn features(q: Request) -> Vec<Vec<[f64; 6]>> {
    q.profiles
        .iter()
        .map(|p| {
            let ranker = j1r::retrieval::Ranker::new(p);
            let mut fits: Vec<_> = q
                .jobs
                .iter()
                .map(|j| {
                    ranker.rank_with(
                        &Document {
                            title: &j.title,
                            role: j.role.as_deref().or_else(|| roles::classify(&j.title)),
                            description: &j.description,
                            style: j.arrangement.as_str(),
                        },
                        std::slice::from_ref(&j.location),
                        &j.salary,
                    )
                })
                .collect();
            j1r::retrieval::compare(&mut fits);
            fits.iter()
                .map(|fit| {
                    [
                        fit.work,
                        fit.evidence,
                        fit.focus,
                        fit.seniority,
                        fit.distinctive,
                        fit.preference_points(),
                    ]
                })
                .collect()
        })
        .collect()
}

/// Apply the actual saved-search constraint without a profile or ranking cap.
fn backend_jobs(q: Request) -> Result<Vec<usize>> {
    let n = q.jobs.len();
    ensure!((1..=25).contains(&n), "Use 1–25 jobs per filter check");
    let db = publish(&q.jobs)?;
    let mut plan = Plan::from_filters(Criteria::default());
    plan.size = n as u8;
    plan.backend_only = true;
    let report = db.preview_daily(None, &plan, AT)?;
    ensure!(report.inspected == n && report.picks.len() == report.qualified);
    let mut ids: Vec<_> = report.picks.iter().map(|p| n - p.job.id as usize).collect();
    ids.sort_unstable();
    Ok(ids)
}

fn main() -> Result<()> {
    let mode = std::env::args().nth(1);
    for line in io::stdin().lock().lines() {
        let q = serde_json::from_str(&line?)?;
        let out = match mode.as_deref() {
            Some("--features") => serde_json::to_string(&features(q))?,
            Some("--backend") => serde_json::to_string(&backend_jobs(q)?)?,
            None => serde_json::to_string(&run(q)?)?,
            Some(flag) => anyhow::bail!("Unknown option {flag}"),
        };
        println!("{out}");
    }
    Ok(())
}
