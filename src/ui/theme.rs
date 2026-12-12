use eframe::egui::{self, *};
use lucide_icons::{Icon, LUCIDE_FONT_BYTES};
use std::collections::HashMap;

pub const INK: Color32 = Color32::from_rgb(24, 40, 35);
pub const BODY: Color32 = Color32::from_rgb(55, 68, 64);
pub const MUTED: Color32 = Color32::from_rgb(92, 108, 101);
pub const PALE: Color32 = Color32::from_rgb(112, 128, 121);
pub const LINE: Color32 = Color32::from_rgb(219, 226, 221);
pub const RAIL: Color32 = Color32::from_rgb(246, 248, 245);
pub const HOVER: Color32 = Color32::from_rgb(234, 239, 235);
pub const PINE: Color32 = Color32::from_rgb(12, 99, 75);
pub const ACCENT: Color32 = Color32::from_rgb(213, 240, 226);
pub const SELECTED: Color32 = Color32::from_rgb(226, 244, 234);
pub const EDGE: Color32 = Color32::from_rgb(167, 212, 190);
pub const FOREST: Color32 = Color32::from_rgb(18, 60, 52);
pub const MINT: Color32 = Color32::from_rgb(108, 224, 177);
pub const WASH: Color32 = Color32::from_rgb(189, 213, 203);
pub const WHITE: Color32 = Color32::WHITE;
pub const GREEN: Color32 = Color32::from_rgb(20, 126, 83);
pub const AMBER: Color32 = Color32::from_rgb(156, 88, 10);
pub const RED: Color32 = Color32::from_rgb(180, 51, 44);

