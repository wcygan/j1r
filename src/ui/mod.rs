mod agent;
mod backend;
mod collections;
pub(super) mod daily;
mod directory;
mod filters;
mod find;
mod intelligence;
mod matches;
mod motion;
mod profile;
mod reader;
mod shell;
mod sources;
mod theme;

use anyhow::Result;
use backend::{Backend, Reply, Request, Stats};
use eframe::egui::{self, *};
use j1r::{
    engine::Indexer,
    now,
    search::{Criteria, JobDetail, Results},
    store::Store,
};
use lucide_icons::Icon;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use theme::*;

const PAGE: usize = 50;
const TYPE_DELAY: Duration = Duration::from_millis(65);
const ROW: f32 = 78.;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Search,
    Collections,
    Sources,
    Profile,
    Daily,
}

struct Desktop {
    #[cfg(target_os = "macos")]
    trackpad: bool,
    probe: Option<motion::Probe>,
    hub: intelligence::Hub,
    agent: agent::Panel,
    daily: daily::Panel,
    picks: Option<agent::Picks>,
    loading_picks: Option<agent::Picks>,
    backend: Backend,
    indexer: Option<Indexer>,
    logos: Logos,
    stats: Stats,
    last_refresh: Instant,
    requesting_stats: bool,
    tab: Tab,
    split_fraction: f32,
    criteria: Criteria,
    requested: Criteria,
    picker_query: String,
    back: Vec<Criteria>,
    forward: Vec<Criteria>,
    serial: u64,
    debounce: Option<Instant>,
    pending: bool,
    results: Results,
    selected: Option<usize>,
    detail: Option<Box<JobDetail>>,
    detail_error: Option<String>,
    fetch_after: Option<Instant>,
    show_detail: bool,
    reveal_selection: bool,
    scroll_offset: f32,
    title_focus: bool,
    sources: sources::SourcesView,
    collections: collections::CollectionsView,
    notice: Option<(String, Instant, bool)>,
    stale: bool,
}

