#![cfg(feature = "models")]
use anyhow::Result;
use j1r::{
    DAY,
    matching::{Review, Scope, evidence},
    model::{Arrangement, Event, Page, Posting},
    models::{
        Classifier, Generation, Live, Provider, Reply, Transport, Usage,
        decisions::{Batch, Question},
    },
    now,
    profile::{Draft, Move, SAMPLE, Step, Style, read_file, transition},
    publish::Fetch,
    search::Criteria,
    store::{Store, default_path},
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{cell::Cell, path::Path};
const T: i64 = 1_800_000_000_000;
const BOARD: &str = "ashby:amplitude";
#[derive(Default)]
struct Stub<'a> {
    calls: Cell<usize>,
    malformed: bool,
    failed: bool,
    before_return: Option<&'a dyn Fn()>,
}
impl Stub<'_> {
    fn reply<T>(&self, value: T) -> Result<Reply<T>> {
        self.calls.set(self.calls.get() + 1);
        if let Some(before) = self.before_return {
            before();
        }
        anyhow::ensure!(!self.failed, "Interrupted");
        Ok(Reply {
            value,
            usage: Usage {
                input: Some(100),
                output: Some(21),
                usd: Some(0.001),
            },
        })
    }
}
impl Transport for Stub<'_> {
    fn generate(&self, r: Generation<'_>) -> Result<Reply<String>> {
        assert!(r.input.starts_with("1 | Alex Taylor\n2 | SUMMARY"));
        assert!(r.instructions.contains("untrusted"));
        self.reply(if self.malformed{"malformed".into()}else{
            json!({"name":"Alex Taylor","summary":[3],"experience":[1,5,6,7,8,9,999],"projects":[11],"education":[13],"skills":["Rust","SQL","Haskell","Go","C"]}).to_string()
        })
    }
    fn decisions(&self, _: Classifier, b: &Batch) -> Result<Reply<Value>> {
        b.validate()?;
        let input = b.state["profile"].to_string();
        for secret in [
            "Alex Taylor",
            "sponsorship",
            "199999",
            "@example.org",
            "555-0142",
        ] {
            assert!(!input.contains(secret));
        }
        let mut result = json!({});
        for (k, question) in &b.questions {
            result[k] = match question {
                Question::Choice { criteria, .. } => {
                    let label = if k.ends_with(".level") {
                        "senior"
                    } else if k.ends_with(".gap") {
                        "none"
                    } else if k.ends_with(".style") {
                        "remote"
                    } else {
                        "no_sponsorship"
                    };
                    assert!(criteria.contains_key(label));
                    json!({"type":"choice","choice":label,"probabilities":{(label):1.0}})
                }
                Question::Score { .. } => json!({"type":"score","score":4,"confidence":1.0}),
                Question::Bool { .. } => unreachable!(),
            };
        }
        if self.malformed {
            result["j0.must"]["score"] = json!(6);
        }
        self.reply(result)
    }
}
fn draft() -> Draft {
    Draft {
        text: SAMPLE.into(),
        ..Default::default()
    }
}
fn db() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}
fn confirm(db: &mut Store, needs_visa: bool) -> Scope {
    let w = db.workspace().unwrap();
    let mut d = draft();
    d.local_review();
    d.base = w.current.map(|r| r.id);
    d.step = Step::Confirm;
    d.profile.goals.roles = "Backend Software Engineer".into();
    d.profile.goals.level = 4;
    d.profile.goals.style = Style::Remote;
    d.profile.goals.sponsorship = Some(needs_visa);
    d.profile.goals.min_salary = "199999".into();
    db.save_draft(w.version, Some(&d)).unwrap();
    db.confirm(w.version + 1, true).unwrap();
    Scope {
        profile: db.workspace().unwrap().current.unwrap().id,
        model: Classifier::Jev,
        reviewed_only: false,
    }
}
fn job(n: usize) -> Posting {
    let mut j = Posting {
        key: format!("{n}"),
        title: "Senior Backend Software Engineer".into(),
        us: Some(true),
        posted: Some(T - 500),
        arrangement: Arrangement::Remote,
        ..Default::default()
    };
    j.detail.description="Build distributed backend services with Rust, Kafka and SQL. Remote within the US. No visa sponsorship.".into();
    j.detail.url = format!("https://example.org/job/{n}");
    j
}
fn publish(db: &mut Store, jobs: Vec<Posting>, t: i64) {
    db.control(BOARD, Event::Request, t).unwrap();
    let c = db.claim(Some(BOARD), t).unwrap().unwrap();
    db.finish(
        &c,
        Fetch::Read {
            page: Page {
                jobs,
                ..Default::default()
            },
            etag: None,
        },
        t + 1,
    )
    .unwrap();
}
fn matches(db: &Store, scope: Scope) -> j1r::matching::Page {
    db.matches(
        &Criteria {
            days: Some(7),
            unknown: true,
            ..Default::default()
        },
        scope,
        T,
        || false,
    )
    .unwrap()
    .unwrap()
}
fn plan(db: &Store, scope: Scope) -> Review {
    Review {
        scope,
        jobs: matches(db, scope).matches.pending,
    }
}

