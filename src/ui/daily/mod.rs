//! A dedicated read/rank worker keeps list rendering independent of SQLite.
use super::*;
use background::Status;
use j1r::daily::{
    Inbox, Key as SearchKey, Mark, Plan, Report, Search, Trigger,
    schedule::{self, Schedule},
};
use std::sync::mpsc::{Receiver, Sender};
use worker::{Request as Job, Update};
mod background;
mod dialogs;
use dialogs::Dialog;
mod editor;
mod inbox;
mod worker;
pub(super) use inbox::rating_bar;

pub(crate) fn background_status(path: &std::path::Path) -> Result<&'static str> {
    Ok(match background::service(path, None)? {
        Status::Off => "Off",
        Status::NoRecord => "No registration record found",
        Status::Enabled => "Enabled",
        Status::Approval => "Requires approval in System Settings",
        Status::Unavailable => "Unavailable",
    })
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Page {
    #[default]
    Search,
    Saved,
    Feedback,
}

enum Intent {
    Work(Job),
    Choose(i64),
    Draft(Box<Plan>, Option<SearchKey>),
    Describe,
    Chat,
    FromProfile,
    Open(Vec<(i64, i64)>, Option<i64>),
    Cancel,
    ConfirmRemove(SearchKey),
    Access,
    Budget(SearchKey),
}

pub(super) struct Panel {
    send: Sender<Job>,
    updates: Receiver<Update>,
    pub inbox: Inbox,
    pub busy: bool,
    pub ready: bool,
    page: Page,
    selected: Option<i64>,
    read: Option<i64>,
    editor: Option<editor::Editor>,
    ticket: u64,
    background: Status,
    dialog: Option<Dialog>,
    primary: bool,
    error: Option<String>,
    offline: bool,
}

impl Panel {
    pub fn new(ctx: &Context, path: PathBuf, offline: bool) -> Result<Self> {
        let primary = j1r::store::default_path().is_ok_and(|p| p == path);
        let (send, updates) = worker::start(ctx, path, offline)?;
        Ok(Self {
            send,
            updates,
            inbox: Inbox::default(),
            ready: false,
            busy: false,
            page: Page::Search,
            selected: None,
            read: None,
            editor: None,
            ticket: 0,
            background: Status::Unavailable,
            dialog: None,
            primary,
            error: None,
            offline,
        })
    }
    pub fn editing(&self) -> bool {
        self.editor.is_some()
    }
    pub fn origin(&self) -> Option<i64> {
        self.editor.as_ref().and_then(|e| e.origin)
    }
    pub fn hide_drawer(&mut self) -> bool {
        self.editor
            .as_mut()
            .is_some_and(|e| std::mem::take(&mut e.drawer))
    }
    pub fn return_to_chat(&mut self) -> bool {
        self.editor
            .as_mut()
            .is_some_and(|e| std::mem::take(&mut e.return_chat))
    }
    pub fn modal(&self) -> bool {
        self.dialog.is_some()
    }
    pub fn refresh(&mut self) {
        if let Some(e) = &mut self.editor {
            e.refresh();
        }
        if !self.busy {
            self.submit(Job::Load(self.inbox.current));
        }
    }
    pub fn reset(&mut self) {
        self.editor = None;
        self.page = Page::Search;
        self.selected = None;
        self.read = None;
        self.inbox = Inbox::default();
        self.ready = false;
        self.dialog = None;
        self.submit(Job::Load(None));
    }
    fn submit(&mut self, req: Job) {
        if self.busy && !matches!(req, Job::Load(_)) {
            return;
        }
        self.busy = true;
        self.error = None;
        if self.send.send(req).is_err() {
            self.busy = false;
            self.error = Some("Reopen Job Index to restart Daily.".into());
        }
    }
    pub fn rate(&mut self, key: (i64, i64), mark: Mark) {
        if !self.ready || self.busy {
            return;
        }
        let vote = Mark::toggle(self.inbox.marks.get(&key.0).copied(), mark);
        self.submit(Job::Rate(self.inbox.profile, key, vote));
    }
}

