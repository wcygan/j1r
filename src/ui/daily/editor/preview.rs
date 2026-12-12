//! A read-only shortlist until the user explicitly saves the search.
use super::*;

impl Editor {
    pub(super) fn samples(
        &self,
        ui: &mut Ui,
        panel: Rect,
        logos: &mut Logos,
        metered: bool,
    ) -> Option<Intent> {
        ui.painter().rect_filled(panel, 0, RAIL);
        vline(ui, panel.left(), panel.top(), panel.bottom());
        let pad = ((panel.width() - 620.) / 2.).max(if panel.width() < 410. { 18. } else { 24. });
        let r = panel.shrink2(vec2(pad, 0.));
        let t = r.top();
        let x = r.left();
        let w = r.width();
        label(ui, pos2(x, t + 30.), "Shortlist preview", bold(18.), INK);
        right(
            ui,
            pos2(r.right(), t + 30.),
            "$0 per run",
            medium(13.5),
            PINE,
        );
        let bottom = r.bottom() - if metered { 92. } else { 68. };
        hline(ui, x, bottom, r.right());
        label(
            ui,
            pos2(x, bottom + 22.),
            "Ranked locally with your feedback.",
            medium(13.5),
            INK,
        );
        label(
            ui,
            pos2(x, bottom + 44.),
            if self.daily {
                "No paid calls or applications. Pause any time."
            } else {
                "No paid calls or applications."
            },
            normal(13.),
            MUTED,
        );
        if metered {
            label(
                ui,
                pos2(x, bottom + 66.),
                "Saving turns off paid reviews for this search.",
                medium(13.),
                AMBER,
            );
        }
        let Some(report) = &self.preview else {
            let mut area = region(ui, "progress", rect(x, t + 56., w, bottom - t - 60.));
            if let Some(msg) = &self.error {
                area.colored_label(RED, msg);
            } else {
                area.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Checking your filters…");
                });
            }
            return None;
        };
        let info = if report.inspected < report.eligible {
            format!(
                "{} of {} checked   ·   {} eligible",
                amount(report.inspected),
                amount(report.eligible),
                amount(report.qualified)
            )
        } else {
            format!(
                "{} checked   ·   {} with text   ·   {} eligible",
                amount(report.inspected),
                report.described,
                report.qualified
            )
        };
        clipped(ui, pos2(x, t + 55.), w, &info, normal(13.), MUTED);
        let area = rect(x, t + 76., w, bottom - t - 76.);
        hline(ui, x, area.top(), r.right());
        let mut preview = region(ui, "sample", area.expand2(vec2(12., 0.)));
        preview.spacing_mut().item_spacing.y = 0.;
        let mut intent = None;
        ScrollArea::vertical()
            .id_salt(("shortlist", self.origin, self.key.map(|k| k.id)))
            .auto_shrink([false,false]).show(&mut preview, |ui| {
                ui.set_width(w + 24.);
                if report.picks.is_empty() {
                    Frame::new().inner_margin(Margin::symmetric(12,24)).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.;
                        ui.label(RichText::new("No matches right now").font(display(22.)).color(INK));
                        ui.label(RichText::new(
                            "Try fewer required terms, a wider date range, or save the search to catch future openings."
                        ).font(normal(14.)).line_height(Some(20.)).color(MUTED));
                    });
                }
                for (i,pick) in report.picks.iter().enumerate() {
                    if sample(ui, pick, logos, i > 0) {
                        let keys = report.picks.iter().map(|p| (p.job.id,p.job.revision)).collect();
                        intent = Some(Intent::Open(keys,Some(pick.job.id)));
                    }
                }
            });
        intent
    }
}

fn sample(ui: &mut Ui, pick: &j1r::daily::Pick, logos: &mut Logos, rule: bool) -> bool {
    let j = &pick.job;
    let width = ui.available_width() - 24. - 50.;
    let reason = if pick.title_only {
        "Title only · No description cached"
    } else {
        pick.reasons
            .first()
            .map_or("Matches your filters", String::as_str)
    };
    let ink = if pick.title_only
        || reason.starts_with("Check ")
        || reason.starts_with("Work arrangement ")
        || reason.starts_with("Listed pay ")
    {
        AMBER
    } else {
        PINE
    };
    let title = ui.painter().layout(j.title.clone(), bold(15.5), INK, width);
    let evidence = ui
        .painter()
        .layout(reason.to_owned(), normal(13.), ink, width);
    let height = 58. + title.size().y + evidence.size().y;
    let (b, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if !ui.is_rect_visible(b) {
        return false;
    }
    let response = button(
        ui,
        b.shrink2(vec2(2., 2.)),
        ("sample", j.id),
        &format!("Read {} at {}", j.title, j.company),
    );
    let r = b.shrink2(vec2(12., 0.));
    if rule {
        hline(ui, r.left(), r.top(), r.right());
    }
    if response.hovered() {
        ui.painter().rect_filled(b.shrink(2.), 9, WHITE);
    }
    logos.paint(
        ui,
        rect(r.left(), r.top() + 17., 37., 37.),
        &j.source,
        &j.company,
    );
    let x = r.left() + 50.;
    let t = r.top();
    let place = if j.location.is_empty() {
        j.company.clone()
    } else {
        let location = j
            .location
            .trim_end_matches(", United States")
            .trim_end_matches(", USA");
        format!("{}   ·   {}", j.company, location)
    };
    clipped(
        ui,
        pos2(x, t + 23.),
        width - 42.,
        &place,
        medium(13.),
        MUTED,
    );
    right(
        ui,
        pos2(r.right(), t + 23.),
        age(j.date(), now()),
        normal(12.5),
        MUTED,
    );
    let reason_y = t + 41. + title.size().y;
    ui.painter().galley(pos2(x, t + 35.), title, INK);
    ui.painter().galley(pos2(x, reason_y), evidence, ink);
    response
        .on_hover_ui(|ui| {
            ui.set_max_width(340.);
            ui.label(RichText::new(&j.title).font(bold(14.)));
            ui.label(RichText::new(place).font(normal(13.)).color(MUTED));
            for note in &pick.reasons {
                ui.label(RichText::new(note).font(normal(13.)).color(BODY));
            }
        })
        .clicked()
}