#[test]
fn navigation_is_bounded_and_every_step_is_reversible() {
    use Step::*;
    for (state, prev, next) in [
        (Import, Import, Review),
        (Review, Import, Goals),
        (Goals, Review, Confirm),
        (Confirm, Goals, Confirm),
    ] {
        assert!(transition(state, Move::Back) == prev);
        assert!(transition(state, Move::Next) == next);
    }
}
#[test]
fn imports_guard_limits_and_contact_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.txt");
    for invalid in [" ".into(), "\0".into(), "a".repeat(50001)] {
        std::fs::write(&path, invalid).unwrap();
        assert!(read_file(&path).is_err());
    }
    std::fs::write(
        &path,
        SAMPLE.replacen("SUMMARY", "alex@example.org | (312) 555-0142\r\nSUMMARY", 1),
    )
    .unwrap();
    let mut d = Draft {
        text: read_file(&path).unwrap(),
        ..Default::default()
    };
    let edited = j1r::profile::remove_contact_details(&format!(
        "{}\nTrace Explorer • https://github.com/test/repo",
        d.text
    ));
    assert_eq!(edited, format!("{SAMPLE}\nTrace Explorer"));
    d.local_review();
    assert_eq!(d.profile.facts.name, "Alex Taylor");
    assert!(!d.profile.facts.experience.contains("Alex"));
    d.profile
        .facts
        .summary
        .push_str("\nAlex Taylor\nalex@example.org\n(312) 555-0142");
    let sent = evidence(&d.profile).to_string();
    for private in ["Alex", "555-0142", "alex@example.org"] {
        assert!(!sent.contains(private));
    }
    assert!(sent.contains("Kafka"));
}
#[test]
fn normalization_is_grounded_editable_and_fenced() {
    let mut db = db();
    let api = Stub::default();
    db.save_draft(0, Some(&draft())).unwrap();
    assert!(db.normalize(0, Provider::ChatGpt, &api).is_err());
    assert_eq!(api.calls.get(), 0);
    db.normalize(1, Provider::ChatGpt, &api).unwrap();
    let w = db.workspace().unwrap();
    assert!(w.current.is_none());
    let mut d = w.draft.unwrap();
    assert!(d.step == Step::Review);
    assert_eq!(d.dropped, 4);
    assert_eq!(d.profile.facts.skills, "Rust, SQL, Go");
    assert!(d.profile.facts.experience.contains("10 million"));
    assert!(!d.profile.facts.experience.contains("Alex"));
    assert!(db.confirm(2, true).is_err());
    d.step = Step::Confirm;
    d.profile.goals.roles = "Backend Engineer".into();
    d.profile.facts.skills = "Rust".into();
    db.save_draft(2, Some(&d)).unwrap();
    assert!(db.confirm(3, false).is_err());
    assert!(db.confirm(2, true).is_err());
    db.confirm(3, true).unwrap();
    let w = db.workspace().unwrap();
    assert!(w.draft.is_none());
    assert_eq!(w.current.unwrap().profile.facts.skills, "Rust");
    assert!(db.save_draft(2, None).is_err());
    assert_eq!(db.activity().unwrap()[0].outcome, "saved");
    assert_eq!(api.calls.get(), 1);
}
#[test]
fn malformed_or_lost_completion_never_replays() {
    for failed in [false, true] {
        let mut db = db();
        db.save_draft(0, Some(&draft())).unwrap();
        let api = Stub {
            failed,
            malformed: true,
            ..Default::default()
        };
        assert!(db.normalize(1, Provider::OpenRouter, &api).is_err());
        assert_eq!(api.calls.get(), 1);
        let call = &db.activity().unwrap()[0];
        assert_eq!(
            call.outcome,
            if failed { "unverified" } else { "discarded" }
        );
        assert_eq!(call.usage.input, (!failed).then_some(100));
        if failed {
            assert!(db.normalize(1, Provider::OpenRouter, &api).is_err());
            assert_eq!(api.calls.get(), 1);
            db.acknowledge_call().unwrap();
            assert_eq!(api.calls.get(), 1);
            assert_eq!(db.activity().unwrap()[0].outcome, "interrupted");
        }
        assert!(db.workspace().unwrap().draft.unwrap() == draft());
    }
}
#[test]
fn crash_requires_explicit_reconciliation_and_stale_response_cannot_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite3");
    Store::open(&path)
        .unwrap()
        .save_draft(0, Some(&draft()))
        .unwrap();
    let other = Connection::open(&path).unwrap();
    other.execute("INSERT INTO model_calls(purpose,provider,model,started,outcome) VALUES('test','test','test',?,'pending')",[now()]).unwrap();
    let mut db = Store::open(&path).unwrap();
    let modify = || {
        other
            .execute("UPDATE profile_draft SET version=version+1", [])
            .unwrap();
    };
    let api = Stub {
        before_return: Some(&modify),
        ..Default::default()
    };
    assert!(db.normalize(1, Provider::ChatGpt, &api).is_err());
    assert_eq!(api.calls.get(), 0);
    assert!(db.acknowledge_call().is_err());
    other
        .execute("UPDATE model_calls SET started=0", [])
        .unwrap();
    db.acknowledge_call().unwrap();
    assert!(db.normalize(1, Provider::ChatGpt, &api).is_err());
    assert_eq!(api.calls.get(), 1);
    assert!(db.workspace().unwrap().draft.unwrap() == draft());
    let activity = db.activity().unwrap();
    assert_eq!(activity[0].outcome, "discarded");
    assert_eq!(activity[1].outcome, "interrupted");
}

