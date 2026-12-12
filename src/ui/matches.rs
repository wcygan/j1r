use super::intelligence::Command;
use super::*;
use j1r::matching::{Fit, PAGE_LIMIT, evidence};

impl Desktop {
    pub(super) fn match_bar(&mut self, ui: &mut Ui, b: Rect) {
        let y = b.center().y;
        let mut prepare = None;
        let mut start = b.left() + 18.;
        for (name, w, on, reviewed) in [
            ("Newest", 84., false, false),
            ("Best matches", 132., true, false),
            ("Reviewed", 104., true, true),
        ] {
            let r = rect(start, y - 15., w, 30.);
            let resp = button(ui, r, name, name);
            let active = self.hub.ranked == on && self.hub.reviewed_only == reviewed;
            if active || resp.hovered() {
                ui.painter()
                    .rect_filled(r, 7, if active { SELECTED } else { RAIL });
            }
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                name,
                medium(14.),
                if active { PINE } else { BODY },
            );
            if resp.clicked() && !active {
                self.hub.ranked = on;
                self.hub.reviewed_only = reviewed;
                self.hub.matches = None;
                if on {
                    self.criteria.open = true;
                }
                self.search(true);
            }
            start += w + 4.;
        }
        let right = b.right() - 18.;
        if self.hub.ranked {
            let control = rect(right - 156., y - 16., 156., 32.);
            let msg = if let Some(busy) = &self.hub.busy {
                if self.hub.can_stop
                    && action(ui, control, "Stop after call", None, false).clicked()
                {
                    self.hub.cancel();
                }
                busy.clone()
            } else if self.pending || self.debounce.is_some() || self.criteria != self.requested {
                "Updating matches…".to_owned()
            } else if let Some(m) = &self.hub.matches {
                let shown = self.results.total.unwrap_or_default();
                let prefix = if shown > PAGE_LIMIT {
                    format!("Top {PAGE_LIMIT}  ·  ")
                } else {
                    String::new()
                };
                if !m.pending.is_empty() && !self.hub.offline {
                    if self.hub.accounts[1] {
                        if action(ui, control, "Review with AI", Some(Icon::Sparkles), true)
                            .clicked()
                        {
                            prepare =
                                Some(Command::Prepare(self.serial, m.scope, m.candidates.clone()));
                        }
                    } else if action(ui, control, "Connect for AI", None, false).clicked() {
                        self.hub.access = true;
                        self.tab = Tab::Profile;
                    }
                }
                if self.hub.reviewed_only && m.reviewed == 0 {
                    "No reviews for these filters. Select Best matches to review jobs.".into()
                } else if m.reviewed == 0 {
                    format!("{prefix}Local ranking  ·  Roles, experience and preferences")
                } else {
                    format!(
                        "{prefix}{} reviewed  ·  {}",
                        amount(m.reviewed),
                        m.scope.model.id()
                    )
                }
            } else {
                "No assessments".into()
            };
            clipped(
                ui,
                pos2(start + 12., y),
                control.left() - start - 18.,
                &msg,
                normal(13.),
                MUTED,
            );
        } else {
            clipped(
                ui,
                pos2(start + 12., y),
                right - start - 16.,
                "Newest postings first",
                normal(13.),
                MUTED,
            );
        }
        if let Some(cmd) = prepare {
            self.hub.run(cmd);
        }
        hline(ui, b.left(), b.bottom(), b.right());
    }

    pub(super) fn review_dialog(&mut self, ctx: &Context) {
        let Some(plan) = self.hub.preview.as_mut() else {
            return;
        };
        let Some(m) = self.hub.matches.as_ref() else {
            self.hub.preview = None;
            return;
        };
        let Some(rev) = &self.hub.work.current else {
            self.hub.preview = None;
            return;
        };
        if plan.scope != m.scope
            || !plan.jobs.iter().all(|job| m.pending.contains(job))
            || plan.scope.profile != rev.id
        {
            self.hub.preview = None;
            return;
        }
        let mut go = false;
        let mut cancel = false;
        let dialog = Modal::new(Id::new("ai-review")).frame(
            Frame::window(&ctx.style())
                .inner_margin(24)
                .corner_radius(15),
        );
        let modal = dialog.show(ctx, |ui| {
            ui.set_width(504.);
            ui.spacing_mut().item_spacing.y = 10.;
            let shortlist = self.picks.is_some();
            ui.label(RichText::new(if shortlist { "Review agent shortlist" } else { "Review best matches" }).font(display(26.)).color(INK));
            ui.label(format!("OpenRouter   /   {}   ·   Profile v{}", plan.scope.model.id(), rev.id));
            if shortlist {
                ui.label("Choose which unreviewed jobs from this shortlist to send for scoring.");
            } else {
                ui.label(format!("Compared {} listings locally using titles and résumé evidence. Select jobs to review. The same title at one company appears once.",m.candidates.len()));
            }
            ui.horizontal(|ui| {
                let mut last = 0;
                for n in [1, 6, 24, 60] {
                    let n = m.pending.len().min(n);
                    if last == n { continue; }
                    last = n;
                    let label = if n == 1 { "1 job".into() } else { format!("{n} jobs") };
                    if ui.selectable_label(m.pending[..n] == plan.jobs, label).clicked() {
                        plan.jobs = m.pending[..n].to_vec();
                    }
                }
            });
            ScrollArea::vertical().id_salt("preview-jobs").max_height(116.).show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
                for (key, note) in m.pending.iter().zip(&m.labels) {
                    let mut selected = plan.jobs.contains(key);
                    let label = RichText::new(note).font(normal(13.)).color(BODY);
                    if ui.checkbox(&mut selected, label).on_hover_text(note).changed() {
                        if selected {
                            plan.jobs.push(*key);
                        } else {
                            plan.jobs.retain(|k| k != key);
                        }
                    }
                }
            });
            let calls = plan.calls();
            let unit = if calls == 1 { "request" } else { "requests" };
            let estimate = 0.00015 * plan.jobs.len() as f64;
            let amount = if plan.jobs.is_empty() {
                "Select at least one job to review".to_owned()
            } else {
                format!("{} selected  ·  Up to {calls} paid {unit}  ·  ~${estimate:.4}", plan.jobs.len())
            };
            ui.label(RichText::new(amount).font(bold(15.)).color(PINE));
            let caveat = "Estimated at $0.042 per million input tokens. Actual billing varies. Missing descriptions may be read from public boards.";
            ui.label(RichText::new(caveat).font(normal(13.)).color(MUTED));
            ui.collapsing("Preview the profile sent to OpenRouter", |ui| {
                let outbound = serde_json::to_string_pretty(&evidence(&rev.profile)).unwrap_or_default();
                ScrollArea::vertical().max_height(85.).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(outbound).font(mono(12.))).wrap().selectable(true));
                });
            });
            ui.label("Check free text for personal details. The PDF, name field, sponsorship answer and salary target stay on this device.");
            ui.separator();
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if plan.jobs.is_empty() {
                        ui.disable();
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(220., 38.), Sense::hover());
                    go = action(ui, r, "Send and review", Some(Icon::Sparkles), true).clicked();
                });
            });
        });
        if go && !plan.jobs.is_empty() {
            let plan = self.hub.preview.take().unwrap();
            self.hub.run(Command::Review(plan));
        } else if cancel || modal.should_close() {
            self.hub.preview = None;
        }
    }
}

