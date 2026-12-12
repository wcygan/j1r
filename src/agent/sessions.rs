use super::{
    Card, Chats, History, MAX_DAYS, MAX_MESSAGE, MAX_PICKS, Task, Thread, Trace, Turn, clip,
    lifecycle::End,
};
use crate::{
    matching::{Fit, Matches, QUESTIONS, Recorded, Scope},
    models::Provider,
    now,
    search::{Criteria, Results, Summary},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};

pub(super) fn check_profile(db: &Connection, profile: Option<i64>) -> Result<()> {
    let current: Option<i64> =
        db.query_row("SELECT max(id) FROM profile_revisions", [], |r| r.get(0))?;
    ensure!(
        current == profile,
        "The profile changed. Start a new chat with your current profile."
    );
    Ok(())
}

pub(super) fn current(db: &Connection, profile: Option<i64>, turn: i64) -> Result<()> {
    check_profile(db, profile)?;
    ensure!(
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_turns a JOIN agent_threads t ON a.thread=t.id
        WHERE a.id=? AND a.status='running' AND t.profile IS ?)",
            params![turn, profile],
            |r| r.get::<_, bool>(0)
        )?,
        "This turn is no longer active."
    );
    Ok(())
}

fn provider(name: &str) -> rusqlite::Result<Provider> {
    match name {
        "ChatGPT" => Ok(Provider::ChatGpt),
        "OpenRouter" => Ok(Provider::OpenRouter),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

impl Store {
    /// Fetch titles only when opening the picker. An older conversation
    /// stays addressable by its ID independent of the currently shown page.
    pub fn agent_chats(&self, profile: Option<i64>, page: u32) -> Result<Chats> {
        const SIZE: usize = 40;
        check_profile(&self.db, profile)?;
        let mut q = self.db.prepare(
            "SELECT id,title,provider FROM agent_threads WHERE profile IS ?1
             ORDER BY updated DESC,id DESC LIMIT ?2 OFFSET ?3",
        )?;
        let mut threads = q
            .query_map(
                params![profile, SIZE + 1, i64::from(page) * SIZE as i64],
                |r| {
                    Ok(Thread {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        provider: provider(r.get_ref(2)?.as_str()?)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = threads.len() > SIZE;
        threads.truncate(SIZE);
        Ok(Chats {
            page,
            more,
            threads,
        })
    }

    pub fn agent_history(&self, profile: Option<i64>, thread: Option<i64>) -> Result<History> {
        check_profile(&self.db, profile)?;
        let selected = self.db.query_row(
            "SELECT id,provider FROM agent_threads WHERE profile IS ?1 AND (?2 IS NULL OR id=?2)
             ORDER BY updated DESC,id DESC LIMIT 1",
            params![profile,thread],
            |r|Ok((r.get::<_,i64>(0)?,provider(r.get_ref(1)?.as_str()?)?)),
        ).optional()?;
        ensure!(
            thread.is_none() || selected.is_some(),
            "Chat unavailable. Start a new one."
        );
        let current = selected.map(|t| t.0);
        let mut turns = Vec::new();
        if let Some(id) = current {
            let mut q = self.db.prepare(
                "SELECT id,started,status,question,answer,steps,cards FROM agent_turns
                 WHERE thread=? ORDER BY id DESC LIMIT 30",
            )?;
            let mut rows = q.query([id])?;
            let at = now();
            let mut keys = vec![];
            while let Some(r) = rows.next()? {
                let mut turn = Turn {
                    id: r.get(0)?,
                    started: r.get(1)?,
                    status: r.get(2)?,
                    question: r.get(3)?,
                    answer: r.get(4)?,
                    steps: serde_json::from_str(r.get_ref(5)?.as_str()?)?,
                    cards: serde_json::from_str(r.get_ref(6)?.as_str()?)?,
                };
                if turn.status == "running" && at.saturating_sub(turn.started) > 150_000 {
                    turn.status = "interrupted".into();
                    turn.answer="The previous turn was interrupted. No requests were repeated. Check Model access before retrying.".into();
                }
                keys.extend(turn.cards.iter().map(|c| (c.id, c.revision)));
                turns.push(turn);
            }
            turns.reverse();
            let c = Criteria {
                days: Some(MAX_DAYS),
                ..Default::default()
            };
            let mut live = HashSet::new();
            for chunk in keys.chunks(100) {
                live.extend(
                    self.agent_rows(&c, chunk, at)?
                        .into_iter()
                        .map(|s| (s.id, s.revision)),
                );
            }
            for card in turns.iter_mut().flat_map(|t| &mut t.cards) {
                card.stale = !live.contains(&(card.id, card.revision));
            }
        }
        Ok(History {
            provider: selected.map(|t| t.1).unwrap_or_default(),
            current,
            turns,
        })
    }

    pub fn delete_chat(&mut self, profile: Option<i64>, id: i64) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_profile(&tx, profile)?;
        ensure!(
            tx.execute(
                "DELETE FROM agent_threads WHERE id=?1 AND profile IS ?2 AND NOT EXISTS (
            SELECT 1 FROM agent_turns WHERE thread=?1 AND status='running' AND started>=?3)",
                params![id, profile, now() - 150_000]
            )? == 1,
            "This chat changed or is still running."
        );
        tx.commit()?;
        Ok(())
    }

    pub(super) fn begin_agent(&mut self, task: &Task) -> Result<(i64, i64)> {
        ensure!(
            !task.text.trim().is_empty() && task.text.chars().count() <= MAX_MESSAGE,
            "Enter a message up to 3,000 characters."
        );
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_profile(&tx, task.profile)?;
        let at = now();
        let provider = task.provider.name();
        let thread = if let Some(id) = task.thread {
            ensure!(
                tx.execute(
                    "UPDATE agent_threads SET updated=? WHERE id=? AND profile IS ? AND provider=?",
                    params![at, id, task.profile, provider]
                )? == 1,
                "Start a new conversation for this profile or provider."
            );
            tx.execute("UPDATE agent_turns SET status='interrupted',ended=?1,answer='Interrupted. Check Model access before retrying.'
                WHERE thread=?2 AND status='running' AND started<?1-150000",params![at,id])?;
            id
        } else {
            let title = clip(
                &task.text.split_whitespace().collect::<Vec<_>>().join(" "),
                80,
            );
            tx.execute(
                "INSERT INTO agent_threads(profile,provider,title,updated) VALUES(?,?,?,?)",
                params![task.profile, provider, title, at],
            )?;
            tx.last_insert_rowid()
        };
        ensure!(tx.execute("INSERT INTO agent_turns(thread,started,status,question) VALUES(?,?,'running',?) ON CONFLICT DO NOTHING",
            params![thread,at,task.text.trim()])?==1,"A message in this chat is already being processed.");
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok((thread, id))
    }

    pub(super) fn checkpoint_agent(&self, turn: i64, steps: &[Trace]) -> Result<()> {
        ensure!(
            self.db.execute(
                "UPDATE agent_turns SET steps=? WHERE id=? AND status='running'",
                params![serde_json::to_string(steps)?, turn]
            )? == 1,
            "This chat changed."
        );
        Ok(())
    }

    /// A terminal model response, the native cards and the call ledger
    /// settle in one transaction. No provider request runs inside it.
    pub(super) fn finish_agent(
        tx: &Connection,
        turn: i64,
        status: End,
        answer: &str,
        steps: &[Trace],
        cards: &[Card],
    ) -> Result<()> {
        let status = match status {
            End::Done => "done",
            End::Stopped => "stopped",
            End::Failed => "failed",
            End::Limited => "limited",
        };
        ensure!(tx.execute("UPDATE agent_turns SET status=?,ended=?,answer=?,steps=?,cards=? WHERE id=? AND status='running'",
            params![status,now(),clip(answer,6500),serde_json::to_string(steps)?,serde_json::to_string(cards)?,turn])?==1,
            "The conversation is no longer active.");
        Ok(())
    }

    pub(super) fn agent_fits(&self, scope: Scope, jobs: &[Summary]) -> Result<HashMap<i64, Fit>> {
        Self::agent_fits_in(&self.db, scope, jobs)
    }

    pub(crate) fn agent_fits_in(
        db: &Connection,
        scope: Scope,
        jobs: &[Summary],
    ) -> Result<HashMap<i64, Fit>> {
        check_profile(db, Some(scope.profile))?;
        let raw: String = db.query_row(
            "SELECT document FROM profile_revisions WHERE id=?",
            [scope.profile],
            |r| r.get(0),
        )?;
        let profile = serde_json::from_str(&raw)?;
        let mut q=db.prepare_cached(
            "SELECT answers FROM assessments WHERE profile=? AND job=? AND revision=? AND model=? AND questions=?")?;
        let mut out = HashMap::new();
        for j in jobs {
            let raw: Option<String> = q
                .query_row(
                    params![scope.profile, j.id, j.revision, scope.model.id(), QUESTIONS],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(raw) = raw {
                out.insert(j.id, serde_json::from_str::<Recorded>(&raw)?.fit(&profile));
            }
        }
        Ok(out)
    }

    /// User-initiated handoff into the existing job reader and approval flow.
    pub fn agent_picks(
        &self,
        keys: &[(i64, i64)],
        scope: Option<Scope>,
    ) -> Result<(Results, Option<Matches>)> {
        ensure!(
            !keys.is_empty() && keys.len() <= MAX_PICKS,
            "Choose 1–25 jobs."
        );
        let tx = self.db.unchecked_transaction()?;
        check_profile(&tx, scope.map(|s| s.profile))?;
        let criteria = Criteria {
            days: Some(MAX_DAYS),
            ..Default::default()
        };
        let jobs = Self::agent_rows_in(&tx, &criteria, keys, now())?;
        ensure!(
            !jobs.is_empty(),
            "These postings changed or expired. Run a new search."
        );
        let mut matches = None;
        if let Some(scope) = scope {
            let mut fits = Self::agent_fits_in(&tx, scope, &jobs)?;
            let mut pending = vec![];
            let mut labels = vec![];
            for j in &jobs {
                if !fits.contains_key(&j.id) {
                    pending.push((j.id, j.revision));
                    labels.push(format!("{}  ·  {}", j.title, j.company));
                }
            }
            let candidates: Vec<_> = pending.iter().map(|x| x.0).collect();
            let reviewed = fits.len();
            if !candidates.is_empty() {
                let p = crate::matching::confirmed(&tx, scope.profile)?;
                for r in self
                    .rank_candidates(&tx, scope, &p, &candidates, || false)?
                    .context("Interrupted")?
                {
                    fits.insert(r.key.0, r.fit.into_fit());
                }
            }
            matches = Some(Matches {
                scope,
                reviewed,
                fits,
                pending,
                candidates,
                labels,
            });
        }
        let results = Results {
            total: Some(jobs.len()),
            jobs,
            generation: self.generation().context("Index changed.")?,
            next: None,
        };
        Ok((results, matches))
    }
}
