//! The dock, full-window mode and their shared context/history pages.
use super::*;

impl Desktop {
    pub(in crate::ui) fn agent_dialog(&mut self, ctx: &Context) {
        let Some(check) = &self.agent.confirm else {
            return;
        };
        let mut go = false;
        let mut cancel = false;
        let frame = Frame::window(&ctx.style())
            .inner_margin(22)
            .corner_radius(14);
        let (title, text, button, color) = match check {
            Confirm::Metered(task) => (
                "Send to OpenRouter?",
                format!(
                    "This message can make up to {MODEL_LIMIT} paid requests to {}. \
                     The price depends on token usage. Job reviews require separate approval.",
                    task.provider.generation_model()
                ),
                "Send message",
                PINE,
            ),
            Confirm::Remove(_) => (
                "Delete this chat?",
                "This removes the conversation and its saved job cards from this index. \
                 Your profile, reviews and request history stay in place."
                    .into(),
                "Delete chat",
                RED,
            ),
        };
        let modal = Modal::new(Id::new("agent-confirm"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(390.);
                ui.spacing_mut().item_spacing.y = 12.;
                ui.label(RichText::new(title).font(display(23.)).color(INK));
                body(ui, &text, 15., BODY);
                ui.horizontal(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let action = Button::new(RichText::new(button).color(WHITE)).fill(color);
                        go = ui.add_enabled(self.hub.busy.is_none(), action).clicked();
                    });
                });
            });
        if go {
            match self.agent.confirm.take().unwrap() {
                Confirm::Metered(task) => self.start_agent(task),
                Confirm::Remove(id) => {
                    self.agent.drafts.remove(&Some(id));
                    if self.agent.history.current == Some(id) {
                        self.agent.draft.clear();
                    }
                    self.hub
                        .run(Command::Chat(ChatWork::Remove(self.current_profile(), id)));
                }
            }
        } else if cancel || modal.should_close() {
            self.agent.confirm = None;
        }
    }
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(bold(15.)).color(INK));
}
fn choice(ui: &mut Ui, glyph: Icon, title: &str, desc: &str) -> Response {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 61.), Sense::hover());
    let resp = button(ui, r, title, title);
    ui.painter()
        .rect_filled(r, 9, if resp.hovered() { SELECTED } else { WHITE });
    border(ui, r, 9, if resp.hovered() { EDGE } else { LINE });
    icon(ui, r.left_center() + vec2(22., 0.), glyph, 17., PINE);
    let x = r.left() + 42.;
    clipped(
        ui,
        pos2(x, r.center().y - 10.),
        r.width() - 60.,
        title,
        medium(14.5),
        INK,
    );
    clipped(
        ui,
        pos2(x, r.center().y + 10.),
        r.width() - 59.,
        desc,
        normal(13.),
        MUTED,
    );
    resp
}

