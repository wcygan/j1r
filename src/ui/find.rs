use super::*;
use j1r::{model::Arrangement, search::Summary};

const SPLIT_MIN: f32 = 880.;
const FILTER_HEIGHT: f32 = 68.;

// Resolve against the actual viewport when the list next appears, even
// after navigating several jobs or resizing the expanded reader.
fn reveal(offset: f32, index: usize, viewport: f32) -> f32 {
    let y = index as f32 * ROW;
    offset.clamp((y + ROW - viewport.max(ROW)).max(0.), y)
}

fn list_width(width: f32, fraction: f32) -> f32 {
    if width < SPLIT_MIN {
        width
    } else {
        (width * fraction).clamp(368., width - 480.)
    }
}

impl Desktop {
    pub(super) fn find(&mut self, ui: &mut Ui, r: Rect) {
        if self.show_detail && self.selected.is_some() {
            self.posting(&mut region(ui, "reader", r), r, true);
            return;
        }
        let filters = rect(r.left(), r.top(), r.width(), FILTER_HEIGHT);
        let was_picks = self.picks.is_some();
        if was_picks {
            self.picks_bar(ui, filters);
        } else {
            self.filters(ui, filters);
        }
        let mut top = filters.bottom() + 1.;
        if !was_picks && self.hub.work.current.is_some() {
            self.match_bar(ui, rect(r.left(), top, r.width(), 46.));
            top += 46.;
        }
        let body = Rect::from_min_max(pos2(r.left(), top), r.right_bottom());
        if body.width() < SPLIT_MIN || self.results.jobs.is_empty() {
            self.list(&mut region(ui, "results", body), body, true);
            return;
        }
        let width = list_width(body.width(), self.split_fraction);
        let list = rect(body.left(), body.top(), width, body.height());
        let detail = Rect::from_min_max(list.right_top() + vec2(1., 0.), body.right_bottom());
        self.list(&mut region(ui, "results", list), list, false);
        self.posting(&mut region(ui, "reader", detail), detail, false);
        let x = list.right();
        let handle = ui
            .interact(
                rect(x - 2., body.top(), 8., body.height()),
                ui.make_persistent_id("divider"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        if handle.double_clicked() {
            self.split_fraction = 0.405;
        } else if handle.dragged()
            && let Some(pos) = handle.interact_pointer_pos()
        {
            self.split_fraction =
                list_width(body.width(), (pos.x - body.left()) / body.width()) / body.width();
        }
        vline(ui, x, body.top(), body.bottom());
        ui.painter().rect_filled(
            rect(x - 1., body.center().y - 18., 3., 36.),
            2,
            if handle.dragged() || handle.hovered() {
                PINE
            } else {
                EDGE
            },
        );
    }

    fn list(&mut self, ui: &mut Ui, r: Rect, narrow: bool) {
        ui.painter().rect_filled(r, 0, RAIL);
        let header = rect(r.left(), r.top(), r.width(), 55.);
        let n = self.results.total.unwrap_or(0);
        let count = if self.pending && self.results.jobs.is_empty() {
            "Searching…".to_string()
        } else {
            format!("{} US {}", amount(n), if n == 1 { "job" } else { "jobs" })
        };
        ui.interact(
            rect(r.left(), r.top(), r.width() - 200., 55.),
            ui.make_persistent_id("total"),
            Sense::hover(),
        )
        .widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &count));
        label(
            ui,
            header.left_center() + vec2(22., 0.),
            count,
            bold(18.),
            INK,
        );
        let edge = r.right();
        if self.picks.is_none() {
            self.date_filter(ui, rect(edge - 186., r.top() + 11., 132., 33.));
        }
        if tool(
            ui,
            rect(edge - 46., r.top() + 11., 32., 33.),
            Icon::RefreshCw,
            if self.stale {
                "Index updated · Reload latest matches   ⌘R"
            } else {
                "Reload latest matches   ⌘R"
            },
        )
        .clicked()
        {
            self.refresh();
        }
        let top = header.bottom();
        if self.stale {
            ui.painter()
                .circle_filled(pos2(edge - 19., r.top() + 17.), 3., PINE);
        }
        let area = Rect::from_min_max(pos2(r.left(), top), r.right_bottom());
        if self.results.jobs.is_empty() {
            self.empty_results(ui, area);
            return;
        }
        let mut rows = region(ui, "scroll", area);
        rows.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("jobs")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reveal_selection) {
            scroll = scroll.vertical_scroll_offset(reveal(
                self.scroll_offset,
                self.selected.unwrap_or(0),
                area.height(),
            ));
        }
        let len = self.results.jobs.len();
        let mut picked = None;
        let output = scroll.show_rows(&mut rows, ROW, len, |ui, range| {
            if range.end + 8 >= len {
                self.next();
            }
            for i in range {
                let job = &self.results.jobs[i];
                let fit = self.hub.matches.as_ref().and_then(|m| m.fits.get(&job.id));
                if result_row(ui, &mut self.logos, job, self.selected == Some(i), fit).clicked() {
                    picked = Some(i);
                }
            }
        });
        self.scroll_offset = output.state.offset.y;
        if let Some(i) = picked {
            self.select(i, narrow);
        }
    }

    fn date_filter(&mut self, ui: &mut Ui, b: Rect) {
        let title = match self.criteria.days {
            None => "Any time".to_string(),
            Some(1) => "Past 24 hours".into(),
            Some(d) => format!("Past {d} days"),
        };
        let resp = button(ui, b, "posted", &format!("Posting date · {title}"));
        let color = if self.criteria.days.is_some() {
            PINE
        } else {
            BODY
        };
        if resp.hovered() {
            ui.painter().rect_filled(b, 6, HOVER);
        }
        let tw = ui
            .painter()
            .layout_no_wrap(title.clone(), medium(13.5), color)
            .size()
            .x;
        icon(
            ui,
            b.right_center() - vec2(tw + 36., 0.),
            Icon::CalendarDays,
            15.,
            color,
        );
        right(
            ui,
            b.right_center() - vec2(21., 0.),
            title,
            medium(13.5),
            color,
        );
        icon(
            ui,
            b.right_center() - vec2(8., 0.),
            Icon::ChevronDown,
            14.,
            color,
        );
        Popup::from_toggle_button_response(&resp)
            .width(160.)
            .show(|ui| {
                ui.set_width(160.);
                for (days, text) in [
                    (None, "Any time"),
                    (Some(1), "Past 24 hours"),
                    (Some(3), "Past 3 days"),
                    (Some(7), "Past 7 days"),
                    (Some(30), "Past 30 days"),
                    (Some(90), "Past 90 days"),
                ] {
                    if ui
                        .selectable_label(self.criteria.days == days, text)
                        .clicked()
                    {
                        self.criteria.days = days;
                    }
                }
            });
    }

    fn empty_results(&mut self, ui: &mut Ui, list: Rect) {
        let w = list.width();
        let waiting = self.stats.boards.iter().all(|s| s.last_ok.is_none());
        let center = list.center() - vec2(0., 26.);
        icon(
            ui,
            center - vec2(0., 50.),
            if waiting {
                Icon::Database
            } else {
                Icon::Search
            },
            30.,
            PALE,
        );
        if self.pending {
            return;
        }
        let widen = self.criteria.days.is_some_and(|d| d < 30);
        let (title, msg) = if !waiting && widen {
            (
                "No US matches in this period",
                "Try a longer posting window with the same filters.",
            )
        } else if !waiting {
            (
                "No matching US jobs",
                "Try a shorter title or reset your search.",
            )
        } else if self.automatic() {
            (
                "Indexing your first boards",
                "New jobs appear here as boards finish.",
            )
        } else if self.indexer.is_none() {
            (
                "This index is empty",
                "Reopen without --offline to read boards.",
            )
        } else {
            ("This index is empty", "Resume indexing or scan a source.")
        };
        ui.interact(
            Rect::from_center_size(center, vec2(w, 64.)),
            ui.make_persistent_id("empty"),
            Sense::hover(),
        )
        .widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, format!("{title}. {msg}")));
        ui.painter().text(
            center - vec2(0., 8.),
            Align2::CENTER_CENTER,
            title,
            bold(17.),
            INK,
        );
        ui.painter().text(
            center + vec2(0., 19.),
            Align2::CENTER_CENTER,
            msg,
            normal(14.),
            MUTED,
        );
        if action(
            ui,
            Rect::from_center_size(center + vec2(0., 69.), vec2(144., 36.)),
            if waiting {
                "View sources"
            } else if widen {
                "Try 30 days"
            } else {
                "Reset search"
            },
            None,
            false,
        )
        .clicked()
        {
            if waiting {
                self.change_tab(Tab::Sources);
            } else if widen {
                self.criteria.days = Some(30);
            } else {
                self.criteria = recent_jobs();
            }
        }
    }
}

