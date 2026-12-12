use super::PAGE;
use anyhow::Result;
use eframe::egui::Context;
use j1r::{
    boards::Reader,
    matching::{Matches, Scope},
    model::Event,
    now,
    search::{Criteria, Cursor, JobDetail, Results},
    store::{Board, Store},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

pub struct Stats {
    pub boards: Vec<Board>,
    pub(super) collections: Vec<super::collections::Row>,
    pub weekly: Option<HashMap<String, usize>>,
    pub generation: i64,
}
impl Stats {
    pub fn read(db: &Store, with_weekly: bool) -> Result<Self> {
        let mut boards = db.boards()?;
        let counts = db.us_open_counts()?;
        for board in &mut boards {
            board.listed = counts.get(&board.id).copied().unwrap_or_default();
        }
        let mut stats = Self {
            collections: Vec::new(),
            generation: db.generation()?,
            boards,
            weekly: with_weekly
                .then(|| db.weekly_counts_for(now(), true))
                .transpose()?,
        };
        stats.collections = super::collections::summarize(&stats);
        Ok(stats)
    }
}

pub enum Request {
    Picks {
        serial: u64,
        keys: Vec<(i64, i64)>,
        scope: Option<Scope>,
    },
    Query {
        serial: u64,
        criteria: Criteria,
        cursor: Option<Cursor>,
        scope: Option<Scope>,
    },
    Refresh {
        with_weekly: bool,
    },
    Source(String, Event),
    Add(String, String),
    Preference(String, String),
    Detail(i64, i64),
}

pub enum Reply {
    Jobs(u64, bool, Results, Option<Matches>),
    Status(Option<Stats>),
    SearchFailed(u64, String),
    Body(i64, i64, Result<Box<JobDetail>, String>),
    Notice(String),
    Error(String),
    Silent,
}

pub struct Backend {
    send: Sender<Request>,
    latest: Arc<AtomicU64>,
    pub receive: Receiver<Reply>,
    pub descriptions: Option<Sender<(i64, i64)>>,
}

impl Backend {
    pub fn submit(&self, request: Request) -> bool {
        if let Request::Query { serial, .. } | Request::Picks { serial, .. } = &request {
            self.latest.store(*serial, Ordering::Relaxed);
        }
        self.send.send(request).is_ok()
    }

    pub fn start(ctx: &Context, path: PathBuf, mut db: Store, offline: bool) -> Result<Self> {
        let (send, inbox) = mpsc::channel::<Request>();
        let (outbox, receive) = mpsc::channel();
        let context = ctx.clone();
        let (details, queued) = mpsc::channel::<(i64, i64)>();
        if !offline {
            let outbox = outbox.clone();
            let context = ctx.clone();
            let mut db = Store::connect(&path)?;
            thread::Builder::new()
                .name("descriptions".into())
                .spawn(move || {
                    let mut reader = None;
                    while let Ok(request) = queued.recv() {
                        // Skip intermediate selections if a previous request was slow.
                        let (id, revision) = queued.try_iter().last().unwrap_or(request);
                        let result = (|| -> Result<JobDetail> {
                            if reader.is_none() {
                                reader = Some(Reader::new()?);
                            }
                            db.fetch_description(reader.as_ref().unwrap(), id, revision)?;
                            db.detail(id, Some(revision))
                        })();
                        if outbox
                            .send(Reply::Body(
                                id,
                                revision,
                                result.map(Box::new).map_err(|e| format!("{e:#}")),
                            ))
                            .is_err()
                        {
                            break;
                        }
                        context.request_repaint();
                    }
                })?;
        }
        let latest = Arc::new(AtomicU64::new(0));
        let active = latest.clone();
        thread::Builder::new()
            .name("search".into())
            .spawn(move || {
                let mut version = None;
                for req in inbox {
                    let serial = match &req {
                        Request::Query { serial, .. } | Request::Picks { serial, .. } => {
                            Some(*serial)
                        }
                        _ => None,
                    };
                    let result = (|| -> Result<Reply> {
                        Ok(match req {
                            Request::Picks {
                                serial,
                                keys,
                                scope,
                            } => {
                                let (results, matches) = db.agent_picks(&keys, scope)?;
                                Reply::Jobs(serial, false, results, matches)
                            }
                            Request::Query {
                                serial,
                                criteria,
                                cursor,
                                scope,
                            } => {
                                let current = active.clone();
                                if let Some(scope) = scope {
                                    let Some(page) = db.matches(&criteria, scope, now(), || {
                                        current.load(Ordering::Relaxed) != serial
                                    })?
                                    else {
                                        return Ok(Reply::Silent);
                                    };
                                    db.save_preference(
                                        super::SAVED_SEARCH,
                                        &serde_json::to_string(&criteria)?,
                                    )?;
                                    return Ok(Reply::Jobs(
                                        serial,
                                        false,
                                        page.results,
                                        Some(page.matches),
                                    ));
                                }
                                let Some(jobs) = db.search_while_current(
                                    &criteria,
                                    cursor.as_ref(),
                                    PAGE,
                                    now(),
                                    move || current.load(Ordering::Relaxed) != serial,
                                )?
                                else {
                                    return Ok(Reply::Silent);
                                };
                                if cursor.is_none() {
                                    db.save_preference(
                                        super::SAVED_SEARCH,
                                        &serde_json::to_string(&criteria)?,
                                    )?;
                                }
                                Reply::Jobs(serial, cursor.is_some(), jobs, None)
                            }
                            Request::Refresh { with_weekly } => {
                                // The moving seven-day window can change without a commit.
                                let before = db.data_version()?;
                                if !with_weekly && version == Some(before) {
                                    Reply::Status(None)
                                } else {
                                    let stats = Stats::read(&db, with_weekly)?;
                                    version = Some(before);
                                    Reply::Status(Some(stats))
                                }
                            }
                            Request::Detail(id, revision) => Reply::Body(
                                id,
                                revision,
                                db.detail(id, Some(revision))
                                    .map(Box::new)
                                    .map_err(|e| format!("{e:#}")),
                            ),
                            Request::Source(id, event) => {
                                version = None; // Same-connection writes do not bump data_version.
                                let status = db.control(&id, event, now())?;
                                Reply::Notice(format!("{id} · {status}"))
                            }
                            Request::Add(id, name) => {
                                version = None;
                                db.add(&id, &name, now())?;
                                Reply::Notice(format!("Tracking {name}"))
                            }
                            Request::Preference(key, value) => {
                                db.save_preference(&key, &value)?;
                                Reply::Silent
                            }
                        })
                    })();
                    let reply = match result {
                        Ok(Reply::Silent) => continue,
                        Ok(reply) => reply,
                        Err(e) => match serial {
                            Some(id) => Reply::SearchFailed(id, format!("{e:#}")),
                            None => Reply::Error(format!("{e:#}")),
                        },
                    };
                    if outbox.send(reply).is_err() {
                        break;
                    }
                    context.request_repaint();
                }
            })?;
        Ok(Self {
            send,
            latest,
            receive,
            descriptions: (!offline).then_some(details),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn unchanged_refresh_skips_rows_and_both_writers_invalidate() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("jobs.sqlite3");
        let mut external = Store::open(&path)?;
        let ui = Backend::start(
            &Context::default(),
            path.clone(),
            Store::connect(&path)?,
            true,
        )?;
        let request = |msg| -> Result<Reply> {
            assert!(ui.submit(msg));
            Ok(ui.receive.recv_timeout(Duration::from_secs(3))?)
        };
        let refresh = || request(Request::Refresh { with_weekly: false });
        assert!(matches!(refresh()?, Reply::Status(Some(_))));
        assert!(matches!(refresh()?, Reply::Status(None)));
        external.control("ashby:linear", Event::Disable, now())?;
        assert!(matches!(refresh()?, Reply::Status(Some(_))));
        assert!(matches!(
            request(Request::Source("ashby:linear".into(), Event::Enable))?,
            Reply::Notice(_)
        ));
        assert!(matches!(refresh()?, Reply::Status(Some(_))));
        assert!(matches!(
            request(Request::Refresh { with_weekly: true })?,
            Reply::Status(Some(Stats {
                weekly: Some(_),
                ..
            }))
        ));
        Ok(())
    }
}
