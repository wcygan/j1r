use super::{
    directory::{self, Directory},
    *,
};
use j1r::{
    catalog::{ADDABLE, display_name, validate_custom},
    model::Event,
    store::Board,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
enum Order {
    #[default]
    Company,
    Open,
    Last,
}

#[derive(Default)]
pub(super) struct SourcesView {
    order: Order,
    filter: String,
    provider: String,
    state: String,
    pub(super) form: bool,
    company: String,
    board: String,
    ats: usize,
}

fn issue(b: &Board, now: i64) -> bool {
    b.error.is_some() || b.blocked_until > now
}

impl SourcesView {
    fn controls(&mut self, ui: &mut Ui, bar: Rect, boards: &[Board], focus: bool, now: i64) {
        let width = (bar.width() - 523.).min(430.);
        let search = rect(bar.left(), bar.top(), width, bar.height());
        search_box(
            ui,
            search,
            "board-search",
            &mut self.filter,
            "Find a company or board",
            focus,
            false,
        );
        let selector = rect(search.right() + 10., bar.top(), 153., bar.height());
        self.provider_menu(ui, selector, boards);
        let issues = boards.iter().filter(|b| issue(b, now)).count();
        let tabs = Rect::from_min_max(pos2(bar.right() - 340., bar.top()), bar.right_bottom());
        directory::tabs(
            ui,
            tabs,
            &mut self.state,
            [
                ("", format!("All {}", amount(boards.len()))),
                ("active", "In progress".into()),
                ("issues", format!("Issues {issues}")),
                ("paused", "Paused".into()),
            ],
        );
    }

    fn provider_menu(&mut self, ui: &mut Ui, selector: Rect, boards: &[Board]) {
        let resp = button(ui, selector, "providers", "Filter by provider");
        if resp.hovered() {
            ui.painter().rect_filled(selector, 7, RAIL);
        }
        border(ui, selector, 7, LINE);
        label(
            ui,
            selector.left_center() + vec2(13., 0.),
            if self.provider.is_empty() {
                "All providers"
            } else {
                display_name(&self.provider)
            },
            medium(14.),
            BODY,
        );
        icon(
            ui,
            selector.right_center() - vec2(15., 0.),
            Icon::ChevronDown,
            15.,
            MUTED,
        );
        Popup::from_toggle_button_response(&resp)
            .width(170.)
            .show(|ui| {
                ui.set_width(166.);
                if ui
                    .selectable_label(self.provider.is_empty(), "All providers")
                    .clicked()
                {
                    self.provider.clear();
                }
                let providers = boards
                    .iter()
                    .map(|b| b.provider.as_str())
                    .collect::<BTreeSet<_>>();
                for p in providers {
                    if ui
                        .selectable_label(self.provider == p, display_name(p))
                        .clicked()
                    {
                        self.provider = p.to_string();
                    }
                }
            });
    }

    fn matches(&self, b: &Board, query: &str, now: i64) -> bool {
        (self.provider.is_empty() || b.provider == self.provider)
            && (query.is_empty()
                || b.company.to_lowercase().contains(query)
                || b.id.to_lowercase().contains(query))
            && match self.state.as_str() {
                "active" => b.reading(now) || b.pages > 0 || b.requested,
                "issues" => issue(b, now),
                "paused" => !b.enabled,
                _ => true,
            }
    }
}

struct Columns {
    company: f32,
    provider: Option<f32>,
    status: f32,
    open: f32,
    last: f32,
    next: f32,
    actions: Option<f32>,
}

impl Columns {
    fn new(area: Rect, online: bool) -> Self {
        let end = area.right() - if online { 142. } else { 4. };
        let company = area.left() + 12.;
        let room = end - company;
        let spacing = (room * 0.12).clamp(83., 128.);
        let next = end - spacing;
        let last = next - spacing;
        let open = last - 25.;
        let status = open - (room * 0.24).clamp(191., 287.);
        let provider = (room >= 810.).then_some(status - 152.);
        Self {
            company,
            provider,
            status,
            open,
            last,
            next,
            actions: online.then_some(end),
        }
    }
    fn headings(&self, ui: &mut Ui, y: f32, order: &mut Order) {
        for (title, x) in [
            ("Provider", self.provider),
            ("Status", Some(self.status)),
            ("Next read", Some(self.next)),
        ] {
            if let Some(x) = x {
                label(ui, pos2(x, y), title, medium(13.), MUTED);
            }
        }
        for (key, title, x) in [
            (Order::Company, "Company", self.company),
            (Order::Open, "US jobs", self.open - 81.),
            (Order::Last, "Last read", self.last),
        ] {
            directory::sort_label(ui, pos2(x, y), title, order, key, key == Order::Company);
        }
    }
    fn row(&self, ui: &mut Ui, area: Rect, b: &Board, logos: &mut Logos, now: i64) -> bool {
        let y = area.center().y;
        let provider = display_name(&b.provider);
        let next = due(b, now);
        let last = b.last_ok.map_or_else(|| "Never".into(), timestamp);
        let count = directory::count(b.listed, b.last_ok.is_some());
        let info = status_info(b, now);
        let mut name = format!(
            "{} · {provider} · {count} open US jobs · {}",
            b.company,
            b.status(now)
        );
        if !info.is_empty() {
            name.push_str(" · ");
            name.push_str(&info);
        }
        let link = rect(
            area.left(),
            area.top() + 2.,
            self.actions.unwrap_or(area.right()) - area.left(),
            area.height() - 4.,
        );
        let btn = button(ui, link, ("search", &b.id), &name);
        if btn.hovered() {
            ui.painter().rect_filled(link, 7, RAIL);
        }
        let clicked = btn.clicked();
        btn.on_hover_text(
            format!(
                "Search US jobs with current filters · {}\nLast read {last} · Next read {next}\n{info}",
                b.id
            )
            .trim_end(),
        );
        logos.paint(ui, rect(self.company, y - 17., 34., 34.), &b.id, &b.company);
        let text = self.company + 45.;
        let width = self.provider.unwrap_or(self.status) - text - 12.;
        clipped(
            ui,
            pos2(text, y - if self.provider.is_some() { 0. } else { 9. }),
            width,
            &b.company,
            bold(15.),
            INK,
        );
        if let Some(x) = self.provider {
            clipped(ui, pos2(x, y), 134., provider, normal(14.), BODY);
        } else {
            clipped(ui, pos2(text, y + 11.), width, provider, normal(13.), MUTED);
        }
        let color = if !b.enabled {
            MUTED
        } else if issue(b, now) {
            AMBER
        } else if b.reading(now) || b.requested || b.pages > 0 {
            PINE
        } else if b.last_ok.is_some() {
            GREEN
        } else {
            PALE
        };
        let baseline = y - if info.is_empty() { 0. } else { 10. };
        ui.painter()
            .circle_filled(pos2(self.status + 4., baseline), 3.5, color);
        label(
            ui,
            pos2(self.status + 16., baseline),
            b.status(now),
            medium(13.5),
            color,
        );
        if !info.is_empty() {
            clipped(
                ui,
                pos2(self.status, y + 11.),
                self.open - self.status - 63.,
                &info,
                normal(12.),
                MUTED,
            );
        }
        right(ui, pos2(self.open, y), count, mono(14.), INK);
        let elapsed = b.last_ok.map_or_else(
            || "Never".to_owned(),
            |t| match age(t, now).as_str() {
                "now" => "Just now".into(),
                s => format!("{s} ago"),
            },
        );
        label(ui, pos2(self.last, y), elapsed, normal(14.), MUTED);
        label(ui, pos2(self.next, y), next, normal(14.), MUTED);
        hline(ui, area.left() + 8., area.bottom() - 0.5, area.right() - 8.);
        clicked
    }
}

fn status_info(b: &Board, now: i64) -> String {
    if let Some(error) = &b.error {
        return error.clone();
    }
    if b.blocked_until > now {
        return format!("Provider paused until {}", timestamp(b.blocked_until));
    }
    if b.pages > 0 {
        return match b.expected {
            Some(n) => format!("{} of {} jobs", amount(b.seen), amount(n)),
            None => format!("{} jobs · {} pages", amount(b.seen), b.pages),
        };
    }
    if b.id == "meta:meta" && !b.enabled {
        return "Permission required".into();
    }
    String::new()
}

fn board_actions(ui: &mut Ui, b: &Board, now: i64) -> Option<Event> {
    let r = ui.max_rect();
    if !b.enabled {
        return action(
            ui,
            rect(r.left(), r.top(), 100., 30.),
            "Enable",
            Some(Icon::Play),
            false,
        )
        .clicked()
        .then_some(Event::Enable);
    }
    if b.reading(now) || b.requested {
        label(
            ui,
            r.left_center() + vec2(8., 0.),
            if b.reading(now) {
                "Reading…"
            } else {
                "Queued"
            },
            medium(13.),
            PINE,
        );
    } else if action(
        ui,
        rect(r.left(), r.top(), 86., 30.),
        "Scan now",
        None,
        false,
    )
    .clicked()
    {
        return Some(Event::Request);
    }
    tool(
        ui,
        rect(r.left() + 90., r.top(), 32., 30.),
        Icon::Pause,
        "Pause this board",
    )
    .clicked()
    .then_some(Event::Disable)
}

impl Desktop {
    pub(super) fn sources(&mut self, ui: &mut Ui, r: Rect) {
        let now = now();
        let boards = &self.stats.boards;
        let read = boards.iter().filter(|b| b.last_ok.is_some()).count();
        let mode = if self.indexer.is_none() {
            "Offline".into()
        } else if !self.automatic() {
            "Automatic indexing paused".into()
        } else if let Some(b) = boards
            .iter()
            .filter(|b| b.enabled && !b.reading(now))
            .min_by_key(|b| b.due)
        {
            format!("Next up   {}   ·   {}", b.company, due(b, now))
        } else {
            "No scheduled boards".into()
        };
        let summary = format!(
            "{} of {} boards read    ·    {mode}",
            amount(read),
            amount(boards.len())
        );
        let d = Directory::new(ui, r, "Sources", &summary, 184.);
        let refresh = tool(
            ui,
            rect(d.right - 173., d.y + 29., 34., 34.),
            Icon::RefreshCw,
            "Refresh status",
        )
        .clicked();
        if action(
            ui,
            rect(d.right - 126., d.y + 27., 126., 38.),
            "Add board",
            Some(Icon::Plus),
            true,
        )
        .clicked()
        {
            self.sources.form = true;
        }
        let filters = &mut self.sources;
        filters.controls(
            ui,
            d.bar,
            boards,
            std::mem::take(&mut self.title_focus),
            now,
        );
        let query = filters.filter.trim().to_lowercase();
        let mut rows: Vec<_> = boards
            .iter()
            .filter(|b| filters.matches(b, &query, now))
            .collect();
        let columns = Columns::new(d.body, self.indexer.is_some());
        columns.headings(ui, d.heading.center().y, &mut filters.order);
        match filters.order {
            Order::Company => (), // Store returns company names in alphabetical order.
            Order::Open => rows.sort_by_key(|b| std::cmp::Reverse((b.listed, b.last_ok.is_some()))),
            Order::Last => rows.sort_by_key(|b| std::cmp::Reverse(b.last_ok)),
        }
        if rows.is_empty() {
            directory::empty(
                ui,
                d.body,
                if query.is_empty() && filters.state == "issues" {
                    "No board errors in this view"
                } else {
                    "No boards match these filters"
                },
            );
        }
        let mut run = None;
        let mut jump = None;
        let mut body = region(ui, "source-table", d.body);
        body.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical()
            .id_salt((&filters.state, &filters.provider, &query, filters.order))
            .auto_shrink([false, false])
            .show_rows(&mut body, 62., rows.len(), |ui, range| {
                for i in range {
                    let b = rows[i];
                    let (area, _) =
                        ui.allocate_exact_size(vec2(d.body.width(), 62.), Sense::hover());
                    if columns.row(ui, area, b, &mut self.logos, now) {
                        jump = Some(b.id.clone());
                    }
                    if let Some(x) = columns.actions {
                        let mut controls =
                            region(ui, &b.id, rect(x, area.center().y - 15., 123., 30.));
                        if let Some(event) = board_actions(&mut controls, b, now) {
                            run = Some((b.id.clone(), event));
                        }
                    }
                }
            });
        if refresh {
            self.stats();
        }
        if let Some((id, event)) = run {
            self.send(Request::Source(id, event));
        }
        if let Some(id) = jump {
            self.view_jobs(Criteria {
                companies: [id].into(),
                ..Default::default()
            });
        }
    }
    pub(super) fn add_source(&mut self, ctx: &Context) {
        let mut add = false;
        let mut cancel = false;
        let form = &mut self.sources;
        let result = Modal::new(Id::new("add-board"))
            .frame(
                Frame::window(&ctx.style())
                    .inner_margin(24)
                    .corner_radius(12),
            )
            .show(ctx, |ui| {
                ui.set_width(396.);
                ui.label(RichText::new("Add a job board").font(display(26.)));
                ui.add_space(10.);
                ui.label("Company");
                ui.add(
                    TextEdit::singleline(&mut form.company)
                        .hint_text("Company name")
                        .desired_width(380.)
                        .margin(Margin::symmetric(9, 8)),
                );
                ui.add_space(5.);
                ui.label("Provider");
                ComboBox::from_id_salt("ats")
                    .width(390.)
                    .selected_text(display_name(ADDABLE[form.ats]))
                    .show_ui(ui, |ui| {
                        for (i, p) in ADDABLE.iter().enumerate() {
                            ui.selectable_value(&mut form.ats, i, display_name(p));
                        }
                    });
                ui.add_space(5.);
                ui.label("Board slug");
                ui.add(
                    TextEdit::singleline(&mut form.board)
                        .hint_text("e.g. linear")
                        .desired_width(380.)
                        .margin(Margin::symmetric(9, 8)),
                );
                let id = format!("{}:{}", ADDABLE[form.ats], form.board.trim());
                let validation = validate_custom(&id, form.company.trim());
                let exists = self
                    .stats
                    .boards
                    .iter()
                    .any(|s| s.id.eq_ignore_ascii_case(&id));
                if exists {
                    ui.colored_label(AMBER, "This board is already tracked.");
                } else if let Err(error) = &validation {
                    ui.label(
                        RichText::new(error.to_string())
                            .font(normal(13.))
                            .color(MUTED),
                    );
                } else {
                    ui.label(RichText::new(&id).font(mono(13.)).color(MUTED));
                }
                ui.add_space(14.);
                let (foot, _) = ui.allocate_exact_size(vec2(396., 36.), Sense::hover());
                cancel = action(
                    ui,
                    rect(foot.right() - 215., foot.top(), 88., 36.),
                    "Cancel",
                    None,
                    false,
                )
                .clicked();
                ui.add_enabled_ui(!exists && validation.is_ok(), |ui| {
                    add = action(
                        ui,
                        rect(foot.right() - 116., foot.top(), 116., 36.),
                        "Add board",
                        Some(Icon::Plus),
                        true,
                    )
                    .clicked();
                });
            });
        if result.should_close() || cancel {
            form.form = false;
        }
        if add {
            let id = format!("{}:{}", ADDABLE[form.ats], form.board.trim());
            let name = form.company.trim().to_string();
            self.sources = SourcesView {
                filter: name.clone(),
                ..Default::default()
            };
            self.send(Request::Add(id, name));
        }
    }
}

fn due(b: &Board, now: i64) -> String {
    if !b.enabled {
        "—".into()
    } else if b.reading(now) {
        "Reading".into()
    } else if b.due <= now {
        "Due now".into()
    } else if b.due - now < 60_000 {
        format!("in {}s", 1 + (b.due - now) / 1000)
    } else {
        format!("in {}", age(b.due, now))
    }
}
