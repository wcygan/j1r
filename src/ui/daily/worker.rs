use super::{
    background::{self, Status},
    *,
};
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
};

pub(super) enum Request {
    Load(Option<i64>),
    Preview(u64, Option<i64>, Box<Plan>),
    Save(Option<i64>, Option<SearchKey>, Box<Plan>),
    Pause(Option<i64>, SearchKey, bool),
    Remove(Option<i64>, SearchKey),
    Check(Option<i64>, SearchKey, Trigger),
    Rate(Option<i64>, (i64, i64), Option<Mark>),
    Open(Option<i64>, i64),
    Background(bool),
    Budget(i64, SearchKey, Option<j1r::models::Classifier>),
}
pub(super) struct Snapshot {
    pub inbox: Inbox,
    pub background: Status,
    pub notice: Option<String>,
    pub saved: bool,
    pub activity: Option<Vec<j1r::models::Activity>>,
}
pub(super) enum Update {
    Checked(Result<usize>),
    Preview(u64, Result<Report>),
    Finished(Result<Box<Snapshot>>),
    Automatic(Result<Box<Snapshot>>),
}

struct Worker<'a> {
    db: Store,
    path: &'a Path,
    offline: bool,
    selected: Option<i64>,
    background: Status,
}
impl Worker<'_> {
    fn execute(&mut self, req: Request) -> Result<Box<Snapshot>> {
        use Request::*;
        let mut saved = false;
        let message = match req {
            Load(id) => {
                self.selected = id;
                None
            }
            Save(profile, key, plan) => {
                self.selected = Some(self.db.save_search(profile, key, &plan, now())?);
                saved = true;
                Some("Search saved".into())
            }
            Pause(profile, key, pause) => {
                self.db.pause_search(profile, key, pause, now())?;
                Some(
                    if pause {
                        "Daily search paused"
                    } else {
                        "Daily search resumed"
                    }
                    .into(),
                )
            }
            Remove(profile, key) => {
                self.db.delete_search(profile, key)?;
                self.selected = None;
                Some("Search removed. Your feedback is still available.".into())
            }
            Rate(profile, key, mark) => {
                self.db.rate_job(profile, key, mark, now())?;
                Some(
                    match mark {
                        Some(Mark::Saved) => "Saved · Future shortlists will favor similar jobs",
                        Some(Mark::Dismissed) => "Dismissed · Undo in Feedback",
                        Some(Mark::SavedMore) => "Saved · Favoring similar jobs",
                        Some(Mark::SavedLess) => "Saved · Showing fewer similar jobs",
                        Some(Mark::More) => "Future shortlists will favor similar jobs",
                        Some(Mark::Less) => "Future shortlists will show fewer similar jobs",
                        None => "Feedback removed",
                    }
                    .into(),
                )
            }
            Check(profile, key, kind) => {
                let report = self
                    .db
                    .run_search(profile, key, kind, now())?
                    .unwrap_or_default();
                Some(if kind == Trigger::Rerank {
                    format!(
                        "Re-ranked {} jobs with your latest feedback",
                        report.inspected
                    )
                } else if report.new + report.changed == 0 {
                    "No new or changed jobs since the last check".into()
                } else {
                    format!(
                        "{} new · {} changed · {} shortlisted",
                        report.new,
                        report.changed,
                        report.picks.len()
                    )
                })
            }
            Open(profile, id) => {
                self.db.open_delivery(profile, id)?;
                None
            }
            Budget(profile, key, model) => {
                if model.is_some() {
                    anyhow::ensure!(
                        !self.offline && self.path == j1r::store::default_path()?,
                        "Scheduled reviews require the default index."
                    );
                }
                self.db.set_daily_review(profile, key, model)?;
                Some(
                    if model.is_some() {
                        "One review request per day approved"
                    } else {
                        "Scheduled reviews switched off"
                    }
                    .into(),
                )
            }
            Background(activate) => {
                anyhow::ensure!(
                    !self.offline,
                    "Reopen the installed app online to manage background access."
                );
                self.background = background::service(self.path, Some(activate))?;
                None
            }
            Preview(..) => unreachable!(),
        };
        self.snapshot(message, saved)
    }
    fn snapshot(&mut self, notice: Option<String>, saved: bool) -> Result<Box<Snapshot>> {
        let inbox = self.db.daily_inbox(self.selected, now())?;
        self.selected = inbox.current;
        let activity = inbox
            .searches
            .iter()
            .any(|s| s.last_review.is_some())
            .then(|| self.db.activity())
            .transpose()?;
        Ok(Box::new(Snapshot {
            inbox,
            activity,
            background: self.background,
            notice,
            saved,
        }))
    }
    fn tick(&mut self) -> Result<Box<Snapshot>> {
        if !self.offline {
            self.background = background::service(self.path, None).unwrap_or(Status::Unavailable);
        }
        self.snapshot(None, false)
    }
}

// On wake or relaunch the normal board scheduler may be updating an old
// snapshot. Give it one pulse before publishing. A network outage must not
// postpone local delivery indefinitely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pulse {
    Idle,
    Refreshing,
    Deliver,
}