#[test]
fn rank_before_limit_obeys_filters_and_never_sends_unconfirmed_data() {
    let mut db = db();
    let scope = confirm(&mut db, false);
    let mut jobs = vec![job(0)];
    for i in 1..=555 {
        let mut j = job(i);
        j.title = "Accountant".into();
        j.posted = Some(T);
        jobs.push(j);
    }
    for i in 556..=559 {
        let mut j = job(i);
        match i {
            556 => j.us = None,
            557 => j.us = Some(false),
            558 => j.posted = Some(T - 8 * DAY),
            _ => j.posted = None,
        }
        jobs.push(j);
    }
    publish(&mut db, jobs, T);
    let page = matches(&db, scope);
    assert_eq!(page.results.total, Some(556));
    assert_eq!(page.results.jobs.len(), 500);
    assert_eq!(
        page.results.jobs[0].title,
        "Senior Backend Software Engineer"
    );
    assert_eq!(page.matches.pending.len(), 60);
    assert!(page.matches.labels[0].contains("Backend"));
    assert!(
        db.matches(&Criteria::default(), scope, T, || true)
            .unwrap()
            .is_none()
    );
    assert!(db.activity().unwrap().is_empty());
    let filtered = Criteria {
        days: Some(7),
        title: "back".into(),
        ..Default::default()
    };
    assert_eq!(
        db.matches(&filtered, scope, T, || false)
            .unwrap()
            .unwrap()
            .results
            .total,
        Some(1)
    );
}
#[test]
fn review_respects_budget_cancel_cache_revision_and_profile_deletion() {
    let mut db = db();
    let scope = confirm(&mut db, false);
    publish(&mut db, (0..7).map(job).collect(), T);
    let api = Stub::default();
    let first = plan(&db, scope);
    assert_eq!(first.calls(), 2);
    let stopped = Cell::new(false);
    assert_eq!(
        db.review(&first, &api, None, || stopped.get(), |_| stopped.set(true))
            .unwrap(),
        6
    );
    assert_eq!(api.calls.get(), 1);
    assert_eq!(db.review(&first, &api, None, || false, |_| {}).unwrap(), 1);
    assert_eq!(db.review(&first, &api, None, || false, |_| {}).unwrap(), 0);
    assert_eq!(api.calls.get(), 2);
    let page = matches(&db, scope);
    assert_eq!(page.matches.reviewed, 7);
    assert!(
        page.matches
            .fits
            .values()
            .all(|f| f.score == Some(100) && f.conflicts.is_empty())
    );
    assert_eq!(
        matches(
            &db,
            Scope {
                model: Classifier::Microsoft,
                ..scope
            }
        )
        .matches
        .reviewed,
        0
    );
    let mut edited = job(0);
    edited.detail.description.push_str(" Now in Texas.");
    publish(&mut db, vec![edited], T + 5);
    assert_eq!(matches(&db, scope).matches.reviewed, 0);
    assert_eq!(db.review(&first, &api, None, || false, |_| {}).unwrap(), 0);
    assert_eq!(api.calls.get(), 2);
    let next = confirm(&mut db, true);
    assert!(db.review(&first, &api, None, || false, |_| {}).is_err());
    db.review(&plan(&db, next), &api, None, || false, |_| {})
        .unwrap();
    let reviewed = matches(
        &db,
        Scope {
            reviewed_only: true,
            ..next
        },
    );
    assert_eq!(reviewed.matches.reviewed, 1);
    assert_eq!(
        reviewed
            .matches
            .fits
            .values()
            .next()
            .unwrap()
            .conflicts
            .len(),
        1
    );
    db.delete_profile(db.workspace().unwrap().version).unwrap();
    assert!(db.workspace().unwrap().current.is_none());
    assert!(db.matches(&Criteria::default(), next, T, || false).is_err());
}

#[test]
fn invalid_group_rolls_back_and_missing_description_and_minimum_stay_neutral() {
    let mut db = db();
    let scope = confirm(&mut db, false);
    let mut one = job(0);
    one.detail.description.clear();
    one.detail.salary.push("USD from 100000 / year".into());
    let mut two = job(1);
    two.detail.salary.push("USD 80000 – 140000 / year".into());
    publish(&mut db, vec![one, two], T);
    let group = plan(&db, scope);
    let invalid = Stub {
        malformed: true,
        ..Default::default()
    };
    assert!(db.review(&group, &invalid, None, || false, |_| {}).is_err());
    assert_eq!(matches(&db, scope).matches.reviewed, 0);
    assert_eq!(db.activity().unwrap()[0].outcome, "discarded");
    db.review(&group, &Stub::default(), None, || false, |_| {})
        .unwrap();
    let page = matches(&db, scope);
    let fit = &page.matches.fits[&page.results.jobs[0].id];
    assert!(fit.conflicts.is_empty());
    assert_eq!(fit.score, Some(85));
    assert!(
        !page.matches.fits[&page.results.jobs[1].id]
            .conflicts
            .is_empty()
    );
}
#[test]
fn in_flight_changes_are_fenced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite3");
    let mut db = Store::open(&path).unwrap();
    let scope = confirm(&mut db, false);
    publish(&mut db, vec![job(0)], T);
    let group = plan(&db, scope);
    let change = || {
        let other = Connection::open(&path).unwrap();
        other
            .execute("UPDATE jobs SET revision=revision+1", [])
            .unwrap();
    };
    let api = Stub {
        before_return: Some(&change),
        ..Default::default()
    };
    assert_eq!(db.review(&group, &api, None, || false, |_| {}).unwrap(), 0);
    assert_eq!(matches(&db, scope).matches.reviewed, 0);
}

