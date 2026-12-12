use super::*;

impl Editor {
    pub(super) fn controls(&mut self, ui: &mut Ui, boards: &[Board], paused: bool) {
        ui.spacing_mut().item_spacing = vec2(10., 7.);
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = WHITE;
        widgets.hovered.weak_bg_fill = HOVER;
        widgets.inactive.corner_radius = CornerRadius::same(6);
        widgets.hovered.corner_radius = CornerRadius::same(6);
        widgets.active.corner_radius = CornerRadius::same(6);
        ui.add_space(19.);
        ui.label(RichText::new("Search settings").font(bold(18.)).color(INK));
        ui.add_space(10.);
        field(
            ui,
            "Search name",
            &mut self.plan.name,
            "Senior backend roles",
            64,
        );
        ui.add_space(6.);
        toggle(ui, "Daily shortlist", &mut self.daily);
        ui.add_space(2.);
        ui.columns(if self.daily { 3 } else { 2 }, |columns| {
            if self.daily {
                let ui = &mut columns[0];
                caption(ui, "Local time");
                ui.add(input(&mut self.time, "08:00", 5).id_salt("daily-time"));
            }
            let i = usize::from(self.daily);
            let ui = &mut columns[i];
            caption(ui, "Max jobs");
            number(ui, "job limit", &mut self.plan.size, 1..=25);
            let ui = &mut columns[i + 1];
            caption(ui, "Days back");
            number(
                ui,
                "days back",
                self.plan.criteria.days.get_or_insert(7),
                1..=30,
            );
        });
        hint(
            ui,
            if self.daily && paused {
                "This search stays paused until you resume it."
            } else if self.key.is_some() {
                "Changing filters refreshes the list. Earlier lists stay in history."
            } else if self.daily {
                "First list now, then only new or changed jobs."
            } else {
                "First list now. Check again whenever you like."
            },
        );

        section(ui, "Job filters", "Open US jobs with a known posting date");
        let c = &mut self.plan.criteria;
        toggle(ui, "Remote only", &mut c.remote);
        toggle(ui, "Internships only", &mut c.internship);
        toggle(ui, "Require backend work", &mut self.plan.backend_only);
        if self.plan.backend_only {
            hint(
                ui,
                "Requires a backend title or evidence of backend work in the posting.",
            );
        }
        ui.add_space(5.);
        ui.spacing_mut().interact_size.y = 34.;
        ui.columns(2, |columns| {
            let ui = &mut columns[0];
            ui.spacing_mut().combo_width = ui.available_width();
            let titles = if c.roles.is_empty() {
                "All roles".into()
            } else {
                format!(
                    "{} {}",
                    c.roles.len(),
                    if c.roles.len() == 1 { "role" } else { "roles" }
                )
            };
            ComboBox::from_id_salt("role-menu")
                .selected_text(titles)
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .height(300.)
                .show_ui(ui, |ui| {
                    if ui.button("Clear role filters").clicked() {
                        c.roles.clear();
                    }
                    for name in roles::ROLES {
                        multi(ui, &mut c.roles, name, name);
                    }
                });
            let ui = &mut columns[1];
            ui.spacing_mut().combo_width = ui.available_width();
            let count = c.companies.len() + c.collections.len();
            let companies = if count == 0 {
                "All employers".into()
            } else {
                format!(
                    "{count} {}",
                    if count == 1 {
                        "selection"
                    } else {
                        "selections"
                    }
                )
            };
            ComboBox::from_id_salt("employers")
                .selected_text(companies)
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .height(360.)
                .show_ui(ui, |ui| {
                    ui.set_width(322.);
                    if ui.button("Clear employer filters").clicked() {
                        c.companies.clear();
                        c.collections.clear();
                    }
                    ui.add(input(
                        &mut self.company,
                        "Find a company or collection",
                        100,
                    ));
                    let q = self.company.trim().to_lowercase();
                    ui.label(RichText::new("Collections").font(medium(13.)).color(MUTED));
                    for group in CATALOG
                        .collections
                        .iter()
                        .filter(|g| g.name.to_lowercase().contains(&q))
                    {
                        multi(ui, &mut c.collections, &group.id, &group.name);
                    }
                    ui.separator();
                    ui.label(RichText::new("Companies").font(medium(13.)).color(MUTED));
                    let mut matched: Vec<_> = boards
                        .iter()
                        .filter(|b| b.company.to_lowercase().contains(&q) || b.id.contains(&q))
                        .collect();
                    matched.sort_by_key(|b| (!c.companies.contains(&b.id), &b.company));
                    for b in matched.iter().take(80) {
                        ui.push_id(&b.id, |ui| multi(ui, &mut c.companies, &b.id, &b.company))
                            .inner
                            .on_hover_text(&b.id);
                    }
                    if matched.len() > 80 {
                        ui.label("Type to find more companies.");
                    }
                });
        });
        if !c.roles.is_empty() || !c.companies.is_empty() || !c.collections.is_empty() {
            let mut parts: Vec<_> = c.roles.iter().cloned().collect();
            parts.extend(
                CATALOG
                    .collections
                    .iter()
                    .filter(|g| c.collections.contains(&g.id))
                    .map(|g| g.name.clone()),
            );
            parts.extend(
                boards
                    .iter()
                    .filter(|b| c.companies.contains(&b.id))
                    .map(|b| b.company.clone()),
            );
            CollapsingHeader::new(
                RichText::new("Selected roles and employers")
                    .font(medium(13.))
                    .color(PINE),
            )
            .show(ui, |ui| {
                for name in parts {
                    ui.label(RichText::new(name).font(normal(13.)).color(BODY));
                }
            });
        }
        section(
            ui,
            "Search terms",
            "The title must include this exact phrase.",
        );
        field(ui, "Title contains", &mut c.title, "Any title", 200);
        ui.add_space(6.);
        hint(
            ui,
            "For the fields below, separate phrases with commas or line breaks.",
        );
        for (i, (title, example)) in [
            ("Title includes any", "e.g. Senior, Staff"),
            ("Exclude titles with", "e.g. Manager, Frontend"),
            ("US locations · any", "e.g. Chicago, New York"),
            ("Title or description must mention all", "e.g. Rust, Kafka"),
            (
                "Prioritize these topics",
                "e.g. Payments, Distributed systems",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            ui.add_space(8.);
            caption(ui, title);
            ui.add(
                TextEdit::multiline(&mut self.fields[i])
                    .id_salt(title)
                    .font(normal(14.5))
                    .desired_rows(1)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 8))
                    .char_limit(744)
                    .hint_text(RichText::new(example).color(PALE).font(normal(14.))),
            );
        }