impl Pulse {
    fn next(self, inbox: &Inbox, at: i64) -> Self {
        let due = inbox
            .searches
            .iter()
            .any(|s| s.schedule.next().ok().flatten().is_some_and(|t| t <= at));
        if !due {
            return Self::Idle;
        }
        let stale = inbox
            .last_sync
            .is_none_or(|last| at - last > 10 * j1r::MINUTE);
        if self == Self::Idle && stale && inbox.automatic {
            return Self::Refreshing;
        }
        Self::Deliver
    }
}

pub(super) fn start(
    ctx: &Context,
    path: PathBuf,
    offline: bool,
) -> Result<(Sender<Request>, Receiver<Update>)> {
    let db = Store::connect(&path)?;
    let ctx = ctx.clone();
    let (send, rx) = mpsc::channel();
    let (tx, updates) = mpsc::channel();
    // A provider timeout must never block the editor, a pause, or revoking
    // permission. Only one pulse can be queued behind an in-flight check.
    let (pulse, ticks) = mpsc::sync_channel::<()>(1);
    if !offline {
        let mut runner = Store::connect(&path)?;
        let (out, wake) = (tx.clone(), ctx.clone());
        std::thread::Builder::new()
            .name("daily-delivery".into())
            .spawn(move || {
                while ticks.recv().is_ok() {
                    let result = runner.run_due_online();
                    if matches!(result, Ok(0)) {
                        continue;
                    }
                    if out.send(Update::Checked(result)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            })?;
    }
    std::thread::Builder::new()
        .name("daily-search".into())
        .spawn(move || {
            let mut worker = Worker {
                db,
                path: &path,
                offline,
                selected: None,
                background: Status::Unavailable,
            };
            let mut next = Instant::now();
            let mut state = Pulse::Idle;
            loop {
                let update = if Instant::now() >= next {
                    next = Instant::now() + Duration::from_secs(30);
                    let result = worker.tick();
                    if !worker.offline
                        && let Ok(snapshot) = &result
                    {
                        state = state.next(&snapshot.inbox, now());
                        if state == Pulse::Deliver {
                            let _ = pulse.try_send(());
                        }
                    }
                    Update::Automatic(result)
                } else {
                    match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                        Ok(Request::Preview(ticket, profile, plan)) => {
                            Update::Preview(ticket, worker.db.preview_daily(profile, &plan, now()))
                        }
                        // A read receipt must not block a first click on a job.
                        Ok(req @ Request::Open(..)) => Update::Automatic(worker.execute(req)),
                        Ok(req) => Update::Finished(worker.execute(req)),
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                };
                if tx.send(update).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        })?;
    Ok((send, updates))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_board_data_gets_only_one_pulse_to_refresh() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        let t = now();
        db.save_search(
            None,
            None,
            &Plan::from_filters(Criteria::default()),
            t - 2 * j1r::DAY,
        )?;
        let mut inbox = db.daily_inbox(None, t)?;
        assert!(inbox.automatic);
        assert_eq!(Pulse::Idle.next(&inbox, t), Pulse::Refreshing);
        assert_eq!(Pulse::Refreshing.next(&inbox, t), Pulse::Deliver);
        assert_eq!(Pulse::Deliver.next(&inbox, t), Pulse::Deliver);
        inbox.automatic = false;
        assert_eq!(Pulse::Idle.next(&inbox, t), Pulse::Deliver);
        inbox.automatic = true;
        inbox.last_sync = Some(t - 1);
        assert_eq!(Pulse::Idle.next(&inbox, t), Pulse::Deliver);
        db.run_due(t)?;
        let caught_up = db.daily_inbox(None, t)?;
        for state in [Pulse::Idle, Pulse::Refreshing, Pulse::Deliver] {
            assert_eq!(state.next(&caught_up, t), Pulse::Idle);
        }
        Ok(())
    }

    #[test]
    fn foreground_thread_publishes_a_due_search_without_board_or_model_access() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("app.db");
        let mut db = Store::open(&path)?;
        db.save_preference("automatic", "off")?;
        let plan = Plan::from_filters(Criteria::default());
        db.save_search(None, None, &plan, now() - 2 * j1r::DAY)?;
        let ctx = Context::default();
        let (tx, rx) = start(&ctx, path, false)?;
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let event = rx.recv_timeout(until.saturating_duration_since(Instant::now()))?;
            if let Update::Checked(result) = event {
                assert_eq!(result?, 1);
                break;
            }
        }
        tx.send(Request::Load(None))?;
        let Update::Finished(result) = rx.recv_timeout(Duration::from_secs(2))? else {
            panic!("Expected snapshot")
        };
        let snapshot = result?;
        assert_eq!(snapshot.inbox.history.len(), 2);
        assert!(snapshot.inbox.history[0].report.picks.is_empty());
        assert!(db.activity()?.is_empty());
        assert_eq!(db.run_due(now())?, 0);
        Ok(())
    }
}
