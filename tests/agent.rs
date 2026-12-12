#![cfg(feature = "models")]
use anyhow::{Result, bail};
use j1r::agent::Sandbox;
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

fn sandbox() -> Sandbox {
    Sandbox::with_app(env!("CARGO_BIN_EXE_j1r").into())
}
fn run(code: &str) -> Result<Value> {
    sandbox().execute(
        code,
        &AtomicBool::new(false),
        // Include the cold launch of a freshly linked debug binary. The host
        // still enforces the five-second production cap. Timing is tested separately.
        Instant::now() + Duration::from_secs(5),
        |_, _| bail!("Denied"),
    )
}
#[test]
fn program_joins_two_reads_and_returns_only_selected_evidence() -> Result<()> {
    let mut calls = Vec::new();
    let value=sandbox().execute(r#"
        const {jobs} = await index.search({days:3,remote:true});
        const ids = jobs.filter(j=>j.title.includes('Backend')).map(j=>j.id);
        const {jobs:details} = index.details({ids});
        return details.filter(d=>d.text.includes('Kafka')).map(d=>d.id);
    "#,&AtomicBool::new(false),Instant::now()+Duration::from_secs(3),|name,args| {
        calls.push(name.to_owned());
        match name {
            "search_jobs"=>{assert_eq!(args,json!({"days":3,"remote":true}));
                Ok(json!({"jobs":[{"id":10,"title":"Senior Backend"},{"id":22,"title":"Backend"},{"id":98,"title":"Frontend"}]}))},
            "job_details"=>{assert_eq!(args,json!({"ids":[10,22]}));
                Ok(json!({"jobs":[{"id":10,"text":"Kafka platform"},{"id":22,"text":"Redis work"}]}))},
            _=>bail!("Unexpected call")
        }
    })?;
    assert_eq!(calls, ["search_jobs", "job_details"]);
    assert_eq!(value, json!([10]));
    Ok(())
}

#[test]
fn javascript_cannot_see_host_facilities_or_a_previous_program() -> Result<()> {
    let value = run(
        "globalThis.a=123;return [typeof process,typeof require,typeof fetch,typeof std,typeof os,typeof Deno,typeof WebSocket,Object.keys(index).sort()];",
    )?;
    assert_eq!(
        value,
        json!([
            "undefined",
            "undefined",
            "undefined",
            "undefined",
            "undefined",
            "undefined",
            "undefined",
            ["catalog", "details", "search"]
        ])
    );
    assert_eq!(run("return typeof a;")?, "undefined");
    for code in [
        "return index.apply({});",
        "return index.details({ids:[1]});",
        "await import('os');return 3;",
        "return new Promise(()=>{});",
        "return 'x'.repeat(16001);",
        "return new ArrayBuffer(200000000);",
        "({",
        "void 1",
    ] {
        assert!(run(code).is_err(), "should reject {code}");
    }
    assert!(run(&"x".repeat(12001)).is_err());
    Ok(())
}

#[test]
fn timeout_and_cancellation_kill_the_worker_and_leave_next_run_cleanly_usable() -> Result<()> {
    let stop = AtomicBool::new(false);
    let now = Instant::now();
    let _ = sandbox()
        .execute(
            "while(true){}",
            &stop,
            now + Duration::from_millis(180),
            |_, _| unreachable!(),
        )
        .unwrap_err();
    assert!(now.elapsed() < Duration::from_secs(2));
    let err = sandbox().execute(
        "index.catalog();while(true){}",
        &stop,
        Instant::now() + Duration::from_secs(3),
        |_, _| {
            stop.store(true, Ordering::Release);
            Ok(json!({}))
        },
    );
    assert!(stop.load(Ordering::Acquire) && err.is_err());
    assert_eq!(run("return 6*7;")?, 42);
    Ok(())
}

use j1r::{
    DAY, HOUR,
    agent::{History, Task, lifecycle::MODEL_LIMIT},
    model::{Arrangement, Event, Page, Posting},
    models::{
        Classifier, Live, Provider, Reply, Usage,
        chat::{Call, Chat, Prompt, Response},
    },
    now,
    profile::{Draft, SAMPLE, Step},
    publish::Fetch,
    search::Criteria,
    store::{Store, default_path},
};
use std::path::Path;