impl Desktop {
    pub(in crate::ui) fn agent_view(&mut self, ui: &mut Ui, r: Rect) {
        if !self.agent.loaded && self.hub.busy.is_none() {
            self.hub
                .run(Command::Chat(ChatWork::Load(self.current_profile(), None)));
        }
        let active_profile = self.current_profile().is_some();
        let selected = self.current_job().is_some();
        let idle = self.hub.busy.is_none();
        let offline = self.hub.offline;
        let connected = self.hub.connected(self.agent.provider);
        let days = self.criteria.days.unwrap_or(MAX_DAYS).clamp(1, MAX_DAYS);
        let reviewing = self.tab == Tab::Daily && self.daily.editing();
        let origin = self.daily.origin().filter(|_| reviewing);
        let panel = &mut self.agent;
        let mut intent = None;
        let mut r = r;
        let results = panel.history.turns.last().filter(|turn| {
            panel.full_screen()
                && panel.page == Screen::Chat
                && r.width() >= 790.
                && turn.status == "done"
                && !turn.cards.is_empty()
        });
        if let Some(turn) = results {
            let edge = r.right() - results_width(r.width());
            let jobs = Rect::from_min_max(pos2(edge, r.top()), r.max);
            transcript::results_panel(ui, jobs, turn, &mut intent);
            r.max.x = edge;
        }
        let results = results.map(|turn| turn.id);
        if !reviewing {
            ui.painter().rect_filled(r, 0, WHITE);
            vline(ui, r.left(), r.top(), r.bottom());
        }
        let pad = if reviewing || panel.full_screen() {
            (r.width() * 0.055).clamp(22., 44.).round()
        } else {
            PAD
        };
        let width = (r.width() - pad * 2.).min(740.);
        let left = r.center().x - width / 2.;
        let top = rect(left, r.top(), width, HEAD);
        let y = top.center().y;
        let right = top.right();
        let title = match panel.page {
            Screen::History => "Conversations",
            Screen::Context => "Search context",
            Screen::Chat => "Agent",
        };
        if panel.page == Screen::Chat {
            icon(ui, pos2(left + 9., y), Icon::MessageSquareText, 19., PINE);
        } else if tool(
            ui,
            rect(left - 6., y - 15., 30., 30.),
            Icon::ArrowLeft,
            "Back to chat",
        )
        .clicked()
        {
            panel.page = Screen::Chat;
            panel.focus = true;
        }
        label(ui, pos2(left + 29., y), title, bold(17.), INK);
        if tool(
            ui,
            rect(right - 27., y - 15., 30., 30.),
            Icon::X,
            "Close agent   ⌘J",
        )
        .clicked()
        {
            panel.close();
            ui.ctx().memory_mut(|m| m.surrender_focus(editor()));
        }
        let mut edge = right - 34.;
        if !panel.compact && !reviewing {
            let (g, name) = if panel.expanded {
                (Icon::Minimize2, "Dock beside jobs")
            } else {
                (Icon::Maximize2, "Expand agent")
            };
            if tool(ui, rect(edge - 27., y - 15., 30., 30.), g, name).clicked() {
                panel.expanded = !panel.expanded;
            }
            edge -= 34.;
        }
        if idle && panel.loaded {
            if tool(
                ui,
                rect(edge - 27., y - 15., 30., 30.),
                Icon::SquarePen,
                "New chat",
            )
            .clicked()
            {
                panel.new_chat();
            }
            if panel.page == Screen::Chat {
                edge -= 34.;
                if tool(
                    ui,
                    rect(edge - 27., y - 15., 30., 30.),
                    Icon::History,
                    "Recent chats",
                )
                .clicked()
                {
                    panel.page = Screen::History;
                    intent = Some(Intent::List(0));
                }
            }
        }
        if !reviewing {
            hline(ui, r.left(), top.bottom(), r.right());
        }
        let footer = if panel.page == Screen::Chat {
            FOOT
        } else {
            12.
        };
        let area = Rect::from_min_max(
            pos2(left, top.bottom() + 1.),
            pos2(right + 12., r.bottom() - footer - 9.),
        );
        let mut main = region(ui, "agent-body", area);
        main.spacing_mut().item_spacing.y = 9.;
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]).id_salt((
            "chat",
            origin,
            panel.history.current,
            match panel.page {
                Screen::Chat => 0,
                Screen::Context => 1,
                Screen::History => 2 + panel.chats.page,
            },
        ));
        // Keep a draft reply visible across reflow. A deliberate scroll up
        // releases the anchor, so reading an earlier message is uninterrupted.
        if panel.page == Screen::Chat
            && let Some(turn) = panel.history.turns.last()
            && (origin == Some(turn.id)
                || (self.tab == Tab::Daily
                    && !reviewing
                    && turn.steps.iter().any(|s| s.proposal.is_some())))
        {
            scroll = scroll.stick_to_bottom(true);
        }
        if (panel.reveal || panel.measure.2 != origin) && panel.page == Screen::Chat {
            scroll = scroll.animated(false);
        }
        scroll.show(&mut main, |ui| {
            ui.set_width(width);
            ui.add_space(if panel.full_screen() { 16. } else { 8. });
            match panel.page {
                Screen::Chat => {
                    if !panel.loaded {
                        ui.spinner();
                    } else if panel.history.turns.is_empty() && panel.sending.is_none() {
                        panel.welcome(
                            ui,
                            active_profile,
                            selected,
                            connected,
                            offline,
                            &mut intent,
                        );
                    } else {
                        panel.transcript(ui, origin, results, &mut intent);
                    }
                }
                Screen::History => panel.conversations(ui, width, idle, &mut intent),
                Screen::Context => {
                    panel.context(ui, &self.criteria, days, active_profile, &mut intent)
                }
            }
            if let Some(msg) = &panel.error {
                body(ui, msg, 14., RED);
                if ui.link("Reload chat").clicked() && idle {
                    intent = Some(Intent::Reload);
                }
            }
            if !reviewing {
                ui.add_space(4.);
            }
        });
        if panel.page == Screen::Chat {
            let foot = rect(left, r.bottom() - FOOT, width, FOOT);
            if !reviewing {
                hline(ui, left, foot.top() - 6., right);
            }
            if let Some(next) = panel.composer(ui, foot, idle, connected, offline, days) {
                intent = Some(next);
            }
        }
        if let Some(what) = intent {
            self.handle_chat(what);
        }
    }
}