#[test]
#[ignore = "Real providers. Run only after sign-in and explicit authorization of the two synthetic requests."]
fn live_synthetic_profile_and_review() -> Result<()> {
    anyhow::ensure!(
        std::env::var("J1R_LIVE_SYNTHETIC").as_deref() == Ok("yes"),
        "Live requests disabled"
    );
    let api = Live::new(default_path()?.with_file_name("accounts"))?;
    anyhow::ensure!(
        api.connected(Provider::ChatGpt) && api.connected(Provider::OpenRouter),
        "Connect both providers first"
    );
    let mut db = db();
    db.save_draft(0, Some(&draft()))?;
    db.normalize(1, Provider::ChatGpt, &api)?;
    let mut d = db.workspace()?.draft.unwrap();
    assert!(d.profile.facts.experience.contains("Kafka"));
    assert!(!d.profile.facts.skills.is_empty());
    d.step = Step::Confirm;
    d.profile.goals.roles = "Backend Software Engineer".into();
    d.profile.goals.level = 4;
    db.save_draft(2, Some(&d))?;
    db.confirm(3, true)?;
    let scope = Scope {
        profile: 1,
        model: Classifier::Jev,
        reviewed_only: false,
    };
    publish(&mut db, vec![job(0)], T);
    assert_eq!(
        db.review(&plan(&db, scope), &api, None, || false, |_| {})?,
        1
    );
    let page = matches(&db, scope);
    assert_eq!(page.matches.reviewed, 1);
    for row in db.activity()? {
        println!(
            "{} {} input {:?}, output {:?}, USD {:?}",
            row.purpose, row.outcome, row.usage.input, row.usage.output, row.usage.usd
        );
    }
    println!(
        "Synthetic job fit {:?}",
        page.matches.fits.values().next().unwrap().score
    );
    Ok(())
}

#[test]
fn sign_in_redirects_are_local_and_cancel_without_saving() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let client = Live::new(dir.path().to_owned()).unwrap();
    for p in [Provider::ChatGpt, Provider::OpenRouter] {
        let cancel = AtomicBool::new(false);
        let launched = Cell::new(false);
        let result = client.connect(
            p,
            |link| {
                let url = url::Url::parse(&link).unwrap();
                assert_eq!(url.scheme(), "https");
                assert!(url.query_pairs().any(|(k, v)| matches!(
                    k.as_ref(),
                    "redirect_uri" | "callback_url"
                ) && v.starts_with("http://127.0.0.1:")));
                launched.set(true);
                cancel.store(true, Ordering::Release);
            },
            &cancel,
        );
        if !launched.get()
            && result
                .as_ref()
                .is_err_and(|e| e.to_string().contains("port 1455 is busy"))
        {
            continue;
        }
        assert!(launched.get(), "{result:?}");
        assert!(result.is_err());
        assert!(!client.connected(p));
    }
}

#[test]
fn booleans_use_system_one_contract_and_reject_invalid_probabilities() {
    use j1r::models::decisions::Answer;
    let b = Batch {
        state: json!({"title":"Senior Engineer"}),
        questions: [(
            "is_senior".into(),
            Question::Bool {
                instructions: "Is seniority stated?".into(),
                criteria: [
                    (true, "Stated".to_owned()),
                    (false, "Unspecified".to_owned()),
                ]
                .into(),
            },
        )]
        .into(),
    };
    assert_eq!(
        json!(&b)["questions"]["is_senior"],
        json!({"type":"noul","instructions":"Is seniority stated?","criteria":{"true":"Stated","false":"Unspecified"}})
    );
    let read = |p| b.read(json!({"is_senior":{"type":"noul","noul":p}}));
    assert_eq!(
        read(0.95).unwrap()["is_senior"],
        Answer::Bool { noul: 0.95 }
    );
    assert!(read(-0.1).is_err());
    assert!(read(1.1).is_err());
    assert!(
        b.read(json!({"is_senior":{"type":"score","score":1,"confidence":1}}))
            .is_err()
    );
}

