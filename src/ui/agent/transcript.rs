//! Presentation of the transcript, local activity and verified postings.
use super::*;

fn message(ui: &mut Ui, text: &str, wide: bool) {
    let (size, line) = if wide { (15.5, 22.) } else { (14.5, 20.) };
    ui.add(
        Label::new(
            RichText::new(text)
                .font(normal(size))
                .line_height(Some(line))
                .color(INK),
        )
        .wrap()
        .selectable(true),
    );
}

fn prompt_bubble(ui: &mut Ui, text: &str) {
    ui.with_layout(Layout::top_down(Align::Max), |ui| {
        let wide = ui.available_width() >= 520.;
        let max = ui.available_width() * if wide { 0.86 } else { 0.94 };
        Frame::new()
            .inner_margin(Margin::symmetric(16, 12))
            .corner_radius(14)
            .fill(SELECTED)
            .show(ui, |ui| {
                ui.set_max_width(max - 32.);
                ui.with_layout(Layout::top_down(Align::Min), |ui| message(ui, text, wide));
            });
    });
}

fn activity(ui: &mut Ui, steps: &[Trace], intent: &mut Option<Intent>) {
    if steps.is_empty() {
        return;
    }
    let code = steps.iter().any(|s| s.code.is_some());
    let summary = format!(
        "{} {}{}",
        steps.len(),
        if steps.len() == 1 { "step" } else { "steps" },
        if code { "   ·   Code Mode" } else { "" }
    );
    CollapsingHeader::new(RichText::new(summary).font(medium(13.)).color(PINE))
        .id_salt("activity")
        .show(ui, |ui| {
            for (i, t) in steps.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.;
                    ui.label(RichText::new(&t.label).font(medium(13.5)).color(INK));
                    body(ui, &t.detail, 13., MUTED);
                    if let Some(code) = &t.code {
                        Frame::new()
                            .inner_margin(8)
                            .fill(RAIL)
                            .corner_radius(7)
                            .show(ui, |ui| {
                                ScrollArea::vertical()
                                    .id_salt("code")
                                    .max_height(164.)
                                    .show(ui, |ui| {
                                        ui.add(
                                            Label::new(
                                                RichText::new(code).font(mono(12.)).color(INK),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                    });
                            });
                        if ui.link("Copy JavaScript").clicked() {
                            ui.ctx().copy_text(code.clone());
                        }
                    }
                    if let Some(c) = &t.filters {
                        if !c.title.is_empty() {
                            body(ui, &format!("Title contains “{}”", c.title), 13., BODY);
                        }
                        if ui.link("Use these filters in Jobs").clicked() {
                            *intent = Some(Intent::Filters(c.clone()));
                        }
                    }
                    ui.separator();
                });
            }
        });
}

pub(super) fn results_panel(ui: &mut Ui, r: Rect, turn: &Turn, intent: &mut Option<Intent>) {
    ui.painter().rect_filled(r, 0, RAIL);
    vline(ui, r.left(), r.top(), r.bottom());
    let inset = if r.width() < 410. { 18. } else { 24. };
    let area = r.shrink2(vec2(inset, 0.));
    label(
        ui,
        pos2(area.left(), r.top() + HEAD / 2.),
        "Jobs from this reply",
        bold(18.),
        INK,
    );
    let mut list = region(
        ui,
        "chat-results",
        Rect::from_min_max(area.min + vec2(0., HEAD), area.max + vec2(12., 0.)),
    );
    list.spacing_mut().item_spacing.y = 12.;
    ScrollArea::vertical()
        .id_salt(turn.id)
        .auto_shrink([false, false])
        .show(&mut list, |ui| {
            ui.set_width(area.width());
            show_cards(ui, &turn.cards, intent);
            ui.add_space(16.);
        });
}

