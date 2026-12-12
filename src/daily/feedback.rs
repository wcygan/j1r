use super::{Inbox, Rated, Store};
use crate::{
    DAY,
    retrieval::{self, words},
    search::{Criteria, Summary},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};
use std::collections::BTreeMap;

// A single reversible signal per posting. Similarity is learned only from
// explicit feedback, never from impressions, opening a job or a model score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Saved,
    Dismissed,
    More,
    Less,
    SavedMore,
    SavedLess,
}
impl Mark {
    pub fn saved(self) -> bool {
        matches!(self, Self::Saved | Self::SavedMore | Self::SavedLess)
    }
    pub fn selected(self, action: Self) -> bool {
        self == action
            || (self.saved() && action == Self::Saved)
            || matches!(
                (self, action),
                (Self::SavedMore, Self::More) | (Self::SavedLess, Self::Less)
            )
    }
    /// A bookmark can coexist with an explicit relevance rating. The
    /// explicit vote takes precedence and the job contributes exactly once.
    pub fn toggle(current: Option<Self>, action: Self) -> Option<Self> {
        use Mark::*;
        match (current, action) {
            (Some(SavedMore), Saved) => Some(More),
            (Some(SavedLess), Saved) => Some(Less),
            (Some(SavedMore), More) | (Some(SavedLess), Less) => Some(Saved),
            (Some(More), Saved) | (Some(Saved | SavedLess), More) => Some(SavedMore),
            (Some(Less), Saved) | (Some(Saved | SavedMore), Less) => Some(SavedLess),
            (Some(old), next) if old == next => None,
            _ => Some(action),
        }
    }
    fn db(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Dismissed => "dismissed",
            Self::More => "more",
            Self::Less => "less",
            Self::SavedMore => "saved_more",
            Self::SavedLess => "saved_less",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Saved => "Saved",
            Self::Dismissed => "Dismissed",
            Self::More => "More like this",
            Self::Less => "Less like this",
            Self::SavedMore => "Saved · More",
            Self::SavedLess => "Saved · Less",
        }
    }
    fn parse(raw: &str) -> Result<Self> {
        Ok(match raw {
            "saved" => Self::Saved,
            "dismissed" => Self::Dismissed,
            "more" => Self::More,
            "less" => Self::Less,
            "saved_more" => Self::SavedMore,
            "saved_less" => Self::SavedLess,
            _ => anyhow::bail!("Unknown feedback."),
        })
    }
    fn sign(self) -> i32 {
        match self {
            Self::Saved | Self::More | Self::SavedMore => 1,
            Self::Dismissed | Self::Less | Self::SavedLess => -1,
        }
    }
}

