//! One optional decision batch per approved search and local calendar day.
//! The reservation and model-call intent commit together before dispatch.
//! Lost and invalid replies consume the allowance and revoke future requests.
use super::{Key, Schedule, Store, rank, store};
use crate::{
    matching::{Review, Scope},
    models::{Classifier, Live, Permit, Provider, Transport},
    now,
    store::default_path,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};

pub(crate) struct Charge {
    key: Key,
    profile: i64,
    feedback: i64,
    jobs: Vec<(i64, i64)>,
}

fn day() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

pub(super) fn recently_pending(db: &Connection, search: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM daily_limits l JOIN model_calls m ON m.id=l.last_call
        WHERE search=? AND outcome='pending' AND started>?)",
        params![search, now() - 150_000],
        |r| r.get(0),
    )?)
}
impl Charge {
    pub(crate) fn reserve(&self, db: &Connection, call: i64, model: &str) -> Result<()> {
        let search = store::get(db, Some(self.profile), self.key)?;
        ensure!(
            search.schedule.next()?.is_some_and(|next| next <= now()),
            "This search is no longer due."
        );
        ensure!(
            store::generation(db)? == self.feedback && store::classifier(db)?.id() == model,
            "The review context changed."
        );
        let mut current = db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM jobs
             WHERE id=? AND revision=? AND closed IS NULL AND us=1)",
        )?;
        for &(job, revision) in &self.jobs {
            ensure!(
                current.query_row(params![job, revision], |r| r.get::<_, bool>(0))?,
                "A job changed before review."
            );
        }
        ensure!(
            db.execute(
                "UPDATE daily_limits SET day=?1,last_call=?2
            WHERE search=?3 AND model=?4 AND (day IS NULL OR day<?1)",
                params![day(), call, self.key.id, model]
            )? == 1,
            "Daily review disabled or already used today."
        );
        Ok(())
    }
}

impl Store {
    /// Called only by the budget confirmation UI. Never exposed to chat.
    pub fn set_daily_review(
        &mut self,
        profile: i64,
        key: Key,
        model: Option<Classifier>,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let search = store::get(&tx, Some(profile), key)?;
        if let Some(model) = model {
            ensure!(
                matches!(search.schedule, Schedule::Active { .. }),
                "Enable a daily schedule first."
            );
            ensure!(
                model == store::classifier(&tx)?,
                "Check the selected model in Profile."
            );
            tx.execute(
                "INSERT INTO daily_limits(search,model,approved) VALUES(?,?,?)
              ON CONFLICT(search) DO UPDATE SET model=excluded.model,approved=excluded.approved",
                params![key.id, model.id(), now()],
            )?;
        } else {
            tx.execute(
                "UPDATE daily_limits SET model=NULL,approved=NULL WHERE search=?",
                [key.id],
            )?;
        }
        tx.execute(
            "UPDATE daily_searches SET version=version+1 WHERE id=?",
            [key.id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn revoke_daily_reviews(&self) -> Result<()> {
        // An account can also be disconnected from an independent --db
        // window before the primary catalog has ever installed Daily.
        if !self.db.table_exists(None, "daily_limits")? {
            return Ok(());
        }
        self.db.execute(
            "UPDATE daily_limits SET model=NULL,approved=NULL WHERE model IS NOT NULL",
            [],
        )?;
        Ok(())
    }

    fn review_due(
        &mut self,
        profile: i64,
        key: Key,
        at: i64,
        provider: &dyn Transport,
    ) -> Result<usize> {
        let tx = self.db.unchecked_transaction()?;
        let search = store::get(&tx, Some(profile), key)?;
        let model = store::classifier(&tx)?;
        if search.review_model.as_deref() != Some(model.id())
            || !search.schedule.next()?.is_some_and(|next| next <= at)
            || search
                .last_review
                .as_ref()
                .is_some_and(|(d, _, _)| d >= &day())
        {
            return Ok(0);
        }
        search.plan.validate()?;
        let batch = rank::rank(
            &tx,
            Some(profile),
            &search.plan,
            Some(key.id),
            at,
            usize::from(search.plan.size),
        )?;
        tx.commit()?;
        if batch.unreviewed.is_empty() {
            return Ok(0);
        }
        let plan = Review {
            scope: Scope {
                profile,
                model,
                reviewed_only: false,
            },
            jobs: batch.unreviewed,
        };
        let charge = Charge {
            key,
            profile,
            feedback: batch.feedback_version,
            jobs: plan.jobs.clone(),
        };
        self.review_permitted(
            &plan,
            provider,
            None,
            || false,
            |_| (),
            Permit::daily(charge),
        )
    }

    /// Local delivery remains independent of sign-in, classifier capacity and
    /// service outages. The model activity ledger records any dispatched call.
    pub fn run_due_with(&mut self, api: &dyn Transport) -> Result<usize> {
        let at = now();
        let profile = self
            .db
            .query_row("SELECT max(id) FROM profile_revisions", [], |r| {
                r.get::<_, Option<i64>>(0)
            })?;
        if let Some(profile) = profile {
            for s in store::searches(&self.db, Some(profile))? {
                if s.review_model.is_some()
                    && s.schedule.next()?.is_some_and(|next| next <= at)
                    && self.review_due(profile, s.key, at, api).is_err()
                {
                    // Avoid printing provider output or applicant data.
                    eprintln!("Daily review skipped. Check Model access for any recorded request.");
                }
            }
        }
        self.run_due(at)
    }
    pub fn run_due_online(&mut self) -> Result<usize> {
        let at = now();
        // An imported or --db catalog cannot authorize use of the personal
        // account. Construct a model transport only if a real grant is due.
        if let Ok(path) = default_path()
            && self.db.path() == path.to_str()
            && self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM daily_limits WHERE model IS NOT NULL)",
                [],
                |r| r.get::<_, bool>(0),
            )?
            && let Some(profile) =
                self.db
                    .query_row("SELECT max(id) FROM profile_revisions", [], |r| {
                        r.get::<_, Option<i64>>(0)
                    })?
            && store::searches(&self.db, Some(profile))?.iter().any(|s| {
                s.review_model.is_some()
                    && s.schedule.next().ok().flatten().is_some_and(|t| t <= at)
            })
            && let Ok(api) = Live::new(path.with_file_name("accounts"))
            && api.connected(Provider::OpenRouter)
        {
            return self.run_due_with(&api);
        }
        self.run_due(at)
    }
}
