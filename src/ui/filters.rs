use super::*;
use j1r::{catalog::CATALOG, roles};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Picker {
    Companies,
    Collections,
    Roles,
}

impl Picker {
    fn label(self) -> &'static str {
        match self {
            Self::Companies => "Companies",
            Self::Collections => "Collections",
            Self::Roles => "Roles",
        }
    }
    fn icon(self) -> Icon {
        match self {
            Self::Companies => Icon::Building2,
            Self::Collections => Icon::Layers,
            Self::Roles => Icon::BriefcaseBusiness,
        }
    }
    fn selected(self, c: &mut Criteria) -> &mut BTreeSet<String> {
        match self {
            Self::Companies => &mut c.companies,
            Self::Collections => &mut c.collections,
            Self::Roles => &mut c.roles,
        }
    }
}

impl Desktop {
    pub(super) fn filters(&mut self, ui: &mut Ui, r: Rect) {
        let quick = r.width() >= 1030.;
        let history = r.width() >= 920.;
        let compact = r.width() < 920.;
        let widths = if compact {
            [132., 132., 98.]
        } else {
            [144., 141., 119.]
        };
        let mid = r.center().y;
        let mut x = r.left() + 18.;
        if history {
            for (back, glyph, disabled, tip) in [
                (
                    true,
                    Icon::ChevronLeft,
                    self.back.is_empty(),
                    "Previous search",
                ),
                (
                    false,
                    Icon::ChevronRight,
                    self.forward.is_empty(),
                    "Next search",
                ),
            ] {
                let b = rect(x, mid - 16., 30., 32.);
                if disabled {
                    icon(ui, b.center(), glyph, 17., Color32::from_gray(182));
                } else if tool(ui, b, glyph, tip).clicked() {
                    self.history(back);
                }
                x += 30.;
            }
            x += 10.;
        }
        let controls = widths.iter().sum::<f32>()
            + 3. * 8.
            + if quick { 102. } else { 0. }
            + 132.
            + 8.
            + 34.
            + 38.;
        let search = rect(x, mid - 20., r.right() - 18. - controls - x - 16., 40.);
        let response = search_box(
            ui,
            search,
            "job-search",
            &mut self.criteria.title,
            "Search job titles",
            std::mem::take(&mut self.title_focus),
            true,
        );
        if response.lost_focus()
            && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.command)
            && self.criteria != self.requested
        {
            self.search(true);
        }
        x = search.right() + 16.;
        for (kind, width) in [Picker::Companies, Picker::Collections, Picker::Roles]
            .into_iter()
            .zip(widths)
        {
            self.picker(ui, rect(x, mid - 18., width, 36.), kind, compact);
            x += width + 8.;
        }
        if quick {
            let (name, w, on) = ("Remote", 94., &mut self.criteria.remote);
            let b = rect(x, mid - 18., w, 36.);
            let resp = button(ui, b, name, name);
            if resp.clicked() {
                *on = !*on;
            }
            resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *on, name));
            field(ui, b, *on, resp.hovered());
            box_mark(ui, pos2(x + 17., mid), *on);
            label(
                ui,
                pos2(x + 31., mid),
                name,
                medium(13.5),
                if *on { PINE } else { BODY },
            );
            x += w + 8.;
        }
        let options = rect(x, mid - 18., 132., 36.);
        self.options(ui, options, quick);
        if tool(
            ui,
            rect(options.right() + 46., mid - 17., 34., 34.),
            Icon::BookmarkPlus,
            "Save this search in Daily",
        )
        .clicked()
        {
            self.daily_draft(j1r::daily::Plan::from_filters(self.criteria.clone()), None);
        }
        if tool(
            ui,
            rect(options.right() + 8., mid - 17., 34., 34.),
            Icon::RotateCcw,
            "Reset filters to open US jobs from the past 7 days",
        )
        .clicked()
        {
            self.criteria = Criteria {
                title: self.criteria.title.clone(),
                ..recent_jobs()
            };
        }
        hline(ui, r.left(), r.bottom(), r.right());
    }

    fn options(&mut self, ui: &mut Ui, r: Rect, quick: bool) {
        let c = &self.criteria;
        let n = [!c.open, c.internship, !quick && c.remote]
            .into_iter()
            .filter(|v| *v)
            .count();
        let resp = chip(
            ui,
            r,
            "Filters",
            "Filters",
            Some(Icon::SlidersHorizontal),
            n,
        );
        Popup::from_toggle_button_response(&resp)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(266.)
            .show(|ui| {
                ui.set_width(266.);
                ui.spacing_mut().item_spacing.y = 2.;
                let c = &mut self.criteria;
                for (name, value) in [
                    ("Open jobs only", &mut c.open),
                    ("Remote", &mut c.remote),
                    ("Internships", &mut c.internship),
                ] {
                    let (row, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
                    if name == "Open jobs only" && self.hub.ranked {
                        label(
                            ui,
                            row.left_center(),
                            "Matches include open jobs only",
                            normal(14.),
                            MUTED,
                        );
                    } else {
                        check(ui, row, name, value);
                    }
                }
                ui.separator();
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 35.), Sense::hover());
                if action(
                    ui,
                    row,
                    "Restore US engineering filters",
                    Some(Icon::RotateCcw),
                    false,
                )
                .clicked()
                {
                    self.criteria = Criteria {
                        title: self.criteria.title.clone(),
                        days: Some(7),
                        ..Criteria::suggested()
                    };
                    ui.close();
                }
            });
    }

    fn picker(&mut self, ui: &mut Ui, r: Rect, kind: Picker, compact: bool) {
        let title = kind.label();
        let selected = kind.selected(&mut self.criteria);
        let name = if selected.len() == 1 {
            let id = selected.first().unwrap();
            match kind {
                Picker::Companies => self
                    .stats
                    .boards
                    .iter()
                    .find(|b| &b.id == id)
                    .map(|b| b.company.as_str()),
                Picker::Collections => CATALOG
                    .collections
                    .iter()
                    .find(|c| &c.id == id)
                    .map(|c| c.name.as_str()),
                Picker::Roles => Some(id.as_str()),
            }
            .unwrap_or(title)
        } else {
            title
        };
        let count = selected.len();
        let glyph = (!compact && count <= 1).then(|| kind.icon());
        let resp = chip(ui, r, title, name, glyph, count);
        let popup = Popup::from_toggle_button_response(&resp)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .gap(6.)
            .width(320.);
        if resp.clicked() {
            self.picker_query.clear();
        }
        popup.show(|ui| {
            ui.set_width(320.);
            ui.spacing_mut().item_spacing.y = 2.;
            let filter = &mut self.picker_query;
            let (top, _) = ui.allocate_exact_size(vec2(320., 36.), Sense::hover());
            search_box(
                ui,
                top,
                title,
                filter,
                &format!("Find {}", title.to_lowercase()),
                resp.clicked(),
                false,
            );
            let query = filter.trim().to_lowercase();
            let values: Vec<_> = match kind {
                Picker::Companies => self
                    .stats
                    .boards
                    .iter()
                    .map(|b| (b.id.as_str(), b.company.as_str()))
                    .collect(),
                Picker::Collections => CATALOG
                    .collections
                    .iter()
                    .map(|c| (c.id.as_str(), c.name.as_str()))
                    .collect(),
                Picker::Roles => roles::ROLES.iter().map(|&r| (r, r)).collect(),
            };
            let visible = values
                .into_iter()
                .filter(|(id, name)| {
                    query.is_empty()
                        || name.to_lowercase().contains(&query)
                        || id.to_lowercase().contains(&query)
                })
                .collect::<Vec<_>>();
            let (line, _) = ui.allocate_exact_size(vec2(320., 32.), Sense::hover());
            label(
                ui,
                line.left_center() + vec2(6., 0.),
                format!("{count} selected"),
                normal(13.),
                MUTED,
            );
            let clear = button(
                ui,
                rect(line.right() - 58., line.top(), 58., 32.),
                "clear-menu",
                "Clear selection",
            );
            right(
                ui,
                line.right_center() - vec2(6., 0.),
                "Clear",
                medium(13.),
                PINE,
            );
            if clear.clicked() {
                selected.clear();
            }
            if visible.is_empty() {
                ui.label("No matches");
            }
            ScrollArea::vertical()
                .id_salt((kind, &query))
                .max_height(285.)
                .show_rows(ui, 34., visible.len(), |ui, range| {
                    for idx in range {
                        let (key, name) = visible[idx];
                        let (row, _) = ui.allocate_exact_size(vec2(314., 34.), Sense::hover());
                        let response = button(ui, row, key, name);
                        if response.clicked() && !selected.remove(key) {
                            selected.insert(key.into());
                        }
                        if response.hovered() {
                            ui.painter().rect_filled(row, 5, HOVER);
                        }
                        let checked = selected.contains(key);
                        response.widget_info(|| {
                            WidgetInfo::selected(WidgetType::Checkbox, true, checked, name)
                        });
                        box_mark(ui, row.left_center() + vec2(13., 0.), checked);
                        let indent = if kind == Picker::Companies {
                            self.logos.paint(
                                ui,
                                rect(row.left() + 29., row.top() + 5., 24., 24.),
                                key,
                                name,
                            );
                            60.
                        } else {
                            30.
                        };
                        clipped(
                            ui,
                            row.left_center() + vec2(indent, 0.),
                            row.width() - indent - 6.,
                            name,
                            normal(14.),
                            if checked { PINE } else { INK },
                        );
                        response.on_hover_text(if kind == Picker::Companies { key } else { name });
                    }
                });
        });
    }
}