pub fn setup(ctx: &Context) {
    let mut defs = FontDefinitions::default();
    let base = FontFamily::Proportional;
    let mut fallbacks = defs.families[&base].clone();
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/Supplemental/Arial Unicode.ttf") {
        defs.font_data
            .insert("unicode".into(), FontData::from_owned(bytes).into());
        fallbacks.push("unicode".into());
    }
    let mut serif = fallbacks.clone();
    for path in [
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "C:/Windows/Fonts/georgia.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data
                .insert("editorial".into(), FontData::from_owned(bytes).into());
            serif.insert(0, "editorial".into());
            break;
        }
    }
    defs.families
        .insert(FontFamily::Name("editorial".into()), serif);
    for (name, index, family) in [
        ("regular", 0, base.clone()),
        ("medium", 10, FontFamily::Name("medium".into())),
        ("bold", 1, FontFamily::Name("bold".into())),
    ] {
        let mut list = fallbacks.clone();
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/HelveticaNeue.ttc") {
            let mut data = FontData::from_owned(bytes);
            data.index = index;
            defs.font_data.insert(name.into(), data.into());
            list.insert(0, name.into());
        } else if let Ok(bytes) = std::fs::read(if index == 0 {
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
        } else {
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"
        }) {
            defs.font_data
                .insert(name.into(), FontData::from_owned(bytes).into());
            list.insert(0, name.into());
        }
        defs.families.insert(family, list);
    }
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/Menlo.ttc") {
        defs.font_data
            .insert("menlo".into(), FontData::from_owned(bytes).into());
        defs.families
            .get_mut(&FontFamily::Monospace)
            .unwrap()
            .insert(0, "menlo".into());
    }
    defs.font_data.insert(
        "lucide".into(),
        FontData::from_static(LUCIDE_FONT_BYTES).into(),
    );
    defs.families
        .insert(FontFamily::Name("icons".into()), vec!["lucide".into()]);
    ctx.set_fonts(defs);
    ctx.set_theme(ThemePreference::Light);
    let mut style = Style {
        visuals: Visuals::light(),
        ..Default::default()
    };
    style.text_styles.insert(TextStyle::Body, normal(15.));
    style.text_styles.insert(TextStyle::Button, medium(14.));
    style.text_styles.insert(TextStyle::Heading, bold(25.));
    style.visuals.override_text_color = Some(INK);
    style.visuals.hyperlink_color = PINE;
    style.visuals.panel_fill = WHITE;
    style.visuals.window_fill = WHITE;
    style.visuals.window_stroke = Stroke::new(1_f32, LINE);
    style.visuals.selection.bg_fill = Color32::from_rgb(170, 225, 199);
    style.visuals.selection.stroke = Stroke::new(1_f32, PINE);
    style.visuals.extreme_bg_color = WHITE;
    style.visuals.widgets.noninteractive.weak_bg_fill = RAIL;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, LINE);
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1_f32, LINE);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, PALE);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1_f32, PINE);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1_f32, MUTED);
    style.spacing.item_spacing = vec2(8., 6.);
    style.spacing.scroll.floating_width = 5.;
    style.spacing.button_padding = vec2(10., 6.);
    style.animation_time = 0.12;
    ctx.set_style(style);
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("editorial".into()))
}
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
pub fn normal(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn icon(ui: &Ui, center: Pos2, icon: Icon, size: f32, color: Color32) {
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        char::from(icon),
        FontId::new(size, FontFamily::Name("icons".into())),
        color,
    );
}
pub fn label(ui: &Ui, at: Pos2, value: impl ToString, font: FontId, color: Color32) {
    ui.painter()
        .text(at, Align2::LEFT_CENTER, value, font, color);
}
pub fn right(ui: &Ui, at: Pos2, value: impl ToString, font: FontId, color: Color32) {
    ui.painter()
        .text(at, Align2::RIGHT_CENTER, value, font, color);
}
pub fn clipped(ui: &Ui, at: Pos2, max: f32, value: &str, font: FontId, color: Color32) {
    let mut job = text::LayoutJob::simple_singleline(value.to_string(), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(max.max(1.));
    let galley = ui.painter().layout_job(job);
    ui.painter()
        .galley(at - vec2(0., galley.size().y / 2.), galley, color);
}
pub fn border(ui: &Ui, r: Rect, radius: u8, color: Color32) {
    ui.painter()
        .rect_stroke(r, radius, Stroke::new(1_f32, color), StrokeKind::Inside);
}
pub fn hline(ui: &Ui, x: f32, y: f32, end: f32) {
    ui.painter().hline(x..=end, y, Stroke::new(1_f32, LINE));
}
pub fn vline(ui: &Ui, x: f32, y: f32, end: f32) {
    ui.painter().vline(x, y..=end, Stroke::new(1_f32, LINE));
}
pub fn region(ui: &mut Ui, id: impl std::hash::Hash, r: Rect) -> Ui {
    let mut panel = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    panel.set_clip_rect(r.intersect(ui.clip_rect()));
    panel
}
/// Shared width for the right-hand job list in chat and Daily.
pub fn results_width(width: f32) -> f32 {
    (0.355 * width).round().clamp(374., 520.)
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

pub fn button(ui: &mut Ui, r: Rect, id: impl std::hash::Hash, name: &str) -> Response {
    let resp = ui
        .interact(r, ui.make_persistent_id(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), name));
    if resp.has_focus() && !resp.hovered() {
        border(ui, r.expand(1.), 6, PINE);
    }
    resp
}
pub fn tool(ui: &mut Ui, r: Rect, glyph: Icon, tip: &str) -> Response {
    let resp = button(ui, r, tip, tip);
    if resp.hovered() {
        ui.painter().rect_filled(r, 7, HOVER);
    }
    icon(
        ui,
        r.center(),
        glyph,
        17.,
        if resp.hovered() { INK } else { MUTED },
    );
    resp.on_hover_text(tip)
}
pub fn action(ui: &mut Ui, r: Rect, text: &str, glyph: Option<Icon>, primary: bool) -> Response {
    let resp = button(ui, r, text, text);
    let fill = match (primary, resp.hovered()) {
        (true, true) => Color32::from_rgb(8, 76, 58),
        (true, false) => PINE,
        (false, true) => HOVER,
        (false, false) => WHITE,
    };
    let ink = if !ui.is_enabled() {
        MUTED
    } else if primary {
        WHITE
    } else {
        BODY
    };
    ui.painter()
        .rect_filled(r, 7, if ui.is_enabled() { fill } else { HOVER });
    if !primary {
        border(ui, r, 7, LINE);
    }
    let w = if glyph.is_some() { 21. } else { 0. };
    let font = medium(14.);
    let galley = ui.painter().layout_no_wrap(text.into(), font, ink);
    let center = r.center();
    let x = center.x - (galley.size().x + w) / 2.;
    if let Some(g) = glyph {
        icon(ui, pos2(x + 7., center.y), g, 15., ink);
    }
    ui.painter()
        .galley(pos2(x + w, center.y - galley.size().y / 2.), galley, ink);
    resp
}
pub fn box_mark(ui: &Ui, center: Pos2, checked: bool) {
    let r = Rect::from_center_size(center, vec2(16., 16.));
    ui.painter()
        .rect_filled(r, 4, if checked { PINE } else { WHITE });
    if checked {
        icon(ui, center, Icon::Check, 14., WHITE);
    } else {
        border(ui, r, 4, Color32::from_rgb(152, 169, 161));
    }
}
pub fn check(ui: &mut Ui, r: Rect, title: &str, on: &mut bool) -> Response {
    let resp = button(ui, r, title, title);
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *on, title));
    if resp.clicked() {
        *on = !*on;
    }
    if resp.hovered() {
        ui.painter().rect_filled(r, 6, HOVER);
    }
    box_mark(ui, pos2(r.left() + 12., r.center().y), *on);
    label(
        ui,
        r.left_center() + vec2(32., 0.),
        title,
        normal(14.5),
        if *on { INK } else { BODY },
    );
    resp
}

