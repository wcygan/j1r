use super::{
    Delivery, HISTORY, Inbox, Key, MAX_SEARCHES, Plan, Report, Schedule, Search, Store, feedback,
    rank, schedule::Event,
};
use crate::{DAY, models::Classifier};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Scheduled,
    Check,
    Rerank,
}

pub(super) fn owner(db: &Connection, profile: Option<i64>) -> Result<()> {
    let latest = db.query_row("SELECT max(id) FROM profile_revisions", [], |r| {
        r.get::<_, Option<i64>>(0)
    })?;
    ensure!(profile == latest, "Your profile changed. Reopen Daily.");
    Ok(())
}

pub(super) fn classifier(db: &Connection) -> Result<Classifier> {
    Ok(db
        .query_row(
            "SELECT value FROM preferences WHERE key='classifier'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

pub(super) fn generation(db: &Connection) -> Result<i64> {
    Ok(db.query_row("SELECT generation FROM daily_state", [], |r| r.get(0))?)
}

pub(super) fn searches(db: &Connection, profile: Option<i64>) -> Result<Vec<Search>> {
    let mut q = db.prepare_cached(
        "SELECT s.id,version,plan,active_since,checked,
        (SELECT count(*) FROM daily_runs r WHERE r.search=s.id AND opened=0),
        l.model,l.day,m.outcome,m.usd
        FROM daily_searches s LEFT JOIN daily_limits l ON s.id=l.search LEFT JOIN model_calls m ON l.last_call=m.id WHERE profile IS ? ORDER BY s.id DESC",
    )?;
    let mut rows = q.query([profile])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let plan: Plan = serde_json::from_str(&r.get::<_, String>(2)?)?;
        let schedule = match (plan.minute, r.get::<_, Option<i64>>(3)?) {
            (None, _) => Schedule::Manual,
            (Some(minute), Some(since)) => Schedule::Active { minute, since },
            (Some(minute), None) => Schedule::Paused { minute },
        };
        out.push(Search {
            key: Key {
                id: r.get(0)?,
                version: r.get(1)?,
            },
            plan,
            schedule,
            checked: r.get(4)?,
            unread: r.get(5)?,
            review_model: r.get(6)?,
            last_review: if let Some(day) = r.get(7)? {
                Some((day, r.get(8)?, r.get(9)?))
            } else {
                None
            },
        });
    }
    Ok(out)
}

pub(super) fn get(db: &Connection, profile: Option<i64>, key: Key) -> Result<Search> {
    owner(db, profile)?;
    searches(db, profile)?
        .into_iter()
        .find(|s| s.key == key)
        .context("This search changed in another window. Reload Daily.")
}
fn active(s: Schedule) -> Option<i64> {
    if let Schedule::Active { since, .. } = s {
        Some(since)
    } else {
        None
    }
}

fn history(db: &Connection, id: i64, now: i64) -> Result<Vec<Delivery>> {
    let mut q = db.prepare_cached(
        "SELECT id,at,opened,report,earlier FROM daily_runs WHERE search=? ORDER BY id DESC LIMIT ?",
    )?;
    let mut verify=db.prepare_cached("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=? AND revision=? AND closed IS NULL AND us=1 AND posted BETWEEN ? AND ?)")?;
    let mut rows = q.query(params![id, HISTORY])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let mut report: Report = serde_json::from_str(&r.get::<_, String>(3)?)?;
        for pick in &mut report.picks {
            let j = &pick.job;
            pick.stale = !verify
                .query_row(params![j.id, j.revision, now - 30 * DAY, now], |r| {
                    r.get::<_, bool>(0)
                })?;
        }
        out.push(Delivery {
            id: r.get(0)?,
            at: r.get(1)?,
            unread: !r.get::<_, bool>(2)?,
            earlier: r.get(4)?,
            report,
        });
    }
    Ok(out)
}

// Recheck all interactive writes and scheduled completions under the same
// short writer lock. A losing worker cannot advance a cursor or duplicate a
// delivery. Unrelated index activity doesn't force expensive retries.
fn publish(
    db: &Connection,
    key: Key,
    schedule: Schedule,
    at: i64,
    batch: &rank::Batch,
    unread: bool,
) -> Result<()> {
    ensure!(
        generation(db)? == batch.feedback_version,
        "Feedback changed while ranking. Run this search again."
    );
    ensure!(db.execute("UPDATE daily_searches SET version=version+1,checked=?,active_since=? WHERE id=? AND version=?",
        params![at,active(schedule),key.id,key.version])?==1,"This search was already checked or edited.");
    let mut check = db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM jobs WHERE id=? AND revision=? AND closed IS NULL AND us=1)",
    )?;
    for pick in &batch.report.picks {
        ensure!(
            check.query_row(params![pick.job.id, pick.job.revision], |r| r
                .get::<_, bool>(0))?,
            "A selected job changed during ranking. Check again."
        );
    }
    batch.checkpoint.save(db, key.id)?;
    db.execute(
        "INSERT INTO daily_runs(search,at,opened,report) VALUES(?,?,?,?)",
        params![
            key.id,
            at,
            !unread || batch.report.picks.is_empty(),
            serde_json::to_string(&batch.report)?
        ],
    )?;
    db.execute("DELETE FROM daily_runs WHERE search=?1 AND id IN (SELECT id FROM daily_runs WHERE search=?1 ORDER BY id DESC LIMIT -1 OFFSET ?2)",params![key.id,HISTORY])?;
    Ok(())
}