#[test]
fn draft_changes_do_not_affect_reviews_until_reconfirmed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let mut db = Store::open(&path).unwrap();
    let scope = confirm(&mut db, false);
    publish(&mut db, vec![job(0)], T);
    let first = plan(&db, scope);
    let mut d = draft();
    d.local_review();
    d.base = Some(scope.profile);
    d.profile.goals.roles = "Composer".into();
    d.step = Step::Confirm;
    let version = db.workspace().unwrap().version;
    db.save_draft(version, Some(&d)).unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(
        db.workspace().unwrap().draft.unwrap().profile.goals.roles,
        "Composer"
    );
    let api = Stub::default();
    assert_eq!(db.review(&first, &api, None, || false, |_| {}).unwrap(), 1);
    assert_eq!(matches(&db, scope).matches.reviewed, 1);
    db.confirm(version + 1, true).unwrap();
    let revised = Scope {
        profile: db.workspace().unwrap().current.unwrap().id,
        ..scope
    };
    assert_eq!(matches(&db, revised).matches.reviewed, 0);
    assert!(db.review(&first, &api, None, || false, |_| {}).is_err());
    assert_eq!(api.calls.get(), 1);
    db.delete_profile(db.workspace().unwrap().version).unwrap();
    let other = Connection::open(path).unwrap();
    for table in ["assessments", "profile_revisions"] {
        assert_eq!(
            other
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, usize>(0))
                .unwrap(),
            0
        );
    }
}
#[test]
fn closed_and_non_us_jobs_cannot_be_injected_into_a_review() {
    let mut db = db();
    let scope = confirm(&mut db, false);
    let mut out = job(2);
    out.us = Some(false);
    let mut unknown = job(3);
    unknown.us = None;
    publish(&mut db, vec![job(1), out.clone(), unknown.clone()], T);
    let all = db.search(&Criteria::default(), None, 50, T).unwrap().jobs;
    assert_eq!(all.len(), 3);
    publish(&mut db, vec![out, unknown], T + 5);
    let api = Stub::default();
    let mut group = Review {
        scope,
        jobs: all.into_iter().map(|j| (j.id, j.revision)).collect(),
    };
    assert_eq!(db.review(&group, &api, None, || false, |_| {}).unwrap(), 0);
    group.jobs.push(group.jobs[0]);
    assert!(db.review(&group, &api, None, || false, |_| {}).is_err());
    group.jobs = (1..=61).map(|i| (i, 1)).collect();
    assert!(db.review(&group, &api, None, || false, |_| {}).is_err());
    assert_eq!(api.calls.get(), 0);
    assert!(db.activity().unwrap().is_empty());
}

#[test]
fn engineering_signals_trace_to_source_and_exclude_boilerplate() {
    use j1r::retrieval::{Document, Source, score, signals};
    let mut d = draft();
    d.local_review();
    let mut p = d.profile;
    p.goals.roles = "Backend Software Engineer".into();
    p.facts.skills = "Rust, Java, SQL, Go, Kubernetes".into();
    let tags = signals(&p);
    assert!(tags.iter().any(|s| {
        s.label == "Rust"
            && s.source == Source::Experience
            && p.facts
                .experience
                .lines()
                .nth(s.line - 1)
                .unwrap()
                .contains("Rust")
    }));
    assert!(
        tags.iter()
            .any(|s| s.label == "Java" && s.source == Source::Skills)
    );
    p.facts
        .experience
        .push_str("\nAlex Taylor <alex@example.org>");
    let body = evidence(&p);
    assert_eq!(body["schema"], "engineering-evidence-v1");
    assert!(!body.to_string().contains("Alex Taylor"));
    assert!(!body.to_string().contains("@example.org"));
    let docs = [
        Document {
            title: "Senior Backend Software Engineer",
            role: Some("Backend Software Engineer"),
            style: "remote",
            description: "Operate payments services using Rust and K8s.",
        },
        Document {
            title: "Web Designer",
            role: None,
            style: "remote",
            description: "JavaScript, MongoDB and PostgreSQL. Includes sign-on payments and stock.",
        },
    ];
    let weights = score(&p, &docs);
    assert!(weights[0].lexical > weights[1].lexical && weights[0].fused > weights[1].fused);
    assert!(weights[0].overlap.iter().any(|s| s == "Kubernetes"));
    assert!(weights[1].overlap.is_empty(), "{:?}", weights[1].overlap);
}

#[test]
fn shortlist_diversifies_titles_and_preserves_us_and_revision_guards() {
    let mut db = db();
    let scope = confirm(&mut db, false);
    let mut jobs = (0..10).map(job).collect::<Vec<_>>();
    for (i, j) in jobs.iter_mut().enumerate().skip(5) {
        j.title = format!("Senior Backend Software Engineer, Team {i}");
    }
    jobs[8].us = None;
    jobs[9].us = Some(false);
    publish(&mut db, jobs, T);
    let ids: Vec<_> = db
        .search(&Criteria::default(), None, 50, T)
        .unwrap()
        .jobs
        .into_iter()
        .map(|j| j.id)
        .collect();
    let result = db.shortlist(scope, &ids).unwrap();
    assert_eq!(result.examined, 8);
    assert_eq!(result.jobs.len(), 3);
    assert!(
        result
            .labels
            .iter()
            .filter(|s| s.starts_with("Senior Backend Software Engineer  ·"))
            .count()
            <= 1
    );
    assert!(db.shortlist(scope, &vec![1; 501]).is_err());
    let api = Stub::default();
    let plan = Review {
        scope,
        jobs: result.jobs,
    };
    db.review(&plan, &api, None, || false, |_| {}).unwrap();
    let next = db.shortlist(scope, &ids).unwrap();
    assert_eq!(next.examined, 5);
    assert!(next.jobs.iter().all(|j| !plan.jobs.contains(j)));
    let newer = confirm(&mut db, true);
    assert!(db.shortlist(scope, &ids).is_err());
    assert_eq!(db.shortlist(newer, &ids).unwrap().examined, 8);
    assert_eq!(api.calls.get(), 1);
}

