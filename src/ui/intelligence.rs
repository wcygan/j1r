//! Separate from interactive search and the board scheduler. A slow OAuth
//! callback, PDF parse or model request must never hold the UI or search queue.
use super::*;
use j1r::{
    agent::{Chats, History, Progress, Sandbox, Task},
    boards::Reader,
    matching::{Matches, Review, Scope},
    models::{Activity, Classifier, Live, Provider},
    profile::{Draft, Workspace, read_file},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub(super) enum ChatWork {
    Ask(Box<Task>),
    Load(Option<i64>, Option<i64>),
    List(Option<i64>, u32),
    Remove(Option<i64>, i64),
}

pub(super) enum Command {
    Chat(ChatWork),
    Save(i64, Box<Draft>),
    Load,
    Import(PathBuf),
    Connect(Provider),
    Disconnect(Provider),
    Normalize(Provider),
    Confirm(bool),
    Delete,
    Discard,
    Prepare(u64, Scope, Vec<i64>),
    Review(Review),
    Acknowledge,
}

struct State {
    workspace: Workspace,
    accounts: [bool; 2],
    activity: Vec<Activity>,
}
enum Update {
    ChatProgress(Progress),
    ChatList(Chats),
    ChatReady(Box<History>, Vec<Activity>),
    ChatError(String),
    Ready(Box<State>),
    Finished(String, Option<String>),
    Problem(String),
    Progress(usize, usize),
    Saved(i64),
    Open(String),
    Prepared(u64, Scope, j1r::retrieval::Shortlist),
}

pub(super) struct Hub {
    queue: mpsc::Sender<(i64, Command)>,
    updates: mpsc::Receiver<Update>,
    stop: Arc<AtomicBool>,
    pub work: Workspace,
    pub offline: bool,
    pub busy: Option<String>,
    pub can_stop: bool,
    pub message: Option<(String, bool)>,
    pub accounts: [bool; 2],
    pub activity: Vec<Activity>,
    pub provider: Provider,
    pub model: Classifier,
    pub access: bool,
    pub accurate: bool,
    pub delete: bool,
    pub discard: bool,
    pub reviewed_only: bool,
    pub matches: Option<Matches>,
    pub ranked: bool,
    pub preview: Option<Review>,
    pub save_error: bool,
    pub saved: i64,
}
impl Hub {
    pub fn start(ctx: &Context, path: PathBuf, db: &Store, offline: bool) -> Result<Self> {
        let work = db.workspace()?;
        let saved = work.version;
        let ranked = work.current.is_some();
        let model = db
            .preference("classifier")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let provider = db
            .preference("normalizer")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let activity = db.activity()?;
        let (queue, inbox) = mpsc::channel::<(i64, Command)>();
        let (outbox, updates) = mpsc::channel::<Update>();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let ctx = ctx.clone();
        let load_accounts = path.as_os_str() != ":memory:";
        let mut db = Store::connect(&path)?;
        std::thread::Builder::new()
            .name("profile-models".into())
            .spawn(move || {
                let send = |update| {
                    let _ = outbox.send(update);
                    ctx.request_repaint();
                };
                let client = if offline {
                    None
                } else {
                    j1r::store::default_path()
                        .ok()
                        .and_then(|p| Live::new(p.with_file_name("accounts")).ok())
                };
                let accounts = || {
                    [Provider::ChatGpt, Provider::OpenRouter]
                        .map(|p| client.as_ref().is_some_and(|v| v.connected(p)))
                };
                let live = || {
                    client
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("Models are unavailable offline."))
                };
                let reload = |db: &Store| -> Result<()> {
                    send(Update::Ready(Box::new(State {
                        workspace: db.workspace()?,
                        accounts: accounts(),
                        activity: db.activity()?,
                    })));
                    Ok(())
                };
                // Initial account state cannot replace a draft already being edited.
                for (version, cmd) in inbox {
                    if let Command::Save(v, d) = cmd {
                        match db.save_draft(v, Some(&d)) {
                            Ok(()) => send(Update::Saved(v + 1)),
                            Err(e) => send(Update::Problem(e.to_string())),
                        }
                        continue;
                    }
                    if let Command::Chat(work) = cmd {
                        let result = (|| -> Result<_> {
                            let history = match work {
                                ChatWork::Ask(task) => {
                                    let client = live()?;
                                    anyhow::ensure!(
                                        client.connected(task.provider),
                                        "Connect {} in Model access.",
                                        task.provider.name()
                                    );
                                    db.ask(
                                        &task,
                                        &mut client.conversation(),
                                        &Sandbox::installed()?,
                                        &cancelled,
                                        |p| send(Update::ChatProgress(p)),
                                    )?
                                }
                                ChatWork::List(profile, page) => {
                                    return db.agent_chats(profile, page).map(Update::ChatList);
                                }
                                ChatWork::Load(profile, thread) => {
                                    db.agent_history(profile, thread)?
                                }
                                ChatWork::Remove(profile, thread) => {
                                    db.delete_chat(profile, thread)?;
                                    db.agent_history(profile, None)?
                                }
                            };
                            Ok(Update::ChatReady(Box::new(history), db.activity()?))
                        })();
                        send(result.unwrap_or_else(|e| Update::ChatError(e.to_string())));
                        continue;
                    }
                    if let Command::Prepare(serial, scope, ids) = cmd {
                        match db.shortlist(scope, &ids) {
                            Ok(list) => send(Update::Prepared(serial, scope, list)),
                            Err(e) => send(Update::Problem(e.to_string())),
                        }
                        continue;
                    }
                    let result = (|| -> Result<(String, Option<String>)> {
                        if matches!(
                            cmd,
                            Command::Connect(Provider::OpenRouter)
                                | Command::Disconnect(Provider::OpenRouter)
                        ) {
                            // All catalogs share one account. A grant for the
                            // previous account must never follow a sign-in.
                            let primary = j1r::store::default_path()?;
                            if path == primary {
                                db.revoke_daily_reviews()?;
                            } else if primary.is_file() {
                                Store::connect(&primary)?.revoke_daily_reviews()?;
                            }
                        }
                        let msg = match cmd {
                            Command::Save(..) | Command::Prepare(..) | Command::Chat(_) => {
                                unreachable!()
                            }
                            Command::Load => String::new(),
                            Command::Import(path) => {
                                return Ok((
                                    "Résumé loaded locally.".into(),
                                    Some(read_file(&path)?),
                                ));
                            }
                            Command::Connect(p) => {
                                live()?.connect(p, |url| send(Update::Open(url)), &cancelled)?;
                                format!("{} connected.", p.name())
                            }
                            Command::Disconnect(p) => {
                                live()?.disconnect(p)?;
                                format!("{} disconnected on this Mac.", p.name())
                            }
                            Command::Acknowledge => {
                                db.acknowledge_call()?;
                                "Acknowledged. No request was repeated.".into()
                            }
                            Command::Discard => {
                                db.save_draft(version, None)?;
                                "Draft discarded.".into()
                            }
                            Command::Delete => {
                                db.delete_profile(version)?;
                                "Profile and reviews removed.".into()
                            }
                            Command::Confirm(accurate) => {
                                db.confirm(version, accurate)?;
                                "Profile confirmed. Best matches are ready.".into()
                            }
                            Command::Normalize(p) => {
                                db.normalize(version, p, live()?)?;
                                "Draft ready. Check each field against your résumé.".into()
                            }
                            Command::Review(plan) => {
                                let live = live()?;
                                let reader = Reader::new()?;
                                let total = plan.jobs.len();
                                let done = db.review(
                                    &plan,
                                    live,
                                    Some(&reader),
                                    || cancelled.load(Ordering::Acquire),
                                    |n| send(Update::Progress(n, total)),
                                )?;
                                format!("Reviewed {done} of {total} jobs. Results saved.")
                            }
                        };
                        Ok((msg, None))
                    })();
                    if let Err(e) = reload(&db) {
                        send(Update::Problem(e.to_string()));
                        continue;
                    }
                    match result {
                        Ok((msg, text)) => send(Update::Finished(msg, text)),
                        Err(e) => send(Update::Problem(e.to_string())),
                    }
                }
            })?;
        let mut h = Self {
            queue,
            updates,
            stop,
            work,
            offline,
            busy: None,
            can_stop: false,
            message: None,
            accounts: [false; 2],
            activity,
            provider,
            model,
            access: false,
            accurate: false,
            delete: false,
            matches: None,
            ranked,
            discard: false,
            reviewed_only: false,
            preview: None,
            save_error: false,
            saved,
        };
        if load_accounts {
            h.run(Command::Load);
        }
        Ok(h)
    }
    pub fn scope(&self) -> Option<Scope> {
        self.work
            .current
            .as_ref()
            .filter(|_| self.ranked)
            .map(|r| Scope {
                profile: r.id,
                model: self.model,
                reviewed_only: self.reviewed_only,
            })
    }
    pub fn connected(&self, p: Provider) -> bool {
        self.accounts[usize::from(p == Provider::OpenRouter)]
    }
    pub fn persist(&mut self) {
        if self.save_error {
            return;
        }
        if let Some(draft) = self.work.draft.clone() {
            let v = self.work.version;
            if self
                .queue
                .send((v, Command::Save(v, Box::new(draft))))
                .is_ok()
            {
                self.work.version += 1;
            } else {
                self.message = Some(("Draft not saved. Restart Job Index.".into(), true));
                self.save_error = true;
            }
        }
    }
    pub fn run(&mut self, cmd: Command) {
        if self.busy.is_some() {
            return;
        }
        self.can_stop = matches!(
            cmd,
            Command::Connect(_) | Command::Review(_) | Command::Chat(ChatWork::Ask(_))
        );
        self.stop.store(false, Ordering::Release);
        self.message = None;
        self.busy = Some(
            match &cmd {
                Command::Chat(ChatWork::Ask(_)) => "Searching with the agent…",
                Command::Chat(_) => "Opening chat…",
                Command::Connect(_) => "Finish signing in with your browser…",
                Command::Import(_) => "Reading résumé on this device…",
                Command::Normalize(_) => "Organizing résumé…",
                Command::Prepare(..) => "Comparing descriptions locally…",
                Command::Review(_) => "Reviewing jobs…",
                _ => "Updating…",
            }
            .into(),
        );
        if self.queue.send((self.work.version, cmd)).is_err() {
            self.busy = None;
            self.message = Some(("Model worker unavailable. Reopen the app.".into(), true));
        }
    }
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Release)
    }
}

