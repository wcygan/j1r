//! One chat can be docked beside any page or expanded. Only the user's
//! actions navigate, load a shortlist, or open the paid review dialog.
use super::{
    intelligence::{ChatWork, Command},
    *,
};
use j1r::{
    agent::{
        Card, Chats, History, MAX_DAYS, MAX_MESSAGE, Progress, Task, Trace, Turn,
        lifecycle::MODEL_LIMIT,
    },
    matching::{Review, Scope},
    models::Provider,
};
use std::collections::HashMap;

const MIN_DOCK: f32 = 1150.;
const HEAD: f32 = 59.;
const FOOT: f32 = 165.;
const PAD: f32 = 18.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnTo {
    Search,
    Daily,
    Chat(Tab),
}

#[derive(Clone)]
pub(super) struct Picks {
    keys: Vec<(i64, i64)>,
    pub focus: Option<i64>,
    back: ReturnTo,
}

struct Pending {
    question: String,
    step: String,
    traces: Vec<Trace>,
    stopping: bool,
}

enum Confirm {
    Metered(Box<Task>),
    Remove(i64),
}

#[derive(Default, PartialEq, Eq)]
enum Screen {
    #[default]
    Chat,
    History,
    Context,
}

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    pub unread: bool,
    expanded: bool,
    compact: bool,
    page: Screen,
    loaded: bool,
    focus: bool,
    reveal: bool,
    history: History,
    chats: Chats,
    // A transcript is immutable until the next load. Only visible turns
    // need to lay out their cards on every frame.
    heights: Vec<f32>,
    // Geometry changes when a draft or a job list moves out of the transcript.
    measure: (f32, f32, Option<i64>, Option<i64>),
    drafts: HashMap<Option<i64>, String>,
    draft: String,
    sending: Option<Pending>,
    error: Option<String>,
    confirm: Option<Confirm>,
    provider: Provider,
    ignore_filters: bool,
    compose_daily: bool,
}

fn editor() -> Id {
    Id::new("agent-message")
}

impl Panel {
    pub fn describe_daily(&mut self) {
        self.open = true;
        self.focus = true;
        self.page = Screen::Chat;
        if self.sending.is_some() {
            return;
        }
        if !self.loaded {
            self.compose_daily = true;
            return;
        }
        self.new_chat();
        self.ignore_filters = true;
        if self.draft.is_empty() {
            self.draft =
                "Every morning, find up to five recent US jobs that match my profile. Prioritize "
                    .into();
        }
    }
    pub fn confirming(&self) -> bool {
        self.confirm.is_some()
    }
    pub fn typing(&self, ctx: &Context) -> bool {
        ctx.memory(|m| m.has_focus(editor()))
    }
    pub fn full_screen(&self) -> bool {
        self.open && (self.expanded || self.compact)
    }
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.unread = false;
            self.focus = true;
        }
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    pub fn reset(&mut self) {
        *self = Self {
            open: self.open,
            expanded: self.expanded,
            ..Default::default()
        };
    }
    pub fn layout(
        &mut self,
        r: Rect,
        tab: Tab,
        daily: &daily::Panel,
    ) -> (Option<Rect>, Option<Rect>) {
        // Daily owns the embedded conversation and reserves the right side for jobs.
        if tab == Tab::Daily && daily.editing() {
            self.compact = false;
            self.expanded = false;
            return (Some(r), None);
        }
        self.compact = r.width() < MIN_DOCK || tab == Tab::Daily;
        if !self.open {
            return (Some(r), None);
        }
        if self.full_screen() {
            return (None, Some(r));
        }
        let width = (r.width() * 0.31)
            .clamp(360., 464.)
            .min((r.width() - 880.).max(360.));
        let edge = r.right() - width;
        (
            Some(Rect::from_min_max(r.min, pos2(edge, r.bottom()))),
            Some(Rect::from_min_max(pos2(edge, r.top()), r.max)),
        )
    }

    pub fn progress(&mut self, update: Progress) {
        if let Some(p) = &mut self.sending {
            p.step = update.message;
            if let Some(t) = update.step {
                p.traces.push(t);
            }
        }
    }
    fn switch_draft(&mut self, to: Option<i64>) {
        if self.history.current != to {
            self.ignore_filters = false;
            if !self.draft.is_empty() {
                self.drafts
                    .insert(self.history.current, std::mem::take(&mut self.draft));
            }
            self.draft = self.drafts.remove(&to).unwrap_or_default();
        }
        self.focus = true;
        self.reveal = true;
        self.page = Screen::Chat;
        self.error = None;
    }
    fn new_chat(&mut self) {
        self.switch_draft(None);
        self.history.current = None;
        self.history.turns.clear();
        self.provider = Provider::ChatGpt;
    }
    pub fn listed(&mut self, chats: Chats) {
        self.chats = chats;
        self.error = None;
    }
    pub fn ready(&mut self, h: History) {
        let sent = self.sending.take().is_some();
        if sent {
            self.unread = !self.open;
            self.reveal = true;
            self.error = None;
        } else {
            self.switch_draft(h.current);
        }
        self.provider = h.provider;
        self.heights.clear();
        self.history = h;
        self.loaded = true;
        if std::mem::take(&mut self.compose_daily) {
            self.describe_daily();
        }
    }
    pub fn problem(&mut self, why: String) {
        if let Some(pending) = self.sending.take()
            && self.draft.is_empty()
        {
            self.draft = pending.question;
        }
        self.error = Some(why);
        self.loaded = true;
        if std::mem::take(&mut self.compose_daily) {
            self.describe_daily();
        }
    }
}