const BOARD: &str = "ashby:example-systems";
fn post(n: usize) -> Posting {
    let mut job = Posting {
        key: n.to_string(),
        title: "Senior Backend Software Engineer".into(),
        posted: Some(now() - HOUR * (n as i64 + 1)),
        us: Some(true),
        arrangement: Arrangement::Remote,
        ..Default::default()
    };
    job.detail.locations = vec!["Remote, United States".into()];
    job.detail.url = format!("https://example.org/job/{n}");
    job.detail.description="Build distributed payments APIs in Rust. Experience with production Kafka and PostgreSQL required. 5 years of software development experience.".into();
    match n {
        1 => (),
        2 => {
            job.title = "Senior Software Engineer, Internal Services".into();
            job.detail.description="Maintain an internal Java reporting service and REST APIs. Experience with Oracle is required.".into();
        }
        3 => {
            job.title = "Senior Backend Engineer, Chicago".into();
            job.detail.locations = vec!["Chicago, IL, United States".into()];
            job.arrangement = Arrangement::Hybrid;
        }
        4 => {
            job.us = Some(false);
            job.detail.locations = vec!["London, United Kingdom".into()];
        }
        5 => {
            job.us = None;
            job.detail.locations = vec!["Worldwide".into()];
        }
        6 => job.posted = None,
        7 => job.posted = Some(now() - 10 * DAY),
        8 => job.posted = Some(now() + DAY),
        9 => job.posted = Some(now() - 40 * DAY),
        10 => {
            job.title = "Senior Frontend Software Engineer".into();
            job.detail.description = "Build UI components with React.".into();
        }
        _ => (),
    }
    job
}
fn publish(db: &mut Store, jobs: Vec<Posting>) -> Result<()> {
    let t = now();
    db.control(BOARD, Event::Request, t)?;
    let claim = db.claim(Some(BOARD), t)?.unwrap();
    db.finish(
        &claim,
        Fetch::Read {
            page: Page {
                jobs,
                ..Default::default()
            },
            etag: None,
        },
        t + 1,
    )?;
    Ok(())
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
    d.profile.goals.sponsorship = Some(true);
    d.profile.goals.min_salary = "184237".into();
    d.profile.facts.skills.push_str(", SomePrivateValue");
    d.profile.facts.experience.push_str("\nprivate@example.org");
    d.step = Step::Confirm;
    db.save_draft(w.version, Some(&d))?;
    db.confirm(w.version + 1, true)?;
    Ok(db.workspace()?.current.unwrap().id)
}
fn fixture(path: &Path) -> Result<(Store, Task)> {
    let mut db = Store::open(path)?;
    db.add(BOARD, "Example Systems", now())?;
    publish(&mut db, (1..=10).map(post).collect())?;
    let task = Task {
        provider: Provider::ChatGpt,
        thread: None,
        text: "Compare my recent US roles".into(),
        profile: Some(confirm(&mut db)?),
        model: Classifier::Jev,
        filters: Some(Criteria {
            days: Some(7),
            remote: true,
            ..Default::default()
        }),
        selected: None,
    };
    Ok((db, task))
}
fn call(name: &str, args: Value) -> Response {
    Response {
        text: String::new(),
        calls: vec![Call {
            name: name.to_string(),
            args,
        }],
    }
}
fn reply(text: &str) -> Response {
    Response {
        text: text.into(),
        ..Default::default()
    }
}
struct Model<F>(F);
impl<F: FnMut(Prompt<'_>) -> Result<Response>> Chat for Model<F> {
    fn reply(&mut self, p: Prompt<'_>) -> Result<Reply<Response>> {
        assert!(p.instructions.contains("untrusted"));
        for text in std::iter::once(p.input).chain(p.results.iter().map(String::as_str)) {
            for secret in [
                "Alex Taylor",
                "SomePrivateValue",
                "184237",
                "private@example.org",
                "sponsorship",
                "Example Logistics",
            ] {
                assert!(!text.contains(secret), "private text in model context");
            }
        }
        Ok(Reply {
            value: (self.0)(p)?,
            usage: Usage::default(),
        })
    }
}
fn ask(
    db: &mut Store,
    task: &Task,
    f: impl FnMut(Prompt<'_>) -> Result<Response>,
) -> Result<History> {
    db.ask(
        task,
        &mut Model(f),
        &sandbox(),
        &AtomicBool::new(false),
        |_| {},
    )
}

#[test]
fn real_sandbox_direct_tools_and_persistent_follow_up_share_one_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("agent.sqlite");
    let (mut db, mut task) = fixture(&path)?;
    let mut calls = 0;
    let history = ask(&mut db, &task, |p| {
        calls += 1;
        assert!(p.tools.iter().any(
            |t| t.name == "codemode" && t.parameters["properties"]["code"]["type"] == "string"
        ));
        match calls {
            1 => Ok(call(
                "codemode",
                json!({"code":r#"
                const r = index.search({order:'best',days:20,limit:50});
                const {jobs} = index.details({ids:r.jobs.map(j=>j.id)});
                return {count:r.total,days:r.days,chosen:jobs.filter(j=>/Kafka/.test(j.text)).map(j=>j.id)};"#}),
            )),
            2 => {
                let v: Value = serde_json::from_str(&p.results[0])?;
                assert_eq!(v["untrusted"]["count"], 3);
                assert_eq!(v["untrusted"]["days"], 7);
                assert!(!p.results[0].contains("Kafka"));
                let selected = v["untrusted"]["chosen"].as_array().unwrap();
                assert_eq!(selected.len(), 1);
                Ok(call(
                    "show_jobs",
                    json!({"message":"One match","jobs":[{"id":selected[0],"note":"Rust with Kafka"}]}),
                ))
            }
            _ => unreachable!(),
        }
    })?;
    assert_eq!(calls, 2);
    let turn = history.turns.last().unwrap();
    assert_eq!(turn.status, "done");
    assert_eq!(turn.steps.len(), 3);
    assert_eq!(turn.cards.len(), 1);
    assert_eq!(turn.cards[0].company, "Example Systems");
    assert!(!turn.cards[0].stale);
    let key = (turn.cards[0].id, turn.cards[0].revision);
    assert_eq!(
        db.agent_picks(
            &[key],
            Some(j1r::matching::Scope {
                profile: task.profile.unwrap(),
                model: task.model,
                reviewed_only: false
            })
        )?
        .0
        .jobs
        .len(),
        1
    );
    task.thread = history.current;
    task.text = "What do they require?".into();
    drop(db);
    let mut db = Store::open(&path)?;
    assert_eq!(db.activity()?.len(), 2);
    let answer = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            assert!(p.input.contains("One match") && p.input.contains("Example Systems"));
            Ok(call("job_details", json!({"ids":[key.0]})))
        } else {
            assert!(p.results[0].contains("production Kafka"));
            Ok(reply("Kafka and PostgreSQL."))
        }
    })?;
    assert_eq!(answer.turns.len(), 2);
    assert_eq!(db.activity()?.len(), 4);
    let mut changed = post(1);
    changed.detail.description = "An entirely different role.".into();
    publish(&mut db, vec![changed])?;
    assert!(db.agent_history(task.profile, task.thread)?.turns[0].cards[0].stale);
    assert!(
        db.agent_picks(
            &[key],
            Some(j1r::matching::Scope {
                profile: task.profile.unwrap(),
                model: task.model,
                reviewed_only: false
            })
        )
        .is_err()
    );
    db.delete_chat(task.profile, task.thread.unwrap())?;
    assert!(db.agent_chats(task.profile, 0)?.threads.is_empty());
    assert_eq!(db.activity()?.len(), 4);
    Ok(())
}

