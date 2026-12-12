//! Saved searches, local feedback and daily delivery. No model/network
//! client is in the ranking path. Only an explicit user action saves a plan.
pub(crate) mod budget;
mod feedback;
mod rank;
pub mod schedule;
mod store;
pub mod worker;

use crate::{
    search::{Criteria, Summary},
    store::Store,
};
use anyhow::{Result, ensure};
use schedule::Schedule;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use feedback::Mark;
pub use store::Trigger;

pub const MAX_SEARCHES: usize = 24;
pub const MAX_TERMS: usize = 12;
pub const HISTORY: usize = 30;

/// Canonical engineering categories that can include server-side work.
/// Job text or the title must also show backend evidence.
pub(crate) fn backend_roles() -> [String; 5] {
    [0, 1, 4, 5, 6].map(|i| crate::roles::ROLES[i].to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub name: String,
    pub criteria: Criteria,
    #[serde(default)]
    pub backend_only: bool,
    pub title_any: Vec<String>,
    pub exclude_title: Vec<String>,
    pub locations: Vec<String>,
    pub required: Vec<String>,
    pub preferred: Vec<String>,
    pub size: u8,
    /// Minutes since local midnight. None means manual checks only.
    pub minute: Option<u16>,
}

impl Plan {
    pub fn from_filters(mut criteria: Criteria) -> Self {
        criteria.days = Some(criteria.days.unwrap_or(7).clamp(1, 30));
        criteria.open = true;
        criteria.us = true;
        criteria.unknown = false;
        let name = if !criteria.title.trim().is_empty() {
            criteria.title.trim().to_owned()
        } else if criteria.roles.len() == 1 {
            criteria.roles.first().unwrap().clone()
        } else if criteria.remote {
            "Remote US jobs".to_owned()
        } else {
            "Recent US jobs".to_owned()
        };
        Self {
            name: name.chars().take(64).collect(),
            criteria,
            backend_only: false,
            title_any: vec![],
            exclude_title: vec![],
            locations: vec![],
            required: vec![],
            preferred: vec![],
            size: 5,
            minute: Some(8 * 60),
        }
    }

    /// Start from recognized role and technology names only. The person can
    /// review the filters before saving. Free-form résumé text stays private.
    pub fn from_profile(p: &crate::profile::Profile) -> Self {
        use crate::{
            profile::{LEVELS, Style},
            retrieval, roles,
        };
        let mut criteria = Criteria {
            remote: p.goals.style == Style::Remote,
            internship: p.goals.level == 1,
            ..Default::default()
        };
        criteria.roles.extend(
            p.goals
                .roles
                .split([',', ';', '\n', '|'])
                .filter_map(roles::classify)
                .map(str::to_owned),
        );
        let backend = criteria.roles.contains(roles::ROLES[1])
            || retrieval::words(&p.goals.roles).contains(" backend ");
        if backend {
            // A generic Software Engineer title often covers backend work.
            criteria.roles.extend(backend_roles());
        }
        let mut plan = Self::from_filters(criteria);
        let title = if backend {
            "backend engineering".to_owned()
        } else if plan.criteria.roles.len() == 1 {
            plan.name.to_lowercase()
        } else {
            "profile matches".to_owned()
        };
        if let Some(level) = LEVELS
            .get(p.goals.level)
            .filter(|_| (4..=6).contains(&p.goals.level))
        {
            plan.title_any.push(level.to_string());
            plan.name = format!("{level} {title}");
        } else {
            plan.name = if backend {
                "Backend engineering"
            } else {
                "My profile matches"
            }
            .into();
        }
        if backend {
            plan.backend_only = true;
            plan.exclude_title = ["Frontend", "Mobile", "iOS", "Android", "Manager"]
                .map(String::from)
                .into();
            plan.preferred.push("Backend".into());
        }
        for signal in retrieval::signals(p) {
            if let Some(label) = retrieval::public_signal(&signal.label)
                && !(backend && label == "Backend services")
                && !plan.preferred.iter().any(|s| s == label)
            {
                plan.preferred.push(label.to_owned());
                if plan.preferred.len() == 5 {
                    break;
                }
            }
        }
        plan
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.criteria.open
                && self.criteria.us
                && !self.criteria.unknown
                && matches!(self.criteria.days, Some(1..=30)),
            "Choose open, dated US jobs from the last 1–30 days."
        );
        self.criteria.query(0)?;
        ensure!(
            (1..=64).contains(&self.name.trim().chars().count())
                && !self.name.chars().any(char::is_control),
            "Give this search a name up to 64 characters."
        );
        ensure!((1..=25).contains(&self.size), "Choose 1–25 jobs.");
        ensure!(
            self.minute.is_none_or(|t| t < 1440),
            "Use a time from 00:00 to 23:59."
        );
        ensure!(
            self.criteria.companies.len() <= 2000
                && self.criteria.companies.iter().all(|id| id.len() <= 200),
            "Choose up to 2,000 boards."
        );
        for terms in [
            &self.title_any,
            &self.exclude_title,
            &self.locations,
            &self.required,
            &self.preferred,
        ] {
            ensure!(
                terms.len() <= MAX_TERMS
                    && terms.iter().all(|s| s.chars().count() <= 60
                        && !s.chars().any(|c| c.is_control() || c == ',')
                        && !crate::retrieval::words(s).trim().is_empty()),
                "Use up to 12 comma-separated terms per field, each 1–60 characters."
            );
        }
        Ok(())
    }
    /// Search names and delivery time don't change the local ranking.
    pub fn same_preview(&self, other: &Self) -> bool {
        self.size == other.size && self.same_pool(other)
    }
    fn same_pool(&self, other: &Self) -> bool {
        self.criteria == other.criteria
            && self.backend_only == other.backend_only
            && self.title_any == other.title_any
            && self.exclude_title == other.exclude_title
            && self.locations == other.locations
            && self.required == other.required
            && self.preferred == other.preferred
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub id: i64,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub struct Search {
    pub key: Key,
    pub plan: Plan,
    pub schedule: Schedule,
    pub checked: Option<i64>,
    pub unread: usize,
    pub review_model: Option<String>,
    pub last_review: Option<(String, String, Option<f64>)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pick {
    pub job: Summary,
    pub changed: bool,
    pub reasons: Vec<String>,
    pub adjustment: i32,
    pub review: Option<u8>,
    pub title_only: bool,
    #[serde(skip)]
    pub stale: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Report {
    pub eligible: usize,
    pub new: usize,
    pub changed: usize,
    #[serde(default)]
    pub reranked: bool,
    pub inspected: usize,
    pub qualified: usize,
    pub described: usize,
    pub reviewed: usize,
    pub signals: usize,
    pub picks: Vec<Pick>,
}

#[derive(Debug, Clone)]
pub struct Delivery {
    pub id: i64,
    pub at: i64,
    pub unread: bool,
    /// A change to filters starts a new baseline and preserves past lists.
    pub earlier: bool,
    pub report: Report,
}

#[derive(Debug, Clone)]
pub struct Rated {
    pub job: Summary,
    pub mark: Mark,
    pub stale: bool,
}
#[derive(Clone, Default)]
pub struct Inbox {
    pub profile: Option<i64>,
    pub searches: Vec<Search>,
    pub current: Option<i64>,
    pub history: Vec<Delivery>,
    pub feedback: Vec<Rated>,
    pub marks: BTreeMap<i64, Mark>,
    pub learned: Vec<String>,
    pub last_sync: Option<i64>,
    pub automatic: bool,
}
impl Inbox {
    pub fn search(&self) -> Option<&Search> {
        self.searches
            .iter()
            .find(|s| Some(s.key.id) == self.current)
    }
    pub fn unread(&self) -> usize {
        self.searches.iter().map(|s| s.unread).sum()
    }
}

impl Store {
    pub fn validate_search(&self, plan: &Plan) -> Result<()> {
        plan.validate()?;
        let mut q = self
            .db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM sources WHERE id=?)")?;
        for company in &plan.criteria.companies {
            ensure!(
                q.query_row([company], |r| r.get::<_, bool>(0))?,
                "That board isn’t in this index."
            );
        }
        Ok(())
    }
}