enum Intent {
    Ask,
    Stop,
    Switch(i64),
    List(u32),
    Show(Vec<(i64, i64)>, Option<i64>),
    Filters(Criteria),
    Draft(i64, Box<j1r::daily::Plan>),
    Access,
    Reload,
}

impl Desktop {
    fn current_profile(&self) -> Option<i64> {
        self.hub.work.current.as_ref().map(|v| v.id)
    }
    fn current_job(&self) -> Option<(i64, i64)> {
        if self.tab != Tab::Search || self.pending || self.debounce.is_some() {
            return None;
        }
        self.selected
            .and_then(|i| self.results.jobs.get(i))
            .filter(|j| {
                let now = now();
                j.us == Some(true)
                    && j.closed.is_none()
                    && j.posted.is_some_and(|date| {
                        (now - i64::from(MAX_DAYS) * j1r::DAY..=now).contains(&date)
                    })
            })
            .map(|j| (j.id, j.revision))
    }
    fn chat_task(&self) -> Task {
        Task {
            thread: self.agent.history.current,
            profile: self.current_profile(),
            provider: self.agent.provider,
            text: self.agent.draft.trim().into(),
            model: self.hub.model,
            filters: (!self.agent.ignore_filters).then(|| self.criteria.clone()),
            selected: self.current_job(),
        }
    }

    fn start_agent(&mut self, task: Box<Task>) {
        if self.hub.busy.is_some()
            || self.agent.sending.is_some()
            || self.current_profile() != task.profile
            || !self.hub.connected(task.provider)
            || self.hub.offline
        {
            self.agent.error = Some("Check model access and try again.".into());
            return;
        }
        self.agent.sending = Some(Pending {
            question: task.text.clone(),
            step: "Starting…".into(),
            traces: vec![],
            stopping: false,
        });
        self.agent.reveal = true;
        self.agent.error = None;
        self.agent.draft.clear();
        self.hub.run(Command::Chat(ChatWork::Ask(task)));
        if self.hub.busy.is_none() {
            self.agent
                .problem("The model worker is unavailable. Reopen Job Index.".into());
        }
    }
    fn handle_chat(&mut self, what: Intent) {
        match what {
            Intent::Ask => {
                let task = Box::new(self.chat_task());
                if task.text.is_empty() {
                    return;
                }
                if task.provider == Provider::OpenRouter {
                    self.agent.confirm = Some(Confirm::Metered(task));
                } else {
                    self.start_agent(task);
                }
            }
            Intent::Stop => {
                if let Some(p) = &mut self.agent.sending {
                    p.stopping = true;
                    self.hub.cancel();
                }
            }
            Intent::Access => {
                self.agent.close();
                self.hub.access = true;
                self.change_tab(Tab::Profile);
            }
            Intent::List(page) => self
                .hub
                .run(Command::Chat(ChatWork::List(self.current_profile(), page))),
            Intent::Switch(thread) => self.hub.run(Command::Chat(ChatWork::Load(
                self.current_profile(),
                Some(thread),
            ))),
            Intent::Reload => self.hub.run(Command::Chat(ChatWork::Load(
                self.current_profile(),
                self.agent.history.current,
            ))),
            Intent::Show(keys, focus) => {
                let back = if self.agent.full_screen() || self.tab == Tab::Daily {
                    self.agent.close();
                    ReturnTo::Chat(self.tab)
                } else {
                    ReturnTo::Search
                };
                self.change_tab(Tab::Search);
                self.open_picks(Picks { keys, focus, back });
            }
            Intent::Draft(turn, plan) => self.review_proposal(turn, *plan),
            Intent::Filters(c) => {
                self.change_tab(Tab::Search);
                self.criteria = c;
                self.search(true);
            }
        }
    }