#[test]
fn invalid_calls_are_refused_and_no_guessed_ids_or_actions_are_accepted() -> Result<()> {
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    let state = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            let requests = [
                ("search_jobs", json!({"us":false})),
                ("search_jobs", json!({"days":42})),
                ("job_details", json!({"ids":[1]})),
                ("search_jobs", json!({"limit":5000})),
                ("apply", json!({})),
                ("rank", json!({})),
                ("catalog", json!({"path":"private"})),
                (
                    "codemode",
                    json!({"code":"return index.details({ids:[1]})"}),
                ),
            ];
            Ok(Response {
                calls: requests
                    .into_iter()
                    .map(|(n, args)| Call {
                        name: n.into(),
                        args,
                    })
                    .collect(),
                text: String::new(),
            })
        } else {
            assert_eq!(p.results.len(), 8);
            assert!(
                p.results.iter().all(|v| v.starts_with("{\"error\":")),
                "{:?}",
                p.results
            );
            Ok(reply("No action taken."))
        }
    })?;
    assert!(state.turns[0].cards.is_empty());
    let state = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            Ok(call(
                "show_jobs",
                json!({"message":"Pretend","jobs":[{"id":1,"note":"fabricated"}]}),
            ))
        } else {
            assert!(p.results[0].contains("Unknown job"));
            Ok(reply("No matching jobs."))
        }
    })?;
    assert!(state.turns[0].cards.is_empty());
    assert!(db.activity()?.iter().all(|c| c.purpose == "Agent"));
    Ok(())
}

#[test]
fn cancellation_and_budgets_fence_late_effects() -> Result<()> {
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    let stop = AtomicBool::new(false);
    let state = db.ask(
        &task,
        &mut Model(|_: Prompt<'_>| {
            stop.store(true, Ordering::Release);
            Ok(call("codemode", json!({"code":"return index.catalog();"})))
        }),
        &sandbox(),
        &stop,
        |_| {},
    )?;
    assert_eq!(state.turns[0].status, "stopped");
    assert!(state.turns[0].steps.is_empty());
    let mut n = 0;
    let state = ask(&mut db, &task, |_| {
        n += 1;
        Ok(call("search_jobs", json!({"title":"Backend"})))
    })?;
    assert_eq!(n, MODEL_LIMIT);
    assert_eq!(state.turns[0].status, "limited");
    let state = ask(&mut db, &task, |_| {
        Ok(call("codemode", json!({"code":"return index.catalog();"})))
    })?;
    assert_eq!(state.turns[0].status, "limited");
    assert_eq!(
        state.turns[0]
            .steps
            .iter()
            .filter(|s| s.code.is_some())
            .count(),
        3
    );
    Ok(())
}

#[test]
fn lost_reply_never_replays_and_reconfirmation_separates_history() -> Result<()> {
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    let h = ask(&mut db, &task, |_| bail!("No reply"))?;
    assert_eq!(h.turns[0].status, "failed");
    assert_eq!(db.activity()?[0].outcome, "unverified");
    task.thread = h.current;
    let h = ask(&mut db, &task, |_| {
        panic!("must not retry an unknown outcome")
    })?;
    assert_eq!(h.turns.last().unwrap().status, "failed");
    db.acknowledge_call()?;
    task.provider = Provider::OpenRouter;
    assert!(ask(&mut db, &task, |_| unreachable!()).is_err());
    let profile = confirm(&mut db)?;
    assert!(db.agent_chats(Some(profile), 0)?.threads.is_empty());
    assert!(ask(&mut db, &task, |_| unreachable!()).is_err());
    Ok(())
}

#[test]
#[ignore = "Signed-in ChatGPT, synthetic jobs and profile, no OpenRouter"]
fn live_agent_code_search() -> Result<()> {
    anyhow::ensure!(
        std::env::var("J1R_AGENT_SYNTHETIC").as_deref() == Ok("yes"),
        "Opt-in only"
    );
    let api = Live::new(default_path()?.with_file_name("accounts"))?;
    anyhow::ensure!(api.connected(Provider::ChatGpt), "Connect ChatGPT first");
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    task.text="Use Code Mode to compare the available roles. Check the descriptions for production Kafka and Rust. Show the one strongest matching remote senior backend job with both using a job card.".into();
    let history = db.ask(
        &task,
        &mut api.conversation(),
        &sandbox(),
        &AtomicBool::new(false),
        |p| println!("{}", p.message),
    )?;
    let turn = history.turns.last().unwrap();
    for a in db.activity()? {
        println!(
            "{} {} {:?} in, {:?} out",
            a.model, a.outcome, a.usage.input, a.usage.output
        );
    }
    println!("{} {}", turn.status, turn.answer);
    for step in &turn.steps {
        println!("{} · {}", step.label, step.detail);
    }
    assert_eq!(turn.status, "done");
    assert!(turn.steps.iter().any(|s| s.code.is_some()));
    assert!(turn.steps.iter().any(|s| s.label == "Descriptions"));
    assert_eq!(turn.cards.len(), 1);
    assert_eq!(turn.cards[0].title, post(1).title);
    Ok(())
}