fn features(j: &Summary, body: &str) -> Vec<String> {
    let mut out = vec![format!("Company|{}", j.company)];
    if let Some(r) = &j.role {
        out.push(format!("Role|{r}"));
    }
    if j.arrangement != crate::model::Arrangement::Unknown {
        out.push(format!("Work|{}", j.arrangement.label()));
    }
    let title = words(&j.title);
    let evidence = retrieval::feedback_words(body);
    // Treat programming languages and tools in the description as evidence
    // even when the title is generic. Word boundaries keep Java distinct from
    // JavaScript. Avoid learning the ordinary verb "go" as a programming skill.
    for &skill in retrieval::SKILLS {
        let found = match skill {
            "Go" => {
                evidence.contains(" golang ")
                    || title.contains(" golang ")
                    || [j.title.as_str(), body]
                        .iter()
                        .any(|s| s.split(|c: char| !c.is_alphanumeric()).any(|s| s == "Go"))
            }
            "PostgreSQL" if evidence.contains(" postgres ") => true,
            "Kubernetes" if evidence.contains(" k8s ") => true,
            _ => {
                let needle = words(skill);
                title.contains(&needle) || evidence.contains(&needle)
            }
        };
        if found {
            out.push(format!("Skill|{skill}"));
        }
    }
    let body = evidence;
    for &(label, aliases) in retrieval::TOPICS {
        if aliases.iter().any(|t| title.contains(&format!(" {t} "))) {
            out.push(format!("Focus|{label}"));
        } else if aliases.iter().any(|t| body.contains(&format!(" {t} "))) {
            out.push(format!("Topic|{label}"));
        }
    }
    for t in title
        .split_whitespace()
        .filter(|s| {
            s.len() >= 2
                && s.len() <= 32
                && !matches!(
                    *s,
                    "and"
                        | "the"
                        | "for"
                        | "of"
                        | "in"
                        | "at"
                        | "remote"
                        | "hybrid"
                        | "software"
                        | "developer"
                        | "developers"
                        | "engineer"
                        | "engineers"
                        | "engineering"
                        | "sr"
                        | "senior"
                        | "jr"
                        | "junior"
                        | "staff"
                        | "principal"
                        | "iii"
                        | "ii"
                        | "iv"
                        | "us"
                        | "usa"
                        | "team"
                        | "united"
                        | "states"
                        | "to"
                        | "an"
                        | "or"
                        | "new"
                        | "full"
                        | "time"
                )
        })
        .take(12)
    {
        if retrieval::public_signal(t).is_none() {
            out.push(format!("Title|{t}"));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[derive(Default)]
pub(super) struct Learned {
    pub count: usize,
    signals: BTreeMap<String, (i32, i32)>,
}

impl Learned {
    pub fn load(db: &Connection, profile: Option<i64>) -> Result<Self> {
        let mut out = Self::default();
        let mut q=db.prepare_cached("SELECT mark,features FROM daily_feedback WHERE profile IS ? ORDER BY at DESC,job DESC LIMIT 200")?;
        let mut rows = q.query([profile])?;
        while let Some(row) = rows.next()? {
            let mark = Mark::parse(&row.get::<_, String>(0)?)?;
            let features: Vec<String> = serde_json::from_str(&row.get::<_, String>(1)?)?;
            for label in features {
                let pair = out.signals.entry(label).or_default();
                pair.0 += mark.sign();
                pair.1 += 1;
            }
            out.count += 1;
        }
        Ok(out)
    }
    fn weight(key: &str, (sum, n): (i32, i32)) -> f64 {
        // Shrink single votes. Balanced votes cancel and repeated signals
        // saturate, so a single employer or a common work style can't dominate.
        let factor = match key.split_once('|').map(|s| s.0) {
            Some("Focus") => 7.,
            Some("Title") => 5.,
            Some("Skill") => 4.,
            Some("Topic") => 2.,
            Some("Company" | "Role") => 3.,
            _ => 1.5,
        };
        factor * f64::from(sum) / f64::from(n + 1)
    }
    fn highlights(&self) -> Vec<String> {
        let mut terms: Vec<_> = self
            .signals
            .iter()
            .map(|(k, &v)| (Self::weight(k, v), k))
            .filter(|(v, _)| v.abs() >= 1.0)
            .collect();
        terms.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
        terms
            .iter()
            .take(5)
            .map(|(v, k)| {
                format!(
                    "{} {}",
                    if *v > 0. { "+" } else { "−" },
                    k.split_once('|').unwrap().1
                )
            })
            .collect()
    }
    pub fn adjustment(&self, j: &Summary, body: &str) -> (i32, Option<String>) {
        if self.count == 0 {
            return (0, None);
        }
        let mut total = 0.;
        let mut best: (f64, String) = (0., String::new());
        let mut worst = best.clone();
        for key in features(j, body) {
            if let Some(&votes) = self.signals.get(&key) {
                let v = Self::weight(&key, votes);
                total += v;
                let label = key.split_once('|').unwrap().1.to_string();
                if v > best.0 {
                    best = (v, label)
                } else if v < worst.0 {
                    worst = (v, label)
                }
            }
        }
        let points = total.round().clamp(-14., 14.) as i32;
        let reason = match points.cmp(&0) {
            std::cmp::Ordering::Greater => Some(format!("Feedback favors {}", best.1)),
            std::cmp::Ordering::Less => Some(format!("Feedback lowers {}", worst.1)),
            _ => None,
        };
        (points, reason)
    }
}

pub(super) fn list(db: &Connection, out: &mut Inbox, now: i64) -> Result<()> {
    let mut q=db.prepare("SELECT f.job,f.mark,f.snapshot,j.revision,j.closed IS NOT NULL OR j.us IS NOT 1 OR j.posted IS NULL OR j.posted NOT BETWEEN ?1 AND ?2
        FROM daily_feedback f JOIN jobs j ON j.id=f.job WHERE f.profile IS ?3 ORDER BY f.at DESC,f.job DESC")?;
    let mut rows = q.query(params![now - 30 * DAY, now, out.profile])?;
    while let Some(r) = rows.next()? {
        let mark = Mark::parse(&r.get::<_, String>(1)?)?;
        out.marks.insert(r.get(0)?, mark);
        let job: Summary = serde_json::from_str(&r.get::<_, String>(2)?)?;
        let stale = job.revision != r.get::<_, i64>(3)? || r.get::<_, bool>(4)?;
        out.feedback.push(Rated { job, mark, stale });
    }
    out.learned = Learned::load(db, out.profile)?.highlights();
    Ok(())
}

impl Store {
    pub fn rate_job(
        &mut self,
        profile: Option<i64>,
        key: (i64, i64),
        mark: Option<Mark>,
        now: i64,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        super::store::owner(&tx, profile)?;
        if let Some(value) = mark {
            let c = Criteria {
                days: Some(30),
                ..Default::default()
            };
            let j = Self::agent_rows_in(&tx, &c, &[key], now)?
                .pop()
                .context("That job changed or expired. Refresh before rating it.")?;
            let body:String=tx.query_row("SELECT substr(coalesce(extra,json_extract(body,'$.description'),''),1,9000) FROM details WHERE job=?",[j.id],|r|r.get(0))?;
            tx.execute("INSERT INTO daily_feedback(job,profile,at,mark,snapshot,features) VALUES(?,?,?,?,?,?)
                ON CONFLICT(job) DO UPDATE SET at=excluded.at,mark=excluded.mark,snapshot=excluded.snapshot,features=excluded.features",
                params![j.id,profile,now,value.db(),serde_json::to_string(&j)?,serde_json::to_string(&features(&j,&body))?])?;
        } else {
            ensure!(tx.execute("DELETE FROM daily_feedback WHERE job=? AND profile IS ? AND json_extract(snapshot,'$.revision')=?",params![key.0,profile,key.1])?==1,"That rating already changed.");
        }
        tx.execute("UPDATE daily_state SET generation=generation+1", [])?;
        tx.commit()?;
        Ok(())
    }
}
