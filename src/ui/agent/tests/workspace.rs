//! Exercise the real desktop widgets and the offline Daily worker together.
use super::*;

impl Window {
    fn visible(&self, value: &str) -> bool {
        self.result.shapes.iter().any(|s| matches!(&s.shape,Shape::Text(t)
            if t.galley.text()==value && t.visual_bounding_rect().intersect(s.clip_rect).is_positive()))
    }
    fn review(width: f32, height: f32) -> Result<Self> {
        let mut w = Self::new(width, height)?;
        w.daily_example();
        w.click("Review search");
        w.daily_ready(true);
        assert!(w.app.agent.open && w.app.daily.editing());
        assert_eq!(w.app.daily.origin(), Some(9));
        assert!(!w.visible("Review search"));
        assert!(w.visible("Search settings") && !w.visible("Search name"));
        Ok(w)
    }
}

#[test]
fn editing_filters_refreshes_jobs_while_protecting_the_unsent_message() -> Result<()> {
    let mut w = Window::review(1240., 748.)?;
    let first = w.point("Senior Backend Engineer");
    let message = "Focus on data infrastructure.";
    w.click("Ask about jobs…");
    w.frame(vec![Event::Text(message.into())]);
    assert_eq!(w.app.agent.draft, message);
    let filters = w.app.criteria.clone();
    w.click("Search settings");
    w.daily_ready(true);
    let text = w.point(message);
    assert!(w.point("Search name").x < text.x && text.x < first.x);
    assert_eq!(first, w.point("Senior Backend Engineer"));
    w.click("Internships only");
    assert!(!w.visible("Senior Backend Engineer"));
    w.click("Start daily search");
    w.daily_ready(true);
    w.point("No matches right now");
    w.click("Internships only");
    w.daily_ready(true);
    w.click("Daily shortlist");
    w.key(Key::Escape, Modifiers::NONE);
    w.daily_ready(true);
    assert!(w.app.agent.open && !w.visible("Search name"));
    assert_eq!(w.point("Senior Backend Engineer"), first);
    assert!(w.visible("Save search"));
    assert_eq!(w.app.agent.draft, message);
    assert_eq!(w.app.criteria, filters);
    assert!(w.app.daily.inbox.searches.is_empty());
    assert!(w.app.hub.busy.is_none());
    Ok(())
}

#[test]
fn compact_settings_return_to_chat_and_block_an_invalid_schedule() -> Result<()> {
    let mut w = Window::review(790., 620.)?;
    w.click("Search settings");
    w.daily_ready(true);
    w.point("Back to chat");
    assert!(!w.visible("Ask about jobs…"));
    w.click("08:30");
    w.key(Key::A, Modifiers::COMMAND);
    w.frame(vec![Event::Text("25:99".into())]);
    w.frame(vec![]);
    w.point("Use a time from 00:00 to 23:59.");
    w.click("Back to chat");
    w.point("Ask about jobs…");
    w.point("Use a time from 00:00 to 23:59.");
    w.click("Start daily search");
    assert!(w.app.daily.editing() && w.app.daily.inbox.searches.is_empty());
    w.click("Search settings");
    w.point("25:99");
    w.click("Daily shortlist");
    w.daily_ready(true);
    w.click("Back to chat");
    w.point("Save search");
    w.click("Cancel");
    w.frame(vec![]);
    w.point("Discard your edits?");
    w.click("Keep editing");
    w.point("Save search");
    w.click("Cancel");
    w.frame(vec![]);
    w.click("Discard edits");
    w.daily_ready(false);
    assert!(w.app.agent.open && !w.app.daily.editing());
    assert!(w.app.daily.inbox.searches.is_empty());
    Ok(())
}

#[test]
fn opening_a_preview_and_returning_preserves_the_draft_and_drawer() -> Result<()> {
    for (width, height) in [(1240., 748.), (790., 620.)] {
        let mut w = Window::review(width, height)?;
        let criteria = w.app.criteria.clone();
        w.click("Search settings");
        w.daily_ready(true);
        w.click("Daily shortlist");
        w.daily_ready(true);
        w.click("Senior Backend Engineer");
        w.ready();
        assert!(
            w.app.show_detail
                && w.app
                    .picks
                    .as_ref()
                    .is_some_and(|p| p.back == ReturnTo::Daily)
        );
        assert_eq!(
            w.app.detail.as_ref().unwrap().body.url,
            "https://example.org/job/0"
        );
        assert!(!w.app.agent.open);
        assert!(w.visible("Back to Daily") && w.visible("All results"));
        w.click("Back to Daily");
        w.daily_ready(true);
        assert!(w.app.agent.open && w.app.tab == Tab::Daily);
        assert!(w.visible("Save search") && w.visible("Search name"));
        w.key(Key::Escape, Modifiers::NONE);
        assert!(w.visible("Ask about jobs…"));
        assert_eq!(w.app.criteria, criteria);
        assert!(w.app.daily.inbox.searches.is_empty());
    }
    Ok(())
}