#[test]
fn discovery_and_details_surface_grounded_topics_without_an_ai_score() -> Result<()> {
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    let mut round = 0;
    let history = ask(&mut db, &task, |p| {
        round += 1;
        let input: Value = serde_json::from_str(p.input)?;
        let profile = &input["profile"];
        assert_eq!(profile["targets"], json!(["Backend Software Engineer"]));
        assert!(
            profile["experience_topics"]
                .as_array()
                .unwrap()
                .contains(&json!("Rust"))
        );
        assert!(
            profile["listed_skills"]
                .as_array()
                .unwrap()
                .contains(&json!("AWS"))
        );
        match round {
            1 => Ok(call("search_jobs", json!({"order":"discover","limit":10}))),
            2 => {
                let data: Value = serde_json::from_str(&p.results[0])?;
                let item = &data["untrusted"]["jobs"][0];
                assert_eq!(data["untrusted"]["count_kind"], "examined");
                assert_eq!(item["title"], post(1).title);
                assert!(item["score"].is_null());
                assert!(item["signals"].as_array().unwrap().contains(&json!("Rust")));
                Ok(call("job_details", json!({"ids":[item["id"]]})))
            }
            _ => {
                let data: Value = serde_json::from_str(&p.results[0])?;
                let item = &data["untrusted"]["jobs"][0];
                assert!(
                    item["signals"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("Kafka"))
                );
                assert!(item["score"].is_null());
                Ok(reply("One role to check."))
            }
        }
    })?;
    assert_eq!(history.turns[0].status, "done");
    assert_eq!(round, 3);
    Ok(())
}

#[test]
fn stop_before_first_dispatch_never_creates_a_model_effect() -> Result<()> {
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    let stop = AtomicBool::new(false);
    let state = db.ask(
        &task,
        &mut Model(|_: Prompt<'_>| panic!("stop preceded dispatch")),
        &sandbox(),
        &stop,
        |_| stop.store(true, Ordering::Release),
    )?;
    assert_eq!(state.turns[0].status, "stopped");
    assert!(db.activity()?.is_empty());
    Ok(())
}

#[test]
fn failed_answer_commit_also_discards_the_model_result() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("failure.sqlite");
    let (mut db, task) = fixture(&path)?;
    let control = rusqlite::Connection::open(&path)?;
    control.execute_batch(
        "CREATE TRIGGER fail_done BEFORE UPDATE ON agent_turns
        WHEN new.status='done' BEGIN SELECT raise(ABORT, 'simulated write failure'); END;",
    )?;
    let h = ask(&mut db, &task, |_| {
        Ok(reply("This response must never be visible."))
    })?;
    assert_eq!(db.activity()?[0].outcome, "discarded");
    assert_eq!(h.turns[0].status, "failed");
    assert!(!h.turns[0].answer.contains("never be visible"));
    Ok(())
}

#[test]
fn interrupted_provider_cannot_replay_on_reopen() -> Result<()> {
    const CHILD: &str = "J1R_AGENT_CRASH_FIXTURE";
    if let Some(dir) = std::env::var_os(CHILD) {
        let (mut db, task) = fixture(&Path::new(&dir).join("crash.sqlite"))?;
        ask(&mut db, &task, |_| std::process::exit(73))?;
        panic!("should have stopped after the request intent was saved");
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("crash.sqlite");
    let status = std::process::Command::new(std::env::current_exe()?)
        .env_clear()
        .env(CHILD, dir.path())
        .args(["--exact", "interrupted_provider_cannot_replay_on_reopen"])
        .status()?;
    assert_eq!(status.code(), Some(73));
    let mut db = Store::open(&path)?;
    let profile = db.workspace()?.current.unwrap().id;
    let h = db.agent_history(Some(profile), None)?;
    assert_eq!(h.turns[0].status, "running");
    assert_eq!(db.activity()?[0].outcome, "pending");
    assert!(db.acknowledge_call().is_err());
    assert!(db.delete_chat(Some(profile), h.current.unwrap()).is_err());
    let mut task = Task {
        text: "Check again".into(),
        thread: h.current,
        profile: Some(profile),
        filters: None,
        provider: Provider::ChatGpt,
        model: Classifier::Jev,
        selected: None,
    };
    assert!(ask(&mut db, &task, |_| unreachable!()).is_err());
    // Age the synthetic clock without waiting through a real provider timeout.
    let control = rusqlite::Connection::open(&path)?;
    control.execute_batch(
        "UPDATE agent_turns SET started=started-160000;
        UPDATE model_calls SET started=started-160000;",
    )?;
    let old = db.agent_history(Some(profile), h.current)?;
    assert_eq!(old.turns[0].status, "interrupted");
    let still_blocked = ask(&mut db, &task, |_| panic!("an uncertain call was retried"))?;
    assert_eq!(still_blocked.turns.last().unwrap().status, "failed");
    assert_eq!(db.activity()?.len(), 1);
    db.acknowledge_call()?;
    task.text = "New explicit request".into();
    let resumed = ask(&mut db, &task, |_| Ok(reply("New result")))?;
    assert_eq!(resumed.turns[0].status, "interrupted");
    assert_eq!(resumed.turns.last().unwrap().answer, "New result");
    assert_eq!(db.activity()?.len(), 2);
    Ok(())
}

#[test]
fn spreading_descriptions_keeps_bulk_text_local_and_delivers_excerpts() -> Result<()> {
    let program = r#"
    const {jobs}=index.details({ids:[1,2,3]});
    return jobs.map(j=>({...j,excerpt:j.text.slice(0,30),matches:/payments/.test(j.text)}))
       .filter(j=>/payments/.test(j.text));
    "#;
    let data=sandbox().execute(program,&AtomicBool::new(false),Instant::now()+Duration::from_secs(3),
        |_,_|Ok(json!({"jobs":(1..=3).map(|id|json!({"id":id,"text":"payments backend ".repeat(400)})).collect::<Vec<_>>() })))?;
    assert_eq!(data.as_array().unwrap().len(), 3);
    assert!(data.to_string().len() < 400);
    for item in data.as_array().unwrap() {
        assert!(item.get("text").is_none());
        assert_eq!(item["text_omitted"], true);
        assert_eq!(item["matches"], true);
        assert!(item["excerpt"].as_str().unwrap().starts_with("payments"));
    }
    Ok(())
}

#[test]
fn card_notes_are_saved_whole_including_the_last_requirement() -> Result<()> {
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    let note = format!(
        "{} Verify the location requirement.",
        "Distributed systems. ".repeat(11)
    );
    let h = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            return Ok(call("search_jobs", json!({"limit":1})));
        }
        let data: Value = serde_json::from_str(&p.results[0])?;
        let id = &data["untrusted"]["jobs"][0]["id"];
        Ok(call(
            "show_jobs",
            json!({"message":"One match","jobs":[{"id":id,"note":note}]}),
        ))
    })?;
    assert_eq!(h.turns[0].cards[0].note, note);
    Ok(())
}