    pub(super) fn open_daily_jobs(&mut self, keys: Vec<(i64, i64)>, focus: Option<i64>) {
        self.change_tab(Tab::Search);
        self.open_picks(Picks {
            keys,
            focus,
            back: ReturnTo::Daily,
        });
    }
    pub(super) fn leave_picks(&mut self) {
        let back = self.picks.as_ref().map_or(ReturnTo::Search, |p| p.back);
        self.search(false);
        match back {
            ReturnTo::Search => (),
            ReturnTo::Daily => self.change_tab(Tab::Daily),
            ReturnTo::Chat(tab) => {
                self.change_tab(tab);
                self.agent.open = true;
            }
        }
    }
    fn open_picks(&mut self, picks: Picks) {
        self.serial += 1;
        self.debounce = None;
        self.pending = true;
        self.show_detail = false;
        let scope = self.current_profile().map(|profile| Scope {
            profile,
            model: self.hub.model,
            reviewed_only: false,
        });
        self.send(Request::Picks {
            serial: self.serial,
            keys: picks.keys.clone(),
            scope,
        });
        self.loading_picks = Some(picks);
    }
    pub(super) fn reload_picks(&mut self) {
        if let Some(mut p) = self.picks.clone() {
            p.focus = if self.show_detail {
                self.current_job().map(|j| j.0)
            } else {
                None
            };
            self.open_picks(p);
        }
    }
    pub(super) fn shortlist_return(&self) -> Option<&'static str> {
        match self.picks.as_ref()?.back {
            ReturnTo::Search => None,
            ReturnTo::Daily => Some("Back to Daily"),
            ReturnTo::Chat(_) => Some("Back to chat"),
        }
    }
    pub(super) fn picks_bar(&mut self, ui: &mut Ui, b: Rect) {
        let y = b.center().y;
        let back = rect(b.left() + 17., y - 18., 162., 36.);
        let dest = self.picks.as_ref().map_or(ReturnTo::Search, |p| p.back);
        if action(
            ui,
            back,
            self.shortlist_return().unwrap_or("Back to search"),
            Some(Icon::ArrowLeft),
            false,
        )
        .clicked()
        {
            self.leave_picks();
            return;
        }
        label(
            ui,
            pos2(back.right() + 21., y),
            if dest == ReturnTo::Daily {
                "Daily shortlist"
            } else {
                "Agent shortlist"
            },
            bold(17.),
            INK,
        );
        if let Some(m) = &self.hub.matches {
            right(
                ui,
                pos2(b.right() - 209., y),
                format!("{} reviewed", m.reviewed),
                normal(14.),
                MUTED,
            );
            if !self.hub.offline
                && !m.pending.is_empty()
                && !self.pending
                && self.hub.busy.is_none()
            {
                let a = rect(b.right() - 189., y - 18., 171., 36.);
                if self.hub.accounts[1] {
                    if action(ui, a, "Review with AI", Some(Icon::Sparkles), true).clicked() {
                        self.hub.preview = Some(Review {
                            scope: m.scope,
                            jobs: m.pending.clone(),
                        });
                    }
                } else if action(ui, a, "Connect for AI", None, false).clicked() {
                    self.handle_chat(Intent::Access);
                }
            }
        }
        hline(ui, b.left(), b.bottom(), b.right());
    }
}
fn body(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    ui.add(
        Label::new(RichText::new(text).font(normal(size)).color(color))
            .wrap()
            .selectable(true),
    );
}
mod composer;
#[cfg(test)]
mod tests;
mod transcript;
mod view;
