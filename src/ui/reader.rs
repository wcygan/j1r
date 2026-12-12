use super::*;
use j1r::{catalog::display_name, model::Arrangement, search::Summary};

impl Desktop {
    pub(super) fn posting(&mut self, ui: &mut Ui, r: Rect, expanded: bool) {
        let Some(index) = self.selected else {
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "Select a job to read the posting",
                display(23.),
                MUTED,
            );
            return;
        };
        let mut y = r.top();
        if expanded {
            let nav = rect(r.left(), y, r.width(), 52.);
            ui.painter().rect_filled(nav, 0, RAIL);
            let mut x = r.left() + 17.;
            let shortcut = self.shortlist_return();
            if let Some(title) = shortcut {
                let dest = rect(x, y + 9., 142., 34.);
                if action(ui, dest, title, Some(Icon::ArrowLeft), false)
                    .on_hover_text(format!("{title}   ⌘["))
                    .clicked()
                {
                    self.leave_picks();
                    return;
                }
                x = dest.right() + 13.;
            }
            let back = rect(x, y + 9., 108., 34.);
            let resp = button(ui, back, "back", "Back to jobs").on_hover_text("All results   Esc");
            if resp.clicked() {
                self.show_detail = false;
            }
            if resp.hovered() {
                ui.painter().rect_filled(back, 6, HOVER);
            }
            icon(
                ui,
                back.left_center() + vec2(12., 0.),
                if shortcut.is_some() {
                    Icon::List
                } else {
                    Icon::ChevronLeft
                },
                16.,
                PINE,
            );
            label(
                ui,
                back.left_center() + vec2(26., 0.),
                "All results",
                medium(14.),
                PINE,
            );
            ui.painter().text(
                nav.center(),
                Align2::CENTER_CENTER,
                format!(
                    "{} of {} jobs",
                    amount(index + 1),
                    amount(self.results.total.unwrap_or(0))
                ),
                medium(14.),
                MUTED,
            );
            for (i, (down, glyph, name)) in [
                (false, Icon::ChevronUp, "Previous job"),
                (true, Icon::ChevronDown, "Next job"),
            ]
            .into_iter()
            .enumerate()
            {
                let b = rect(nav.right() - 94. + i as f32 * 38., y + 9., 34., 34.);
                if !down && index == 0
                    || down && index + 1 == self.results.jobs.len() && self.results.next.is_none()
                {
                    icon(ui, b.center(), glyph, 17., PALE);
                } else if tool(ui, b, glyph, name).clicked() {
                    self.step(ui.ctx(), down);
                    return;
                }
            }
            hline(ui, r.left(), nav.bottom(), r.right());
            y += 52.;
        }
        let job = &self.results.jobs[index];
        // No remote detail reads for an off-screen job, a passing selection,
        // or a list-only window. The local title and facts are already visible.
        if let Some(at) = self.fetch_after
            && !self.pending
            && self.debounce.is_none()
            && let Some(queue) = &self.backend.descriptions
        {
            if Instant::now() >= at {
                self.fetch_after = None;
                let _ = queue.send((job.id, job.revision));
            } else {
                ui.ctx()
                    .request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }

        let pad = if r.width() < 580. { 24. } else { 38. };
        let width = (r.width() - pad * 2.).min(790.);
        let x = r.center().x - width / 2.;
        let top = rect(x, y + 25., width, 44.);
        self.logos
            .paint(ui, rect(x, top.top(), 44., 44.), &job.source, &job.company);
        let provider = display_name(job.source.split_once(':').map_or("", |p| p.0));
        let mut edge = top.right();
        let mut copied = false;
        if let Some(detail) = &self.detail {
            let open = action(
                ui,
                rect(edge - 142., top.top() + 3., 142., 38.),
                "Open posting",
                Some(Icon::ArrowUpRight),
                true,
            );
            if open.clicked() {
                self.open_link(ui.ctx());
            }
            open.on_hover_text(&detail.body.url);
            edge -= 150.;
            if tool(
                ui,
                rect(edge - 34., top.top() + 5., 34., 34.),
                Icon::Copy,
                "Copy posting link",
            )
            .clicked()
            {
                ui.ctx().copy_text(detail.body.url.clone());
                copied = true;
            }
            edge -= 38.;
        }
        if !expanded {
            if tool(
                ui,
                rect(edge - 34., top.top() + 5., 34., 34.),
                Icon::Maximize2,
                "Expand reader   ↵",
            )
            .clicked()
            {
                self.show_detail = true;
            }
            edge -= 38.;
        }
        clipped(
            ui,
            pos2(x + 56., top.top() + 11.),
            edge - x - 62.,
            &job.company,
            bold(17.),
            INK,
        );
        clipped(
            ui,
            pos2(x + 56., top.top() + 33.),
            edge - x - 62.,
            provider,
            normal(13.5),
            MUTED,
        );
        let area = Rect::from_min_max(pos2(r.left(), top.bottom() + 18.), r.right_bottom());
        let mut scroller = region(ui, "reading", area);
        let mut mark = None;
        ScrollArea::vertical()
            .id_salt(("description", job.id, job.revision))
            .auto_shrink([false, false])
            .show(&mut scroller, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    ui.add_space(x - r.left());
                    ui.vertical(|ui| {
                        self.job_facts(ui, job, width, &mut mark);
                    });
                });
            });
        if let Some(value) = mark {
            self.daily.rate((job.id, job.revision), value);
        }
        if copied {
            self.toast("Posting link copied", false);
        }
    }

    fn job_facts(
        &self,
        ui: &mut Ui,
        job: &Summary,
        width: f32,
        rating: &mut Option<j1r::daily::Mark>,
    ) {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.x = 9.;
        ui.spacing_mut().item_spacing.y = 5.;
        ui.add(
            Label::new(
                RichText::new(&job.title)
                    .font(display(if width < 448. { 28. } else { 34. }))
                    .color(INK),
            )
            .wrap()
            .selectable(true),
        );
        let at = now();
        if self.daily.ready
            && job.closed.is_none()
            && job.us == Some(true)
            && job
                .posted
                .is_some_and(|t| (at - 30 * j1r::DAY..=at).contains(&t))
        {
            ui.add_space(4.);
            let (r, _) = ui.allocate_exact_size(vec2(width, 32.), Sense::hover());
            *rating = daily::rating_bar(ui, r, self.daily.inbox.marks.get(&job.id).copied(), true);
        }
        if let Some(fit) = self.hub.matches.as_ref().and_then(|m| m.fits.get(&job.id)) {
            super::matches::explain(ui, fit);
        }
        if job.closed.is_some() {
            ui.label(
                RichText::new("No longer listed")
                    .font(medium(14.))
                    .color(AMBER),
            );
        }
        ui.add_space(8.);
        let detail = self.detail.as_ref().map(|d| &d.body);
        let locations = detail
            .map(|d| {
                let mut locations = d.locations.iter().collect::<Vec<_>>();
                locations.sort_by_key(|s| *s != &job.location);
                locations
                    .into_iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| job.location.clone());
        fact(
            ui,
            Icon::MapPin,
            if locations.is_empty() {
                "Location unspecified"
            } else {
                &locations
            },
        );
        let mut terms = vec![];
        if job.arrangement != Arrangement::Unknown {
            terms.push(job.arrangement.label().to_string());
        }
        if let Some(d) = detail {
            let kind = match d.employment.as_str() {
                "FullTime" | "FULL TIME" | "FULL_TIME" => "Full-time",
                "PartTime" | "PART_TIME" | "PART TIME" => "Part-time",
                "Intern" => "Internship",
                s => s,
            };
            if !kind.is_empty() {
                terms.push(kind.to_owned());
            }
            if !d.department.is_empty() {
                terms.push(d.department.clone());
            }
            if !d.team.is_empty() && d.team != d.department {
                terms.push(d.team.clone());
            }
        }
        if !terms.is_empty() {
            fact(ui, Icon::BriefcaseBusiness, &terms.join("  ·  "));
        }
        if let Some(d) = detail
            && !d.salary.is_empty()
        {
            fact(ui, Icon::Banknote, &d.salary[0]);
            if d.salary.len() > 1 {
                ui.collapsing(
                    format!(
                        "{} other pay range{}",
                        d.salary.len() - 1,
                        if d.salary.len() == 2 { "" } else { "s" }
                    ),
                    |ui| {
                        for s in &d.salary[1..] {
                            ui.label(RichText::new(s).font(normal(14.)).color(BODY));
                        }
                    },
                );
            }
        }
        fact(ui, Icon::CalendarDays, &dates(job));
        ui.add_space(14.);
        ui.separator();
        ui.add_space(13.);
        match &self.detail {
            None => {
                if let Some(error) = &self.detail_error {
                    ui.colored_label(AMBER, error);
                } else {
                    ui.spinner();
                }
            }
            Some(d) if d.body.description.is_empty() => {
                ui.label(RichText::new("Job description").font(bold(17.)).color(INK));
                let msg = if let Some(e) = &d.fetch_error {
                    format!(
                        "The description could not be loaded ({e}). Open the posting for details."
                    )
                } else if j1r::boards::has_detail(&d.source) && self.indexer.is_some() {
                    "No description saved yet. You can also open the posting.".into()
                } else {
                    "No description is saved for this job. Open the posting to read it.".into()
                };
                ui.label(RichText::new(msg).font(normal(15.)).color(BODY));
            }
            Some(d) => description(ui, &d.body.description),
        }
        ui.add_space(24.);
    }
}