pub fn search_box(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    value: &mut String,
    hint: &str,
    focus: bool,
    shortcut: bool,
) -> Response {
    let eid = ui.make_persistent_id(id);
    let focused = ui.memory(|m| m.has_focus(eid)) || focus;
    ui.painter().rect_filled(r, 9, WHITE);
    border(
        ui,
        r,
        9,
        if focused {
            PINE
        } else {
            Color32::from_rgb(200, 211, 205)
        },
    );
    icon(
        ui,
        r.left_center() + vec2(19., 0.),
        Icon::Search,
        17.,
        if focused { PINE } else { MUTED },
    );
    let show_key = shortcut && !focused && value.is_empty() && r.width() >= 220.;
    let inner = rect(
        r.left() + 35.,
        r.center().y - 12.,
        r.width()
            - if show_key {
                93.
            } else if value.is_empty() {
                46.
            } else {
                70.
            },
        24.,
    );
    // The shortcut and the first typed characters can arrive together.
    // Set focus and selection before TextEdit consumes this frame's events.
    if focus {
        ui.memory_mut(|m| m.request_focus(eid));
        let mut state = TextEdit::load_state(ui.ctx(), eid).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(value.chars().count()),
            )));
        TextEdit::store_state(ui.ctx(), eid, state);
    }
    let edit = TextEdit::singleline(value)
        .id(eid)
        .char_limit(200)
        .hint_text(RichText::new(hint).color(PALE))
        .text_color(INK)
        .font(normal(if shortcut { 16. } else { 14. }))
        .margin(Margin::ZERO)
        .frame(false)
        .vertical_align(Align::Center)
        .desired_width(inner.width());
    let resp = ui.put(inner, edit);
    if r.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default()))
        && ui.input(|i| i.pointer.primary_clicked())
        && ui.rect_contains_pointer(r)
    {
        resp.request_focus();
    }
    if !value.is_empty() {
        let clear = Rect::from_center_size(r.right_center() - vec2(19., 0.), vec2(26., 26.));
        if tool(ui, clear, Icon::CircleX, "Clear search").clicked() {
            value.clear();
            resp.request_focus();
        }
    } else if show_key {
        let k = Rect::from_center_size(r.right_center() - vec2(29., 0.), vec2(37., 23.));
        ui.painter().rect_filled(k, 5, RAIL);
        border(ui, k, 5, LINE);
        icon(ui, k.center() - vec2(6., 0.), Icon::Command, 12., MUTED);
        label(ui, k.center() + vec2(2., 0.), "F", medium(12.), MUTED);
    }
    resp
}

#[derive(Default)]
pub struct Logos(HashMap<String, Option<TextureHandle>>);

impl Logos {
    fn load(ctx: &Context, source: &str) -> Option<TextureHandle> {
        let data = if source == "brand" {
            include_bytes!("../../assets/icon.png").as_slice()
        } else {
            j1r::catalog::logo(source)?
        };
        let img = image::load_from_memory(data).ok()?;
        let img = if img.width().max(img.height()) > 128 {
            img.thumbnail(128, 128)
        } else {
            img
        }
        .into_rgba8();
        let pixels = ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        );
        Some(ctx.load_texture(source, pixels, TextureOptions::LINEAR))
    }

    pub fn paint(&mut self, ui: &Ui, area: Rect, source: &str, name: &str) {
        if !self.0.contains_key(source) {
            self.0
                .insert(source.to_owned(), Self::load(ui.ctx(), source));
        }
        let texture = &self.0[source];
        if source != "brand" {
            ui.painter().rect_filled(area, 7, WHITE);
            border(ui, area, 7, LINE);
        }
        if let Some(tex) = texture {
            let size = tex.size_vec2();
            let factor =
                (area.width() - if source == "brand" { 0. } else { 6. }) / size.x.max(size.y);
            let r = Rect::from_center_size(area.center(), size * factor);
            egui::Image::new(tex).corner_radius(5).paint_at(ui, r);
        } else {
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                name.chars().next().unwrap_or('?'),
                bold(area.height() * 0.5),
                PINE,
            );
        }
    }
}

pub fn amount(n: usize) -> String {
    j1r::boards::format_count(n)
}
pub fn date(t: i64) -> String {
    chrono::DateTime::from_timestamp_millis(t).map_or_else(
        || "Unknown".into(),
        |d| {
            d.with_timezone(&chrono::Local)
                .format("%b %-d, %Y")
                .to_string()
        },
    )
}
pub fn timestamp(t: i64) -> String {
    chrono::DateTime::from_timestamp_millis(t).map_or_else(
        || "Unknown".into(),
        |d| {
            d.with_timezone(&chrono::Local)
                .format("%b %-d, %Y · %-I:%M %p")
                .to_string()
        },
    )
}
pub fn age(t: i64, now: i64) -> String {
    let s = now.abs_diff(t) / 1000;
    if s < 60 {
        "now".to_string()
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else if s < 86400 {
        format!("{}h", s / 3600)
    } else {
        format!("{}d", s / 86400)
    }
}

#[test]
fn focus_and_typing_within_one_frame_replaces_the_previous_title() {
    let ctx = Context::default();
    setup(&ctx);
    let mut title = String::from("engineer");
    let input = RawInput {
        events: vec![Event::Text("pl".into())],
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        CentralPanel::default().show(ctx, |ui| {
            search_box(
                ui,
                rect(10., 10., 400., 40.),
                "title",
                &mut title,
                "Search",
                true,
                true,
            );
        });
    });
    assert_eq!(title, "pl");
}
