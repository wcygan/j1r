//! Full app frames using a disposable index. The model worker, network and
//! automatic scans stay offline, even when simulating a connected account.
use super::*;
use eframe::App;
use j1r::{
    HOUR,
    model::{Arrangement, Event as BoardEvent, Page, Posting},
    profile::{Draft, SAMPLE, Step},
    publish::Fetch,
};

const QUESTION: &str = "Which recent backend jobs mention Kafka? Compare the requirements.";

struct Window {
    app: Desktop,
    ctx: Context,
    size: Vec2,
    result: FullOutput,
    _dir: tempfile::TempDir,
}

impl Window {
    fn new(width: f32, height: f32) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("index.db");
        let mut db = Store::open(&path)?;
        let t = now();
        for (n, (company, title, description)) in [
            ("Northwind", "Senior Backend Engineer", "Build payments APIs in Rust and Kafka. Own services in production and mentor engineers.\n\nWhat you'll need\nFive years of engineering experience, including experience operating distributed systems."),
            ("Cobalt", "Senior Software Engineer, Data", "Develop streaming services with Go, Kafka and PostgreSQL. Participate in the engineering on-call rotation."),
            ("Riverstone", "Platform Engineer", "Automate service releases and own our Kubernetes infrastructure."),
            ("Juniper Labs", "Software Engineer, APIs", "Help customers integrate our TypeScript SDK."),
        ].into_iter().enumerate() {
            let board = format!("ashby:example-{n}");
            db.add(&board, company, t)?;
            db.control(&board, BoardEvent::Request, t)?;
            let claim = db.claim(Some(&board),t)?.unwrap();
            let mut job = Posting { key: n.to_string(), title:title.into(), posted:Some(t-HOUR*(2+n as i64*5)), us:Some(true),arrangement:Arrangement::Remote, ..Default::default() };
            job.detail.url = format!("https://example.org/job/{n}");
            job.detail.locations=vec!["Remote, United States".into()];
            job.detail.description=description.into();
            db.finish(&claim,Fetch::Read{page:Page{jobs:vec![job],..Default::default()},etag:None},t+1)?;
        }
        db.save_preference(SAVED_SEARCH, &serde_json::to_string(&recent_jobs())?)?;
        let mut d = Draft {
            text: SAMPLE.into(),
            ..Default::default()
        };
        d.local_review();
        d.profile.goals.roles = "Backend Software Engineer".to_owned();
        d.step = Step::Confirm;
        let version = db.workspace()?.version;
        db.save_draft(version, Some(&d))?;
        db.confirm(version + 1, true)?;
        let ctx = Context::default();
        setup(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.);
        let app = Desktop::new(&ctx, path, db, true)?;
        let mut w = Self {
            app,
            ctx,
            size: vec2(width, height),
            result: FullOutput::default(),
            _dir: dir,
        };
        w.frame(vec![]);
        w.key(Key::J, Modifiers::COMMAND);
        w.ready();
        assert!(w.app.agent.open);
        assert_eq!(w.app.results.jobs.len(), 4);
        Ok(w)
    }

    fn frame(&mut self, events: Vec<Event>) {
        let modifiers = events
            .iter()
            .find_map(|e| match e {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            modifiers,
            ..Default::default()
        };
        self.app.raw_input_hook(&self.ctx, &mut input);
        let mut frame = eframe::Frame::_new_kittest();
        self.result
            .append(self.ctx.run(input, |ctx| self.app.update(ctx, &mut frame)));
    }

    fn ready(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            self.frame(vec![]);
            if !self.app.pending
                && self.app.hub.busy.is_none()
                && (!self.app.agent.open || self.app.agent.loaded)
                && self.app.detail.is_some()
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "app never settled, pending {} busy {} agent loaded {} detail {} error {:?}",
                self.app.pending,
                self.app.hub.busy.is_some(),
                self.app.agent.loaded,
                self.app.detail.is_some(),
                self.app.agent.error
            );
            std::thread::yield_now();
        }
        self.frame(vec![]);
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }
    fn point(&self, text: &str) -> Pos2 {
        self.result
            .shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == text => {
                    let r = t.visual_bounding_rect().intersect(s.clip_rect);
                    r.is_positive().then(|| r.center())
                }
                _ => None,
            })
            .unwrap_or_else(|| {
                panic!(
                    "Missing visible {text:?}. Got {:?}",
                    self.result
                        .shapes
                        .iter()
                        .filter_map(|s| if let Shape::Text(t) = &s.shape {
                            Some(t.galley.text())
                        } else {
                            None
                        })
                        .collect::<Vec<_>>()
                )
            })
    }
    fn scroll(&mut self, point: Pos2, dy: f32) {
        self.frame(vec![
            Event::PointerMoved(point),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., dy),
                modifiers: Modifiers::NONE,
            },
        ]);
        for _ in 0..18 {
            self.frame(vec![]);
        }
        self.frame(vec![Event::PointerGone]);
    }
    fn click_at(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.frame(vec![]);
    }
    fn click(&mut self, text: &str) {
        self.click_at(self.point(text));
    }
    fn show_connected(&mut self) {
        self.app.hub.offline = false;
        self.app.hub.accounts = [true; 2];
        self.frame(vec![]);
        self.frame(vec![]);
    }
    fn example(&mut self) {
        let cards = ["Northwind", "Cobalt"]
            .into_iter()
            .zip([
                "Rust and Kafka in payments. Check the five-year experience minimum.",
                "Go and Kafka for streaming. Confirm the on-call schedule.",
            ])
            .map(|(name, note)| {
                let j = self
                    .app
                    .results
                    .jobs
                    .iter()
                    .find(|j| j.company == name)
                    .unwrap();
                Card {
                    id: j.id,
                    revision: j.revision,
                    company: j.company.clone(),
                    title: j.title.clone(),
                    location: j.location.clone(),
                    posted: j.date(),
                    score: None,
                    note: note.into(),
                    basis: Some(j1r::agent::Basis::Description),
                    stale: false,
                }
            })
            .collect();
        let mut filters = self.app.criteria.clone();
        filters.remote = true;
        let steps=vec![
            Trace{
                proposal:None,
                label:"Search jobs".into(),
                detail:"4 recent US postings".into(),
                code:None,
                filters:Some(filters),
            },
            Trace{
                proposal:None,
                label:"Code Mode".into(),
                detail:"Compared the requirements in 4 descriptions".into(),
                code:Some("const { jobs } = index.search({ remote: true });\n\
                    const ids = jobs.map(job => job.id);\n\
                    return index.details({ ids }).jobs\n  .filter(job => /Kafka/i.test(job.text))\n  .map(job => job.id);".into()),
                filters:None,
            },
        ];
        let turn=Turn{
            id:9, started:now(),status:"done".into(),question:QUESTION.into(),
            answer:"Two roles mention Kafka. Northwind focuses on payments APIs. Cobalt focuses on streaming data.".into(),
            steps,cards,
        };
        self.app.agent.ready(History {
            provider: Provider::ChatGpt,
            current: Some(7),
            turns: vec![turn],
        });
        self.frame(vec![]);
        self.frame(vec![]);
    }
}