fn show_cards(ui: &mut Ui, cards: &[Card], intent: &mut Option<Intent>) {
    if cards.is_empty() {
        return;
    }
    let keys: Vec<_> = cards
        .iter()
        .filter(|c| !c.stale)
        .map(|c| (c.id, c.revision))
        .collect();
    if !keys.is_empty() {
        let text = format!("View {} in Jobs", keys.len());
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 35.), Sense::hover());
        if action(ui, r, &text, Some(Icon::ArrowRight), false).clicked() {
            *intent = Some(Intent::Show(keys.clone(), None));
        }
    }
    for card in cards {
        ui.push_id(card.id, |ui| {
            let available = ui.available_width();
            let frame = Frame::new()
                .inner_margin(12)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(10)
                .fill(WHITE);
            let section = frame.show(ui, |ui| {
                ui.set_width(available - 26.);
                ui.spacing_mut().item_spacing.y = 5.;
                ui.horizontal(|ui| {
                    let left = ui.available_width();
                    let (r, _) = ui.allocate_exact_size(vec2(left, 17.), Sense::hover());
                    let age = age(card.posted, now());
                    let badge = if card.stale {
                        "Expired or changed".into()
                    } else if let Some(score) = card.score {
                        format!("{score}/100   ·   {age}")
                    } else {
                        age
                    };
                    clipped(
                        ui,
                        r.left_center(),
                        left - if card.stale { 128. } else { 96. },
                        &card.company,
                        bold(14.),
                        PINE,
                    );
                    right(
                        ui,
                        r.right_center(),
                        badge,
                        medium(12.),
                        if card.stale { AMBER } else { MUTED },
                    );
                });
                ui.add(
                    Label::new(RichText::new(&card.title).font(bold(15.)).color(INK))
                        .wrap()
                        .selectable(false),
                );
                let (line, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 16.), Sense::hover());
                clipped(
                    ui,
                    line.left_center(),
                    line.width() - 18.,
                    &card.location,
                    normal(13.),
                    MUTED,
                );
                if !card.stale {
                    icon(
                        ui,
                        line.right_center() - vec2(7., 0.),
                        Icon::ChevronRight,
                        14.,
                        PINE,
                    );
                }
                use j1r::agent::Basis;
                let caveat = match card.basis {
                    Some(Basis::TitleOnly) => {
                        Some(("No description cached · Check the posting", AMBER))
                    }
                    Some(Basis::Summary) => Some(("Based on the search summary", MUTED)),
                    Some(Basis::Excerpt) => Some(("Partial description", MUTED)),
                    _ => None,
                };
                if let Some((label, color)) = caveat {
                    ui.add(
                        Label::new(RichText::new(label).font(medium(12.5)).color(color))
                            .wrap()
                            .selectable(false),
                    );
                }
                if !card.note.is_empty() {
                    ui.add_space(2.);
                    ui.add(
                        Label::new(RichText::new(&card.note).font(normal(13.5)).color(BODY))
                            .wrap()
                            .selectable(false),
                    );
                }
            });
            if !card.stale {
                let r = section.response.rect;
                let resp = button(
                    ui,
                    r,
                    "open-job",
                    &format!("Read {} at {}", card.title, card.company),
                );
                if resp.hovered() {
                    border(ui, r, 10, PINE);
                }
                if resp.clicked() {
                    *intent = Some(Intent::Show(keys.clone(), Some(card.id)));
                }
            }
        });
    }
}