impl Desktop {
    pub(super) fn poll_hub(&mut self, ctx: &Context) {
        while let Ok(update) = self.hub.updates.try_recv() {
            match update {
                Update::ChatProgress(p) => self.agent.progress(p),
                Update::ChatList(chats) => {
                    self.hub.busy = None;
                    self.agent.listed(chats);
                }
                Update::ChatReady(history, activity) => {
                    self.hub.busy = None;
                    self.hub.can_stop = false;
                    self.hub.activity = activity;
                    self.agent.ready(*history);
                }
                Update::ChatError(msg) => {
                    self.hub.busy = None;
                    self.hub.can_stop = false;
                    self.agent.problem(msg);
                }
                Update::Prepared(serial, scope, list) => {
                    self.hub.busy = None;
                    if self.tab != Tab::Search
                        || serial != self.serial
                        || self.hub.scope() != Some(scope)
                        || self.debounce.is_some()
                    {
                        continue;
                    }
                    if list.jobs.is_empty() {
                        self.toast("These jobs changed. Refresh and try again.", true);
                        continue;
                    }
                    if let Some(m) = &mut self.hub.matches {
                        m.pending = list.jobs;
                        m.labels = list.labels;
                        self.hub.preview = Some(Review {
                            scope,
                            jobs: m.pending.iter().take(6).copied().collect(),
                        });
                    }
                }
                Update::Open(url) => ctx.open_url(OpenUrl::new_tab(url)),
                Update::Progress(n, total) => {
                    self.hub.busy = Some(format!("Reviewed {n} of {total}…"))
                }
                Update::Saved(v) => self.hub.saved = v,
                Update::Ready(state) => {
                    let previous = self.hub.work.current.as_ref().map(|r| r.id);
                    self.hub.work = state.workspace;
                    self.hub.saved = self.hub.work.version;
                    self.hub.accounts = state.accounts;
                    self.hub.activity = state.activity;
                    self.hub.save_error = false;
                    if previous != self.hub.work.current.as_ref().map(|r| r.id) {
                        self.agent.reset();
                        self.daily.reset();
                        self.hub.ranked = self.hub.work.current.is_some();
                        self.hub.matches = None;
                        self.hub.accurate = false;
                        self.hub.delete = false;
                        self.hub.reviewed_only = false;
                        self.hub.access = false;
                        if self.hub.ranked {
                            self.criteria.open = true;
                        }
                        self.search(false);
                    }
                }
                Update::Finished(message, import) => {
                    self.hub.busy = None;
                    if let Some(text) = import {
                        self.hub.work.draft.get_or_insert_default().text = text;
                        self.hub.persist();
                    }
                    if !message.is_empty() {
                        if self.tab == Tab::Search {
                            self.toast(&message, false);
                        }
                        self.hub.message = Some((message.clone(), false));
                    }
                    if self.picks.is_some() && !message.is_empty() {
                        self.reload_picks();
                    } else if self.hub.ranked && self.tab == Tab::Search && !message.is_empty() {
                        self.search(false)
                    }
                }
                Update::Problem(msg) => {
                    if self.hub.busy.is_none() {
                        self.hub.save_error = true;
                    }
                    self.hub.busy = None;
                    if self.tab == Tab::Search {
                        self.toast(&msg, true);
                        if self.picks.is_some() {
                            self.reload_picks();
                        } else if self.hub.ranked {
                            self.search(false)
                        }
                    }
                    self.hub.message = Some((msg, true));
                }
            }
        }
    }
}