#[test]
fn agent_keyboard_starters_and_metered_confirmation() -> Result<()> {
    let mut w = Window::new(1240., 748.)?;
    w.point("Offline  ·  Saved chats only");
    w.show_connected();
    let selection = w.app.selected;
    w.click("Find my strongest matches");
    assert!(w.app.agent.draft.starts_with("Find my five"));
    assert!(w.app.agent.typing(&w.ctx));
    assert!(w.app.hub.busy.is_none());
    w.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(w.app.selected, selection);
    w.key(Key::Enter, Modifiers::SHIFT);
    assert!(w.app.agent.draft.contains('\n'));
    assert!(!w.app.show_detail);
    w.click("Use filters");
    assert!(w.app.chat_task().filters.is_none());
    w.app.agent.provider = Provider::OpenRouter;
    w.app.agent.focus = true;
    w.frame(vec![]);
    w.key(Key::Enter, Modifiers::COMMAND);
    assert!(w.app.agent.confirming());
    assert!(w.app.hub.busy.is_none());
    assert!(
        w.result
            .platform_output
            .commands
            .iter()
            .all(|c| !matches!(c, OutputCommand::OpenUrl(_)))
    );
    w.frame(vec![]);
    w.click("Cancel");
    assert!(!w.app.agent.confirming());
    assert!(!w.app.agent.draft.is_empty());
    assert!(w.app.hub.busy.is_none());
    w.key(Key::J, Modifiers::COMMAND);
    assert!(!w.app.agent.open);
    Ok(())
}

