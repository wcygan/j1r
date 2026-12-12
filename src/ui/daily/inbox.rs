use super::*;
use j1r::{daily::Pick, search::Summary};

pub(in crate::ui) fn rating_bar(
    ui: &mut Ui,
    r: Rect,
    current: Option<Mark>,
    long: bool,
) -> Option<Mark> {
    let mut choice = None;
    let mut x = r.left();
    for (mark, glyph, text, hint) in [
        (
            Mark::Saved,
            Icon::Bookmark,
            "Save",
            "Save in Daily and favor similar jobs",
        ),
        (
            Mark::Dismissed,
            Icon::X,
            "Dismiss",
            "Hide this job and show fewer like it",
        ),
        (
            Mark::More,
            Icon::ThumbsUp,
            "More like this",
            "Favor similar roles in future shortlists",
        ),
        (
            Mark::Less,
            Icon::ThumbsDown,
            "Less like this",
            "Show fewer similar roles in future shortlists",
        ),
    ] {
        let on = current.is_some_and(|m| m.selected(mark));
        let label = if on { mark.label() } else { text };
        let w = if long {
            match mark {
                Mark::Saved => 84.,
                Mark::Dismissed => 110.,
                _ => {
                    if r.width() > 500. {
                        137.
                    } else {
                        32.
                    }
                }
            }
        } else {
            31.
        };
        let b = rect(x, r.top(), w, r.height());
        let tip = if on {
            format!("Undo {}", mark.label().to_lowercase())
        } else {
            hint.into()
        };
        let resp = button(ui, b, text, &tip);
        if on || resp.hovered() || w > 40. {
            ui.painter().rect_filled(
                b,
                7,
                if on {
                    SELECTED
                } else if resp.hovered() {
                    HOVER
                } else {
                    WHITE
                },
            );
            if w > 40. {
                border(ui, b, 7, if on { EDGE } else { LINE });
            }
        }
        let color = if on {
            PINE
        } else if resp.hovered() {
            INK
        } else {
            MUTED
        };
        icon(
            ui,
            pos2(x + 16., r.center().y),
            if on && mark == Mark::Saved {
                Icon::BookmarkCheck
            } else {
                glyph
            },
            16.,
            color,
        );
        if w > 40. {
            label_text(ui, pos2(x + 31., r.center().y), label, medium(13.5), color);
        }
        if resp.on_hover_text(tip).clicked() {
            choice = Some(mark);
        }
        x += w + 5.;
    }
    choice
}
use super::label as label_text;
fn clock_text(s: &Search) -> String {
    match s.schedule {
        Schedule::Manual => "Manual checks".into(),
        Schedule::Paused { .. } => "Paused".into(),
        Schedule::Active { minute, .. } => format!("Daily at {}", schedule::clock(minute)),
    }
}
fn count_saved(inbox: &Inbox) -> usize {
    inbox.marks.values().filter(|m| m.saved()).count()
}
fn heading(ui: &Ui, r: Rect, text: &str) {
    clipped(
        ui,
        r.left_center(),
        r.width(),
        text,
        display(if r.width() < 370. { 25. } else { 30. }),
        INK,
    );
}
fn blurb(ui: &Ui, r: Rect, text: &str) {
    clipped(ui, r.left_center(), r.width(), text, normal(14.), MUTED);
}

