use super::*;
use j1r::{catalog::CATALOG, roles, store::Board};

mod preview;
mod settings;

pub(super) struct Editor {
    pub origin: Option<i64>,
    pub drawer: bool,
    pub return_chat: bool,
    key: Option<SearchKey>,
    original: Plan,
    plan: Plan,
    daily: bool,
    time: String,
    fields: [String; 5],
    company: String,
    last: Option<Plan>,
    due: Option<Instant>,
    ticket: Option<u64>,
    preview: Option<Report>,
    error: Option<String>,
}

impl Editor {
    pub fn new(plan: Plan, key: Option<SearchKey>, origin: Option<i64>) -> Self {
        let fields = [
            &plan.title_any,
            &plan.exclude_title,
            &plan.locations,
            &plan.required,
            &plan.preferred,
        ]
        .map(|terms| terms.join(", "));
        Self {
            origin,
            drawer: false,
            return_chat: false,
            key,
            fields,
            daily: plan.minute.is_some(),
            time: schedule::clock(plan.minute.unwrap_or(480)),
            original: plan.clone(),
            plan,
            company: String::new(),
            last: None,
            due: None,
            ticket: None,
            preview: None,
            error: None,
        }
    }
    pub fn modified(&self) -> bool {
        self.current().as_ref().ok() != Some(&self.original)
    }
    pub fn refresh(&mut self) {
        self.last = None;
        self.ticket = None;
        self.due = None;
        self.preview = None;
        self.error = None;
    }
    fn current(&self) -> Result<Plan> {
        let mut p = self.plan.clone();
        p.name = p.name.trim().to_owned();
        p.minute = if self.daily {
            Some(schedule::minute(&self.time)?)
        } else {
            None
        };
        [
            p.title_any,
            p.exclude_title,
            p.locations,
            p.required,
            p.preferred,
        ] = self.fields.each_ref().map(|s| {
            s.split([',', '\n'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        });
        p.validate()?;
        Ok(p)
    }
    pub fn preview(
        &mut self,
        ctx: &Context,
        send: &Sender<Job>,
        serial: &mut u64,
        profile: Option<i64>,
    ) {
        let p = match self.current() {
            Ok(plan) => plan,
            Err(e) => {
                self.refresh();
                self.error = Some(e.to_string());
                return;
            }
        };
        if !self.last.as_ref().is_some_and(|last| p.same_preview(last)) {
            let first = self.last.is_none();
            self.last = Some(p.clone());
            self.preview = None;
            self.ticket = None;
            self.error = None;
            self.due = Some(Instant::now() + Duration::from_millis(if first { 0 } else { 180 }));
            ctx.request_repaint();
        }
        if let Some(at) = self.due {
            if at <= Instant::now() {
                self.due = None;
                *serial += 1;
                self.ticket = Some(*serial);
                if send
                    .send(Job::Preview(*serial, profile, Box::new(p)))
                    .is_err()
                {
                    self.error = Some("Reopen Job Index to preview your search.".into());
                }
            } else {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }
    }
    pub fn receive(&mut self, serial: u64, result: Result<Report>) {
        if self.ticket == Some(serial) {
            self.ticket = None;
            match result {
                Ok(r) => self.preview = Some(r),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }
    pub fn layout(&self, r: Rect, agent: bool) -> Workspace {
        Workspace::new(r, agent, self.drawer)
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        space: &Workspace,
        inbox: &Inbox,
        busy: bool,
        boards: &[Board],
        logos: &mut Logos,
    ) -> Option<Intent> {
        let saved = inbox.searches.iter().find(|s| Some(s.key) == self.key);
        let paused = saved.is_some_and(|s| matches!(s.schedule, Schedule::Paused { .. }));
        let metered = saved.is_some_and(|s| s.review_model.is_some());
        if let Some(panel) = space.settings {
            let pad = if panel.width() < 430. { 22. } else { 32. };
            let inner = panel.shrink2(vec2(pad, 0.));
            let mut form = region(
                ui,
                "editor",
                Rect::from_min_max(inner.min, inner.max + vec2(12., 0.)),
            );
            form.set_clip_rect(panel.intersect(ui.clip_rect()));
            ScrollArea::vertical()
                .id_salt(("criteria", self.key.map(|k| k.id), self.origin))
                .auto_shrink([false, false])
                .show(&mut form, |ui| {
                    ui.set_width(inner.width());
                    self.controls(ui, boards, paused);
                });
            vline(ui, panel.right(), panel.top(), panel.bottom());
        }

        let plan = self.current().ok();
        let ready = self.preview.is_some()
            && plan
                .as_ref()
                .zip(self.last.as_ref())
                .is_some_and(|(p, last)| p.same_preview(last));
        let mut intent = self
            .samples(ui, space.jobs, logos, metered)
            .filter(|_| ready && !busy);

        let bar = space.bar;
        let narrow = bar.width() < 980.;
        let pad = if narrow { 18. } else { 26. };
        let edge = bar.right() - pad;
        let y = bar.center().y;
        let toggle = rect(
            bar.left() + pad,
            y - 19.,
            if narrow { 142. } else { 156. },
            38.,
        );
        let (text, glyph) = match (space.agent, space.settings, space.chat) {
            (false, ..) => ("Open chat", Icon::MessageSquareText),
            (_, None, _) => ("Search settings", Icon::SlidersHorizontal),
            (_, _, None) => ("Back to chat", Icon::ArrowLeft),
            _ => ("Hide settings", Icon::PanelLeftClose),
        };
        if action(ui, toggle, text, Some(glyph), false).clicked() {
            ui.memory_mut(|m| m.stop_text_input());
            if space.agent {
                self.drawer = !self.drawer;
            } else {
                self.drawer = false;
                intent = Some(Intent::Chat);
            }
        }
        let primary = rect(edge - 176., y - 19., 176., 38.);
        let cancel = rect(primary.left() - 96., y - 19., 84., 38.);
        let x = toggle.right() + if narrow { 16. } else { 26. };
        self.heading(
            ui,
            rect(x, bar.top(), cancel.left() - x - 14., bar.height()),
            paused,
        );
        hline(ui, bar.left(), bar.bottom(), bar.right());

        let save = if self.key.is_some() {
            "Save changes"
        } else if self.daily {
            "Start daily search"
        } else {
            "Save search"
        };
        let mut actions = region(ui, "review-actions", cancel.union(primary).expand(2.));
        if busy {
            actions.disable();
        }
        if action(&mut actions, cancel, "Cancel", None, false).clicked() {
            intent = Some(Intent::Cancel);
        }
        if !ready {
            actions.disable();
        }
        let glyph = if self.daily && !paused {
            Icon::CalendarCheck
        } else {
            Icon::Bookmark
        };
        if action(&mut actions, primary, save, Some(glyph), true).clicked()
            && let Some(plan) = plan
        {
            intent = Some(Intent::Work(Job::Save(
                inbox.profile,
                self.key,
                Box::new(plan),
            )));
        }
        intent
    }

    fn heading(&self, ui: &mut Ui, r: Rect, paused: bool) {
        let compact = r.width() < 400.;
        let name = self.plan.name.trim();
        let name = if name.is_empty() {
            "Untitled search"
        } else {
            name
        };
        let days = self.plan.criteria.days.unwrap_or(7);
        let day = if days == 1 { "day" } else { "days" };
        let n = self.plan.size;
        let unit = if n == 1 { "job" } else { "jobs" };
        let place = if self.plan.criteria.remote {
            "Remote US"
        } else {
            "US only"
        };
        let when = if !self.daily {
            "Manual".into()
        } else if paused {
            "Paused".into()
        } else if let Ok(minute) = schedule::minute(&self.time) {
            format!("Daily at {} local", schedule::clock(minute))
        } else {
            "Set a valid time".into()
        };
        let regular =
            format!("{when}   ·   Up to {n} {unit}   ·   {place}   ·   Last {days} {day}");
        let mut full = regular.clone();
        if self.plan.backend_only {
            full.push_str("   ·   Backend required");
        }
        if self.plan.criteria.internship {
            full.push_str("   ·   Internships only");
        }
        let summary = if compact {
            format!(
                "{}  ·  {n} {unit}  ·  {place}  ·  {days} {day}",
                when.trim_end_matches(" local").replace(" at ", " ")
            )
        } else {
            if ui
                .painter()
                .layout_no_wrap(full.clone(), normal(13.5), MUTED)
                .size()
                .x
                <= r.width()
            {
                full.clone()
            } else {
                regular
            }
        };
        let center = r.left_center();
        clipped(
            ui,
            center - vec2(0., 11.),
            r.width(),
            name,
            display(if compact { 21. } else { 24. }),
            INK,
        );
        clipped(
            ui,
            center + vec2(0., 15.),
            r.width(),
            &summary,
            normal(if compact { 12.5 } else { 13.5 }),
            MUTED,
        );
        ui.interact(r, ui.id().with("search-summary"), Sense::hover())
            .on_hover_text(format!("{name}\n{full}"));
    }
}

/// Opening settings never moves the shortlist. Below three readable columns
/// the drawer occupies the conversation's space until the user returns.
pub(super) struct Workspace {
    bar: Rect,
    settings: Option<Rect>,
    jobs: Rect,
    pub chat: Option<Rect>,
    agent: bool,
}

impl Workspace {
    fn new(r: Rect, agent: bool, drawer: bool) -> Self {
        let bar = rect(
            r.left(),
            r.top(),
            r.width(),
            if r.height() < 630. { 72. } else { 82. },
        );
        let body = Rect::from_min_max(bar.left_bottom(), r.right_bottom());
        let split = if agent {
            body.right() - results_width(body.width())
        } else {
            body.left() + (body.width() * 0.47).round().clamp(376., 610.)
        };
        let jobs = Rect::from_min_max(pos2(split, body.top()), body.max);
        let left = Rect::from_min_max(body.min, jobs.left_bottom());
        let width = (body.width() * 0.27).round().clamp(348., 400.);
        let inline = left.width() >= width + 420.;
        let settings = if !agent || (drawer && !inline) {
            Some(left)
        } else if drawer {
            Some(rect(left.left(), left.top(), width, left.height()))
        } else {
            None
        };
        let chat = (agent && (!drawer || inline))
            .then(|| Rect::from_min_max(settings.map_or(left.min, |s| s.right_top()), left.max));
        Self {
            bar,
            settings,
            jobs,
            chat,
            agent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_keeps_preview_stationary_and_panes_readable() {
        for width in 790..=2560 {
            let r = rect(0., 58., width as f32, 562.);
            let closed = Workspace::new(r, true, false);
            let open = Workspace::new(r, true, true);
            let manual = Workspace::new(r, false, false);
            assert_eq!(closed.jobs, open.jobs);
            assert!(closed.chat.is_some() && closed.settings.is_none());
            assert!(open.settings.is_some());
            assert!(manual.settings.is_some() && manual.chat.is_none());
            for layout in [closed, open, manual] {
                let mut edge = r.left();
                for (pane, min) in [
                    (layout.settings, 348.),
                    (layout.chat, 416.),
                    (Some(layout.jobs), 374.),
                ] {
                    if let Some(pane) = pane {
                        assert_eq!(pane.left(), edge);
                        assert_eq!(pane.top(), layout.bar.bottom());
                        assert_eq!(pane.bottom(), r.bottom());
                        assert!(pane.width() >= min);
                        edge = pane.right();
                    }
                }
                assert_eq!(edge, r.right());
            }
        }
    }

    #[test]
    fn only_ranking_edits_trigger_rechecks_and_stale_results_are_fenced() {
        let (send, requests) = std::sync::mpsc::channel();
        let ctx = Context::default();
        let mut serial = 0;
        let mut e = Editor::new(Plan::from_filters(Criteria::default()), None, None);
        e.preview(&ctx, &send, &mut serial, None);
        assert!(matches!(requests.try_recv(), Ok(Job::Preview(1, None, _))));
        e.plan.name = "A new search name".to_owned();
        e.time = "07:00".to_owned();
        e.daily = true;
        e.preview(&ctx, &send, &mut serial, None);
        assert!(e.due.is_none() && requests.try_recv().is_err());
        e.receive(1, Ok(Report::default()));
        assert!(e.preview.is_some());
        e.plan.size = 7;
        e.preview(&ctx, &send, &mut serial, None);
        assert!(e.due.is_some() && e.preview.is_none());
        e.due = Some(Instant::now());
        e.preview(&ctx, &send, &mut serial, None);
        assert!(matches!(requests.try_recv(), Ok(Job::Preview(2, None, _))));
        e.fields[3] = "PostgreSQL".into();
        e.preview(&ctx, &send, &mut serial, None);
        e.receive(2, Ok(Report::default()));
        assert!(e.preview.is_none());
        e.time = "91:09".into();
        e.preview(&ctx, &send, &mut serial, None);
        assert!(e.error.is_some() && e.due.is_none() && e.ticket.is_none());
    }
}
