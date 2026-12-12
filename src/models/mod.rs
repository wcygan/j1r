//! The only boundary through which application features dispatch model work.
//! The caller authorizes a finite number of requests. A result and its
//! application writes settle together. A crash never queues a paid replay.
pub mod chat;
pub mod decisions;
mod live;
pub use live::Live;

use crate::{now, store::Store};
use anyhow::{Result, ensure};
use decisions::Batch;
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Provider {
    #[default]
    ChatGpt,
    OpenRouter,
}
impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::ChatGpt => "ChatGPT",
            Self::OpenRouter => "OpenRouter",
        }
    }
    pub fn generation_model(self) -> &'static str {
        match self {
            Self::ChatGpt => "gpt-6-luna",
            Self::OpenRouter => "openai/gpt-6-luna",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Classifier {
    #[default]
    Jev,
    Microsoft,
}
impl Classifier {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Jev => "typesafe/jev-1.14",
            Self::Microsoft => "microsoft/microsoft-decision-1",
        }
    }
}

pub struct Generation<'a> {
    pub instructions: &'a str,
    pub input: &'a str,
    pub provider: Provider,
}

#[derive(Default, Clone, Copy)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub usd: Option<f64>,
}

pub struct Reply<T> {
    pub value: T,
    pub usage: Usage,
}

/// Transport implementations perform exactly one inference with no fallback.
/// No provider SDK types cross this boundary.
pub trait Transport {
    fn generate(&self, request: Generation<'_>) -> Result<Reply<String>>;
    fn decisions(&self, model: Classifier, batch: &Batch) -> Result<Reply<Value>>;
}

pub struct Permit {
    remaining: usize,
    daily: Option<crate::daily::budget::Charge>,
}
impl Permit {
    /// An interactive permit is ephemeral. Scheduled checks can request
    /// one call only after verifying a separate, revocable approval.
    pub fn new(calls: usize) -> Self {
        Self {
            remaining: calls,
            daily: None,
        }
    }
    pub(crate) fn daily(charge: crate::daily::budget::Charge) -> Self {
        Self {
            remaining: 1,
            daily: Some(charge),
        }
    }
    pub(crate) fn review_purpose(&self) -> &'static str {
        if self.daily.is_some() {
            "Daily review"
        } else {
            "Job review"
        }
    }
}

#[derive(Clone)]
pub struct Activity {
    pub purpose: String,
    pub model: String,
    pub outcome: String,
    pub at: i64,
    pub usage: Usage,
}

impl Store {
    pub fn activity(&self) -> Result<Vec<Activity>> {
        let mut q=self.db.prepare("SELECT purpose,model,outcome,started,tokens_in,tokens_out,usd FROM model_calls ORDER BY id DESC LIMIT 8")?;
        Ok(q.query_map([], |r| {
            Ok(Activity {
                purpose: r.get(0)?,
                model: r.get(1)?,
                outcome: r.get(2)?,
                at: r.get(3)?,
                usage: Usage {
                    input: r.get(4)?,
                    output: r.get(5)?,
                    usd: r.get(6)?,
                },
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn acknowledge_call(&self) -> Result<()> {
        ensure!(self.db.execute("UPDATE model_calls SET outcome='interrupted', ended=?1 WHERE outcome='unverified' OR (outcome='pending' AND started<=?1-150000)",[now()])?==1,"Wait until the previous call's time limit expires.");
        Ok(())
    }
}

/// The intent contains operational metadata only. A lost reply blocks
/// further inference until explicitly acknowledged, including after restart.
pub(crate) fn dispatch<T, U>(
    db: &mut Store,
    permit: &mut Permit,
    purpose: &'static str,
    provider: Provider,
    model: &'static str,
    send: impl FnOnce() -> Result<Reply<T>>,
    commit: impl FnOnce(&Connection, T) -> Result<U>,
) -> Result<U> {
    ensure!(permit.remaining > 0, "Approved call limit reached");
    let tx = db
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure!(
        !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM model_calls WHERE outcome='unverified')",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "Check the last request in Model access before starting another."
    );
    let id = tx
        .query_row(
            "INSERT INTO model_calls(purpose,provider,model,started,outcome)
        VALUES (?,?,?,?,'pending') ON CONFLICT DO NOTHING RETURNING id",
            params![purpose, provider.name(), model, now()],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|e| {
            if matches!(e, rusqlite::Error::QueryReturnedNoRows) {
                anyhow::anyhow!("Another call is pending. Check Model access.")
            } else {
                e.into()
            }
        })?;
    if let Some(charge) = &permit.daily {
        ensure!(
            purpose == "Daily review" && provider == Provider::OpenRouter,
            "Invalid daily request."
        );
        charge.reserve(&tx, id, model)?;
    }
    tx.commit()?;
    permit.remaining -= 1;
    let response = send();
    let mut tx = db
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let u = response.as_ref().map(|r| r.usage).unwrap_or_default();
    ensure!(tx.execute("UPDATE model_calls SET outcome=?1,ended=?2,tokens_in=?3,tokens_out=?4,usd=?5 WHERE id=?6 AND outcome='pending'",
        params![if response.is_ok(){"received"}else{"unverified"},now(),u.input,u.output,u.usd,id])?==1,"Call was already reconciled");
    let result = match response {
        Ok(reply) => {
            let mut save = tx.savepoint()?;
            let result = commit(&save, reply.value);
            if result.is_ok() {
                save.commit()?
            } else {
                save.rollback()?;
                drop(save);
            }
            tx.execute(
                "UPDATE model_calls SET outcome=? WHERE id=?",
                params![if result.is_ok() { "saved" } else { "discarded" }, id],
            )?;
            result
        }
        Err(e) => Err(e),
    };
    tx.commit()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorization_consumed_once_even_on_failure() {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let mut permit = Permit::new(1);
        let sent = std::cell::Cell::new(0);
        for _ in 0..2 {
            let result = dispatch(
                &mut db,
                &mut permit,
                "unit",
                Provider::ChatGpt,
                "test",
                || {
                    sent.set(sent.get() + 1);
                    anyhow::bail!("no reply")
                },
                |_, _: ()| Ok(()),
            );
            assert!(result.is_err());
        }
        assert_eq!(sent.get(), 1);
        assert_eq!(db.activity().unwrap().len(), 1);
    }
}
