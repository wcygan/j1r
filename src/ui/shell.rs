use super::*;

pub(super) const HEADER: f32 = 58.;

impl Desktop {
    pub(super) fn header(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, FOREST);
        let y = r.center().y;
        let mut x = r.left() + 20.;
        self.logos
            .paint(ui, rect(x - 5., y - 21., 42., 42.), "brand", "Job Index");
        if r.width() >= 914. {
            label(ui, pos2(x + 43., y), "Job Index", bold(20.), WHITE);
            x += 161.;
        } else {
            x += 48.;
        }
        let compact = r.width() < 1025.;
        for (i, (tab, title, glyph, width)) in [
            (Tab::Search, "Jobs", Icon::BriefcaseBusiness, 88.),
            (Tab::Collections, "Collections", Icon::Layers, 133.),
            (Tab::Sources, "Sources", Icon::Database, 112.),
            (Tab::Profile, "Profile", Icon::UserRound, 104.),
            (Tab::Daily, "Daily", Icon::Sun, 96.),
        ]
        .into_iter()
        .enumerate()
        {
            let w = if compact { width - 22. } else { width };
            let area = rect(x, r.top(), w, r.height());
            let on = self.tab == tab;
            let resp = button(ui, area, tab, title);
            let color = if on || resp.hovered() { WHITE } else { WASH };
            let start = x + 14.;
            if !compact {
                icon(ui, pos2(start + 7., y), glyph, 16., color);
            }
            label(
                ui,
                pos2(start + if compact { 0. } else { 24. }, y),
                title,
                medium(15.),
                color,
            );
            if on || resp.hovered() {
                ui.painter().rect_filled(
                    rect(x + 9., r.bottom() - 3., w - 18., 3.),
                    1,
                    if on { MINT } else { WASH },
                );
            }
            if resp.clicked() {
                self.change_tab(tab);
            }
            if tab == Tab::Daily && self.daily.inbox.unread() > 0 {
                ui.painter()
                    .circle_filled(pos2(area.right() - 7., y - 7.), 4., MINT);
                resp.on_hover_text(format!(
                    "{} unread shortlists   ⌘5",
                    self.daily.inbox.unread()
                ));
            } else {
                resp.on_hover_text(format!("{title}   ⌘{}", i + 1));
            }
            x += w + 6.;
        }
        let compact_agent = r.width() < 845.;
        let width = if compact_agent { 38. } else { 107. };
        let b = rect(x + 4., y - 17., width, 34.);
        let resp = button(ui, b, "agent-panel", "Agent");
        if resp.clicked() {
            self.toggle_agent();
        }
        let on = self.agent.open;
        ui.painter().rect_filled(
            b,
            8,
            if on {
                MINT
            } else {
                Color32::from_white_alpha(if resp.hovered() { 51 } else { 24 })
            },
        );
        let color = if on { FOREST } else { WHITE };
        icon(
            ui,
            pos2(b.left() + 19., y),
            Icon::MessageSquareText,
            17.,
            color,
        );
        if !compact_agent {
            label(ui, pos2(b.left() + 35., y), "Agent", medium(14.5), color);
            right(
                ui,
                pos2(b.right() - 7., y),
                "⌘J",
                normal(11.),
                if on { FOREST } else { WASH },
            );
        }
        if !on && self.agent.unread {
            ui.painter()
                .circle_filled(b.right_top() - vec2(3., -3.), 4., MINT);
        }
        resp.on_hover_text("Toggle job search agent   ⌘J");
        self.index_status(ui, r);
    }

    fn index_status(&mut self, ui: &mut Ui, r: Rect) {
        let auto = self.automatic();
        let online = self.indexer.is_some();
        let y = r.center().y;
        let edge = r.right() - 20.;
        let mode = if !online {
            "Offline"
        } else if auto {
            "Auto index"
        } else {
            "Paused"
        };
        let start = edge - if online { 144. } else { 73. };
        let link = rect(start - 205., y - 16., 190., 32.);
        if r.width() >= 1234. {
            let coverage = &self.stats.boards;
            let open = coverage.iter().map(|b| b.listed).sum();
            let issues = coverage.iter().filter(|b| b.error.is_some()).count();
            let title = if issues > 0 {
                format!("{} US jobs · {issues} issues", amount(open))
            } else {
                format!("{} open US jobs", amount(open))
            };
            let resp = button(ui, link, "coverage", &title);
            right(
                ui,
                link.right_center(),
                title,
                normal(14.),
                if resp.hovered() { WHITE } else { WASH },
            );
            if resp.clicked() {
                self.change_tab(Tab::Sources);
            }
            resp.on_hover_text("All open US jobs across indexed sources");
            ui.painter().vline(
                start,
                y - 9. ..=y + 9.,
                Stroke::new(1_f32, Color32::from_white_alpha(65)),
            );
        }
        ui.painter()
            .circle_filled(pos2(start + 20., y), 4., if auto { MINT } else { WASH });
        label(ui, pos2(start + 32., y), mode, medium(14.), WHITE);
        if let Some(index) = &self.indexer {
            let tip = if auto {
                "Pause automatic indexing"
            } else {
                "Resume automatic indexing"
            };
            let area = rect(edge - 30., y - 15., 30., 30.);
            let resp = button(ui, area, "automatic", tip);
            ui.painter().rect_filled(
                area,
                6,
                Color32::from_white_alpha(if resp.hovered() { 50 } else { 23 }),
            );
            icon(
                ui,
                area.center(),
                if auto { Icon::Pause } else { Icon::Play },
                15.,
                WHITE,
            );
            if resp.on_hover_text(tip).clicked() {
                index.set_automatic(!auto);
                self.send(Request::Preference(
                    "automatic".into(),
                    if auto { "off" } else { "on" }.into(),
                ));
                self.toast(
                    if auto {
                        "Automatic indexing paused. Active pages can finish."
                    } else {
                        "Automatic indexing resumed"
                    },
                    false,
                );
            }
        }
    }
}