fn result_row(
    ui: &mut Ui,
    logos: &mut Logos,
    job: &Summary,
    selected: bool,
    fit: Option<&j1r::matching::Fit>,
) -> Response {
    let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let r = outer.shrink2(vec2(11., 2.));
    let name = format!(
        "{} · {} · {} · {}",
        job.title,
        job.company,
        job.location,
        job.arrangement.label()
    );
    let resp = button(ui, r, ("job", job.id), &name);
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, &name));
    if selected {
        ui.painter().rect_filled(r, 10, SELECTED);
        border(ui, r, 10, EDGE);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 10, HOVER);
    }
    let center = r.center().y;
    logos.paint(
        ui,
        rect(r.left() + 12., center - 21., 42., 42.),
        &job.source,
        &job.company,
    );
    let x = r.left() + 67.;
    let end = r.right() - 14.;
    let title = if selected { PINE } else { INK };
    let mut text = text::LayoutJob::simple(job.title.clone(), bold(15.5), title, end - x - 39.);
    text.wrap.max_rows = 2;
    let galley = ui.painter().layout_job(text);
    let height = galley.size().y;
    let top = center - (height + 23.) / 2.;
    ui.painter().galley(pos2(x, top), galley, title);
    right(
        ui,
        pos2(end, top + 9.),
        job.posted.map_or_else(|| "—".to_owned(), |t| age(t, now())),
        mono(12.),
        MUTED,
    );
    let mut meta = if let Some(f) = fit
        && let Some(score) = f.score
    {
        format!("{} {score}  ·  {}", f.note, job.company)
    } else {
        job.company.clone()
    };
    if job.closed.is_some() {
        meta.push_str("   ·   Closed");
    }
    if job.arrangement != Arrangement::Unknown
        && !job
            .location
            .to_lowercase()
            .contains(job.arrangement.as_str())
    {
        meta.push_str("   ·   ");
        meta.push_str(job.arrangement.label());
    }
    if !job.location.is_empty() {
        meta.push_str("   ·   ");
        meta.push_str(&job.location);
    }
    clipped(
        ui,
        pos2(x, top + height + 14.),
        end - x,
        &meta,
        normal(14.),
        if job.closed.is_some() { AMBER } else { MUTED },
    );
    resp.on_hover_text(format!("{}\n{meta}", job.title))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_the_selected_row_in_view() {
        assert_eq!(reveal(800., 0, 400.), 0.);
        assert_eq!(reveal(0., 10, 400.), 11. * ROW - 400.);
        assert_eq!(reveal(850., 9, 400.), 9. * ROW);
        assert_eq!(reveal(400., 6, 400.), 400.);
    }

    #[test]
    fn divider_preserves_minimum_column_widths() {
        assert_eq!(list_width(790., 0.4), 790.);
        for width in [880., 1000., 1240., 1820.] {
            for fraction in [-2., 0.2, 0.45, 0.8, 2.] {
                let w = list_width(width, fraction);
                assert!(w >= 368. && width - w >= 480.);
            }
        }
    }
}