impl Panel {
    pub(super) fn transcript(
        &mut self,
        ui: &mut Ui,
        origin: Option<i64>,
        results: Option<i64>,
        intent: &mut Option<Intent>,
    ) {
        let reveal = std::mem::take(&mut self.reveal);
        let last = self.history.turns.last().map(|t| t.id);
        let anchor = if reveal {
            last
        } else if self.measure.2 != origin {
            origin
        } else {
            None
        };
        let size = (
            ui.available_width(),
            ui.ctx().pixels_per_point(),
            origin,
            results,
        );
        if self.measure != size {
            self.measure = size;
            self.heights.clear();
        }
        self.heights.resize(self.history.turns.len(), 0.);
        for (
            height,
            Turn {
                id,
                question,
                steps,
                answer,
                status,
                cards,
                ..
            },
        ) in self.heights.iter_mut().zip(&self.history.turns)
        {
            if self.sending.is_none() && Some(*id) == anchor {
                ui.scroll_to_cursor(Some(Align::TOP));
            }
            let bounds = Rect::from_min_size(ui.next_widget_position(), vec2(size.0, *height));
            if *height > 0. && !ui.is_rect_visible(bounds.expand(36.)) {
                ui.advance_cursor_after_rect(bounds);
                continue;
            }
            let response = ui.push_id(id, |ui| {
                prompt_bubble(ui, question);
                ui.add_space(8.);
                activity(ui, steps, intent);
                if status == "done" {
                    message(ui, answer, size.0 >= 520.);
                    if Some(*id) != origin
                        && let Some(plan) = steps.iter().rev().find_map(|s| s.proposal.as_deref())
                    {
                        search_draft(ui, *id, plan, intent);
                    }
                    if Some(*id) != results {
                        show_cards(ui, cards, intent);
                    }
                } else {
                    body(
                        ui,
                        if status == "running" {
                            "This message is unfinished. It will not be sent again automatically."
                        } else {
                            answer
                        },
                        14.,
                        AMBER,
                    );
                    if *status != "running" && self.sending.is_none() {
                        ui.horizontal_wrapped(|ui| {
                            if ui.link("Edit request").clicked() {
                                self.draft = question.clone();
                                self.focus = true;
                            }
                            if matches!(status.as_str(), "failed" | "interrupted")
                                && ui.link("Check model access").clicked()
                            {
                                *intent = Some(Intent::Access);
                            }
                        });
                    }
                }
                if Some(*id) != last || self.sending.is_some() {
                    ui.add_space(14.);
                }
            });
            *height = response.response.rect.height();
        }
        if let Some(p) = &self.sending {
            if reveal {
                ui.scroll_to_cursor(Some(Align::TOP));
            }
            ui.push_id("sending", |ui| {
                prompt_bubble(ui, &p.question);
                activity(ui, &p.traces, intent);
                ui.horizontal(|ui| {
                    ui.spinner();
                    body(
                        ui,
                        if p.stopping {
                            "Stopping after this request…"
                        } else {
                            &p.step
                        },
                        13.,
                        MUTED,
                    );
                });
            });
        }
    }
}

fn search_draft(ui: &mut Ui, turn: i64, plan: &j1r::daily::Plan, intent: &mut Option<Intent>) {
    let schedule = plan
        .minute
        .map(j1r::daily::schedule::clock)
        .map(|s| format!("Daily at {s}"))
        .unwrap_or_else(|| "Manual".into());
    let place = if plan.criteria.remote {
        "Remote US"
    } else {
        "US only"
    };
    let days = plan.criteria.days.unwrap_or(7);
    let scope = if plan.backend_only {
        "  ·  Backend required"
    } else {
        ""
    };
    let unit = if days == 1 { "day" } else { "days" };
    let jobs = if plan.size == 1 { "job" } else { "jobs" };
    let summary = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 6.;
        ui.label(RichText::new(&plan.name).font(bold(15.5)).color(INK));
        body(
            ui,
            &format!("{schedule}  ·  Up to {} {jobs}  ·  $0 per run", plan.size),
            13.5,
            MUTED,
        );
        body(
            ui,
            &format!("{place}  ·  Last {days} {unit}{scope}"),
            13.5,
            PINE,
        );
        body(
            ui,
            "Draft only. Review your shortlist before saving.",
            13.,
            BODY,
        );
    };
    let mut review = |ui: &mut Ui, width| {
        let (r, _) = ui.allocate_exact_size(vec2(width, 37.), Sense::hover());
        if action(ui, r, "Review search", Some(Icon::CalendarDays), true).clicked() {
            *intent = Some(Intent::Draft(turn, Box::new(plan.clone())));
        }
    };
    ui.add_space(6.);
    Frame::new()
        .fill(RAIL)
        .inner_margin(15)
        .corner_radius(12)
        .show(ui, |ui| {
            let width = ui.available_width();
            if width >= 520. {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(width - 172., 0.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width - 172.);
                            summary(ui);
                        },
                    );
                    review(ui, 160.);
                });
            } else {
                summary(ui);
                ui.add_space(6.);
                review(ui, width);
            }
        });
}
