//! Local senior backend workload on a checkpointed trial snapshot.
//! Accepts a SQLite snapshot path, as-of Unix milliseconds and optional
//! --titles. Never changes the input or prints résumé or feedback text.
use anyhow::{Context, Result, ensure};
use j1r::{
    DAY, daily::Plan, matching::Scope, models::Classifier, roles, search::Criteria, store::Store,
};
use std::{fs, time::Instant};

fn time<T>(label: &str, mut f: impl FnMut() -> Result<T>) -> Result<T> {
    let mut samples = vec![];
    let start = Instant::now();
    let result = f()?;
    let first = start.elapsed().as_secs_f64() * 1000.;
    for _ in 0..25 {
        let start = Instant::now();
        let _ = f()?;
        samples.push(start.elapsed().as_secs_f64() * 1000.);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{label} first {first:.2} median {:.2} p95 {:.2} max {:.2} ms",
        samples[12], samples[23], samples[24]
    );
    Ok(result)
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().context("pass the snapshot path")?;
    let at: i64 = args
        .next()
        .context("pass the as-of time in milliseconds")?
        .parse()?;
    let titles = args.next().is_some_and(|s| s == "--titles");
    let temp = tempfile::tempdir()?;
    let dest = temp.path().join("shadow.db");
    fs::copy(path, &dest)?;
    let db = Store::open(&dest)?;
    let current = db.workspace()?.current.context("No trial")?;
    ensure!(
        current.profile.trial,
        "A trial profile is required for the replay."
    );
    let pid = current.id;
    let scope = Scope {
        profile: pid,
        model: Classifier::Jev,
        reviewed_only: false,
    };
    let mut plan = Plan::from_filters(Criteria {
        roles: [0, 1, 4, 5, 6].map(|i| roles::ROLES[i].to_owned()).into(),
        days: Some(7),
        ..Default::default()
    });
    plan.title_any = vec!["Senior".into()];
    plan.exclude_title = ["manager", "frontend", "mobile"].map(String::from).into();
    plan.preferred = [
        "distributed systems",
        "payments",
        "performance",
        "observability",
    ]
    .map(String::from)
    .into();
    plan.backend_only = true;
    let mut no_topics = plan.clone();
    no_topics.preferred.clear();
    for (label, plan) in [("Daily", &plan), ("No topics", &no_topics)] {
        let result = time(label, || db.preview_daily(Some(pid), plan, at))?;
        println!(
            "Inspected {} described {} eligible {} reviewed {} feedback {}",
            result.inspected, result.described, result.qualified, result.reviewed, result.signals
        );
        for p in result.picks {
            let j = p.job;
            ensure!(
                j.closed.is_none()
                    && j.us == Some(true)
                    && j.posted.is_some_and(|t| t <= at && t >= at - 7 * DAY)
            );
            if titles {
                println!(
                    "{} | {} | {} | {}d | {:?}",
                    j.id,
                    j.company,
                    j.title,
                    (at - j.date()) / DAY,
                    p.review
                );
            }
        }
    }
    for (label, criteria) in [
        ("Scoped", plan.criteria.clone()),
        ("Broad", Criteria::default()),
    ] {
        let search = Store::open(&dest)?;
        let page = time(label, || {
            search
                .matches(&criteria, scope, at, || false)?
                .context("interrupted")
        })?;
        println!(
            "{} open, {} reviewed, {} IDs for review",
            page.results.total.unwrap(),
            page.matches.reviewed,
            page.matches.candidates.len()
        );
        for j in page.results.jobs.iter().take(if titles { 5 } else { 0 }) {
            let f = &page.matches.fits[&j.id];
            println!(
                "{} | {} | {} | {}d | {:?} | {} conflicts",
                j.id,
                j.company,
                j.title,
                (at - j.date()) / DAY,
                f.score,
                f.conflicts.len()
            );
        }
        // Preparation runs on its own connection in the desktop app.
        let prepare = Store::open(&dest)?;
        let review = time("Review", || {
            prepare.shortlist(scope, &page.matches.candidates)
        })?;
        println!(
            "{} examined, {} selected",
            review.examined,
            review.jobs.len()
        );
    }
    Ok(())
}