impl Desktop {
    pub(super) fn daily_draft(&mut self, plan: Plan, key: Option<SearchKey>) {
        self.begin_draft(plan, key, None);
    }
    pub(super) fn review_proposal(&mut self, turn: i64, plan: Plan) {
        self.begin_draft(plan, None, Some(turn));
    }
    fn begin_draft(&mut self, plan: Plan, key: Option<SearchKey>, origin: Option<i64>) {
        if origin.is_some() && self.daily.origin() == origin {
            self.change_tab(Tab::Daily);
            self.agent.open = true;
            return;
        }
        let key = key.or_else(|| {
            self.daily
                .inbox
                .searches
                .iter()
                .find(|s| s.plan == plan)
                .map(|s| s.key)
        });
        self.switch_editor(Some(editor::Editor::new(plan, key, origin)));
    }
    fn switch_editor(&mut self, next: Option<editor::Editor>) {
        if self
            .daily
            .editor
            .as_ref()
            .is_some_and(editor::Editor::modified)
        {
            self.daily.dialog = Some(Dialog::Discard(next.map(Box::new)));
        } else {
            self.set_editor(next);
        }
    }
    fn set_editor(&mut self, next: Option<editor::Editor>) {
        if let Some(draft) = &next {
            self.change_tab(Tab::Daily);
            self.agent.open = draft.origin.is_some();
        }
        self.daily.editor = next;
        self.daily.error = None;
    }
    pub(super) fn poll_daily(&mut self) {
        while let Ok(event) = self.daily.updates.try_recv() {
            let result = match event {
                Update::Preview(ticket, r) => {
                    if ticket == self.daily.ticket
                        && let Some(e) = self.daily.editor.as_mut()
                    {
                        e.receive(ticket, r);
                    }
                    continue;
                }
                Update::Checked(result) => {
                    match result {
                        Ok(_) => {
                            self.daily.refresh();
                            self.toast("Daily search complete", false);
                        }
                        Err(e) => self.toast(e.to_string(), true),
                    }
                    continue;
                }
                Update::Automatic(update) => update,
                Update::Finished(update) => {
                    self.daily.busy = false;
                    self.daily.error = None;
                    update
                }
            };
            match result {
                Ok(snapshot) => {
                    let old = self.daily.inbox.current;
                    if snapshot.inbox.profile != self.hub.work.current.as_ref().map(|r| r.id) {
                        self.daily.error =
                            Some("Profile changed. Reopen Job Index to refresh.".into());
                        continue;
                    }
                    // A scheduled review uses another worker. Keep its
                    // receipt visible even if the user never opens a chat.
                    if let Some(log) = snapshot.activity
                        && self.hub.busy.is_none()
                        && log.first().map(|a| a.at) >= self.hub.activity.first().map(|a| a.at)
                    {
                        self.hub.activity = log;
                    }
                    self.daily.inbox = snapshot.inbox;
                    self.daily.background = snapshot.background;
                    self.daily.ready = true;
                    if old != self.daily.inbox.current || snapshot.saved {
                        self.daily.selected = None;
                        self.daily.read = None;
                        self.daily.page = Page::Search;
                    }
                    if snapshot.saved {
                        if self.tab == Tab::Daily && self.daily.editing() {
                            self.agent.close();
                        }
                        self.daily.editor = None;
                    }
                    if let Some(msg) = snapshot.notice {
                        self.toast(msg, false);
                    }
                }
                Err(error) => {
                    let msg = error.to_string();
                    self.daily.error = Some(msg.clone());
                    self.toast(msg, true);
                }
            }
        }
    }
    pub(super) fn daily_view(&mut self, ui: &mut Ui, r: Rect) {
        let p = &mut self.daily;
        let mut intent = None;
        let mut chat = None;
        let mut area = r;
        if p.error.is_some() {
            area.max.y -= 48.;
        }
        if let Some(e) = p.editor.as_mut() {
            let space = e.layout(area, self.agent.open);
            chat = space.chat;
            intent = e.draw(
                ui,
                &space,
                &p.inbox,
                p.busy,
                &self.stats.boards,
                &mut self.logos,
            );
            if p.ready {
                e.preview(ui.ctx(), &p.send, &mut p.ticket, p.inbox.profile);
            }
        } else if p.ready {
            p.inbox_view(ui, r, &self.criteria, &mut self.logos, &mut intent);
        } else {
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "Opening Daily…",
                display(22.),
                MUTED,
            );
        }
        if let Some(message) = &p.error {
            let area = rect(r.left(), r.bottom() - 48., r.width(), 48.);
            ui.painter().rect_filled(area, 0, RAIL);
            hline(ui, r.left(), area.top(), r.right());
            clipped(
                ui,
                area.left_center() + vec2(18., 0.),
                area.width() - 123.,
                message,
                medium(14.),
                RED,
            );
            if action(
                ui,
                rect(area.right() - 103., area.top() + 6., 88., 36.),
                "Reload",
                None,
                false,
            )
            .clicked()
            {
                p.refresh();
            }
        }
        match intent {
            Some(Intent::Work(job)) => {
                if matches!(job, Job::Check(..)) {
                    p.selected = None;
                }
                p.submit(job);
            }
            Some(Intent::Choose(id)) => {
                p.page = Page::Search;
                p.selected = None;
                p.submit(Job::Load(Some(id)));
            }
            Some(Intent::Draft(plan, key)) => self.daily_draft(*plan, key),
            Some(Intent::Open(keys, focus)) => {
                if let Some(e) = &mut p.editor {
                    e.return_chat = self.agent.open;
                    self.agent.close();
                }
                self.open_daily_jobs(keys, focus);
            }
            Some(Intent::Chat) => self.toggle_agent(),
            Some(Intent::Describe) => self.agent.describe_daily(),
            Some(Intent::FromProfile) => {
                if let Some(p) = &self.hub.work.current {
                    self.daily_draft(Plan::from_profile(&p.profile), None);
                }
            }
            Some(Intent::Cancel) => self.switch_editor(None),
            Some(Intent::Access) => p.dialog = Some(Dialog::Background),
            Some(Intent::Budget(k)) => p.dialog = Some(Dialog::Budget(k)),
            Some(Intent::ConfirmRemove(k)) => p.dialog = Some(Dialog::Remove(k)),
            None => (),
        }
        if let Some(chat) = chat
            && self.tab == Tab::Daily
            && self.daily.editing()
            && self.agent.open
        {
            self.agent_view(ui, chat);
        }
    }
}