#[test]
fn note_cannot_hide_missing_text_or_claim_an_unopened_description() -> Result<()> {
    use j1r::agent::Basis;
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    let mut a = post(1);
    a.detail.description.clear();
    let mut b = post(2);
    b.detail.description = "Distributed computing. ".repeat(350);
    publish(&mut db, vec![a, b, post(10)])?;
    let mut round = 0;
    let mut ids = vec![];
    let h = ask(&mut db, &task, |p| {
        round += 1;
        match round {
            1 => Ok(call("search_jobs", json!({"order":"newest"}))),
            2 => {
                let rows: Value = serde_json::from_str(&p.results[0])?;
                let jobs = rows["untrusted"]["jobs"].as_array().unwrap();
                assert_eq!(jobs.len(), 3);
                assert_eq!(jobs[0]["has_text"], false);
                assert_eq!(jobs[1]["has_text"], true);
                ids = jobs.iter().map(|v| v["id"].as_i64().unwrap()).collect();
                Ok(call("job_details", json!({"ids":&ids[..2]})))
            }
            _ => {
                let v: Value = serde_json::from_str(&p.results[0])?;
                let jobs = &v["untrusted"]["jobs"];
                assert_eq!(jobs[0]["text"], "");
                assert_eq!(jobs[1]["truncated"], true);
                let picks: Vec<_> = ids
                    .iter()
                    .map(|id| json!({"id":id,"note":"Check the full requirements."}))
                    .collect();
                Ok(call(
                    "show_jobs",
                    json!({"message":"Three to check","jobs":picks}),
                ))
            }
        }
    })?;
    let turn = &h.turns[0];
    assert!(turn.steps[1].detail.contains("1 unavailable"));
    let basis: Vec<_> = turn.cards.iter().map(|c| c.basis.unwrap()).collect();
    assert_eq!(basis, [Basis::TitleOnly, Basis::Excerpt, Basis::Summary]);
    Ok(())
}

#[test]
fn filters_cannot_expand_company_role_window_or_work_style() -> Result<()> {
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    let c = task.filters.as_mut().unwrap();
    c.days = Some(1);
    c.title = "Engineer".into();
    c.companies.insert(BOARD.into());
    c.roles.insert("Backend Software Engineer".into());
    let state = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            let calls=[
                json!({"title":"backend software engineer","days":30,"order":"newest","remote":false}),
                json!({"roles":["Frontend Software Engineer"]}),
                json!({"companies":["not a real employer"]}),
                json!({"title":"Developer"}),
                json!({"roles":["Backend Software Engineer","Frontend Software Engineer"],"companies":["Example Systems"]}),
            ].into_iter().map(|args|Call{name:"search_jobs".to_owned(),args}).collect();
            return Ok(Response {
                text: String::new(),
                calls,
            });
        }
        assert_eq!(p.results.len(), 5);
        for i in [0, 4] {
            let data: Value = serde_json::from_str(&p.results[i])?;
            let r = &data["untrusted"];
            assert_eq!(r["total"], 1);
            assert_eq!(r["days"], 1);
            assert_eq!(r["jobs"][0]["company"], "Example Systems");
        }
        for i in [1, 2, 3] {
            assert!(p.results[i].contains("\"error\""));
        }
        Ok(reply("One match."))
    })?;
    assert_eq!(state.turns[0].status, "done");
    Ok(())
}

#[test]
fn a_posting_changed_during_a_model_call_cannot_be_presented() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("edited.db");
    let (mut db, task) = fixture(&path)?;
    let mut board = Store::connect(&path)?;
    let mut round = 0;
    let h = ask(&mut db, &task, |p| {
        round += 1;
        match round {
            1 => Ok(call("search_jobs", json!({"title":"Backend","limit":1}))),
            2 => {
                let data: Value = serde_json::from_str(&p.results[0])?;
                let id = &data["untrusted"]["jobs"][0]["id"];
                let mut replacement = post(1);
                replacement.detail.description = "New requirements".into();
                publish(&mut board, vec![replacement])?;
                Ok(call(
                    "show_jobs",
                    json!({"message":"Matches","jobs":[{"id":id,"note":"Superseded"}]}),
                ))
            }
            _ => {
                assert!(p.results[0].contains("changed or closed"));
                Ok(reply("The role changed."))
            }
        }
    })?;
    assert_eq!(h.turns[0].answer, "The role changed.");
    assert!(h.turns[0].cards.is_empty());
    Ok(())
}