        ui.add_space(25.);
    }
}
fn input<'a>(value: &'a mut String, hint: &'a str, max: usize) -> TextEdit<'a> {
    TextEdit::singleline(value)
        .font(normal(14.5))
        .desired_width(f32::INFINITY)
        .margin(Margin::symmetric(10, 8))
        .char_limit(max)
        .hint_text(RichText::new(hint).color(PALE).font(normal(14.)))
}
fn field(ui: &mut Ui, title: &str, value: &mut String, hint: &str, max: usize) {
    caption(ui, title);
    ui.add(input(value, hint, max).id_salt(title));
}
fn number<T: egui::emath::Numeric>(
    ui: &mut Ui,
    name: &str,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
    border(ui, r, 6, LINE);
    let step = 26.;
    for (delta, x, glyph, verb) in [
        (-1., r.left(), "−", "Decrease"),
        (1., r.right() - step, "+", "Increase"),
    ] {
        let hit = rect(x, r.top(), step, r.height()).shrink(2.);
        let next = T::from_f64(value.to_f64() + delta);
        let can_step = range.contains(&next);
        let title = format!("{verb} {name}");
        if can_step {
            let resp = button(ui, hit, &title, &title).on_hover_text(&title);
            if resp.hovered() {
                ui.painter().rect_filled(hit, 5, HOVER);
            }
            if resp.clicked() {
                *value = next;
            }
        }
        ui.painter().text(
            hit.center(),
            Align2::CENTER_CENTER,
            glyph,
            medium(17.),
            if can_step { PINE } else { PALE },
        );
    }
    let mut field = region(ui, name, r.shrink2(vec2(step, 2.)));
    field.spacing_mut().button_padding = vec2(2., 2.);
    field.spacing_mut().interact_size = vec2(20., 24.);
    field.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
    field.centered_and_justified(|ui| {
        ui.add(DragValue::new(value).range(range).speed(0.15))
            .on_hover_text("Click to type or drag to adjust")
    });
}
fn multi(
    ui: &mut Ui,
    values: &mut std::collections::BTreeSet<String>,
    key: &str,
    name: &str,
) -> Response {
    let mut on = values.contains(key);
    let r = ui.checkbox(&mut on, name);
    if r.changed() {
        if on {
            values.insert(key.into());
        } else {
            values.remove(key);
        }
    }
    r
}

fn toggle(ui: &mut Ui, title: &str, on: &mut bool) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    check(ui, area, title, on);
}
fn caption(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).font(medium(13.5)).color(BODY));
}
fn hint(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(normal(13.))
            .line_height(Some(18.))
            .color(MUTED),
    );
}
fn section(ui: &mut Ui, title: &str, desc: &str) {
    ui.add_space(11.);
    ui.separator();
    ui.add_space(8.);
    ui.label(RichText::new(title).font(bold(16.)).color(INK));
    hint(ui, desc);
    ui.add_space(4.);
}