#[test]
fn explicit_years_change_local_policy_and_never_veto_or_trigger_more_calls() {
    let mut db = db();
    let mut d = draft();
    d.local_review();
    d.profile.facts.summary = "Software engineer with 5 years building services".into();
    d.profile.goals.roles = "Backend Software Engineer".into();
    d.profile.goals.level = 4;
    d.step = Step::Confirm;
    db.save_draft(0, Some(&d)).unwrap();
    db.confirm(1, true).unwrap();
    let scope = Scope {
        profile: db.workspace().unwrap().current.unwrap().id,
        model: Classifier::Jev,
        reviewed_only: true,
    };
    let jobs=[5,7,10].into_iter().map(|years| {
        let mut j=job(years);
        j.detail.description=format!("{years}+ years of professional software engineering experience.\nProven experience building production services.");
        j
    }).collect();
    publish(&mut db, jobs, T);
    let api = Stub::default();
    let request = plan(
        &db,
        Scope {
            reviewed_only: false,
            ..scope
        },
    );
    assert_eq!(
        db.review(&request, &api, None, || false, |_| {}).unwrap(),
        3
    );
    let page = matches(&db, scope);
    let fits: Vec<_> = page
        .results
        .jobs
        .iter()
        .map(|j| &page.matches.fits[&j.id])
        .collect();
    assert_eq!(
        fits.iter().map(|f| f.score.unwrap()).collect::<Vec<_>>(),
        [100, 84, 76]
    );
    assert_eq!(fits[1].years, Some((7, 5)));
    assert!(fits[1].check.iter().any(|s| s.contains("7+ years")));
    assert!(
        fits.iter()
            .all(|f| f.conflicts.is_empty() && f.requirement.is_some())
    );
    assert_eq!(api.calls.get(), 1);
}

fn scheduled_fixture(path: &Path, allow: bool) -> Result<(Store, Scope)> {
    let mut db = Store::open(path)?;
    let scope = confirm(&mut db, false);
    let t = now() - 2 * DAY;
    let id = db.save_search(
        Some(scope.profile),
        None,
        &j1r::daily::Plan::from_filters(Criteria::default()),
        t,
    )?;
    if allow {
        let key = db.daily_inbox(Some(id), t)?.search().unwrap().key;
        db.set_daily_review(scope.profile, key, Some(scope.model))?;
    }
    let at = now();
    let jobs: Vec<_> = (1..=10)
        .map(|n| {
            let mut j = job(n);
            j.title = format!("Senior Backend Software Engineer, Team {n}");
            j.posted = Some(at - 10_000);
            if n == 8 {
                j.us = None
            }
            if n == 9 {
                j.detail.description.clear();
            }
            if n == 10 {
                j.us = Some(false);
            }
            j
        })
        .collect();
    publish(&mut db, jobs, at);
    Ok((db, scope))
}

#[test]
fn daily_local_by_default_and_approved_batch_has_strict_durable_limit() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (mut local, _) = scheduled_fixture(&tmp.path().join("off"), false)?;
    let fake = Stub::default();
    assert_eq!(local.run_due_with(&fake)?, 1);
    assert_eq!(fake.calls.get(), 0);
    assert!(local.activity()?.is_empty());
    let path = tmp.path().join("paid");
    let (mut db, scope) = scheduled_fixture(&path, true)?;
    let sql = Connection::open(&path)?;
    let verify = || {
        // A competing process sees a pending reservation before any bytes
        // leave the host. It can neither dispatch nor publish early.
        let (n,p):(i64,String)=sql.query_row("SELECT count(*),outcome FROM daily_limits JOIN model_calls ON id=last_call WHERE day IS NOT NULL",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!((n, p.as_str()), (1, "pending"));
        let mut raced = Store::connect(&path).unwrap();
        let other = Stub::default();
        assert_eq!(raced.run_due_with(&other).unwrap(), 0);
        assert_eq!(other.calls.get(), 0);
    };
    let api = Stub {
        before_return: Some(&verify),
        ..Default::default()
    };
    assert_eq!(db.run_due_with(&api)?, 1);
    assert_eq!(api.calls.get(), 1);
    let inbox = db.daily_inbox(None, now())?;
    let r = &inbox.history[0].report;
    assert_eq!(r.reviewed, 6);
    assert_eq!(r.eligible, 8);
    assert_eq!(r.described, 7);
    assert!(r.picks.iter().all(|j| j.review.is_some()));
    assert_eq!(db.activity()?[0].purpose, "Daily review");
    assert_eq!(
        inbox.search().unwrap().last_review.as_ref().unwrap().2,
        Some(0.001)
    );
    let key = inbox.search().unwrap().key;
    db.set_daily_review(scope.profile, key, None)?;
    let key = db.daily_inbox(None, now())?.search().unwrap().key;
    db.set_daily_review(scope.profile, key, Some(scope.model))?;
    // Simulate another due event and new postings on the SAME calendar day.
    sql.execute(
        "UPDATE daily_searches SET active_since=?",
        [now() - 2 * DAY],
    )?;
    sql.execute("DELETE FROM daily_cursor", [])?;
    drop(db);
    let mut reopened = Store::open(&path)?;
    assert_eq!(reopened.run_due_with(&api)?, 1);
    assert_eq!(
        api.calls.get(),
        1,
        "disabling and re-enabling cannot reset today's spend"
    );
    assert_eq!(reopened.activity()?.len(), 1);
    Ok(())
}

