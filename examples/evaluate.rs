//! Offline replay of J1's synthetic profile fixtures. Labels never enter the ranker.
use anyhow::{Context, Result, ensure};
use j1r::{
    matching::{Local, Scope},
    models::Classifier,
    now,
    profile::{Draft, Profile, SAMPLE, Step, Style, read_file},
    search::Criteria,
    store::Store,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Deserialize)]
struct Data {
    profiles: BTreeMap<String, Persona>,
    jobs: BTreeMap<String, Job>,
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Persona {
    summary: String,
    experience: Vec<Experience>,
    target_roles: Vec<String>,
    target_levels: Vec<String>,
    work_arrangements: Vec<String>,
    skills: Vec<String>,
}
#[derive(Deserialize)]
struct Experience {
    job_title: String,
    bullets: Vec<String>,
}
#[derive(Deserialize)]
struct Job {
    description: String,
    title: String,
    role: Option<String>,
    arrangement: String,
    split: String,
}
#[derive(Deserialize)]
struct Case {
    profile: String,
    job: String,
    grade: u8,
    dealbreakers: Vec<String>,
}
fn dcg(ordered: &[&Case]) -> f64 {
    ordered
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, c)| f64::from((1u32 << kept(c)) - 1) / ((i + 2) as f64).log2())
        .sum()
}
fn kept(c: &Case) -> u8 {
    if c.dealbreakers.is_empty() {
        c.grade
    } else {
        0
    }
}
fn measure(data: &Data, split: &str) -> Result<()> {
    let mut pairs = 0;
    let mut ndcg = [0.; 5];
    let mut leaks = [0; 5];
    let mut found = [0; 5];
    let mut good = 0;
    for (name, persona) in &data.profiles {
        let mut p = Profile::default();
        p.goals.roles = persona.target_roles.join(",");
        p.goals.style = if persona.work_arrangements.iter().any(|s| s == "remote")
            && !persona.work_arrangements.iter().any(|s| s == "onsite")
        {
            Style::HybridOrRemote
        } else {
            Style::Any
        };
        p.goals.level = match persona.target_levels[0].as_str() {
            "L4" => 3,
            "L5" => 4,
            "L6" => 5,
            _ => 0,
        };
        p.facts.skills = persona.skills.join(",");
        p.facts.summary = persona.summary.clone();
        p.facts.experience = persona
            .experience
            .iter()
            .map(|e| format!("{}\n{}", e.job_title, e.bullets.join("\n")))
            .collect::<Vec<_>>()
            .join("\n");
        let local = Local::new(&p);
        let cases: Vec<_> = data
            .cases
            .iter()
            .filter(|c| &c.profile == name && data.jobs[&c.job].split == split)
            .collect();
        pairs += cases.len();
        good += cases.iter().filter(|c| kept(c) >= 2).count();
        let mut ideal = cases.clone();
        ideal.sort_by_key(|c| std::cmp::Reverse(kept(c)));
        let best = dcg(&ideal);
        ensure!(best > 0., "Missing graded cases for {name}");
        let documents = cases
            .iter()
            .map(|c| {
                let job = &data.jobs[&c.job];
                j1r::retrieval::Document {
                    title: &job.title,
                    description: &job.description,
                    style: &job.arrangement,
                    role: job.role.as_deref(),
                }
            })
            .collect::<Vec<_>>();
        let weights = j1r::retrieval::score(&p, &documents);
        let by_id: BTreeMap<_, _> = cases
            .iter()
            .zip(&weights)
            .map(|(c, w)| (&c.job, w))
            .collect();
        for i in 0..5 {
            let mut ordered = cases.clone();
            ordered.sort_by_cached_key(|c| {
                let job = &data.jobs[&c.job];
                std::cmp::Reverse(if i == 0 {
                    i32::from(
                        job.role
                            .as_ref()
                            .is_some_and(|r| persona.target_roles.contains(r)),
                    )
                } else if i == 1 {
                    local.priority(&job.title, job.role.as_deref(), &job.arrangement)
                } else if i == 2 {
                    (by_id[&c.job].lexical * 10000.) as i32
                } else if i == 4 {
                    let base = local.priority(&job.title, job.role.as_deref(), &job.arrangement);
                    base * 1000000 + (by_id[&c.job].lexical * 1000.).min(999999.) as i32
                } else {
                    (by_id[&c.job].fused * 100000000.) as i32
                })
            });
            found[i] += ordered.iter().take(24).filter(|c| kept(c) >= 2).count();
            ndcg[i] += dcg(&ordered) / best;
            leaks[i] += ordered
                .iter()
                .take(10)
                .filter(|c| !c.dealbreakers.is_empty())
                .count();
        }
    }
    for (i, label) in ["role only", "local", "BM25F", "fusion", "tie break"]
        .iter()
        .enumerate()
    {
        println!(
            "{label} {split} ({pairs} pairs) kept NDCG@10 {:.4}, conflicts in top ten {}/{}, viable @24 {}/{good}",
            ndcg[i] / data.profiles.len() as f64,
            leaks[i],
            10 * data.profiles.len(),
            found[i]
        );
    }
    Ok(())
}