#[test]
fn agent_shortlist_roundtrip_preserves_filters_and_routes_review() -> Result<()> {
    let mut w = Window::new(1408., 832.)?;
    w.show_connected();
    w.example();
    let original = w.app.criteria.clone();
    w.click("View 2 in Jobs");
    w.ready();
    assert_eq!(w.app.results.jobs.len(), 2);
    assert!(w.app.picks.is_some());
    w.click("Review with AI");
    assert!(w.app.hub.preview.is_some());
    w.key(Key::Escape, Modifiers::NONE);
    assert!(w.app.hub.preview.is_none());
    assert!(w.app.hub.busy.is_none());
    w.click("Back to search");
    w.ready();
    assert_eq!(w.app.criteria, original);
    assert_eq!(w.app.results.jobs.len(), 4);
    w.click("Cobalt");
    w.ready();
    assert!(w.app.show_detail);
    assert_eq!(
        w.app.detail.as_ref().unwrap().body.url,
        "https://example.org/job/1"
    );
    assert_eq!(w.app.criteria, original);
    Ok(())
}

#[test]
fn compact_panel_trace_opens_exact_filters_and_searches() -> Result<()> {
    let mut w = Window::new(790., 620.)?;
    assert!(w.app.agent.full_screen());
    w.example();
    w.click("2 steps   ·   Code Mode");
    w.frame(vec![]);
    w.click("Use these filters in Jobs");
    w.ready();
    assert!(!w.app.agent.open);
    assert!(w.app.criteria.remote && w.app.requested.remote);
    assert!(w.app.criteria.us && w.app.criteria.open);
    assert!(w.app.picks.is_none());
    Ok(())
}

mod preview;

/// A regression check for the full view, independent of network and GPU.
/// Run in release mode with --ignored --nocapture to print wall times.
#[test]
#[ignore = "timing harness"]
fn long_chat_frames() -> Result<()> {
    let mut w = Window::new(1408., 864.)?;
    w.show_connected();
    w.example();
    let base = w.app.agent.history.turns[0].clone();
    for count in [1, 5, 25] {
        let mut turns = vec![];
        for n in 1..=30 {
            let mut t = base.clone();
            t.id = n;
            t.cards=(0..count).map(|i|{
                let mut c=base.cards[0].clone();
                c.note=format!("{} Confirm whether this is a remote role. Check location, on-call, and scope of team ownership. {n}/{i}",c.note);
                c.id=i+1;
                c
            }).collect();
            turns.push(t);
        }
        w.app.agent.history.turns = turns;
        w.app.agent.heights.clear();
        w.app.agent.reveal = true;
        for _ in 0..8 {
            w.frame(vec![]);
        }
        let mut times = vec![];
        for _ in 0..200 {
            let start = Instant::now();
            w.frame(vec![]);
            times.push(start.elapsed().as_micros());
        }
        times.sort_unstable();
        println!(
            "30 turns * {count} cards, build frame CPU us   median={} p95={} worst={}",
            times[99], times[189], times[199]
        );
    }
    Ok(())
}

#[test]
fn long_thread_reveals_the_newest_turn_and_keeps_it_interactive() -> Result<()> {
    let mut w = Window::new(1408., 832.)?;
    w.example();
    let t = w.app.agent.history.turns[0].clone();
    w.app.agent.history.turns = (1..=30)
        .map(|id| {
            let mut v = t.clone();
            v.question = format!("Comparison number {id}");
            v.cards[0].note = format!("Shortlist number {id}");
            // The last answer must be taller than the viewport for its
            // question to reach the top before hitting the bottom stop.
            for extra in [101, 102] {
                let mut card = v.cards[1].clone();
                card.id = extra;
                v.cards.push(card);
            }
            v.id = id;
            v
        })
        .collect();
    w.app.agent.heights.clear();
    w.app.agent.reveal = true;
    for _ in 0..6 {
        w.frame(vec![]);
    }
    let pos = w.point("Comparison number 30");
    assert!(
        pos.y < 205.,
        "expected latest question near top, got {pos:?}"
    );
    let card = w.point("Shortlist number 30");
    w.frame(vec![]);
    assert!(card.distance(w.point("Shortlist number 30")) < 1.);
    w.click("Shortlist number 30");
    w.ready();
    assert!(w.app.show_detail && w.app.picks.is_some());
    Ok(())
}