fn field(ui: &Ui, r: Rect, on: bool, hover: bool) {
    let fill = match (on, hover) {
        (true, true) => ACCENT,
        (true, false) => SELECTED,
        (false, true) => RAIL,
        _ => WHITE,
    };
    ui.painter().rect_filled(r, 7, fill);
    border(ui, r, 7, if on { EDGE } else { LINE });
}

fn chip(ui: &mut Ui, r: Rect, id: &str, name: &str, glyph: Option<Icon>, count: usize) -> Response {
    let resp = button(ui, r, id, &format!("{id} · {count} selected · {name}"));
    let ink = if count > 0 { PINE } else { BODY };
    field(ui, r, count > 0, resp.hovered());
    let mut start = r.left() + 10.;
    if let Some(g) = glyph {
        icon(ui, pos2(start + 7., r.center().y), g, 15., ink);
        start += 22.;
    }
    let mut end = r.right() - 24.;
    if count > 1 || id == "Filters" && count == 1 {
        let width = if count >= 1000 {
            38.
        } else if count >= 100 {
            30.
        } else {
            24.
        };
        let badge = rect(end - width, r.center().y - 10., width, 20.);
        ui.painter().rect_filled(badge, 5, ACCENT);
        ui.painter().text(
            badge.center(),
            Align2::CENTER_CENTER,
            count,
            medium(12.),
            PINE,
        );
        end -= width + 3.;
    }
    clipped(
        ui,
        pos2(start, r.center().y),
        end - start,
        name,
        medium(13.5),
        ink,
    );
    icon(
        ui,
        r.right_center() - vec2(13., 0.),
        Icon::ChevronDown,
        14.,
        ink,
    );
    resp.on_hover_text(if name == id {
        id.to_owned()
    } else {
        format!("{id} · {name}")
    })
}