fn dates(j: &Summary) -> String {
    let first = date(j.first_seen);
    if let Some(posted) = j.posted {
        format!("Posted {}  ·  First seen {first}", date(posted))
    } else {
        format!("First seen {first}  ·  Posting date unknown")
    }
}

fn fact(ui: &mut Ui, glyph: Icon, text: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(17., 19.), Sense::hover());
        icon(ui, r.center(), glyph, 15., MUTED);
        ui.add(
            Label::new(RichText::new(text).font(normal(14.5)).color(BODY))
                .wrap()
                .selectable(true),
        );
    });
}

fn description(ui: &mut Ui, text: &str) {
    if !text.starts_with("## ") {
        ui.label(RichText::new("Job description").font(bold(17.)).color(INK));
        ui.add_space(5.);
    }
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            ui.add_space(4.);
            continue;
        }
        let heading = line.strip_prefix("## ");
        let (body, font, color) = match heading {
            Some(s) if s.len() <= 150 => (s, bold(17.), INK),
            _ => (line.trim_start_matches("## "), normal(16.), BODY),
        };
        let mut layout = egui::text::LayoutJob::default();
        let format = TextFormat {
            font_id: font,
            color,
            line_height: Some(24.),
            ..Default::default()
        };
        layout.append(body, 0., format);
        ui.add(Label::new(layout).wrap().selectable(true));
    }
}