#[test]
fn drafts_do_not_leak_between_chats_or_on_profile_changes() {
    let mut p = Panel {
        draft: "new question".into(),
        ..Default::default()
    };
    p.ready(History {
        current: Some(2),
        ..Default::default()
    });
    assert!(p.draft.is_empty());
    p.draft = "follow-up".into();
    p.new_chat();
    assert_eq!(p.draft, "new question");
    p.ready(History {
        current: Some(2),
        ..Default::default()
    });
    assert_eq!(p.draft, "follow-up");
    p.reset();
    assert!(p.drafts.is_empty() && p.draft.is_empty());
    assert!(p.history.current.is_none());
}

#[test]
fn history_can_open_an_older_conversation_and_confirms_before_deleting() -> Result<()> {
    let mut w = Window::new(1408., 832.)?;
    let current = w.app.current_profile().unwrap();
    let path = w._dir.path().join("index.db");
    let db = rusqlite::Connection::open(&path)?;
    for n in 1..=41 {
        db.execute(
            "INSERT INTO agent_threads(profile,provider,title,updated) VALUES(?1,'ChatGPT',?2,?3)",
            rusqlite::params![current, format!("Search number {n}"), n],
        )?;
        db.execute("INSERT INTO agent_turns(thread,started,ended,status,question,answer) VALUES(?1,1,2,'done',?2,'Finished')",rusqlite::params![db.last_insert_rowid(),format!("Message {n}")])?;
    }
    let history = pos2(w.size.x - PAD - 3. * 34. - 12., shell::HEADER + HEAD / 2.);
    w.click_at(history);
    w.ready();
    assert!(w.app.agent.page == Screen::History);
    assert_eq!(w.app.agent.chats.threads.len(), 40);
    w.click("Older");
    w.ready();
    assert_eq!(w.app.agent.chats.threads.len(), 1);
    w.click("Search number 1");
    w.ready();
    w.point("Message 1");
    w.click_at(history);
    w.ready();
    w.click("Older");
    w.ready();
    let trash = pos2(w.size.x - PAD - 19., w.point("Search number 1").y + 9.);
    w.click_at(trash);
    assert!(w.app.agent.confirming());
    w.click("Cancel");
    assert!(
        Store::connect(&path)?
            .agent_history(Some(current), Some(1))
            .is_ok()
    );
    w.click_at(trash);
    w.frame(vec![]);
    w.click("Delete chat");
    w.ready();
    let saved = Store::connect(&path)?;
    assert!(saved.agent_history(Some(current), Some(1)).is_err());
    assert!(saved.agent_chats(Some(current), 1)?.threads.is_empty());
    assert!(saved.activity()?.is_empty());
    Ok(())
}