impl Panel {
    fn welcome(
        &mut self,
        ui: &mut Ui,
        profile: bool,
        selected: bool,
        connected: bool,
        offline: bool,
        intent: &mut Option<Intent>,
    ) {
        ui.add_space(7.);
        ui.label(
            RichText::new("What should I look for?")
                .font(display(25.))
                .color(INK),
        );
        if offline {
            body(
                ui,
                "Offline mode keeps your saved chats available. Reopen Job Index online to send a message.",
                14.,
                MUTED,
            );
        } else if !connected {
            body(
                ui,
                &format!(
                    "Connect {} to search your US job index in chat.",
                    self.provider.name()
                ),
                14.,
                MUTED,
            );
            if ui.button("Open model access").clicked() {
                *intent = Some(Intent::Access);
            }
        } else {
            body(
                ui,
                if profile {
                    "I can compare open US roles using your confirmed profile and the evidence in each posting."
                } else {
                    "I can search recent US jobs, read the descriptions and compare requirements."
                },
                14.,
                MUTED,
            );
        }
        ui.add_space(3.);
        let first = if profile {
            (
                "Find my strongest matches",
                "Compare responsibilities and gaps",
                "Find my five best recent matches. Check the descriptions against my experience and flag one key gap or requirement for each.",
            )
        } else {
            (
                "Find senior backend roles",
                "Check for distributed systems work",
                "Find five recent senior backend jobs with distributed systems work. Check the descriptions before recommending them.",
            )
        };
        let second = if selected {
            (
                "Check the selected job",
                "Requirements, strengths and risks",
                "Read the selected job. Which requirements fit and what would I need to verify?",
            )
        } else {
            (
                "Compare recent postings",
                "Check pay and required experience",
                "Compare the top three recent jobs. Check the listed pay, location and experience requirements.",
            )
        };
        for (g, (title, detail, example)) in [
            (Icon::Sparkles, first),
            (
                Icon::Sun,
                (
                    "Set up a daily shortlist",
                    "Learn from what I save or dismiss",
                    "Every day at 8 AM, find up to five recent US jobs that match my profile. Prioritize senior backend engineering and distributed systems.",
                ),
            ),
            (
                Icon::Search,
                (
                    "What's new in remote work?",
                    "Only jobs posted in the last 48 hours",
                    "Find up to five new remote senior software engineering jobs posted within 48 hours. Prioritize backend work.",
                ),
            ),
            (Icon::BookOpen, second),
        ] {
            if choice(ui, g, title, detail).clicked() {
                self.draft = example.into();
                self.focus = true;
            }
        }
    }
}