impl Store {
    pub fn daily_inbox(&self, selected: Option<i64>, now: i64) -> Result<Inbox> {
        let tx = self.db.unchecked_transaction()?;
        let profile = tx.query_row("SELECT max(id) FROM profile_revisions", [], |r| r.get(0))?;
        let searches = searches(&tx, profile)?;
        let current = searches
            .iter()
            .find(|s| Some(s.key.id) == selected)
            .or_else(|| searches.iter().find(|s| s.unread > 0))
            .or_else(|| searches.first())
            .map(|s| s.key.id);
        let history = current
            .map(|id| history(&tx, id, now))
            .transpose()?
            .unwrap_or_default();
        let last_sync = tx.query_row(
            "SELECT max(last_ok) FROM sources WHERE enabled=1",
            [],
            |r| r.get(0),
        )?;
        let automatic = self.preference("automatic")?.as_deref() != Some("off");
        let mut out = Inbox {
            profile,
            searches,
            current,
            history,
            last_sync,
            automatic,
            ..Default::default()
        };
        feedback::list(&tx, &mut out, now)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn preview_daily(&self, profile: Option<i64>, plan: &Plan, now: i64) -> Result<Report> {
        self.personalized(profile, plan, now, usize::from(plan.size))
    }

    /// The agent can reduce up to 100 results in Code Mode. A saved list is
    /// still limited to its explicit size (1–25).
    pub(crate) fn personalized(
        &self,
        profile: Option<i64>,
        plan: &Plan,
        now: i64,
        limit: usize,
    ) -> Result<Report> {
        ensure!((1..=100).contains(&limit), "Use a limit of 1–100.");
        self.validate_search(plan)?;
        let tx = self.db.unchecked_transaction()?;
        owner(&tx, profile)?;
        let batch = rank::rank(&tx, profile, plan, None, now, limit)?;
        tx.commit()?;
        Ok(batch.report)
    }

    /// Create and deliver together. Editing only the name/time leaves
    /// existing results and their checkpoint intact. Filter edits start afresh.
    pub fn save_search(
        &mut self,
        profile: Option<i64>,
        editing: Option<Key>,
        plan: &Plan,
        at: i64,
    ) -> Result<i64> {
        self.validate_search(plan)?;
        let read = self.db.unchecked_transaction()?;
        owner(&read, profile)?;
        let old = editing.map(|key| get(&read, profile, key)).transpose()?;
        let reset = old.as_ref().is_none_or(|s| !s.plan.same_pool(plan));
        let rank_now = old.as_ref().is_none_or(|s| !s.plan.same_preview(plan));
        let batch = rank_now
            .then(|| rank::rank(&read, profile, plan, None, at, usize::from(plan.size)))
            .transpose()?;
        read.commit()?;
        let schedule = match old.as_ref() {
            Some(s) if s.plan.minute == plan.minute => s.schedule,
            Some(s) if matches!(s.schedule, Schedule::Paused { .. }) && plan.minute.is_some() => {
                Schedule::Paused {
                    minute: plan.minute.unwrap(),
                }
            }
            _ => Schedule::start(plan.minute, at),
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        owner(&tx, profile)?;
        let raw = serde_json::to_string(plan)?;
        let key = if let Some(key) = editing {
            get(&tx, profile, key)?;
            if reset {
                // Keep the last 30 deliveries available. Only the new pool
                // participates in incremental matching from this point on.
                tx.execute(
                    "UPDATE daily_runs SET opened=1,earlier=1 WHERE search=? AND earlier=0",
                    [key.id],
                )?;
            }
            tx.execute(
                "UPDATE daily_searches SET version=version+1,plan=?,active_since=? WHERE id=?",
                params![raw, active(schedule), key.id],
            )?;
            Key {
                id: key.id,
                version: key.version + 1,
            }
        } else {
            let existing = searches(&tx, profile)?;
            if let Some(s) = existing.iter().find(|s| s.plan == *plan) {
                // Opening the very same chat proposal twice is idempotent,
                // including a concurrent save from a second window.
                return Ok(s.key.id);
            }
            ensure!(
                existing.len() < MAX_SEARCHES,
                "You can keep up to {MAX_SEARCHES} searches."
            );
            tx.execute(
                "INSERT INTO daily_searches(profile,plan,active_since) VALUES(?,?,?)",
                params![profile, raw, active(schedule)],
            )?;
            Key {
                id: tx.last_insert_rowid(),
                version: 1,
            }
        };
        if let Some(batch) = batch {
            publish(&tx, key, schedule, at, &batch, false)?;
        }
        tx.commit()?;
        Ok(key.id)
    }

    pub fn pause_search(
        &mut self,
        profile: Option<i64>,
        key: Key,
        paused: bool,
        at: i64,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let s = get(&tx, profile, key)?;
        let schedule = s
            .schedule
            .transition(if paused { Event::Pause } else { Event::Resume }, at)?
            .context("This search is already paused or isn’t scheduled.")?;
        tx.execute(
            "UPDATE daily_searches SET version=version+1,active_since=? WHERE id=?",
            params![active(schedule), key.id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_search(&mut self, profile: Option<i64>, key: Key) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        get(&tx, profile, key)?;
        tx.execute("DELETE FROM daily_searches WHERE id=?", [key.id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn open_delivery(&self, profile: Option<i64>, id: i64) -> Result<()> {
        self.db.execute("UPDATE daily_runs SET opened=1 WHERE id=? AND opened=0 AND search IN (SELECT id FROM daily_searches WHERE profile IS ?)",params![id,profile])?;
        Ok(())
    }
}

impl Store {
    pub fn run_search(
        &mut self,
        profile: Option<i64>,
        key: Key,
        kind: Trigger,
        at: i64,
    ) -> Result<Option<Report>> {
        let read = self.db.unchecked_transaction()?;
        owner(&read, profile)?;
        let Some(search) = searches(&read, profile)?.into_iter().find(|s| s.key == key) else {
            ensure!(
                kind == Trigger::Scheduled,
                "The search changed. Reload Daily."
            );
            return Ok(None);
        };
        search.plan.validate()?;
        let event = if kind == Trigger::Scheduled {
            Event::Due
        } else {
            Event::Check
        };
        let Some(schedule) = search.schedule.transition(event, at)? else {
            return Ok(None);
        };
        let incremental = (kind != Trigger::Rerank).then_some(key.id);
        let mut batch = rank::rank(
            &read,
            profile,
            &search.plan,
            incremental,
            at,
            usize::from(search.plan.size),
        )?;
        batch.report.reranked = kind == Trigger::Rerank;
        read.commit()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if kind == Trigger::Scheduled && !searches(&tx, profile)?.iter().any(|s| s.key == key) {
            return Ok(None);
        }
        owner(&tx, profile)?;
        if super::budget::recently_pending(&tx, key.id)? {
            ensure!(
                kind == Trigger::Scheduled,
                "A scheduled review is finishing. Try again shortly."
            );
            return Ok(None);
        }
        if kind == Trigger::Check
            && batch.report.new + batch.report.changed == 0
            && search.schedule == schedule
        {
            // Leave the last useful list in place on repeated manual checks.
            batch.checkpoint.save(&tx, key.id)?;
            ensure!(tx.execute("UPDATE daily_searches SET version=version+1,checked=? WHERE id=? AND version=?",params![at,key.id,key.version])?==1,"Search changed. Refresh Daily.");
        } else {
            publish(&tx, key, schedule, at, &batch, kind == Trigger::Scheduled)?;
        }
        tx.commit()?;
        Ok(Some(batch.report))
    }

    pub fn daily_active(&self) -> Result<bool> {
        Ok(self.db.query_row("SELECT EXISTS(SELECT 1 FROM daily_searches WHERE active_since IS NOT NULL AND profile IS (SELECT max(id) FROM profile_revisions))",[],|r|r.get(0))?)
    }

    pub fn run_due(&mut self, at: i64) -> Result<usize> {
        let profile = self
            .db
            .query_row("SELECT max(id) FROM profile_revisions", [], |r| r.get(0))?;
        let mut runs = 0;
        let mut error = None;
        for s in searches(&self.db, profile)? {
            if s.schedule.next()?.is_some_and(|next| next <= at) {
                match self.run_search(profile, s.key, Trigger::Scheduled, at) {
                    Ok(Some(_)) => runs += 1,
                    Ok(None) => (),
                    Err(e) => error = Some(e),
                }
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
        Ok(runs)
    }
}

impl Store {
    /// The model receives only public posting data after the usual scope
    /// and revision checks. Keep names, learned features and ratings local.
    pub(crate) fn daily_references(&self, profile: Option<i64>) -> Result<Vec<(i64, i64)>> {
        let tx = self.db.unchecked_transaction()?;
        owner(&tx, profile)?;
        let mut q=tx.prepare("SELECT DISTINCT j.id,j.revision
            FROM daily_runs r JOIN daily_searches s ON s.id=r.search, json_each(r.report,'$.picks') p
            JOIN jobs j ON j.id=json_extract(p.value,'$.job.id') AND j.revision=json_extract(p.value,'$.job.revision')
            WHERE s.profile IS ? AND r.id=(SELECT max(id) FROM daily_runs WHERE search=s.id)
            AND NOT EXISTS(SELECT 1 FROM daily_feedback f WHERE f.job=j.id AND f.mark IN ('dismissed','less'))
            ORDER BY r.at DESC,p.key LIMIT 600")?;
        let keys = q
            .query_map([profile], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(keys)
    }
}