#[test]
fn a_second_proposal_cannot_silently_replace_changed_filters() -> Result<()> {
    let mut w = Window::review(1440., 900.)?;
    w.click("Search settings");
    w.click("Daily shortlist");
    w.click("Hide settings");
    w.daily_ready(true);
    let mut next = w.app.agent.history.turns.last().unwrap().clone();
    next.id = 10;
    next.steps[0].proposal.as_mut().unwrap().name = "Morning jobs".into();
    w.app.agent.ready(History {
        current: Some(8),
        turns: vec![next],
        ..Default::default()
    });
    w.frame(vec![]);
    w.frame(vec![]);
    w.click("Review search");
    w.frame(vec![]);
    w.point("Replace your draft?");
    w.click("Keep editing");
    assert_eq!(w.app.daily.origin(), Some(9));
    assert!(w.visible("Save search"));
    w.click("Review search");
    w.frame(vec![]);
    w.click("Replace draft");
    w.daily_ready(true);
    assert!(w.visible("Morning jobs") && w.visible("Start daily search"));
    assert!(!w.visible("Review search"));
    assert_eq!(w.app.daily.origin(), Some(10));
    assert!(w.app.daily.inbox.searches.is_empty());
    Ok(())
}

#[test]
fn expanded_results_live_on_the_right_and_return_to_the_same_chat() -> Result<()> {
    for (width, height) in [(1240., 748.), (790., 620.)] {
        let mut w = Window::new(width, height)?;
        w.example();
        if width >= MIN_DOCK {
            w.click(&char::from(Icon::Maximize2).to_string());
            w.frame(vec![]);
        }
        w.point("Jobs from this reply");
        assert!(w.point(QUESTION).x < w.point("Cobalt").x);
        w.click("Cobalt");
        w.ready();
        assert!(w.app.show_detail);
        assert_eq!(
            w.app.detail.as_ref().unwrap().body.url,
            "https://example.org/job/1"
        );
        assert!(w.visible("Back to chat") && w.visible("All results"));
        w.click("Back to chat");
        w.ready();
        w.point("Jobs from this reply");
        w.point("Northwind");
        w.point(QUESTION);
        assert!(w.app.agent.full_screen());
        if width >= MIN_DOCK {
            w.click(&char::from(Icon::Minimize2).to_string());
            w.frame(vec![]);
            assert!(!w.visible("Jobs from this reply"));
            w.point("View 2 in Jobs");
        }
    }
    Ok(())
}

#[test]
fn stepper_and_keyboard_changes_rerank_and_survive_a_drawer_round_trip() -> Result<()> {
    let mut w = Window::review(1240., 748.)?;
    w.click("Search settings");
    w.daily_ready(true);
    let limit = w.point("5");
    let days = w.point("7");
    w.click_at(limit + vec2(-32., 0.));
    w.click_at(days + vec2(32., 0.));
    w.daily_ready(true);
    w.point("4");
    w.point("8");
    w.click("4");
    w.key(Key::A, Modifiers::COMMAND);
    w.frame(vec![Event::Text("1".into())]);
    w.key(Key::Enter, Modifiers::NONE);
    w.daily_ready(true);
    w.point("1");
    w.point("Senior Backend Engineer");
    assert!(!w.visible("Platform Engineer"));
    w.scroll(pos2(210., 520.), -1600.);
    w.click("e.g. Rust, Kafka");
    w.frame(vec![Event::Text("Terraform".into())]);
    w.daily_ready(true);
    w.point("No matches right now");
    w.key(Key::Escape, Modifiers::NONE);
    w.point("Ask about jobs…");
    assert!(!w.visible("Terraform"));
    w.click("Search settings");
    w.daily_ready(true);
    w.point("Terraform");
    w.size = vec2(790., 620.);
    w.daily_ready(true);
    w.point("Back to chat");
    w.key(Key::J, Modifiers::COMMAND);
    w.point("Open chat");
    w.key(Key::J, Modifiers::COMMAND);
    w.point("Ask about jobs…");
    assert!(w.app.daily.inbox.searches.is_empty());
    Ok(())
}

#[test]
fn reviewing_a_previous_turn_lands_on_its_question() -> Result<()> {
    let mut w = Window::new(1240., 748.)?;
    w.daily_example();
    let mut t = w.app.agent.history.turns[0].clone();
    let plan = t.steps[0].proposal.as_deref().unwrap().clone();
    w.app.agent.history.turns = (1..=12)
        .map(|id| {
            t.id = id;
            t.question = format!("Search request {id}");
            t.clone()
        })
        .collect();
    w.app.agent.heights.clear();
    w.frame(vec![]);
    w.app.review_proposal(7, plan);
    w.daily_ready(true);
    w.point("Search request 7");
    assert!(!w.visible("Search request 1") && !w.visible("Search request 12"));
    Ok(())
}