fn perf(path: &Path) -> Result<()> {
    // Copy the supplied static snapshot, never modify the original or use online accounts.
    let temp = tempfile::tempdir()?;
    let copy = temp.path().join("bench.db");
    fs::copy(path, &copy)?;
    let mut db = Store::open(&copy)?;
    ensure!(
        db.workspace()?.version == 0,
        "Use a clean benchmark snapshot"
    );
    let mut d = Draft {
        text: SAMPLE.into(),
        ..Default::default()
    };
    d.local_review();
    d.step = Step::Confirm;
    d.profile.goals.roles = "Backend Software Engineer, Platform Engineer".into();
    d.profile.goals.level = 4;
    db.save_draft(0, Some(&d))?;
    db.confirm(1, true)?;
    let scope = Scope {
        model: Classifier::Jev,
        profile: 1,
        reviewed_only: false,
    };
    let at = now();
    println!("As of {at}");
    for c in [
        Criteria {
            days: Some(7),
            ..Criteria::suggested()
        },
        Criteria {
            days: Some(7),
            ..Default::default()
        },
        Criteria::default(),
    ] {
        let mut samples = vec![];
        let mut size = 0;
        for _ in 0..25 {
            let start = Instant::now();
            let page = db.matches(&c, scope, at, || false)?.unwrap();
            samples.push(start.elapsed().as_secs_f64() * 1000.);
            size = page.results.total.unwrap();
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "{size} jobs, {} roles, days {:?}  median {:.1} ms, p95 {:.1} ms, max {:.1} ms",
            c.roles.len(),
            c.days,
            samples[12],
            samples[23],
            samples[24]
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(
        args.next()
            .context("Pass the J1 fixtures path and optionally a static catalog snapshot")?,
    );
    let mut pdfs = 0;
    let mut equivalent = 0;
    for entry in fs::read_dir(dir.join("resumes"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "pdf") {
            let pdf = read_file(&path).with_context(|| path.display().to_string())?;
            let text = read_file(&path.with_extension("txt"))?;
            if pdf.split_whitespace().eq(text.split_whitespace()) {
                equivalent += 1;
            }
            pdfs += 1;
        }
    }
    ensure!(pdfs > 0, "No fixture PDFs found");
    println!(
        "Read {pdfs} PDFs. {equivalent} match the text fixtures after splitting on whitespace."
    );
    let data: Data =
        serde_json::from_slice(&fs::read(dir.join("benchmarks/profile-job-personas.json"))?)?;
    measure(&data, "dev")?;
    measure(&data, "judge")?;
    if let Some(path) = args.next() {
        perf(Path::new(&path))?;
    }
    Ok(())
}