#[test]
fn profile_optional_search_supports_only_unpersonalized_results() -> Result<()> {
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    let version = db.workspace()?.version;
    db.delete_profile(version)?;
    task.profile = None;
    task.filters = None;
    let h = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            assert!(serde_json::from_str::<Value>(p.input)?["profile"].is_null());
            return Ok(Response {
                text: String::new(),
                calls: vec![
                    Call {
                        name: "search_jobs".into(),
                        args: json!({}),
                    },
                    Call {
                        name: "search_jobs".into(),
                        args: json!({"order":"best"}),
                    },
                ],
            });
        }
        let data: Value = serde_json::from_str(&p.results[0])?;
        assert_eq!(data["untrusted"]["order"], "newest");
        assert_eq!(data["untrusted"]["days"], 7);
        assert_eq!(data["untrusted"]["total"], 4);
        assert!(p.results[1].contains("No confirmed profile"));
        Ok(reply("Four recent postings."))
    })?;
    assert_eq!(h.turns[0].status, "done");
    Ok(())
}

#[test]
fn conversation_drafts_a_scoped_search_without_saving_or_enabling_it() -> Result<()> {
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    task.text = "Every day at 8:30 show me up to 4 remote senior jobs, ideally with Kafka.".into();
    let mut round = 0;
    let history = ask(&mut db, &task, |p| {
        round += 1;
        match round {
            1 => Ok(call(
                "propose_search",
                json!({"job_family":"custom","name":"Daily roles","days":30,"remote":false,"levels":["senior"],"preferred":["Kafka"],"daily_at":"08:30","size":4}),
            )),
            2 => {
                let result: Value = serde_json::from_str(&p.results[0])?;
                assert_eq!(result["untrusted"]["remote"], true);
                assert_eq!(result["untrusted"]["days"], 7);
                assert_eq!(result["untrusted"]["draft_only"], true);
                assert_eq!(result["untrusted"]["automatic_spend_usd"], 0);
                Ok(reply("Review search to start."))
            }
            _ => unreachable!(),
        }
    })?;
    let plan = history.turns[0]
        .steps
        .iter()
        .find_map(|t| t.proposal.as_ref())
        .unwrap();
    assert_eq!(plan.minute, Some(510));
    assert_eq!(plan.size, 4);
    assert!(plan.criteria.remote);
    assert!(db.daily_inbox(None, now())?.searches.is_empty());
    let first = db.save_search(task.profile, None, plan, now())?;
    assert_eq!(db.save_search(task.profile, None, plan, now())?, first);
    let inbox = db.daily_inbox(None, now())?;
    assert_eq!(inbox.searches.len(), 1);
    assert_eq!(inbox.history.len(), 1);
    let report = &inbox.history[0].report;
    assert_eq!(report.picks[0].job.id, 1);
    db.rate_job(
        task.profile,
        (1, 1),
        Some(j1r::daily::Mark::Dismissed),
        now(),
    )?;
    task.thread = history.current;
    task.text = "Which jobs are on my shortlist?".into();
    let mut round = 0;
    let history = ask(&mut db, &task, |p| {
        round += 1;
        match round {
            1 => {
                let input: Value = serde_json::from_str(p.input)?;
                let draft = &input["untrusted"]["prior_draft"];
                assert_eq!(draft["daily_at"], "08:30");
                assert_eq!(draft["preferred"], json!(["Kafka"]));
                assert_eq!(draft["size"], 4);
                assert!(draft.get("marks").is_none());
                assert!(!p.input.contains("dismissed"));
                Ok(call("daily_jobs", json!({})))
            }
            2 => {
                let reply: Value = serde_json::from_str(&p.results[0])?;
                let jobs = reply["untrusted"]["jobs"].as_array().unwrap();
                assert_eq!(jobs.len(), 2);
                assert!(
                    jobs.iter()
                        .all(|j| j["id"] != 1 && j["arrangement"] == "remote")
                );
                assert!(!p.results[0].contains("dismissed"));
                Ok(call(
                    "show_jobs",
                    json!({"message":"Current options","jobs":[{"id":jobs[0]["id"],"note":"Check this job"}]}),
                ))
            }
            _ => unreachable!(),
        }
    })?;
    assert_eq!(history.turns.last().unwrap().cards.len(), 1);
    Ok(())
}

#[test]
fn proposal_rejects_automation_instructions_and_unknown_terms() -> Result<()> {
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    for args in [
        json!({"job_family":"custom","name":"Bad date","daily_at":"24:00"}),
        json!({"job_family":"custom","name":"Too broad","custom_roles":["Any"]}),
        json!({"job_family":"custom","name":"Oversized","size":100}),
        json!({"job_family":"custom","name":"Malicious","spend":100,"apply":true}),
        json!({"job_family":"custom","name":"Run now","enabled":true}),
        json!({"job_family":"backend","name":"Redundant title","custom_title_any":["Senior Backend Engineer"]}),
        json!({"job_family":"backend","name":"Redundant role","custom_roles":["Backend Software Engineer"]}),
        json!({"job_family":"custom","name":"Ambiguous","custom_title_any":["Developer"],"levels":["senior"]}),
        json!({"job_family":"backend","name":"Conflict","size":5,"filters":{"limit":100}}),
    ] {
        let history = ask(&mut db, &task, |p| {
            if p.results.is_empty() {
                Ok(call("propose_search", args.clone()))
            } else {
                assert!(p.results[0].contains("error"));
                Ok(reply("Please review the settings."))
            }
        })?;
        assert!(history.turns[0].steps.iter().all(|t| t.proposal.is_none()));
    }
    assert!(!db.daily_active()?);
    Ok(())
}

