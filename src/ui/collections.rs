use super::{
    directory::{self, Directory},
    *,
};
use j1r::catalog::{BY_ID, CATALOG, Collection, Source};
use std::{cmp::Reverse, collections::HashMap};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Order {
    Name,
    #[default]
    Open,
    Week,
}

#[derive(Default)]
pub(super) struct CollectionsView {
    query: String,
    group: String,
    order: Order,
}

pub(super) struct Row {
    collection: &'static Collection,
    members: Vec<&'static Source>,
    read: usize,
    listed: usize,
    week: Option<usize>,
}

// Compute membership, coverage and logo order once per database snapshot
// on the backend thread. Scrolling only visits visible rows.
pub(super) fn summarize(stats: &Stats) -> Vec<Row> {
    let boards: HashMap<_, _> = stats.boards.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut rows = Vec::new();
    for c in &CATALOG.collections {
        let mut members: Vec<_> = c
            .members
            .iter()
            .filter_map(|id| boards.get(id.as_str()).copied())
            .collect();
        members.sort_by_key(|b| Reverse(b.listed));
        let read = members.iter().filter(|b| b.last_ok.is_some()).count();
        let listed = members.iter().map(|b| b.listed).sum();
        let week = stats
            .weekly
            .as_ref()
            .map(|map| members.iter().filter_map(|b| map.get(&b.id)).sum());
        rows.push(Row {
            collection: c,
            members: members.iter().map(|b| BY_ID[b.id.as_str()]).collect(),
            listed,
            read,
            week,
        });
    }
    rows
}

impl CollectionsView {
    fn rows<'a>(&self, stats: &'a Stats) -> Vec<&'a Row> {
        let query = self.query.trim().to_lowercase();
        let mut rows = Vec::new();
        for row in &stats.collections {
            let c = row.collection;
            if !self.group.is_empty() && self.group != c.group {
                continue;
            }
            if !query.is_empty()
                && !c.name.to_lowercase().contains(&query)
                && !c.description.to_lowercase().contains(&query)
                && !c
                    .members
                    .iter()
                    .any(|id| BY_ID[id.as_str()].name.to_lowercase().contains(&query))
            {
                continue;
            }
            rows.push(row);
        }
        match self.order {
            Order::Name => rows.sort_by_key(|r| r.collection.name.to_lowercase()),
            Order::Open => rows.sort_by_key(|r| Reverse((r.listed, r.read))),
            Order::Week => rows.sort_by_key(|r| Reverse((r.week, r.listed))),
        }
        rows
    }
}

impl Desktop {
    pub(super) fn collections(&mut self, ui: &mut Ui, r: Rect) {
        let v = &mut self.collections;
        let d = Directory::new(
            ui,
            r,
            "Collections",
            "Open US jobs by employer group. Select a group to use your current filters.",
            320.,
        );
        search_box(
            ui,
            rect(d.right - 316., d.y + 26., 316., 40.),
            "collection-search",
            &mut v.query,
            "Find collections or companies",
            std::mem::take(&mut self.title_focus),
            false,
        );
        let groups = [
            "",
            "AI",
            "Company stage",
            "Finance",
            "Software",
            "Industries",
        ];
        directory::tabs(
            ui,
            d.bar,
            &mut v.group,
            groups.map(|g| {
                (
                    g,
                    if g.is_empty() {
                        format!("All {}", CATALOG.collections.len())
                    } else {
                        g.into()
                    },
                )
            }),
        );
        let columns = Columns::new(&d);
        let Columns {
            read_x,
            open_x,
            week_x,
            ..
        } = columns;
        let heading = d.heading.center().y;
        label(
            ui,
            pos2(read_x - 77., heading),
            "Boards read",
            medium(13.),
            MUTED,
        );
        for (key, title, x) in [
            (Order::Name, "Collection", d.x + 14.),
            (Order::Open, "US jobs", open_x - 84.),
            (Order::Week, "Past 7 days", week_x - 98.),
        ] {
            directory::sort_label(
                ui,
                pos2(x, heading),
                title,
                &mut v.order,
                key,
                key == Order::Name,
            );
        }
        let rows = v.rows(&self.stats);
        let peak = rows
            .iter()
            .filter_map(|row| row.week)
            .max()
            .unwrap_or(1)
            .max(1);
        if rows.is_empty() {
            directory::empty(ui, d.body, "No matching collections");
        }
        let mut picked = None;
        let mut body = region(ui, "collections", d.body);
        body.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical()
            .id_salt((&v.group, &v.query, v.order))
            .auto_shrink([false, false])
            .show_rows(&mut body, 76., rows.len(), |ui, range| {
                for i in range {
                    let row = rows[i];
                    let (a, _) = ui.allocate_exact_size(vec2(d.body.width(), 76.), Sense::hover());
                    if columns.row(ui, &d, a, row, &mut self.logos, peak) {
                        picked = Some(row.collection.id.clone());
                    }
                }
            });
        if let Some(id) = picked {
            self.view_jobs(Criteria {
                collections: [id].into(),
                ..Default::default()
            });
        }
    }
}

