//! Conversational search. The model sees a constrained public catalog API.
//! Only the host may resolve a result into a native job card.
mod codemode;
mod exchange;
pub mod lifecycle;
mod sessions;
mod tools;

pub use codemode::{Sandbox, WORKER, worker_main};
pub use exchange::Progress;

use crate::{
    models::{Classifier, Provider},
    search::Criteria,
};
use serde::{Deserialize, Serialize};

pub const MAX_MESSAGE: usize = 3000;
pub const MAX_PICKS: usize = 25;
pub const MAX_DAYS: u32 = 30;

#[derive(Clone)]
pub struct Task {
    pub thread: Option<i64>,
    pub provider: Provider,
    pub text: String,
    pub profile: Option<i64>,
    pub model: Classifier,
    /// A checked "Use filters" is a hard upper bound for this turn.
    pub filters: Option<Criteria>,
    pub selected: Option<(i64, i64)>,
}

impl Task {
    pub fn scope(&self) -> Criteria {
        let mut c = self.filters.clone().unwrap_or_default();
        c.us = true;
        c.open = true;
        c.unknown = false;
        if self.filters.is_some() {
            c.days = Some(c.days.unwrap_or(MAX_DAYS).clamp(1, MAX_DAYS))
        } else {
            c.days = Some(MAX_DAYS)
        }
        c
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trace {
    pub label: String,
    pub detail: String,
    pub code: Option<String>,
    pub filters: Option<Criteria>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Box<crate::daily::Plan>>,
}

impl Trace {
    fn new(label: &str, detail: impl Into<String>) -> Self {
        Self {
            label: label.to_string(),
            detail: detail.into(),
            code: None,
            filters: None,
            proposal: None,
        }
    }
}

/// What information actually reached a description tool in this turn.
/// This does not certify that the model understood the posting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    TitleOnly,
    Summary,
    Excerpt,
    Description,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Card {
    pub id: i64,
    pub revision: i64,
    pub company: String,
    pub title: String,
    pub location: String,
    pub posted: i64,
    pub score: Option<u8>,
    pub note: String,
    #[serde(default)]
    pub basis: Option<Basis>,
    #[serde(skip)]
    pub stale: bool,
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub id: i64,
    pub started: i64,
    pub status: String,
    pub question: String,
    pub answer: String,
    pub steps: Vec<Trace>,
    pub cards: Vec<Card>,
}

#[derive(Clone)]
pub struct Thread {
    pub id: i64,
    pub title: String,
    pub provider: Provider,
}

#[derive(Default, Clone)]
pub struct Chats {
    pub page: u32,
    pub more: bool,
    pub threads: Vec<Thread>,
}

#[derive(Default, Clone)]
pub struct History {
    pub provider: Provider,
    pub current: Option<i64>,
    pub turns: Vec<Turn>,
}

fn clip(s: &str, limit: usize) -> String {
    s.chars().take(limit).collect()
}