impl Panel {
    fn conversations(&mut self, ui: &mut Ui, width: f32, idle: bool, intent: &mut Option<Intent>) {
        if !idle {
            ui.spinner();
            return;
        }
        let page = self.chats.page;
        if page > 0 || self.chats.more {
            ui.horizontal(|ui| {
                if ui.add_enabled(page > 0, Button::new("Newer")).clicked() {
                    *intent = Some(Intent::List(page.saturating_sub(1)));
                }
                ui.label(format!("Page {}", page + 1));
                if ui
                    .add_enabled(self.chats.more, Button::new("Older"))
                    .clicked()
                {
                    *intent = Some(Intent::List(page + 1));
                }
            });
        }
        if self.chats.threads.is_empty() {
            body(
                ui,
                "Your first message starts a conversation. Chats are saved on this Mac.",
                14.,
                MUTED,
            );
        }
        for t in &self.chats.threads {
            ui.push_id(t.id, |ui| {
                let current = self.history.current == Some(t.id);
                let (b, _) = ui.allocate_exact_size(vec2(width, 56.), Sense::hover());
                let open = Rect::from_min_max(b.min, b.max - vec2(38., 0.));
                let row = button(ui, open, "chat-row", &t.title);
                if row.hovered() || current {
                    ui.painter()
                        .rect_filled(b, 8, if current { SELECTED } else { HOVER });
                }
                clipped(
                    ui,
                    open.left_center() + vec2(10., -9.),
                    open.width() - 20.,
                    &t.title,
                    medium(14.),
                    INK,
                );
                let mut meta = t.provider.name().to_owned();
                if current {
                    meta.push_str("   ·   Current chat");
                }
                label(
                    ui,
                    open.left_center() + vec2(10., 10.),
                    meta,
                    normal(13.),
                    MUTED,
                );
                if row.clicked() && idle {
                    *intent = Some(Intent::Switch(t.id));
                }
                if tool(
                    ui,
                    rect(b.right() - 34., b.center().y - 15., 30., 30.),
                    Icon::Trash2,
                    "Delete chat",
                )
                .clicked()
                    && idle
                {
                    self.confirm = Some(Confirm::Remove(t.id));
                }
            });
        }
        body(
            ui,
            "Each conversation opens its last 30 exchanges. Only chats for this profile are shown.",
            13.,
            MUTED,
        );
    }

    fn context(
        &self,
        ui: &mut Ui,
        criteria: &Criteria,
        days: u32,
        active_profile: bool,
        intent: &mut Option<Intent>,
    ) {
        heading(ui, "Search scope");
        body(
            ui,
            "Only open US postings with known dates from the past 30 days are available. The default search covers seven days.",
            14.,
            BODY,
        );
        if !self.ignore_filters {
            let mut filters = vec![format!("Past {days} days")];
            if criteria.remote {
                filters.push("Remote only".to_string());
            }
            if criteria.internship {
                filters.push("Internships only".to_string());
            }
            if !criteria.companies.is_empty() {
                filters.push(format!("{} companies", criteria.companies.len()));
            }
            if !criteria.collections.is_empty() {
                filters.push(format!("{} collections", criteria.collections.len()));
            }
            body(ui, &filters.join("   ·   "), 14., PINE);
            if !criteria.title.is_empty() {
                body(
                    ui,
                    &format!("Title contains “{}”", criteria.title),
                    14.,
                    BODY,
                );
            }
            if !criteria.roles.is_empty() {
                body(
                    ui,
                    &criteria
                        .roles
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                    14.,
                    BODY,
                );
            }
        } else {
            body(
                ui,
                "Filters are off for this chat. Your Jobs view stays the same.",
                14.,
                PINE,
            );
        }
        heading(ui, &format!("What goes to {}", self.provider.name()));
        body(
            ui,
            "Your message, context from up to four previous exchanges, the selected job if eligible, any active filters you include, and the requested job data. That can include posting text and saved match scores.",
            14.,
            BODY,
        );
        if active_profile {
            body(
                ui,
                "The model receives recognized role names, level, work style, engineering topics and recognized technical skills. Local ranking uses your full confirmed profile. The résumé, drafts, salary target and sponsorship answer stay out of chat unless you type them.",
                14.,
                BODY,
            );
        }
        heading(ui, "Code Mode");
        body(
            ui,
            "The agent can write short JavaScript programs that search, read and compare jobs in a separate local worker. A program returns a compact result. Expand the activity in chat to inspect the code.",
            14.,
            BODY,
        );
        body(
            ui,
            "Each message allows up to six model requests, three programs and 24 reads over two minutes. The agent can draft a daily search. Only you can start it or approve paid reviews. The agent can’t contact employers or apply.",
            14.,
            BODY,
        );
        heading(ui, "Saved on this Mac");
        body(
            ui,
            "The local index stores your messages, answers, tool activity, programs and job cards without encryption. Use Recent chats to delete a conversation.",
            14.,
            BODY,
        );
        if ui.link("Model access and request history").clicked() {
            *intent = Some(Intent::Access);
        }
    }
}