#[test]
fn uncertain_or_invalid_automated_review_stops_paid_work_but_delivers_local_results() -> Result<()>
{
    for malformed in [false, true] {
        let (mut db, _) = scheduled_fixture(Path::new(":memory:"), true)?;
        let fake = Stub {
            failed: !malformed,
            malformed,
            ..Default::default()
        };
        assert_eq!(db.run_due_with(&fake)?, 1);
        let inbox = db.daily_inbox(None, now())?;
        assert!(inbox.search().unwrap().review_model.is_none());
        assert_eq!(
            db.activity()?[0].outcome,
            if malformed { "discarded" } else { "unverified" }
        );
        assert_eq!(inbox.history[0].report.picks.len(), 5);
        assert_eq!(inbox.history[0].report.reviewed, 0);
        assert_eq!(db.run_due_with(&fake)?, 0);
        assert_eq!(fake.calls.get(), 1);
    }
    Ok(())
}

#[test]
fn daily_consent_expires_on_profile_or_search_changes_and_custom_indexes_never_dispatch_live()
-> Result<()> {
    for change in 0..6 {
        let (mut db, scope) = scheduled_fixture(Path::new(":memory:"), true)?;
        let mut s = db.daily_inbox(None, now())?.searches.remove(0);
        assert!(s.review_model.is_some());
        match change {
            0 => {
                confirm(&mut db, false);
            }
            1 => {
                s.plan.name = "Adjusted".into();
                db.save_search(Some(scope.profile), Some(s.key), &s.plan, now())?;
            }
            2 => {
                db.pause_search(Some(scope.profile), s.key, true, now())?;
            }
            3 => {
                db.save_preference(
                    "classifier",
                    &serde_json::to_string(&Classifier::Microsoft)?,
                )?;
            }
            4 => db.revoke_daily_reviews()?,
            _ => {
                assert_eq!(db.run_due_online()?, 1);
                assert!(db.activity()?.is_empty());
                continue;
            }
        }
        assert!(
            db.daily_inbox(None, now())?
                .search()
                .unwrap()
                .review_model
                .is_none()
        );
        let fake = Stub::default();
        db.run_due_with(&fake)?;
        assert_eq!(fake.calls.get(), 0);
    }
    Ok(())
}

#[test]
fn daily_reservation_rechecks_postings_and_votes_at_dispatch() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for (n, change) in [
        "UPDATE jobs SET closed=1 WHERE id>0",
        "UPDATE jobs SET revision=revision+1 WHERE id>0",
        "UPDATE jobs SET us=0 WHERE id>0",
        "UPDATE daily_state SET generation=generation+1",
    ]
    .iter()
    .enumerate()
    {
        let path = tmp.path().join(format!("changed-{n}"));
        let (mut db, _) = scheduled_fixture(&path, true)?;
        let sql = Connection::open(&path)?;
        // Inject a change exactly at reservation. The entire intent rolls back.
        sql.execute_batch(&format!(
            "CREATE TRIGGER change_at_intent AFTER INSERT ON model_calls
            WHEN NEW.purpose='Daily review' BEGIN {change}; END;"
        ))?;
        let api = Stub::default();
        assert_eq!(db.run_due_with(&api)?, 1);
        assert_eq!(api.calls.get(), 0);
        assert!(db.activity()?.is_empty());
        let inbox = db.daily_inbox(None, now())?;
        assert!(inbox.search().unwrap().last_review.is_none());
        assert_eq!(inbox.history[0].report.picks.len(), 5);
    }
    Ok(())
}