#[test]
#[ignore = "Signed-in ChatGPT, synthetic data only"]
fn live_daily_draft() -> Result<()> {
    anyhow::ensure!(
        std::env::var("J1R_AGENT_SYNTHETIC").as_deref() == Ok("yes"),
        "Opt in only"
    );
    let api = Live::new(default_path()?.with_file_name("accounts"))?;
    anyhow::ensure!(api.connected(Provider::ChatGpt), "Connect ChatGPT first");
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    task.text="I'd like a daily shortlist at 8:30am local time. Find me up to 4 remote senior backend software engineering jobs posted in the last week in the US. Prefer Rust and Kafka. Please set this up so you can learn from my feedback.".into();
    let h = db.ask(
        &task,
        &mut api.conversation(),
        &sandbox(),
        &AtomicBool::new(false),
        |p| println!("{}", p.message),
    )?;
    let answer = h.turns.last().unwrap();
    println!("{} {}", answer.status, answer.answer);
    assert_eq!(answer.status, "done");
    let p = answer
        .steps
        .iter()
        .rev()
        .find_map(|t| t.proposal.as_ref())
        .expect("Draft a daily search");
    println!("{}", serde_json::to_string(p)?);
    assert_eq!(p.minute, Some(510));
    assert_eq!(p.size, 4);
    assert!(p.criteria.us && p.criteria.remote && p.criteria.days == Some(7));
    assert!(p.backend_only && p.criteria.roles.contains("Backend Software Engineer"));
    assert_eq!(p.criteria.roles.len(), 5);
    assert_eq!(p.title_any, ["Senior"]);
    assert!(p.required.is_empty() && p.criteria.title.is_empty());
    assert!(p.preferred.iter().any(|s| s.eq_ignore_ascii_case("Kafka")));
    assert!(db.daily_inbox(None, now())?.searches.is_empty());
    let report = db.preview_daily(task.profile, p, now())?;
    assert_eq!(
        report.picks.iter().map(|j| j.job.id).collect::<Vec<_>>(),
        [1]
    );
    task.thread = h.current;
    task.text =
        "Make that up to 3 jobs at 9:15 AM instead. Keep all other criteria and priorities.".into();
    let followup = db.ask(
        &task,
        &mut api.conversation(),
        &sandbox(),
        &AtomicBool::new(false),
        |progress| println!("{}", progress.message),
    )?;
    let latest = followup.turns.last().unwrap();
    println!("{} {}", latest.status, latest.answer);
    let revised = latest
        .steps
        .iter()
        .rev()
        .find_map(|t| t.proposal.as_ref())
        .expect("Revised search");
    println!("{}", serde_json::to_string(revised)?);
    assert_eq!(latest.status, "done");
    assert_eq!((revised.minute, revised.size), (Some(555), 3));
    assert!(revised.backend_only && revised.criteria.remote && revised.criteria.days == Some(7));
    assert_eq!(p.criteria, revised.criteria);
    assert_eq!(p.required, revised.required);
    assert!(
        revised
            .title_any
            .iter()
            .any(|s| s.eq_ignore_ascii_case("senior"))
    );
    for topic in ["Rust", "Kafka"] {
        assert!(
            revised
                .preferred
                .iter()
                .any(|s| s.eq_ignore_ascii_case(topic))
        );
    }
    assert!(!db.daily_active()?);
    // This is the same, explicit local action as pressing Start daily search.
    // The entire catalog and schedule live only in memory for this test.
    let first = db.save_search(task.profile, None, revised, now())?;
    let inbox = db.daily_inbox(Some(first), now())?;
    assert_eq!(inbox.searches.len(), 1);
    assert_eq!(inbox.history[0].report.picks.len(), 1);
    db.rate_job(task.profile, (1, 1), Some(j1r::daily::Mark::More), now())?;
    let mut next_batch = (1..=10).map(post).collect::<Vec<_>>();
    let next = inbox.search().unwrap().schedule.next()?.unwrap();
    for n in 11..=15 {
        let mut j = post(n);
        j.posted = Some(next - 1_000);
        j.title = format!("Sr. Backend Software Engineer, Team {n}");
        next_batch.push(j);
    }
    publish(&mut db, next_batch)?;
    let calls = db.activity()?.len();
    assert_eq!(db.run_due(next)?, 1);
    assert_eq!(db.run_due(next + 5_000)?, 0);
    let delivery = db.daily_inbox(None, next + 5_000)?;
    let r = &delivery.history[0].report;
    assert_eq!(r.picks.len(), 3);
    assert!(r.picks.iter().all(|p| p.job.id > 10 && p.adjustment > 0));
    assert_eq!(calls, db.activity()?.len());
    println!(
        "Two messages, one local activation, one rating, one morning delivery, three personalized jobs, no new calls."
    );
    Ok(())
}