#[cfg(test)]
mod interaction {
    use super::*;
    use j1r::model::Arrangement;

    #[test]
    fn drag_and_double_click_the_live_split_view() {
        let ctx = Context::default();
        setup(&ctx);
        let path = PathBuf::from(":memory:");
        let mut app = Desktop::new(&ctx, path.clone(), Store::open(&path).unwrap(), true).unwrap();
        app.results.jobs.push(Summary {
            id: 1,
            revision: 1,
            source: "ashby:linear".into(),
            company: "Linear".into(),
            title: "Platform Engineer".into(),
            location: "Seattle".into(),
            arrangement: Arrangement::Unknown,
            us: Some(true),
            internship: false,
            role: None,
            posted: None,
            first_seen: now(),
            closed: None,
        });
        app.results.total = Some(1);
        app.selected = Some(0);
        let mut t = 0.;
        let mut frame = |app: &mut Desktop, x: f32, press: Option<bool>| {
            t += 0.05;
            let pos = pos2(x, 430.);
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some(pressed) = press {
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            let input = RawInput {
                time: Some(t),
                events,
                screen_rect: Some(rect(0., 0., 1240., 748.)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let area = rect(0., shell::HEADER, 1240., 748. - shell::HEADER);
                    app.find(&mut region(ui, "main", area), area);
                });
            });
        };
        let start = app.split_fraction;
        let x = 1240. * start;
        frame(&mut app, x, None);
        frame(&mut app, x, Some(true));
        frame(&mut app, 640., None);
        frame(&mut app, 640., Some(false));
        assert!((1240. * app.split_fraction - 640.).abs() < 1.);
        for _ in 0..2 {
            frame(&mut app, 640., Some(true));
            frame(&mut app, 640., Some(false));
        }
        assert_eq!(app.split_fraction, start);
    }
}