impl Panel {
    pub(super) fn inbox_view(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        filters: &Criteria,
        logos: &mut Logos,
        intent: &mut Option<Intent>,
    ) {
        let width = if r.width() < 950. { 208. } else { 253. };
        let rail = rect(r.left(), r.top(), width, r.height());
        let main = Rect::from_min_max(rail.right_top(), r.right_bottom());
        self.sidebar(&mut region(ui, "daily-rail", rail), rail, filters, intent);
        let pad = if main.width() < 685. { 20. } else { 34. };
        let area = main.shrink2(vec2(pad, 0.));
        let mut inside = region(ui, "daily-results", main);
        match self.page {
            Page::Search if self.inbox.search().is_none() => blank(
                &mut inside,
                area,
                filters,
                self.inbox.profile.is_some(),
                intent,
            ),
            Page::Search => self.shortlist(&mut inside, area, logos, intent),
            Page::Saved | Page::Feedback => self.ratings(&mut inside, area, logos, intent),
        }
    }
    fn sidebar(&mut self, ui: &mut Ui, r: Rect, filters: &Criteria, intent: &mut Option<Intent>) {
        ui.painter().rect_filled(r, 0, RAIL);
        vline(ui, r.right() - 1., r.top(), r.bottom());
        let l = r.left() + 16.;
        let w = r.width() - 32.;
        let t = r.top();
        label(ui, pos2(l + 4., t + 33.), "Daily", display(27.), INK);
        if action(
            ui,
            rect(l, t + 64., w, 38.),
            "Ask Agent",
            Some(Icon::MessageSquareText),
            true,
        )
        .clicked()
        {
            *intent = Some(Intent::Describe);
        }
        if action(
            ui,
            rect(l, t + 111., w, 37.),
            "Use Jobs filters",
            Some(Icon::Plus),
            false,
        )
        .clicked()
        {
            *intent = Some(Intent::Draft(
                Box::new(Plan::from_filters(filters.clone())),
                None,
            ));
        }
        label(
            ui,
            pos2(l + 4., t + 181.),
            "SAVED SEARCHES",
            bold(11.),
            MUTED,
        );
        let footer = r.bottom() - 170.;
        let strip = rect(l, t + 201., w, footer - t - 209.);
        if self.inbox.searches.is_empty() {
            label(
                ui,
                strip.left_top() + vec2(4., 13.),
                "No searches yet",
                normal(14.),
                MUTED,
            );
        } else {
            let mut list = region(ui, "searches", strip);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(&mut list, |ui| {
                    for s in &self.inbox.searches {
                        let (b, _) = ui.allocate_exact_size(
                            vec2((ui.available_width() - 2.).max(w - 14.), 58.),
                            Sense::hover(),
                        );
                        let resp = button(ui, b, ("search", s.key.id), &s.plan.name);
                        let on = self.page == Page::Search && self.inbox.current == Some(s.key.id);
                        if on || resp.hovered() {
                            ui.painter()
                                .rect_filled(b, 8, if on { SELECTED } else { HOVER });
                        }
                        let tint = if on { PINE } else { INK };
                        clipped(
                            ui,
                            b.left_top() + vec2(12., 18.),
                            b.width() - 36.,
                            &s.plan.name,
                            medium(14.5),
                            tint,
                        );
                        label(
                            ui,
                            b.left_top() + vec2(12., 40.),
                            clock_text(s),
                            normal(13.),
                            MUTED,
                        );
                        if s.unread > 0 {
                            ui.painter()
                                .circle_filled(b.right_top() + vec2(-14., 18.), 4., PINE);
                        }
                        if resp.on_hover_text(&s.plan.name).clicked() {
                            *intent = Some(Intent::Choose(s.key.id));
                        }
                    }
                });
        }
        hline(ui, l, footer, l + w);
        for (i, (page, glyph, title, count)) in [
            (
                Page::Saved,
                Icon::Bookmark,
                "Saved jobs",
                count_saved(&self.inbox),
            ),
            (
                Page::Feedback,
                Icon::SlidersHorizontal,
                "Feedback",
                self.inbox.feedback.len(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let b = rect(l, footer + 11. + i as f32 * 41., w, 38.);
            let resp = button(ui, b, title, title);
            let on = self.page == page;
            if on || resp.hovered() {
                ui.painter()
                    .rect_filled(b, 7, if on { SELECTED } else { HOVER });
            }
            icon(
                ui,
                b.left_center() + vec2(17., 0.),
                glyph,
                16.,
                if on { PINE } else { MUTED },
            );
            label(
                ui,
                b.left_center() + vec2(35., 0.),
                title,
                medium(14.),
                if on { PINE } else { INK },
            );
            right(
                ui,
                b.right_center() - vec2(10., 0.),
                count,
                normal(13.),
                MUTED,
            );
            if resp.clicked() {
                self.page = page;
            }
        }
        hline(ui, l, footer + 100., l + w);
        let b = rect(l, footer + 109., w, 50.);
        let resp = button(ui, b, "background-settings", "Manage background searches");
        if resp.hovered() {
            ui.painter().rect_filled(b, 7, HOVER);
        }
        let (title, subtitle) = match self.background {
            Status::Enabled => ("Background on", "Runs while closed"),
            Status::Off | Status::NoRecord => ("Background off", "Enable on this Mac"),
            Status::Approval => ("Approval needed", "Open Login Items"),
            Status::Unavailable if self.offline => ("Offline", "Manual checks only"),
            Status::Unavailable => ("While app is open", "Background options"),
        };
        label(ui, b.left_top() + vec2(6., 15.), title, medium(13.5), INK);
        label(
            ui,
            b.left_top() + vec2(6., 34.),
            subtitle,
            normal(12.5),
            MUTED,
        );
        icon(
            ui,
            b.right_center() - vec2(12., 0.),
            Icon::Settings2,
            16.,
            MUTED,
        );
        if resp.clicked() {
            *intent = Some(Intent::Access);
        }
    }
    fn shortlist(&mut self, ui: &mut Ui, r: Rect, logos: &mut Logos, intent: &mut Option<Intent>) {
        let Some(search) = self.inbox.search() else {
            return;
        };
        let profile = self.inbox.profile;
        let key = search.key;
        let plan = &search.plan;
        let t = r.top();
        let left = r.left();
        let edge = r.right();
        let y = t + 38.;
        let paused = matches!(search.schedule, Schedule::Paused { .. });
        let manual = matches!(search.schedule, Schedule::Manual);
        let btn = rect(edge - 127., y - 18., 127., 36.);
        let edit = rect(btn.left() - 80., y - 18., 72., 36.);
        heading(
            ui,
            rect(left, y - 22., edit.left() - left - 10., 44.),
            &plan.name,
        );
        if action(ui, edit, "Edit", Some(Icon::Pencil), false).clicked() {
            *intent = Some(Intent::Draft(Box::new(plan.clone()), Some(key)));
        }
        if action(
            ui,
            btn,
            if self.busy {
                "Checking…"
            } else {
                "Check now"
            },
            Some(Icon::RefreshCw),
            true,
        )
        .on_hover_text("Look for new or changed postings in the index")
        .clicked()
            && !self.busy
        {
            *intent = Some(Intent::Work(Job::Check(profile, key, Trigger::Check)));
        }
        let scope = if plan.criteria.remote {
            "Remote US"
        } else {
            "US only"
        };
        let days = plan.criteria.days.unwrap_or(7);
        let schedule = clock_text(search);
        let settings = format!(
            "{schedule}   ·   {scope}   ·   Last {days} {}   ·   Up to {} jobs",
            if days == 1 { "day" } else { "days" },
            plan.size
        );
        blurb(ui, rect(left, t + 60., r.width() - 130., 22.), &settings);
        let mut x = edge;
        for (glyph, tip, what) in [
            (Icon::Trash2, "Delete search", Intent::ConfirmRemove(key)),
            (
                if paused { Icon::Play } else { Icon::Pause },
                if paused {
                    "Resume daily search"
                } else {
                    "Pause daily search"
                },
                Intent::Work(Job::Pause(profile, key, !paused)),
            ),
            (
                Icon::ListRestart,
                "Re-rank all current matches with my feedback",
                Intent::Work(Job::Check(profile, key, Trigger::Rerank)),
            ),
        ] {
            if manual && matches!(glyph, Icon::Pause) {
                continue;
            }
            x -= 36.;
            if tool(ui, rect(x, t + 56., 32., 31.), glyph, tip).clicked() && !self.busy {
                *intent = Some(what);
            }
        }
        hline(ui, left, t + 99., edge);
        let Some(latest) = self.inbox.history.first() else {
            return;
        };
        let mut select = region(ui, "history", rect(left, t + 112., 222., 36.));
        let shown = self
            .inbox
            .history
            .iter()
            .find(|h| self.selected == Some(h.id))
            .unwrap_or(latest);
        let title = if latest.id == shown.id {
            format!("Latest  ·  {}", short_date(shown.at))
        } else if shown.earlier {
            format!("Earlier filters  ·  {}", short_date(shown.at))
        } else {
            short_date(shown.at)
        };
        ComboBox::from_id_salt("run")
            .selected_text(RichText::new(title).font(medium(14.)).color(INK))
            .width(211.)
            .height(288.)
            .show_ui(&mut select, |ui| {
                for h in &self.inbox.history {
                    let text = format!(
                        "{}   ·   {} jobs{}",
                        short_date(h.at),
                        h.report.picks.len(),
                        if h.unread {
                            "  ·  New"
                        } else if h.earlier {
                            "  ·  Earlier filters"
                        } else {
                            ""
                        }
                    );
                    if ui.selectable_label(shown.id == h.id, text).clicked() {
                        self.selected = Some(h.id);
                    }
                }
            });
        let report = &shown.report;
        let stats = if report.reranked {
            format!("Re-ranked {} jobs", report.inspected)
        } else if report.inspected < report.new + report.changed {
            format!(
                "Ranked {} of {} candidates",
                amount(report.inspected),
                amount(report.new + report.changed)
            )
        } else if self.inbox.history.len() == 1
            || self.inbox.history.get(1).is_some_and(|d| d.earlier) && shown.id == latest.id
        {
            format!(
                "{} shortlisted from {} eligible",
                report.picks.len(),
                amount(report.qualified)
            )
        } else {
            format!(
                "{} new   ·   {} changed   ·   {} picks",
                report.new,
                report.changed,
                report.picks.len()
            )
        };
        let keys: Vec<_> = report
            .picks
            .iter()
            .filter(|p| !p.stale && !hidden(&self.inbox, p.job.id))
            .map(|p| (p.job.id, p.job.revision))
            .collect();
        let meta = rect(
            left + 227.,
            t + 109.,
            r.width() - if keys.is_empty() { 232. } else { 366. },
            32.,
        );
        clipped(
            ui,
            meta.left_center(),
            meta.width(),
            &stats,
            normal(13.5),
            MUTED,
        );
        let count_hint = format!(
            "{} candidates checked · {} descriptions · {} cached scores\n{} feedback signals · {} jobs met all requirements",
            report.inspected, report.described, report.reviewed, report.signals, report.qualified
        );
        ui.interact(meta, ui.id().with("numbers"), Sense::hover())
            .on_hover_text(count_hint);
        if !keys.is_empty()
            && action(
                ui,
                rect(edge - 126., t + 109., 126., 33.),
                "View in Jobs",
                Some(Icon::ArrowUpRight),
                false,
            )
            .clicked()
        {
            *intent = Some(Intent::Open(keys.clone(), None));
        }
        if shown.unread
            && self.read != Some(shown.id)
            && !self.busy
            && self.send.send(Job::Open(profile, shown.id)).is_ok()
        {
            self.read = Some(shown.id);
        }
        let footer = r.bottom() - 43.;
        let area = rect(left, t + 151., r.width(), footer - t - 151.);
        let mut list = region(ui, "delivered", area);
        if report.picks.is_empty() {
            let empty_text = if report.inspected > 0 {
                "No jobs met every requirement"
            } else if report.eligible > 0 {
                "You’re caught up"
            } else {
                "No matching jobs yet"
            };
            let message = if report.inspected > 0 {
                "Check the required terms or try a wider time window."
            } else if report.eligible > 0 {
                "There are no new or revised postings for this search."
            } else {
                "Try another title, location or posting window."
            };
            let mid = area.center().y - 18.;
            label(ui, pos2(left, mid - 22.), empty_text, display(24.), INK);
            label(ui, pos2(left, mid + 10.), message, normal(14.), MUTED);
            if let Some(old) = self
                .inbox
                .history
                .iter()
                .find(|h| h.id < shown.id && !h.report.picks.is_empty())
                && action(
                    ui,
                    rect(left, mid + 38., 188., 36.),
                    "Previous shortlist",
                    Some(Icon::ArrowLeft),
                    false,
                )
                .clicked()
            {
                self.selected = Some(old.id);
            }
        } else {
            list.spacing_mut().item_spacing.y = 0.;
            ScrollArea::vertical()
                .id_salt(shown.id)
                .auto_shrink([false, false])
                .show(&mut list, |ui| {
                    for (i, pick) in report.picks.iter().enumerate() {
                        ui.push_id(pick.job.id, |ui| {
                            pick_row(ui, &self.inbox, pick, i + 1, logos, &keys, intent);
                        });
                    }
                });
        }
        hline(ui, left, footer, edge);
        let info = if self.offline {
            "Offline · Manual checks only".into()
        } else if !self.inbox.automatic {
            "Auto index paused · Using saved postings".into()
        } else if let Some(next) = search.schedule.next().ok().flatten() {
            format!("Next check {}", short_date(next))
        } else {
            schedule
        };
        let stamp = self
            .inbox
            .last_sync
            .map(|t| {
                if now() - t < j1r::MINUTE {
                    "Latest board update just now".to_owned()
                } else {
                    format!("Latest board update {} ago", age(t, now()))
                }
            })
            .unwrap_or_else(|| "Waiting for board updates".into());
        clipped(
            ui,
            pos2(left, footer + 21.),
            r.width() - 180.,
            &format!("{info}   ·   {stamp}"),
            normal(12.5),
            MUTED,
        );
        let stopped = search.last_review.as_ref().is_some_and(|(_, outcome, _)| {
            matches!(outcome.as_str(), "discarded" | "unverified" | "interrupted")
        });
        let budget = if search.review_model.is_some() {
            "AI · 1 request/day"
        } else if stopped {
            "Review stopped"
        } else {
            "Local ranking · $0"
        };
        if action(
            ui,
            rect(edge - 164., footer + 5., 164., 32.),
            budget,
            Some(Icon::Settings2),
            false,
        )
        .on_hover_text(if stopped && search.review_model.is_none() {
            "The last review did not finish. Local ranking continues at $0. Check the review budget."
        } else {
            "Scheduled review budget"
        })
        .clicked()
        {
            *intent = Some(Intent::Budget(key));
        }
    }

    fn ratings(&self, ui: &mut Ui, r: Rect, logos: &mut Logos, intent: &mut Option<Intent>) {
        let saved = self.page == Page::Saved;
        let title = if saved { "Saved jobs" } else { "Your feedback" };
        let t = r.top();
        let l = r.left();
        heading(ui, rect(l, t + 17., r.width(), 44.), title);
        let sub = if saved {
            "Jobs you kept from search and daily shortlists."
        } else {
            "Your last 200 ratings guide future picks. Undo a rating to remove its influence."
        };
        blurb(ui, rect(l, t + 62., r.width(), 22.), sub);
        let mut top = t + 101.;
        if !saved && !self.inbox.learned.is_empty() {
            let b = rect(l, top, r.width(), 42.);
            ui.painter().rect_filled(b, 8, RAIL);
            clipped(
                ui,
                b.left_center() + vec2(13., 0.),
                b.width() - 26.,
                &self.inbox.learned.join("     "),
                medium(14.),
                PINE,
            );
            top += 58.;
        }
        hline(ui, l, top, r.right());
        let rated = self
            .inbox
            .feedback
            .iter()
            .filter(|item| !saved || item.mark.saved())
            .collect::<Vec<_>>();
        if rated.is_empty() {
            label(
                ui,
                pos2(l, top + 55.),
                if saved {
                    "Save a posting to keep it here."
                } else {
                    "Rate a job to start personalizing your shortlist."
                },
                normal(15.),
                MUTED,
            );
            return;
        }
        let area = Rect::from_min_max(pos2(l, top + 1.), r.right_bottom());
        let mut list = region(ui, "past-ratings", area);
        list.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical()
            .id_salt(saved)
            .auto_shrink([false, false])
            .show_rows(&mut list, 83., rated.len(), |ui, rows| {
                for i in rows {
                    let item = rated[i];
                    ui.push_id(item.job.id, |ui| {
                        let (r, _) = ui.allocate_exact_size(
                            vec2(ui.available_width() - 8., 83.),
                            Sense::hover(),
                        );
                        let j = &item.job;
                        let key = (j.id, j.revision);
                        let label = if item.stale {
                            "Expired or changed"
                        } else {
                            item.mark.label()
                        };
                        let end = r.right() - 85.;
                        let b = rect(r.left(), r.top() + 3., r.width() - 222., 76.);
                        if !item.stale && open_row(ui, b, j) {
                            *intent = Some(Intent::Open(vec![key], Some(key.0)));
                        }
                        logos.paint(
                            ui,
                            rect(r.left() + 8., r.top() + 20., 42., 42.),
                            &j.source,
                            &j.company,
                        );
                        clipped(
                            ui,
                            r.left_top() + vec2(64., 29.),
                            b.width() - 68.,
                            &j.title,
                            bold(15.),
                            INK,
                        );
                        clipped(
                            ui,
                            r.left_top() + vec2(64., 53.),
                            b.width() - 68.,
                            &format!("{}   ·   {}", j.company, j.location),
                            normal(13.5),
                            MUTED,
                        );
                        right(
                            ui,
                            pos2(end, r.center().y),
                            label,
                            medium(13.),
                            if item.stale { AMBER } else { PINE },
                        );
                        if action(
                            ui,
                            rect(end + 17., r.center().y - 16., 68., 32.),
                            "Undo",
                            None,
                            false,
                        )
                        .clicked()
                        {
                            *intent = Some(Intent::Work(Job::Rate(
                                self.inbox.profile,
                                key,
                                if saved && !item.stale {
                                    Mark::toggle(Some(item.mark), Mark::Saved)
                                } else {
                                    None
                                },
                            )));
                        }
                        hline(ui, r.left(), r.bottom(), r.right());
                    });
                }
            });
    }
}

fn short_date(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%b %-d, %-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}
fn hidden(inbox: &Inbox, id: i64) -> bool {
    inbox.marks.get(&id) == Some(&Mark::Dismissed)
}
fn open_row(ui: &mut Ui, r: Rect, j: &Summary) -> bool {
    let button = button(
        ui,
        r,
        "read-daily",
        &format!("Read {} at {}", j.title, j.company),
    );
    if button.hovered() {
        ui.painter().rect_filled(r, 8, RAIL);
    }
    button.on_hover_text(&j.title).clicked()
}

fn pick_row(
    ui: &mut Ui,
    inbox: &Inbox,
    pick: &Pick,
    rank: usize,
    logos: &mut Logos,
    keys: &[(i64, i64)],
    intent: &mut Option<Intent>,
) {
    let j = &pick.job;
    let key = (j.id, j.revision);
    let mark = inbox.marks.get(&j.id).copied();
    let hidden = hidden(inbox, j.id);
    let (row, _) = ui.allocate_exact_size(
        vec2(ui.available_width() - 10., if hidden { 55. } else { 104. }),
        Sense::hover(),
    );
    let y = row.center().y;
    let end = row.right();
    hline(ui, row.left(), row.bottom(), end);
    if hidden {
        clipped(
            ui,
            pos2(row.left() + 8., y),
            row.width() - 96.,
            &format!("Dismissed  ·  {} at {}", j.title, j.company),
            normal(14.),
            MUTED,
        );
        if action(ui, rect(end - 77., y - 15., 76., 30.), "Undo", None, false).clicked() {
            *intent = Some(Intent::Work(Job::Rate(inbox.profile, key, None)));
        }
        return;
    }
    let main = rect(
        row.left(),
        row.top() + 3.,
        row.width() - 154.,
        row.height() - 6.,
    );
    if !pick.stale && open_row(ui, main, j) {
        *intent = Some(Intent::Open(keys.to_vec(), Some(j.id)));
    }
    let start = row.left();
    let compact = row.width() < 600.;
    let indent = if compact { 4. } else { 32. };
    if !compact {
        label(ui, pos2(start + 5., y), rank, medium(14.), MUTED);
    }
    logos.paint(
        ui,
        rect(start + indent, y - 25., 44., 44.),
        &j.source,
        &j.company,
    );
    let x = start + indent + 58.;
    let width = main.right() - x - 6.;
    let company = format!(
        "{}   ·   {}   ·   {}",
        j.company,
        age(j.date(), now()),
        j.location
    );
    clipped(ui, pos2(x, y - 24.), width, &company, normal(13.5), MUTED);
    clipped(
        ui,
        pos2(x, y - 1.),
        width,
        &j.title,
        bold(16.5),
        if pick.stale { MUTED } else { INK },
    );
    let reasons = pick.reasons.join("   ·   ");
    let note = if pick.changed {
        format!("Updated   ·   {reasons}")
    } else {
        reasons
    };
    clipped(
        ui,
        pos2(x, y + 24.),
        width,
        &note,
        normal(13.5),
        if pick.adjustment < 0 { AMBER } else { PINE },
    );
    if pick.stale {
        right(
            ui,
            pos2(end - 4., y),
            "Expired or changed",
            medium(13.),
            AMBER,
        );
    } else {
        let label = if let Some(mark) = mark {
            mark.label().into()
        } else if let Some(score) = pick.review {
            format!("{score}/100 reviewed")
        } else if pick.title_only {
            "Title only".into()
        } else if pick.changed {
            "Updated".into()
        } else {
            "Local match".into()
        };
        let badge = rect(end - 148., y - 33., 145., 23.);
        right(
            ui,
            pos2(end - 5., y - 21.),
            label,
            medium(13.),
            if pick.title_only && mark.is_none() {
                AMBER
            } else {
                PINE
            },
        );
        ui.interact(badge, ui.id().with("why"), Sense::hover())
            .on_hover_text(format!(
                "{}{}",
                note,
                if pick.title_only {
                    "\nNo description cached."
                } else {
                    ""
                }
            ));
        if let Some(m) = rating_bar(ui, rect(end - 142., y - 2., 142., 31.), mark, false) {
            *intent = Some(Intent::Work(Job::Rate(
                inbox.profile,
                key,
                Mark::toggle(mark, m),
            )));
        }
    }
}

fn blank(ui: &mut Ui, r: Rect, filters: &Criteria, profile: bool, intent: &mut Option<Intent>) {
    let w = r.width().min(640.);
    let x = r.center().x - w / 2.;
    let y = r.center().y - 200.;
    let icon_box = rect(x, y, 49., 49.);
    ui.painter().rect_filled(icon_box, 13, ACCENT);
    icon(ui, icon_box.center(), Icon::Sun, 26., PINE);
    label(
        ui,
        pos2(x, y + 91.),
        "Your daily shortlist",
        display(34.),
        INK,
    );
    label(
        ui,
        pos2(x, y + 128.),
        if profile {
            "Tell the agent what you want or start from your profile."
        } else {
            "Describe the jobs you want or start with your current filters."
        },
        normal(16.),
        BODY,
    );
    let sample = rect(x, y + 161., w, 91.);
    ui.painter().rect_filled(sample, 10, RAIL);
    border(ui, sample, 10, LINE);
    let mut example = region(ui, "example", sample.shrink2(vec2(20., 14.)));
    let request = "“Every morning, find five senior backend roles in the US. \
                   Prioritize distributed systems and Rust. Skip management.”";
    example
        .label(RichText::new(request).font(normal(16.)).color(BODY))
        .on_hover_text("Example request");
    let btn = if profile {
        ((w - 20.) / 3.).min(180.)
    } else {
        180.
    };
    if action(
        ui,
        rect(x, y + 273., btn, 40.),
        "Describe to Agent",
        Some(Icon::MessageSquareText),
        true,
    )
    .clicked()
    {
        *intent = Some(Intent::Describe);
    }
    if action(
        ui,
        rect(x + btn + 10., y + 273., btn, 40.),
        "Review my filters",
        Some(Icon::SlidersHorizontal),
        false,
    )
    .clicked()
    {
        *intent = Some(Intent::Draft(
            Box::new(Plan::from_filters(filters.clone())),
            None,
        ));
    }
    if profile
        && action(
            ui,
            rect(x + btn * 2. + 20., y + 273., btn, 40.),
            "Use my profile",
            Some(Icon::UserRound),
            false,
        )
        .clicked()
    {
        *intent = Some(Intent::FromProfile);
    }
    label(
        ui,
        pos2(x, y + 350.),
        "Save jobs you like. Dismiss the rest to improve future rankings.",
        normal(14.),
        MUTED,
    );
    label(
        ui,
        pos2(x, y + 377.),
        "Runs locally   ·   $0 per check   ·   You control the schedule",
        medium(13.5),
        PINE,
    );
}