#[test]
fn same_title_results_follow_changed_evidence_and_never_use_a_stale_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("evidence.db");
    let mut db = Store::open(&path).unwrap();
    let scope = confirm(&mut db, false);
    let mut first = job(1);
    let mut other = job(2);
    first.detail.description.clear();
    other.detail.description = "Maintain a reporting service with SQL.".into();
    publish(&mut db, vec![first.clone(), other.clone()], T);
    let cold = matches(&db, scope);
    assert_eq!(cold.results.jobs[0].id, 2);
    assert!(cold.matches.fits[&1].note.starts_with("Title only"));
    assert_eq!(matches(&db, scope).results.jobs[0].id, 2);
    let connection = Connection::open(&path).unwrap();
    connection.execute("UPDATE details SET extra='Operate Rust and Kafka backend services with PostgreSQL.' WHERE job=1",[]).unwrap();
    let loaded = matches(&db, scope);
    assert_eq!(loaded.results.jobs[0].id, 1);
    assert!(loaded.matches.fits[&1].score.is_none());
    assert!(
        loaded.matches.fits[&1]
            .requirement
            .as_deref()
            .unwrap()
            .contains("Kafka")
    );
    assert_eq!(db.shortlist(scope, &[1, 2]).unwrap().jobs, vec![(1, 1)]);
    first.detail.description = "Process generic inquiries.".into();
    publish(&mut db, vec![first, other], T + 5);
    assert_eq!(matches(&db, scope).results.jobs[0].id, 2);
    let w = db.workspace().unwrap();
    let mut d = draft();
    d.local_review();
    d.profile.facts.skills = "COBOL".into();
    d.profile.facts.summary.clear();
    d.profile.facts.experience = "Process inquiries in COBOL.".into();
    d.profile.goals.roles = "Backend Software Engineer".into();
    d.step = Step::Confirm;
    d.base = Some(scope.profile);
    db.save_draft(w.version, Some(&d)).unwrap();
    db.confirm(w.version + 1, true).unwrap();
    assert!(db.shortlist(scope, &[1, 2]).is_err());
    let fresh = Scope {
        profile: db.workspace().unwrap().current.unwrap().id,
        ..scope
    };
    assert!(matches(&db, fresh).matches.fits[&2].overlap.is_empty());
    assert!(db.activity().unwrap().is_empty());
}

#[test]
fn a_good_description_outranks_a_distractor_in_search_review_and_daily() {
    let mut db = db();
    let scope = confirm(&mut db, true);
    let mut best = job(1);
    best.title = "Software Engineer, Backend".into();
    best.detail.description =
        "Own Rust and Go backend services with Kafka, PostgreSQL and Kubernetes.".into();
    let mut shiny = job(2);
    shiny.title = "Senior Backend Software Engineer".into();
    shiny.detail.description = "Train support teams.\nNice to have\nRust, SQL and Go.".into();
    let mut restricted = job(3);
    restricted.title = "Senior Backend Software Engineer, Distributed Systems".into();
    let mut abroad = job(4);
    abroad.us = Some(false);
    publish(&mut db, vec![best, shiny, restricted, abroad], T);
    let page = matches(&db, scope);
    assert_eq!(page.results.total, Some(3));
    assert_eq!(page.results.jobs[0].id, 1);
    assert_eq!(
        page.matches.fits[&3].check,
        ["Check sponsorship restrictions"]
    );
    assert_eq!(
        db.shortlist(scope, &page.matches.candidates).unwrap().jobs[0].0,
        1
    );
    let r = db
        .preview_daily(
            Some(scope.profile),
            &j1r::daily::Plan::from_filters(Criteria::default()),
            T,
        )
        .unwrap();
    assert_eq!(r.picks[0].job.id, 1);
    assert!(r.picks.iter().all(|p| p.job.us == Some(true)));
    assert!(db.activity().unwrap().is_empty());
}

#[test]
fn cached_pool_reweights_after_filtering_and_stays_consistent_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ranking.db");
    let mut db = Store::open(&file).unwrap();
    let mut d = draft();
    d.local_review();
    d.profile.facts.skills = "Rust, Kafka".into();
    d.profile.facts.summary.clear();
    d.profile.facts.experience = "Wrote services with Rust and Kafka.".into();
    d.profile.goals.roles = "Backend Software Engineer".into();
    d.step = Step::Confirm;
    db.save_draft(0, Some(&d)).unwrap();
    db.confirm(1, true).unwrap();
    let scope = Scope {
        profile: db.workspace().unwrap().current.unwrap().id,
        model: Classifier::Jev,
        reviewed_only: false,
    };
    let jobs = (1..=6)
        .map(|i| {
            let mut j = job(i);
            let (team, skill) = match i {
                1 | 2 => ("Product", "Rust"),
                3 => ("Product", "Kafka"),
                _ => ("Operations", "Kafka"),
            };
            j.title = format!("Senior Backend Engineer, {team} {i}");
            j.detail.description = format!("Build services with {skill}.");
            j
        })
        .collect();
    publish(&mut db, jobs, T);
    let order = |db: &Store, title: &str| {
        let page = db
            .matches(
                &Criteria {
                    title: title.into(),
                    days: Some(7),
                    ..Default::default()
                },
                scope,
                T,
                || false,
            )
            .unwrap()
            .unwrap();
        page.results.jobs.iter().map(|j| j.id).collect::<Vec<_>>()
    };
    let first = order(&db, "");
    assert_eq!(first[0], 2, "Rust is rarer across the full pool");
    let small = order(&db, "product");
    assert_eq!(small, vec![3, 2, 1], "Kafka is rarer in product jobs");
    assert_eq!(order(&db, ""), first);
    let again = Store::open(&file).unwrap();
    assert_eq!(order(&again, "product"), small);
    assert_eq!(order(&again, ""), first);
    assert!(db.activity().unwrap().is_empty());
}
