//! Shared geometry and controls for the two index directories.
use super::*;

pub(super) struct Directory {
    pub x: f32,
    pub y: f32,
    pub right: f32,
    pub bar: Rect,
    pub heading: Rect,
    pub body: Rect,
}

impl Directory {
    pub fn new(ui: &Ui, area: Rect, title: &str, summary: &str, actions: f32) -> Self {
        let w = (area.width() - if area.width() < 940. { 40. } else { 72. }).min(1440.);
        let x = area.center().x - w / 2.;
        let y = area.top();
        let right = x + w;
        label(ui, pos2(x, y + 35.), title, display(30.), INK);
        clipped(
            ui,
            pos2(x, y + 67.),
            w - actions - 18.,
            summary,
            normal(14.),
            MUTED,
        );
        let bar = rect(x, y + 92., w, 36.);
        let heading = rect(x, y + 144., w, 36.);
        let body = Rect::from_min_max(heading.left_bottom(), pos2(right, area.bottom()));
        ui.painter().rect_filled(heading, 6, RAIL);
        Self {
            x,
            y,
            right,
            bar,
            heading,
            body,
        }
    }
}

pub(super) fn tabs<'a>(
    ui: &mut Ui,
    bar: Rect,
    selected: &mut String,
    labels: impl IntoIterator<Item = (&'a str, String)>,
) {
    let mut left = bar.left();
    for (key, title) in labels {
        let width = ui
            .painter()
            .layout_no_wrap(title.clone(), medium(14.), INK)
            .size()
            .x
            + 24.;
        let area = rect(left, bar.top(), width, bar.height());
        let resp = button(ui, area, ("scope", key), &title);
        if resp.clicked() {
            *selected = key.into();
        }
        let active = selected == key;
        resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, &title));
        if active || resp.hovered() {
            ui.painter()
                .rect_filled(area, 7, if active { SELECTED } else { RAIL });
        }
        ui.painter().text(
            area.center(),
            Align2::CENTER_CENTER,
            title,
            medium(14.),
            if active { PINE } else { BODY },
        );
        left += width + 4.;
    }
}

pub(super) fn empty(ui: &Ui, r: Rect, message: &str) {
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        message,
        medium(16.),
        MUTED,
    );
    ui.interact(r, ui.id().with("empty"), Sense::hover())
        .widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, message));
}

/// Partial scans can yield useful numbers before the first complete read.
pub(super) fn count(n: usize, read: bool) -> String {
    if n > 0 || read {
        amount(n)
    } else {
        "—".into()
    }
}

#[test]
fn unknown_is_distinct_from_empty() {
    assert_eq!(count(0, false), "—");
    assert_eq!(count(0, true), "0");
    assert_eq!(count(17, false), "17");
}

/// Names sort alphabetically. Counts and timestamps put the largest value first.
pub(super) fn sort_label<T: Copy + Eq + std::hash::Hash>(
    ui: &mut Ui,
    at: Pos2,
    title: &str,
    order: &mut T,
    key: T,
    ascending: bool,
) {
    let width = ui
        .painter()
        .layout_no_wrap(title.into(), medium(13.), MUTED)
        .size()
        .x;
    let resp = button(
        ui,
        rect(at.x - 4., at.y - 16., width + 26., 32.),
        key,
        &format!("Sort by {title}"),
    );
    if resp.clicked() {
        *order = key;
    }
    let active = *order == key;
    resp.widget_info(|| {
        WidgetInfo::selected(WidgetType::Button, true, active, format!("Sort by {title}"))
    });
    let color = if active || resp.hovered() {
        PINE
    } else {
        MUTED
    };
    label(ui, at, title, medium(13.), color);
    if active || resp.hovered() {
        icon(
            ui,
            at + vec2(width + 11., 0.),
            if ascending {
                Icon::ArrowUp
            } else {
                Icon::ArrowDown
            },
            14.,
            color,
        );
    }
}