impl Window {
    fn daily_ready(&mut self, preview: bool) {
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            self.frame(vec![]);
            let ready = self.app.daily.ready && !self.app.daily.busy && !self.app.pending;
            let checked =
                self.result.shapes.iter().any(
                    |s| matches!(&s.shape,Shape::Text(t) if t.galley.text().contains("eligible")),
                );
            if ready && (!preview || checked) {
                break;
            }
            assert!(
                Instant::now() < until,
                "Daily did not settle: {:?}",
                self.app.notice
            );
            std::thread::yield_now();
        }
        self.frame(vec![Event::PointerGone]);
        self.frame(vec![]);
    }

    fn daily_example(&mut self) {
        self.show_connected();
        self.example();
        let mut draft = j1r::daily::Plan::from_filters(self.app.criteria.clone());
        draft.name = "Backend & infrastructure".into();
        draft.preferred = vec!["Rust".into(), "Kafka".into(), "APIs".into()];
        draft.criteria.remote = true;
        draft.minute = Some(510);
        let turn = self.app.agent.history.turns.last_mut().unwrap();
        turn.question =
            "Every day at 8:30 AM, find up to five remote engineering jobs. Prefer backend work, Rust and Kafka.".into();
        turn.answer="I drafted a search for 8:30 AM. Review the filters and the first four matches before starting.".into();
        turn.steps = vec![Trace {
            label: "Search draft".into(),
            detail: "4 roles checked".into(),
            code: None,
            filters: None,
            proposal: Some(Box::new(draft)),
        }];
        turn.cards.clear();
        self.app.agent.heights.clear();
        self.frame(vec![]);
        self.frame(vec![]);
    }
}

#[test]
fn daily_agent_to_delivery_feedback_reader_and_return() -> Result<()> {
    let mut w = Window::new(1280., 748.)?;
    let original = w.app.criteria.clone();
    w.daily_example();
    w.click("Review search");
    w.daily_ready(true);
    assert!(w.app.tab == Tab::Daily && w.app.agent.open);
    assert!(w.app.daily.inbox.searches.is_empty());
    w.click("Start daily search");
    w.daily_ready(false);
    assert_eq!(w.app.daily.inbox.history[0].report.picks.len(), 4);
    w.click("View in Jobs");
    w.ready();
    assert!(
        w.app
            .picks
            .as_ref()
            .is_some_and(|p| p.back == ReturnTo::Daily)
    );
    w.click("Save");
    w.daily_ready(false);
    assert_eq!(w.app.daily.inbox.marks.len(), 1);
    for (icon, expected) in [
        (Icon::ThumbsUp, j1r::daily::Mark::SavedMore),
        (Icon::ThumbsDown, j1r::daily::Mark::SavedLess),
        (Icon::ThumbsDown, j1r::daily::Mark::Saved),
    ] {
        w.click(&char::from(icon).to_string());
        w.daily_ready(false);
        assert_eq!(w.app.daily.inbox.feedback[0].mark, expected);
    }
    w.click("Back to Daily");
    w.daily_ready(false);
    assert!(w.app.tab == Tab::Daily);
    w.click("Saved jobs");
    w.frame(vec![]);
    w.click("Undo");
    w.daily_ready(false);
    assert!(w.app.daily.inbox.marks.is_empty());
    assert_eq!(w.app.criteria, original);
    w.click("Backend & infrastructure");
    w.daily_ready(false);
    w.click("Check now");
    w.daily_ready(false);
    assert_eq!(w.app.daily.inbox.history.len(), 1);
    w.click("Edit");
    w.daily_ready(true);
    w.click("Daily shortlist");
    w.daily_ready(true);
    w.click("Save changes");
    w.daily_ready(false);
    assert_eq!(w.app.daily.inbox.search().unwrap().plan.minute, None);
    Ok(())
}

#[test]
fn daily_starter_and_manual_search_work_in_a_compact_window() -> Result<()> {
    let mut w = Window::new(790., 620.)?;
    w.key(Key::Num5, Modifiers::COMMAND);
    w.daily_ready(false);
    w.click("Describe to Agent");
    w.frame(vec![]);
    assert!(w.app.agent.open && w.app.agent.draft.contains("Every morning"));
    assert!(w.app.agent.ignore_filters);
    w.key(Key::J, Modifiers::COMMAND);
    w.click("Review my filters");
    w.daily_ready(true);
    w.click("Daily shortlist");
    w.daily_ready(true);
    w.click("Save search");
    w.daily_ready(false);
    assert_eq!(w.app.daily.inbox.search().unwrap().plan.minute, None);
    assert!(w.app.daily.inbox.search().unwrap().plan.criteria.us);
    w.click("Senior Backend Engineer");
    w.ready();
    assert!(w.app.show_detail && w.app.picks.is_some());
    w.key(Key::Escape, Modifiers::NONE);
    w.click("Back to Daily");
    w.daily_ready(false);
    assert!(w.app.tab == Tab::Daily);
    Ok(())
}