pub(super) fn explain(ui: &mut Ui, fit: &Fit) {
    ui.add_space(9.);
    Frame::new()
        .inner_margin(12)
        .fill(if fit.conflicts.is_empty() {
            SELECTED
        } else {
            Color32::from_rgb(255, 244, 224)
        })
        .corner_radius(9)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(score) = fit.score {
                ui.label(
                    RichText::new(format!("AI review   ·   {score} / 100"))
                        .font(bold(15.))
                        .color(PINE),
                );
                ui.label(
                    RichText::new(fit.components.join("   ·   "))
                        .font(normal(13.))
                        .color(BODY),
                );
                if !fit.overlap.is_empty() {
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "Shared signals   ·   {}",
                                fit.overlap.join(", ")
                            ))
                            .font(normal(14.))
                            .color(PINE),
                        )
                        .wrap(),
                    );
                }
                if let Some((required, stated)) = fit.years
                    && stated >= required
                {
                    ui.label(
                        RichText::new(format!(
                            "Experience   ·   {required}+ years listed, {stated} in your summary"
                        ))
                        .font(normal(13.))
                        .color(BODY),
                    );
                }
            } else {
                ui.label(
                    RichText::new(format!("Local match   ·   {}", fit.note))
                        .font(medium(14.))
                        .color(PINE),
                );
            }
            if let Some(excerpt) = &fit.requirement {
                ui.add_space(6.);
                ui.label(
                    RichText::new("From the posting")
                        .font(bold(13.))
                        .color(BODY),
                );
                ui.add(
                    Label::new(RichText::new(excerpt).font(normal(14.)).color(BODY))
                        .wrap()
                        .selectable(true),
                );
            }
            for reason in fit.conflicts.iter().chain(&fit.check) {
                ui.label(RichText::new(reason).font(normal(14.)).color(AMBER));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use j1r::{
        matching::{Matches, Review},
        profile::{Draft, Revision, SAMPLE},
    };

    // Drive only the in-memory egui context. The offline worker has no provider client.
    #[test]
    fn trial_and_batch_controls_fit_the_minimum_window() {
        let ctx = Context::default();
        setup(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.);
        let path = PathBuf::from(":memory:");
        let mut app = Desktop::new(&ctx, path.clone(), Store::open(&path).unwrap(), true).unwrap();
        let mut draft = Draft {
            text: SAMPLE.into(),
            ..Default::default()
        };
        draft.local_review();
        draft.profile.goals.roles =
            "Backend Software Engineer, Distributed Systems Software Engineer".into();
        draft.profile.trial = true;
        app.hub.work.current = Some(Revision {
            id: 1,
            at: now(),
            profile: draft.profile,
        });
        app.hub.ranked = true;
        let scope = app.hub.scope().unwrap();
        let jobs: Vec<_> = (1..=60).map(|i| (i, 1)).collect();
        app.hub.matches = Some(Matches{
            scope, fits:Default::default(),pending:jobs.clone(),reviewed:0,
            labels:jobs.iter().map(|(id,_)|format!("Senior Backend Software Engineer {id}  ·  Example  ·  Distributed systems, Reliability, Infrastructure, Rust, Kubernetes")).collect(),
            candidates:(1..=500).collect(),
        });
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(790., 620.));
        let render = |app: &mut Desktop, events: Vec<Event>| {
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    if app.hub.preview.is_some() {
                        app.review_dialog(ctx);
                    } else {
                        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                            app.profile_view(
                                ui,
                                Rect::from_min_max(pos2(0., shell::HEADER), screen.max),
                            );
                        });
                    }
                },
            );
            output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
                    _ => None,
                })
                .collect::<std::collections::HashMap<_, _>>()
        };
        let _ = render(&mut app, vec![]);
        let profile = render(&mut app, vec![]);
        assert!(profile.keys().any(|text| text.starts_with("Test profile")));
        for name in ["Edit details", "New résumé", "View matches"] {
            assert!(
                screen.contains_rect(profile[name]),
                "{name} {:?}",
                profile[name]
            );
        }
        app.hub.preview = Some(Review {
            scope,
            jobs: jobs[..6].to_vec(),
        });
        let _ = render(&mut app, vec![]);
        let _ = render(&mut app, vec![]);
        let dialog = render(&mut app, vec![]);
        for name in [
            "Cancel",
            "Send and review",
            "24 jobs",
            "Review best matches",
        ] {
            assert!(
                screen.contains_rect(dialog[name]),
                "{name} {:?}",
                dialog[name]
            );
        }
        let click = |app: &mut Desktop, pos: Pos2| {
            for pressed in [true, false] {
                let _ = render(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        click(&mut app, dialog["1 job"].center());
        let first = render(&mut app, vec![]);
        let row = first
            .iter()
            .find(|(label, _)| label.starts_with("Senior Backend Software Engineer 1 "))
            .unwrap()
            .1;
        assert!(screen.contains_rect(*row));
        click(&mut app, row.center());
        assert!(app.hub.preview.as_ref().unwrap().jobs.is_empty());
        let empty = render(&mut app, vec![]);
        assert!(empty.contains_key("Select at least one job to review"));
        click(&mut app, empty["Send and review"].center());
        assert!(app.hub.preview.is_some() && app.hub.busy.is_none());
        click(&mut app, empty["24 jobs"].center());
        assert_eq!(app.hub.preview.as_ref().unwrap().jobs.len(), 24);
        let selected = render(&mut app, vec![]);
        assert!(
            selected
                .keys()
                .any(|text| text.starts_with("24 selected") && text.contains("4 paid requests"))
        );
        click(
            &mut app,
            selected["Preview the profile sent to OpenRouter"].center(),
        );
        let _ = render(&mut app, vec![]);
        let expanded = render(&mut app, vec![]);
        assert!(
            expanded
                .keys()
                .any(|s| s.contains("engineering-evidence-v1"))
        );
        for name in ["Cancel", "Send and review", "Review best matches"] {
            assert!(
                screen.contains_rect(expanded[name]),
                "expanded {name} {:?}",
                expanded[name]
            );
        }
        click(&mut app, expanded["Cancel"].center());
        assert!(app.hub.preview.is_none() && app.hub.busy.is_none());
    }
}