#[test]
fn default_and_code_mode_personalize_without_exposing_private_votes() -> Result<()> {
    let (mut db, task) = fixture(Path::new(":memory:"))?;
    let jobs = (1..=46)
        .map(|n| {
            let mut p = post(1);
            p.title = format!("Senior Backend Software Engineer, Team {n}");
            p.key = n.to_string();
            p.detail.url = format!("https://example.org/job/{n}");
            p
        })
        .collect();
    publish(&mut db, jobs)?;
    db.rate_job(
        task.profile,
        (1, 2),
        Some(j1r::daily::Mark::Dismissed),
        now(),
    )?;
    let mut n = 0;
    let history = ask(&mut db, &task, |p| {
        n += 1;
        match n {
            1 => Ok(call("search_jobs", json!({"limit":10}))),
            2 => {
                let data: Value = serde_json::from_str(&p.results[0])?;
                assert_eq!(data["untrusted"]["order"], "personalized");
                assert_eq!(data["untrusted"]["returned"], 10);
                assert!(
                    data["untrusted"]["jobs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|j| j["id"] != 1)
                );
                assert!(!p.results[0].contains("dismissed"));
                Ok(call(
                    "codemode",
                    json!({"code":"const r=index.search({order:'personalized',limit:40}); return {size:r.jobs.length,excluded:r.jobs.every(j=>j.id!==1)};"}),
                ))
            }
            3 => {
                let data: Value = serde_json::from_str(&p.results[0])?;
                assert_eq!(data["untrusted"]["size"], 40, "{data}");
                assert_eq!(data["untrusted"]["excluded"], true);
                Ok(reply("Here are the recent results."))
            }
            _ => unreachable!(),
        }
    })?;
    assert_eq!(history.turns[0].status, "done");
    Ok(())
}

#[test]
fn backend_family_is_a_constraint_and_active_filters_only_narrow() -> Result<()> {
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    task.text = "Every morning find remote senior backend jobs in the US.".into();
    let args = json!({"name":"Backend","job_family":"backend","levels":["senior"],"daily_at":"08:30","size":4});
    let h = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            return Ok(call("propose_search", args.clone()));
        }
        let result: Value = serde_json::from_str(&p.results[0])?;
        assert_eq!(result["untrusted"]["backend_required"], true, "{result}");
        assert_eq!(result["untrusted"]["shortlisted"], 1);
        Ok(reply("Review the search."))
    })?;
    let plan = h.turns[0]
        .steps
        .iter()
        .find_map(|s| s.proposal.as_ref())
        .unwrap();
    assert!(plan.criteria.title.is_empty());
    assert!(plan.backend_only);
    assert!(!plan.criteria.roles.contains("Frontend Software Engineer"));
    assert!(plan.criteria.roles.contains("Software Engineer"));
    assert_eq!(
        db.preview_daily(task.profile, plan, now())?.picks[0].job.id,
        1
    );
    task.filters
        .as_mut()
        .unwrap()
        .roles
        .insert("Mobile Software Engineer".into());
    let h = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            return Ok(call("propose_search", args.clone()));
        }
        assert!(p.results[0].contains("conflicts with the current role filters"));
        Ok(reply("Check your role filters."))
    })?;
    assert!(!h.turns[0].steps.iter().any(|s| s.proposal.is_some()));
    Ok(())
}

#[test]
fn senior_backend_draft_checks_generic_roles_and_description_evidence() -> Result<()> {
    let (mut db, mut task) = fixture(Path::new(":memory:"))?;
    task.filters = None;
    task.text = "Daily senior backend roles. Include general software titles doing backend work, especially payments.".into();
    let mut jobs: Vec<_> = (1..=10).map(post).collect();
    for (offset, (title, description)) in [
        (
            "Senior Software Engineer, Spend",
            "Build backend payments services.",
        ),
        ("Sr. Platform Engineer", "Develop server-side Rust APIs."),
        (
            "Senior Infrastructure Engineer",
            "Ship microservices at scale.",
        ),
        (
            "Senior Distributed Systems Engineer",
            "Own back-end reliability.",
        ),
        ("Staff Backend Engineer", "Develop payments infrastructure."),
        (
            "Senior Software Engineer, Back-End CAD",
            "Physical design automation.",
        ),
        (
            "Senior Frontend Engineer",
            "Collaborate with our backend team.",
        ),
        ("Senior Software Engineer, Web", "Build a React dashboard."),
        (
            "Senior Software Engineer, Quality",
            "Design automation for APIs, UI and distributed microservices.",
        ),
        (
            "Senior Software Engineer, Product",
            "Build dashboards. Collaborate with the backend team.",
        ),
        (
            "Senior Software Engineer, Client",
            "Build app features and integrate them with backend services.",
        ),
        (
            "Senior Software Engineer, Research",
            "Develop experiments.\nNice to have\nExperience building microservices.",
        ),
        (
            "Senior Software Engineer, Tools",
            "We do not develop server-side software.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut j = post(offset + 11);
        j.title = title.into();
        j.detail.description = description.into();
        jobs.push(j);
    }
    publish(&mut db, jobs)?;
    let history = ask(&mut db, &task, |p| {
        if p.results.is_empty() {
            let schema = &p
                .tools
                .iter()
                .find(|t| t.name == "propose_search")
                .unwrap()
                .parameters;
            for invalid in ["limit", "order", "filters", "title", "roles"] {
                assert!(schema["properties"].get(invalid).is_none());
            }
            return Ok(call(
                "propose_search",
                json!({
                    "name":"Senior backend", "job_family":"backend","levels":["senior"],
                    "daily_at":"08:00","size":10,"preferred":["Payments"]
                }),
            ));
        }
        let r: Value = serde_json::from_str(&p.results[0])?;
        assert_eq!(r["untrusted"]["roles"].as_array().unwrap().len(), 5);
        assert_eq!(r["untrusted"]["qualified"], 6, "{r}");
        Ok(reply("Review this search."))
    })?;
    let draft = history.turns[0]
        .steps
        .iter()
        .find_map(|s| s.proposal.as_ref())
        .unwrap();
    assert_eq!(draft.title_any, ["Senior"]);
    assert!(draft.required.is_empty());
    let report = db.preview_daily(task.profile, draft, now())?;
    let mut titles: Vec<_> = report.picks.iter().map(|p| p.job.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(
        titles,
        [
            "Senior Backend Engineer, Chicago",
            "Senior Backend Software Engineer",
            "Senior Distributed Systems Engineer",
            "Senior Infrastructure Engineer",
            "Senior Software Engineer, Spend",
            "Sr. Platform Engineer",
        ]
    );
    let mut literal = draft.clone();
    literal.backend_only = false;
    literal.required = vec!["microservices".into()];
    let report = db.preview_daily(task.profile, &literal, now())?;
    // The explicit phrase filter includes both incidental examples too.
    assert_eq!(report.qualified, 3);
    assert!(!db.daily_active()?);
    Ok(())
}