#[test]
fn daily_profile_starter_budget_pause_feedback_and_delete() -> Result<()> {
    use j1r::daily::schedule::Schedule;
    let mut w = Window::new(1408., 864.)?;
    w.key(Key::Num5, Modifiers::COMMAND);
    w.daily_ready(false);
    w.click("Use my profile");
    w.daily_ready(true);
    assert!(w.app.daily.inbox.searches.is_empty());
    w.click("Start daily search");
    w.daily_ready(false);
    let s = w.app.daily.inbox.search().unwrap();
    assert!(s.plan.criteria.roles.contains("Backend Software Engineer"));
    let name = s.plan.name.clone();
    assert!(s.review_model.is_none());
    w.click("Local ranking · $0");
    w.frame(vec![]);
    w.point("Scheduled review budget");
    w.point("Open the default index online to enable scheduled reviews.");
    w.click("Close");
    w.frame(vec![]);
    w.click("Offline");
    w.frame(vec![]);
    w.point("Search while Job Index is closed");
    w.click("Done");
    w.frame(vec![]);
    for (icon, pause) in [(Icon::Pause, true), (Icon::Play, false)] {
        w.click(&char::from(icon).to_string());
        w.daily_ready(false);
        assert_eq!(
            matches!(
                w.app.daily.inbox.search().unwrap().schedule,
                Schedule::Paused { .. }
            ),
            pause
        );
    }
    w.click("View in Jobs");
    w.ready();
    w.click("Dismiss");
    w.daily_ready(false);
    assert_eq!(
        w.app.daily.inbox.feedback[0].mark,
        j1r::daily::Mark::Dismissed
    );
    w.click("Back to Daily");
    w.daily_ready(false);
    w.click("Undo");
    w.daily_ready(false);
    assert!(w.app.daily.inbox.marks.is_empty());
    w.click(&char::from(Icon::ListRestart).to_string());
    w.daily_ready(false);
    assert!(w.app.daily.inbox.history[0].report.reranked);
    for (text, kept) in [("Cancel", true), ("Delete search", false)] {
        w.click(&char::from(Icon::Trash2).to_string());
        w.frame(vec![]);
        w.point("Delete saved search?");
        w.click(text);
        w.daily_ready(false);
        assert_eq!(
            w.app
                .daily
                .inbox
                .searches
                .iter()
                .any(|s| s.plan.name == name),
            kept
        );
    }
    Ok(())
}

#[test]
#[ignore = "timing harness"]
fn daily_frames() -> Result<()> {
    fn measure(w: &mut Window, state: &str) {
        for _ in 0..8 {
            w.frame(vec![]);
        }
        let mut times = Vec::new();
        for n in 0..300 {
            let t = Instant::now();
            w.frame(vec![Event::PointerMoved(pos2(
                600.,
                300. + (n % 500) as f32,
            ))]);
            times.push(t.elapsed().as_micros());
        }
        times.sort_unstable();
        println!(
            "{state} · 300 CPU frames µs · median={} p95={} worst={}",
            times[149], times[284], times[299]
        );
    }
    let mut w = Window::new(1408., 864.)?;
    w.daily_example();
    w.click("Review search");
    w.daily_ready(true);
    measure(&mut w, "Chat and preview");
    w.click("Search settings");
    w.daily_ready(true);
    measure(&mut w, "Settings, chat and preview");
    w.key(Key::J, Modifiers::COMMAND);
    w.daily_ready(true);
    measure(&mut w, "Settings and preview");
    w.click("Start daily search");
    w.daily_ready(false);
    w.app.notice = None;
    let base = &mut w.app.daily.inbox.history[0];
    let sample = base.report.picks.clone();
    base.report.picks = (0..25)
        .map(|i| {
            let mut pick = sample[i % 4].clone();
            pick.job.id = (i + 1) as i64;
            pick
        })
        .collect();
    w.app.daily.inbox.history = (1..=30)
        .rev()
        .map(|id| {
            let mut d = base.clone();
            d.id = id;
            d
        })
        .collect();
    measure(&mut w, "30 deliveries · 25 picks each");
    Ok(())
}

mod workspace;