struct Columns {
    wide: bool,
    read_x: f32,
    open_x: f32,
    week_x: f32,
}

impl Columns {
    fn new(d: &Directory) -> Self {
        let wide = d.body.width() >= 960.;
        let week_x = d.right - 48.;
        let open_x = week_x - if wide { 234. } else { 147. };
        let read_x = open_x - 122.;

        Self {
            wide,
            read_x,
            open_x,
            week_x,
        }
    }

    fn row(
        &self,
        ui: &mut Ui,
        d: &Directory,
        a: Rect,
        row: &Row,
        textures: &mut Logos,
        peak: usize,
    ) -> bool {
        let Self {
            wide,
            read_x,
            open_x,
            week_x,
        } = *self;
        let c = row.collection;
        let y = a.center().y;
        let coverage = format!("{} / {}", row.read, c.members.len());
        let available = row.read > 0 || row.listed > 0;
        let open = directory::count(row.listed, row.read > 0);
        let week = match row.week {
            Some(n) if available => amount(n),
            _ => "—".into(),
        };
        let resp = button(
            ui,
            a,
            &c.id,
            &format!(
                "{} · {coverage} boards read · {open} open US jobs · {week} posted in the past seven days",
                c.name
            ),
        );
        if resp.hovered() {
            ui.painter().rect_filled(a, 8, RAIL);
        }
        let clicked = resp.clicked();
        let logos = if wide { 3 } else { 1 };
        for (i, b) in row.members.iter().take(logos).enumerate() {
            textures.paint(
                ui,
                rect(d.x + 12. + 24. * i as f32, y - 18., 36., 36.),
                &b.id,
                &b.name,
            );
        }
        let x = d.x + if wide { 111. } else { 61. };
        let width = read_x - 107. - x;
        clipped(ui, pos2(x, y - 11.), width, &c.name, bold(16.), INK);
        clipped(
            ui,
            pos2(x, y + 12.),
            width,
            &c.description,
            normal(13.5),
            MUTED,
        );
        right(ui, pos2(read_x, y), coverage, mono(13.), MUTED);
        right(ui, pos2(open_x, y), open, medium(16.), INK);
        if wide
            && available
            && let Some(n) = row.week
        {
            let track = rect(open_x + 39., y - 3., 110., 6.);
            ui.painter().rect_filled(track, 3, HOVER);
            if n > 0 {
                ui.painter().rect_filled(
                    rect(
                        track.left(),
                        track.top(),
                        (110. * n as f32 / peak as f32).max(2.),
                        6.,
                    ),
                    3,
                    GREEN,
                );
            }
        }
        right(ui, pos2(week_x, y), week, mono(14.), PINE);
        icon(ui, pos2(d.right - 19., y), Icon::ChevronRight, 16., MUTED);
        hline(ui, d.x + 8., a.bottom() - 0.5, d.right - 8.);
        resp.on_hover_ui(|ui| {
            ui.label(&c.description);
            ui.label(
                row.members
                    .iter()
                    .take(10)
                    .map(|b| b.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            if !available {
                ui.label("No boards in this collection have finished indexing.");
            }
        });

        clicked
    }
}