pub fn run(path: PathBuf, store: Store, offline: bool) -> Result<()> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png"))?;
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: Some(1),
            ..Default::default()
        },
        viewport: ViewportBuilder::default()
            .with_title("Job Index")
            .with_inner_size([1240., 748.])
            .with_min_inner_size([790., 620.])
            .with_icon(icon),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Job Index",
        options,
        Box::new(move |cc| {
            setup(&cc.egui_ctx);
            Ok(Box::new(Desktop::new(&cc.egui_ctx, path, store, offline)?))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Could not open the native window: {e}"))
}

const SAVED_SEARCH: &str = "us_search";

fn recent_jobs() -> Criteria {
    Criteria {
        us: true,
        open: true,
        days: Some(7),
        ..Default::default()
    }
}

fn restore_search(saved: Option<String>, legacy: Option<String>) -> Criteria {
    let parse = |s: String| serde_json::from_str::<Criteria>(&s).ok();
    let mut c = saved.and_then(parse).unwrap_or_else(|| {
        let mut c = legacy.and_then(parse).unwrap_or_else(Criteria::suggested);
        c.days.get_or_insert(7);
        c.open = true;
        c
    });
    c.us = true;
    c.unknown = false;
    c
}

impl Desktop {
    fn new(ctx: &Context, path: PathBuf, store: Store, offline: bool) -> Result<Self> {
        let criteria = restore_search(
            store.preference(SAVED_SEARCH)?,
            store.preference("criteria")?,
        );
        let stats = Stats::read(&store, false)?;
        let results = store.search(&criteria, None, PAGE, now())?;
        let auto = store.preference("automatic")?.as_deref() != Some("off");
        let indexer = if offline {
            None
        } else {
            Some(Indexer::start(&path, auto)?)
        };
        let hub = intelligence::Hub::start(ctx, path.clone(), &store, offline)?;
        let daily = daily::Panel::new(ctx, path.clone(), offline)?;
        let backend = Backend::start(ctx, path, store, offline)?;
        let mut app = Self {
            hub,
            agent: Default::default(),
            daily,
            picks: None,
            loading_picks: None,
            backend,
            indexer,
            #[cfg(target_os = "macos")]
            trackpad: false,
            probe: (offline && std::env::var_os("J1R_FRAME_TEST").is_some())
                .then(motion::Probe::default),
            logos: Logos::default(),
            stats,
            last_refresh: Instant::now(),
            requesting_stats: false,
            tab: Tab::Search,
            split_fraction: 0.405,
            criteria: criteria.clone(),
            requested: criteria,
            picker_query: String::new(),
            back: vec![],
            forward: vec![],
            serial: 0,
            debounce: None,
            pending: false,
            results,
            selected: None,
            detail: None,
            detail_error: None,
            fetch_after: None,
            show_detail: false,
            reveal_selection: false,
            scroll_offset: 0.,
            title_focus: false,
            sources: Default::default(),
            collections: Default::default(),
            notice: None,
            stale: false,
        };
        if app.hub.ranked {
            app.search(false);
        } else if !app.results.jobs.is_empty() {
            app.select(0, false);
        }
        Ok(app)
    }

    fn toast(&mut self, msg: impl Into<String>, error: bool) {
        self.notice = Some((
            msg.into(),
            Instant::now() + Duration::from_secs(if error { 7 } else { 3 }),
            error,
        ));
    }
    fn send(&mut self, request: Request) {
        if !self.backend.submit(request) {
            self.toast("The index connection stopped. Reopen Job Index.", true);
        }
    }
    fn stats(&mut self) {
        if !self.requesting_stats {
            self.requesting_stats = true;
            self.send(Request::Refresh {
                with_weekly: self.tab == Tab::Collections,
            });
        }
    }
    fn apply_changes(&mut self, ctx: &Context, mut original: Criteria) {
        if self.criteria == self.requested {
            self.debounce = None;
        } else if self.criteria != original {
            // Delay typing only. A filter click also commits any text still in flight.
            original.title.clone_from(&self.criteria.title);
            if self.criteria == original && !self.criteria.title.is_empty() {
                self.debounce = Some(Instant::now() + TYPE_DELAY);
                ctx.request_repaint_after(TYPE_DELAY);
            } else {
                self.search(true);
                ctx.request_repaint();
            }
        }
    }

    fn search(&mut self, history: bool) {
        self.picks = None;
        self.loading_picks = None;
        self.criteria.us = true;
        self.criteria.unknown = false;
        if self.hub.ranked {
            self.criteria.open = true;
        }
        if history && self.requested != self.criteria {
            self.back.push(self.requested.clone());
            if self.back.len() > 64 {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        self.requested = self.criteria.clone();
        self.serial += 1;
        self.debounce = None;
        self.pending = true;
        self.show_detail = false;
        self.send(Request::Query {
            serial: self.serial,
            criteria: self.criteria.clone(),
            scope: self.hub.scope(),
            cursor: None,
        });
    }
    fn next(&mut self) {
        if self.pending || self.criteria != self.requested {
            return;
        }
        if let Some(cursor) = self.results.next.clone() {
            self.pending = true;
            self.send(Request::Query {
                serial: self.serial,
                criteria: self.criteria.clone(),
                scope: None,
                cursor: Some(cursor),
            });
        }
    }
    fn history(&mut self, back: bool) {
        let to = if back {
            self.back.pop()
        } else {
            self.forward.pop()
        };
        if let Some(c) = to {
            if back {
                self.forward.push(self.criteria.clone());
            } else {
                self.back.push(self.criteria.clone());
            }
            self.criteria = c;
            self.search(false);
        }
    }
    fn select(&mut self, i: usize, show: bool) {
        let Some(job) = self.results.jobs.get(i) else {
            return;
        };
        self.show_detail = show;
        if self.selected != Some(i) || self.detail.is_none() {
            self.selected = Some(i);
            self.detail = None;
            self.detail_error = None;
            self.fetch_after = None;
            self.send(Request::Detail(job.id, job.revision));
        }
    }
    fn view_jobs(&mut self, scope: Criteria) {
        self.criteria.companies = scope.companies;
        self.criteria.collections = scope.collections;
        self.change_tab(Tab::Search);
        self.search(true);
    }
    fn toggle_agent(&mut self) {
        self.agent.toggle();
        if self.tab == Tab::Daily && self.agent.open {
            self.daily.hide_drawer();
        }
    }
    fn change_tab(&mut self, tab: Tab) {
        if self.agent.full_screen() || (tab == Tab::Daily && !self.daily.editing()) {
            self.agent.close();
        }
        if tab != self.tab {
            self.tab = tab;
            self.title_focus = false;
            self.show_detail = false;
        }
        if tab == Tab::Daily {
            if self.daily.return_to_chat() {
                self.agent.open = true;
            }
            self.daily.refresh();
        }
        if tab != Tab::Search {
            self.stats();
        }
    }
    fn refresh(&mut self) {
        self.stats();
        if self.tab == Tab::Daily {
            self.daily.refresh();
        }
        if self.tab == Tab::Search {
            if self.picks.is_some() {
                self.reload_picks();
            } else {
                self.search(false);
            }
        }
    }
    fn poll(&mut self, ctx: &Context) {
        while let Ok(reply) = self.backend.receive.try_recv() {
            match reply {
                Reply::Jobs(serial, append, results, matches) if serial == self.serial => {
                    if !append {
                        self.hub.matches = matches;
                    }
                    self.pending = false;
                    if append {
                        // A date correction can move an existing job across the
                        // cursor between reads. Never show that row twice.
                        if self.results.generation != results.generation {
                            let loaded: std::collections::HashSet<_> =
                                self.results.jobs.iter().map(|j| j.id).collect();
                            self.results.jobs.extend(
                                results.jobs.into_iter().filter(|j| !loaded.contains(&j.id)),
                            );
                        } else {
                            self.results.jobs.extend(results.jobs);
                        }
                        self.results.next = results.next;
                        self.stale |= results.generation != self.results.generation;
                    } else {
                        self.results = results;
                        self.stale = false;
                        self.reveal_selection = true;
                        self.selected = None;
                        self.detail = None;
                        self.detail_error = None;
                        self.fetch_after = None;
                        self.picks = self.loading_picks.take();
                        if !self.results.jobs.is_empty() {
                            let requested = self.picks.as_ref().and_then(|p| p.focus);
                            let found = requested
                                .and_then(|id| self.results.jobs.iter().position(|j| j.id == id));
                            self.select(found.unwrap_or(0), found.is_some());
                            if requested.is_some() && found.is_none() {
                                self.toast(
                                    "This posting changed. Showing the remaining picks.",
                                    true,
                                );
                            }
                        }
                    }
                }
                Reply::Body(id, revision, detail)
                    if self
                        .selected
                        .and_then(|i| self.results.jobs.get(i))
                        .is_some_and(|j| j.id == id && j.revision == revision) =>
                {
                    match detail {
                        Ok(d) => {
                            if self.detail.is_none()
                                && self.backend.descriptions.is_some()
                                && j1r::boards::has_detail(&d.source)
                                && d.body.description.is_empty()
                            {
                                self.fetch_after =
                                    Some(Instant::now() + Duration::from_millis(300));
                            }
                            self.detail = Some(d);
                            self.detail_error = None;
                        }
                        Err(error) => {
                            self.detail = None;
                            self.detail_error = Some(error);
                            self.fetch_after = None;
                        }
                    }
                }
                Reply::Status(stats) => {
                    self.requesting_stats = false;
                    self.last_refresh = Instant::now();
                    if let Some(stats) = stats {
                        self.stats = stats;
                    }
                    if self.tab == Tab::Collections && self.stats.weekly.is_none() {
                        self.stats();
                    }
                    if self.stats.generation > self.results.generation
                        && !self.pending
                        && self.debounce.is_none()
                    {
                        if self.results.jobs.is_empty() {
                            self.search(false);
                        } else {
                            self.stale = true;
                        }
                    }
                }
                Reply::Notice(msg) => {
                    if let Some(index) = &self.indexer {
                        index.wake();
                    }
                    self.toast(msg, false);
                    self.stats();
                }
                Reply::SearchFailed(id, msg) if id == self.serial => {
                    self.pending = false;
                    let stale = self.loading_picks.take().is_some();
                    self.toast(msg, true);
                    if stale && self.picks.is_some() {
                        self.search(false);
                    }
                }
                Reply::Error(msg) => {
                    self.requesting_stats = false;
                    self.last_refresh = Instant::now();
                    self.toast(msg, true);
                }
                _ => (),
            }
        }
        let mut changed = false;
        let mut error = None;
        if let Some(i) = &self.indexer {
            for event in i.events.try_iter() {
                match event {
                    Ok(report) => changed |= report.outcome != j1r::publish::Outcome::More,
                    Err(e) => error = Some(format!("{e:#}")),
                }
            }
        }
        if let Some(e) = error {
            self.toast(e, true);
        }
        if (changed && self.last_refresh.elapsed() > Duration::from_millis(850))
            || self.last_refresh.elapsed()
                > Duration::from_secs(if self.tab == Tab::Sources { 2 } else { 5 })
        {
            self.stats();
        }
        if let Some(deadline) = self.debounce {
            if Instant::now() >= deadline {
                self.search(true);
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(
            if self.tab == Tab::Sources || self.results.jobs.is_empty() {
                500
            } else {
                1000
            },
        ));
    }
    fn shortcuts(&mut self, ctx: &Context) {
        if self.sources.form
            || self.hub.discard
            || self.hub.preview.is_some()
            || self.agent.confirming()
            || self.daily.modal()
            || Popup::is_any_open(ctx)
        {
            return;
        }
        let command = |key| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if command(Key::J) {
            self.toggle_agent();
            ctx.memory_mut(|m| m.stop_text_input());
            return;
        }
        if command(Key::F) {
            if self.agent.full_screen() {
                self.agent.close();
            }
            if self.picks.is_some() {
                self.search(false);
            }
            self.show_detail = false;
            self.title_focus = true;
        }
        if command(Key::Num1) {
            self.change_tab(Tab::Search);
        }
        if command(Key::Num2) {
            self.change_tab(Tab::Collections);
        }
        if command(Key::Num3) {
            self.change_tab(Tab::Sources);
        }
        if command(Key::Num4) {
            self.change_tab(Tab::Profile);
        }
        if command(Key::Num5) {
            self.change_tab(Tab::Daily);
        }
        if command(Key::R) {
            self.refresh();
        }
        if self.tab == Tab::Daily
            && self.agent.open
            && pressed(Key::Escape)
            && self.daily.hide_drawer()
        {
            ctx.memory_mut(|m| m.stop_text_input());
            return;
        }
        if self.agent.open && (self.agent.full_screen() || self.agent.typing(ctx)) {
            if pressed(Key::Escape) {
                self.agent.close();
                ctx.memory_mut(|m| m.stop_text_input());
            }
            return;
        }
        if self.tab != Tab::Search {
            return;
        }
        if command(Key::OpenBracket) {
            if self.picks.is_some() {
                self.leave_picks();
            } else {
                self.history(true);
            }
        }
        if command(Key::CloseBracket) {
            self.history(false);
        }
        if pressed(Key::Escape) {
            if self.show_detail {
                self.show_detail = false;
            } else if ctx.wants_keyboard_input() {
                ctx.memory_mut(|m| m.stop_text_input());
            } else if self.picks.is_some() {
                self.leave_picks();
            } else if !self.criteria.title.is_empty() {
                self.criteria.title.clear();
                self.search(true);
            }
            return;
        }
        if self.results.jobs.is_empty() || self.pending || self.debounce.is_some() {
            return;
        }
        if pressed(Key::ArrowDown) || pressed(Key::ArrowUp) {
            self.step(ctx, pressed(Key::ArrowDown));
        }
        if command(Key::Enter) {
            self.open_link(ctx);
        }
        if pressed(Key::Enter) && !ctx.input(|i| i.modifiers.command) && !ctx.wants_keyboard_input()
        {
            self.show_detail = true;
        }
    }

    fn step(&mut self, ctx: &Context, down: bool) {
        if self.results.jobs.is_empty() {
            return;
        }

        ctx.memory_mut(|m| m.stop_text_input());
        let from = self.selected.unwrap_or(0);
        let to = if down {
            (from + 1).min(self.results.jobs.len() - 1)
        } else {
            from.saturating_sub(1)
        };
        self.select(to, self.show_detail);
        self.reveal_selection = true;
        if to + 8 >= self.results.jobs.len() {
            self.next();
        }
    }

    fn open_link(&self, ctx: &Context) {
        if let Some(job) = &self.detail
            && let Ok(url) = url::Url::parse(&job.body.url)
            && url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
        {
            ctx.open_url(OpenUrl::new_tab(url.to_string()));
        }
    }

    fn automatic(&self) -> bool {
        self.indexer.as_ref().is_some_and(Indexer::automatic)
    }
}

impl eframe::App for Desktop {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        self.probe(ctx, input);
        input.predicted_dt = 1. / 120.;
    }
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        ctx.input_mut(|input| motion::native_scroll(input, &mut self.trackpad));
        self.poll_hub(ctx);
        self.poll_daily();
        self.poll(ctx);
        self.shortcuts(ctx);
        let original = self.criteria.clone();
        CentralPanel::default()
            .frame(Frame::NONE.fill(WHITE))
            .show(ctx, |ui| {
                let screen = ui.max_rect();
                let top = rect(screen.left(), screen.top(), screen.width(), shell::HEADER);
                self.header(ui, top);
                let content = Rect::from_min_max(top.left_bottom(), screen.right_bottom());
                let (main, chat) = self.agent.layout(content, self.tab, &self.daily);
                if let Some(main) = main {
                    let mut panel = region(ui, "main", main);
                    match self.tab {
                        Tab::Profile => self.profile_view(&mut panel, main),
                        Tab::Daily => self.daily_view(&mut panel, main),
                        Tab::Search => self.find(&mut panel, main),
                        Tab::Collections => self.collections(&mut panel, main),
                        Tab::Sources => self.sources(&mut panel, main),
                    }
                }
                if let Some(chat) = chat {
                    self.agent_view(ui, chat);
                }
            });
        self.agent_dialog(ctx);
        self.daily_dialog(ctx);
        self.review_dialog(ctx);
        self.apply_changes(ctx, original);
        if self.sources.form {
            self.add_source(ctx);
        }
        if let Some((msg, until, bad)) = &self.notice {
            if Instant::now() >= *until {
                self.notice = None;
            } else {
                Area::new(Id::new("notice"))
                    .order(Order::Tooltip)
                    .anchor(Align2::CENTER_BOTTOM, [0., -20.])
                    .interactable(false)
                    .show(ctx, |ui| {
                        Frame::NONE
                            .fill(if *bad { RED } else { INK })
                            .inner_margin(Margin::symmetric(15, 10))
                            .corner_radius(8)
                            .show(ui, |ui| {
                                ui.set_max_width(520.);
                                ui.label(RichText::new(msg).color(WHITE).font(medium(14.)));
                            });
                    });
            }
        }
        self.record();
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;
    #[test]
    fn old_preferences_cannot_restore_worldwide_or_undated_results() {
        let legacy = r#"{"us":false,"unknown":true,"title":"Engineer","days":null}"#.to_string();
        let c = restore_search(None, Some(legacy.clone()));
        assert!(c.us && c.open && !c.unknown);
        assert_eq!(c.days, Some(7));
        assert_eq!(c.title, "Engineer");
        let explicit = restore_search(Some(legacy), None);
        assert!(explicit.us && !explicit.unknown);
        assert_eq!(explicit.days, None);
    }

    #[test]
    fn filters_commit_pending_typing_and_directory_navigation_preserves_intent() {
        let ctx = Context::default();
        let path = PathBuf::from(":memory:");
        let mut app = Desktop::new(&ctx, path.clone(), Store::open(&path).unwrap(), true).unwrap();
        let before = app.criteria.clone();
        app.criteria.title = "Systems".into();
        app.apply_changes(&ctx, before);
        assert!(app.debounce.is_some());
        let before = app.criteria.clone();
        app.criteria.remote = true;
        app.apply_changes(&ctx, before);
        assert!(app.debounce.is_none());
        assert!(app.requested.remote);
        assert_eq!(app.requested.title, "Systems");
        let before = app.criteria.clone();
        app.criteria.days = Some(1);
        app.apply_changes(&ctx, before);
        assert_eq!(app.requested.days, Some(1));
        app.view_jobs(Criteria {
            companies: ["ashby:linear".into()].into(),
            ..Default::default()
        });
        assert!(app.requested.us && app.requested.remote && app.requested.open);
        assert_eq!(app.requested.days, Some(1));
        assert_eq!(app.requested.title, "Systems");
        assert_eq!(app.serial, 3);
    }
}
