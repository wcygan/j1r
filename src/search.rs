use crate::{
    DAY,
    catalog::CATALOG,
    model::{Arrangement, Detail},
    roles,
    store::Store,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Criteria {
    pub title: String,
    pub companies: BTreeSet<String>,
    pub collections: BTreeSet<String>,
    pub roles: BTreeSet<String>,
    pub us: bool,
    pub remote: bool,
    pub internship: bool,
    pub unknown: bool,
    pub open: bool,
    pub days: Option<u32>,
}

pub(crate) struct Query {
    pub(crate) table: &'static str,
    listed_count: Option<&'static str>,
    pub(crate) predicate: String,
    pub(crate) args: Vec<Value>,
}

impl Criteria {
    pub fn suggested() -> Self {
        Self {
            us: true,
            open: true,
            roles: roles::DEFAULT.map(|i| roles::ROLES[i].to_owned()).into(),
            ..Self::default()
        }
    }

    pub(crate) fn query(&self, now: i64) -> Result<Query> {
        let mut table = "jobs";
        let mut clauses = vec![];
        let mut args = vec![];
        let title = self.title.trim().to_lowercase();
        ensure!(title.chars().count() <= 200, "Enter up to 200 characters");
        if !title.is_empty() {
            // Literal substring, including %, _, quotes and backslashes.
            clauses.push("instr(title_key, ?) > 0");
            args.push(Value::Text(title));
        }
        if self.open {
            clauses.push("closed IS NULL");
        }
        if self.us {
            clauses.push(if self.unknown { "us IS NOT 0" } else { "us=1" });
        }
        if self.remote {
            clauses.push(if self.unknown {
                "arrangement IN ('remote','unknown')"
            } else {
                "arrangement='remote'"
            });
        }
        if self.internship {
            clauses.push("internship=1");
        }
        if let Some(days) = self.days {
            ensure!((1..=365).contains(&days), "Choose between 1 and 365 days");
            clauses.push("sort_at BETWEEN ? AND ? AND posted IS NOT NULL");
            args.push(Value::Integer(now.saturating_sub(i64::from(days) * DAY)));
            args.push(Value::Integer(now));
        }
        if !self.roles.is_empty() {
            for r in &self.roles {
                ensure!(roles::ROLES.contains(&r.as_str()), "Unknown role {r}");
            }
            clauses.push("role IN (SELECT value FROM json_each(?))");
            args.push(Value::Text(serde_json::to_string(&self.roles)?));
        }
        // Publication and retention maintain sources.listed atomically.
        // A board-only filter can use the same source parameters for both
        // the exact count and the ordered page in the current snapshot.
        let mut listed_count = (clauses == ["closed IS NULL"])
            .then_some("SELECT coalesce(sum(listed),0) FROM sources");
        if !self.companies.is_empty() || !self.collections.is_empty() {
            let mut boards = self.companies.clone();
            for id in &self.collections {
                let c = CATALOG
                    .collections
                    .iter()
                    .find(|c| id == &c.id)
                    .with_context(|| format!("Unknown collection {id}"))?;
                boards.extend(c.members.iter().cloned());
            }
            // SQLite estimates a tiny IN set for json_each regardless of its
            // size. Walking the unique (source,external) index and sorting
            // every match became costly for large collections at 1M jobs.
            if boards.len() >= 40 {
                table = "jobs INDEXED BY title_search";
            }
            if listed_count.is_some() {
                listed_count = Some(if boards.len() == 1 {
                    "SELECT coalesce(sum(listed),0) FROM sources WHERE id=?"
                } else {
                    "SELECT coalesce(sum(listed),0) FROM sources WHERE id IN (SELECT value FROM json_each(?))"
                });
            }
            if boards.len() == 1 {
                clauses.push("source=?");
                args.push(Value::Text(boards.pop_first().unwrap()));
            } else {
                clauses.push(if boards.len() >= 40 {
                    "board_member(source,?)"
                } else {
                    "source IN (SELECT value FROM json_each(?))"
                });
                args.push(Value::Text(serde_json::to_string(&boards)?));
            }
        }
        // us_open is narrow and ordered by board. For a broad U.S. search
        // with title filters it causes one table lookup per U.S. job.
        // title_search covers those predicates and can stop at the date bound.
        if self.us
            && self.open
            && !self.unknown
            && self.companies.is_empty()
            && self.collections.is_empty()
            && clauses.len() > 2
        {
            table = "jobs INDEXED BY title_search";
        }
        Ok(Query {
            table,
            listed_count,
            predicate: if clauses.is_empty() {
                "1".to_owned()
            } else {
                clauses.join(" AND ")
            },
            args,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cursor {
    key: String,
    at: i64,
    id: i64,
    as_of: i64,
    high_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Summary {
    pub id: i64,
    pub revision: i64,
    pub source: String,
    pub company: String,
    pub title: String,
    pub location: String,
    pub arrangement: Arrangement,
    pub us: Option<bool>,
    pub internship: bool,
    pub role: Option<String>,
    pub posted: Option<i64>,
    pub first_seen: i64,
    pub closed: Option<i64>,
}

impl Summary {
    pub fn date(&self) -> i64 {
        self.posted.unwrap_or(self.first_seen)
    }
}

#[derive(Debug, Serialize)]
pub struct Results {
    pub total: Option<usize>,
    pub generation: i64,
    pub jobs: Vec<Summary>,
    pub next: Option<Cursor>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobDetail {
    pub body: Detail,
    pub external: String,
    pub source: String,
    pub fetch_error: Option<String>,
}

impl Store {
    /// Cancel superseded reads between batches of SQLite instructions.
    /// The hook is confined to this search, never to writes or maintenance.
    #[cfg(feature = "desktop")]
    pub fn search_while_current(
        &self,
        criteria: &Criteria,
        after: Option<&Cursor>,
        limit: usize,
        now: i64,
        obsolete: impl Fn() -> bool + Send + Clone + 'static,
    ) -> Result<Option<Results>> {
        if obsolete() {
            return Ok(None);
        }
        self.db.progress_handler(4096, Some(obsolete.clone()));
        let result = self.search(criteria, after, limit, now);
        self.db.progress_handler(0, None::<fn() -> bool>);
        if obsolete() {
            Ok(None)
        } else {
            result.map(Some)
        }
    }

    /// The first page and count use one WAL snapshot. Later pages resume
    /// strictly below the previous (date, id). The high-water ID also keeps
    /// a newly imported, backdated posting out of an existing page sequence.
    pub fn search(
        &self,
        criteria: &Criteria,
        after: Option<&Cursor>,
        limit: usize,
        now: i64,
    ) -> Result<Results> {
        ensure!(
            (1..=500).contains(&limit),
            "Limit must be between 1 and 500"
        );
        let key = blake3::hash(&serde_json::to_vec(criteria)?)
            .to_hex()
            .to_string();
        let as_of = after.map_or(now, |c| c.as_of);
        let Query {
            table,
            listed_count,
            mut predicate,
            mut args,
        } = criteria.query(as_of)?;
        let tx = self.db.unchecked_transaction()?;
        let (generation, latest) = tx.query_row(
            "SELECT generation, (SELECT coalesce(max(id),0) FROM jobs) FROM meta",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let high_id = after.map_or(latest, |c| c.high_id);
        let total = if let Some(cursor) = after {
            ensure!(cursor.key == key, "Cursor belongs to another search");
            predicate.push_str(" AND (sort_at,id)<(?,?) AND id<=?");
            args.push(Value::Integer(cursor.at));
            args.push(Value::Integer(cursor.id));
            args.push(Value::Integer(high_id));
            None
        } else {
            let sql = if let Some(sql) = listed_count {
                sql.to_owned()
            } else if predicate == "1" {
                "SELECT count(*) FROM jobs".to_string()
            } else {
                format!("SELECT count(*) FROM {table} WHERE {predicate}")
            };
            Some(
                tx.prepare_cached(&sql)?
                    .query_row(params_from_iter(&args), |r| r.get(0))?,
            )
        };
        if total == Some(0) {
            tx.commit()?;
            return Ok(Results {
                total,
                generation,
                jobs: vec![],
                next: None,
            });
        }
        let sql = format!(
            "SELECT id,revision,source,(SELECT company FROM sources WHERE id=jobs.source),
            title,location,arrangement,us,internship,role,posted,first_seen,closed
            FROM {table} WHERE {predicate} ORDER BY sort_at DESC,id DESC LIMIT ?"
        );
        args.push(Value::Integer((limit + 1) as i64));
        let mut jobs = tx
            .prepare_cached(&sql)?
            .query_map(params_from_iter(&args), summary)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        resolve_locations(&tx, criteria, &mut jobs)?;
        tx.commit()?;
        let next = if jobs.len() > limit {
            jobs.pop();
            let last = jobs.last().unwrap();
            Some(Cursor {
                key,
                at: last.date(),
                id: last.id,
                as_of,
                high_id,
            })
        } else {
            None
        };
        Ok(Results {
            total,
            generation,
            jobs,
            next,
        })
    }

    pub fn detail(&self, id: i64, revision: Option<i64>) -> Result<JobDetail> {
        let (raw,extra,external,source,fetch_error) = self.db.query_row(
            "SELECT body,extra,external,source,fetch_error FROM details d JOIN jobs j ON j.id=d.job
                WHERE j.id=?1 AND (?2 IS NULL OR revision=?2)",params![id,revision],
            |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))
            .optional()?.context("This posting changed or expired. Refresh the search.")?;
        let mut body: Detail = serde_json::from_str(&raw)?;
        if let Some(description) = extra {
            body.description = description;
        }
        Ok(JobDetail {
            body,
            external,
            source,
            fetch_error,
        })
    }

    pub fn us_open_counts(&self) -> Result<std::collections::HashMap<String, usize>> {
        let mut q = self.db.prepare_cached(
            "SELECT source,count(*) FROM jobs INDEXED BY us_open
             WHERE us=1 AND closed IS NULL GROUP BY source",
        )?;
        Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn weekly_counts(&self, now: i64) -> Result<std::collections::HashMap<String, usize>> {
        self.weekly_counts_for(now, false)
    }

    pub fn weekly_counts_for(
        &self,
        now: i64,
        us: bool,
    ) -> Result<std::collections::HashMap<String, usize>> {
        // ORDER by source would scan every job. Limit to the last week
        // first. For dated jobs sort_at is exactly posted.
        let mut q = self.db.prepare_cached(
            "SELECT source,count(*) FROM jobs INDEXED BY title_search
            WHERE sort_at BETWEEN ? AND ? AND closed IS NULL AND posted IS NOT NULL AND (NOT ? OR us=1) GROUP BY source",
        )?;
        Ok(q.query_map(params![now - 7 * DAY, now, us], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
}

// SQLite lowers large IN lists to B-tree probes. The second argument is
// constant for each execution, so SQLite can reuse a statement-local set.
pub(crate) fn register(db: &rusqlite::Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags as Flags;
    use std::collections::HashSet;
    db.create_scalar_function(
        "board_member",
        2,
        Flags::SQLITE_UTF8 | Flags::SQLITE_DETERMINISTIC | Flags::SQLITE_DIRECTONLY,
        |ctx| {
            let set = ctx.get_or_create_aux(1, |v| -> rusqlite::Result<HashSet<String>> {
                serde_json::from_slice(v.as_bytes()?)
                    .map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))
            })?;
            Ok(set.contains(ctx.get_raw(0).as_str()?))
        },
    )?;
    Ok(())
}

fn summary(r: &rusqlite::Row<'_>) -> rusqlite::Result<Summary> {
    Ok(Summary {
        id: r.get(0)?,
        revision: r.get(1)?,
        source: r.get(2)?,
        company: r.get(3)?,
        title: r.get(4)?,
        location: r.get(5)?,
        arrangement: Arrangement::from_str_or_unknown(&r.get::<_, String>(6)?),
        us: r.get(7)?,
        internship: r.get(8)?,
        role: r.get(9)?,
        posted: r.get(10)?,
        first_seen: r.get(11)?,
        closed: r.get(12)?,
    })
}

fn resolve_locations(
    tx: &rusqlite::Connection,
    criteria: &Criteria,
    jobs: &mut [Summary],
) -> Result<()> {
    // The primary location can be abroad for a multi-location US job.
    // Resolve only ambiguous rows on this page, never the count or scan.
    if criteria.us && !criteria.unknown {
        let mut places =
            tx.prepare_cached("SELECT json_extract(body,'$.locations') FROM details WHERE job=?")?;
        for job in jobs {
            if !crate::boards::us_location(&job.location) {
                let json: Option<String> = places
                    .query_row([job.id], |r| r.get(0))
                    .optional()?
                    .flatten();
                if let Some(json) = json
                    && let Some(place) = serde_json::from_str::<Vec<String>>(&json)?
                        .into_iter()
                        .find(|s| crate::boards::us_location(s))
                {
                    job.location = place;
                }
            }
        }
    }

    Ok(())
}

#[cfg(feature = "models")]
impl Store {
    /// Score all filtered titles from one snapshot before limiting the list.
    /// Compare cached text only for the bounded pool. Yield to newer input.
    pub fn matches(
        &self,
        criteria: &Criteria,
        scope: crate::matching::Scope,
        at: i64,
        obsolete: impl Fn() -> bool,
    ) -> Result<Option<crate::matching::Page>> {
        use crate::matching::{Local, Matches, PAGE_LIMIT, Page, QUESTIONS, Recorded};
        use std::collections::HashMap;
        let tx = self.db.unchecked_transaction()?;
        let p = &crate::matching::confirmed(&tx, scope.profile)?;
        let local = Local::new(p);
        let mut c = criteria.clone();
        c.us = true;
        c.unknown = false;
        c.open = true;
        let Query {
            predicate,
            args,
            table,
            ..
        } = c.query(at)?;
        let generation = tx.query_row("SELECT generation FROM meta", [], |r| r.get(0))?;
        let mut known = HashMap::new();
        let mut cached = tx.prepare(
            "SELECT a.job,a.answers FROM assessments a JOIN jobs j
            ON j.id=a.job AND j.revision=a.revision
            WHERE a.profile=? AND a.model=? AND a.questions=? AND j.closed IS NULL AND j.us=1",
        )?;
        let mut rows = cached.query(params![scope.profile, scope.model.id(), QUESTIONS])?;
        while let Some(row) = rows.next()? {
            if obsolete() {
                return Ok(None);
            }
            let record: Recorded = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
            known.insert(row.get::<_, i64>(0)?, record.fit(p));
        }
        // The broad scan remains on the existing covering title index.
        let table = if c.companies.is_empty() && c.collections.is_empty() {
            "jobs INDEXED BY title_search"
        } else {
            table
        };
        let mut q = tx.prepare(&format!(
            "SELECT id,title_key,role,arrangement,sort_at FROM {table} WHERE {predicate}"
        ))?;
        let mut rows = q.query(params_from_iter(&args))?;
        // Keep separate shortlists so there are still candidates for the
        // next review when more than a page of results is already assessed.
        use std::{cmp::Reverse, collections::BinaryHeap};
        let mut best = BinaryHeap::with_capacity(PAGE_LIMIT + 1);
        let mut unreviewed = BinaryHeap::with_capacity(PAGE_LIMIT + 1);
        let mut reviewed = 0;
        let mut count = 0;
        while let Some(r) = rows.next()? {
            if obsolete() {
                return Ok(None);
            }
            let key = r.get::<_, i64>(0)?;
            let (list, tier, score) = if let Some(fit) = known.get(&key) {
                reviewed += 1;
                (
                    &mut best,
                    if fit.conflicts.is_empty() { 2 } else { 0 },
                    i32::from(fit.score.unwrap_or_default()),
                )
            } else {
                if scope.reviewed_only {
                    continue;
                }
                (
                    &mut unreviewed,
                    1,
                    local.priority_key(
                        r.get_ref(1)?.as_str()?,
                        r.get_ref(2)?.as_str_or_null()?,
                        r.get_ref(3)?.as_str()?,
                    ),
                )
            };
            count += 1;
            let entry = Reverse((tier, score, r.get::<_, i64>(4)?, key));
            if list.len() < PAGE_LIMIT {
                list.push(entry);
            } else if list.peek().is_some_and(|worst| entry < *worst) {
                *list.peek_mut().unwrap() = entry;
            }
        }
        let total = Some(count);
        let mut ordered = best.into_sorted_vec();
        let pool: Vec<_> = unreviewed
            .into_iter()
            .map(|Reverse((_, _, _, id))| id)
            .collect();
        let Some(ranked) = self.rank_candidates(&tx, scope, p, &pool, &obsolete)? else {
            return Ok(None);
        };
        let mut pending = vec![];
        let mut labels = vec![];
        let mut candidates = Vec::with_capacity(ranked.len());
        for (i, r) in ranked.into_iter().enumerate() {
            let id = r.key.0;
            candidates.push(id);
            if i < 60 {
                pending.push(r.key);
                labels.push(format!("{}  ·  {}", r.title, r.company));
            }
            known.insert(id, r.fit.into_fit());
            ordered.push(Reverse((1, -(i as i32), 0, id)));
        }
        ordered.sort_unstable();
        let mut fits = HashMap::new();
        let mut jobs = vec![];
        let mut get=tx.prepare_cached("SELECT id,revision,source,(SELECT company FROM sources WHERE id=jobs.source),
            title,location,arrangement,us,internship,role,posted,first_seen,closed FROM jobs WHERE id=?")?;
        for Reverse((_, _, _, key)) in ordered.into_iter().take(PAGE_LIMIT) {
            if obsolete() {
                return Ok(None);
            }
            let job = get.query_row([key], summary)?;
            fits.insert(key, known.remove(&key).context("Missing ranking evidence")?);
            jobs.push(job);
        }
        resolve_locations(&tx, &c, &mut jobs)?;
        Ok(Some(Page {
            results: Results {
                jobs,
                total,
                generation,
                next: None,
            },
            matches: Matches {
                scope,
                reviewed,
                pending,
                labels,
                candidates,
                fits,
            },
        }))
    }
}

#[cfg(feature = "models")]
impl Store {
    /// Resolve a small, ordered set of agent references through the same
    /// predicates as Jobs. Changed/closed jobs never inherit an older card.
    pub(crate) fn agent_rows(
        &self,
        criteria: &Criteria,
        keys: &[(i64, i64)],
        now: i64,
    ) -> Result<Vec<Summary>> {
        let tx = self.db.unchecked_transaction()?;
        let data = Self::agent_rows_in(&tx, criteria, keys, now)?;
        tx.commit()?;
        Ok(data)
    }

    pub(crate) fn agent_rows_in(
        tx: &rusqlite::Connection,
        criteria: &Criteria,
        keys: &[(i64, i64)],
        now: i64,
    ) -> Result<Vec<Summary>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        ensure!(keys.len() <= 100, "Too many postings in one read");
        let mut c = criteria.clone();
        c.us = true;
        c.open = true;
        c.unknown = false;
        c.days = Some(c.days.unwrap_or(7).clamp(1, 30));
        let Query {
            predicate,
            mut args,
            ..
        } = c.query(now)?;
        args.push(Value::Text(serde_json::to_string(keys)?));
        let sql = format!(
            "SELECT id,revision,source,(SELECT company FROM sources WHERE id=jobs.source),
              title,location,arrangement,us,internship,role,posted,first_seen,closed
              FROM jobs WHERE {predicate} AND (id,revision) IN
              (SELECT json_extract(value,'$[0]'),json_extract(value,'$[1]') FROM json_each(?))"
        );
        let mut jobs = tx
            .prepare_cached(&sql)?
            .query_map(params_from_iter(&args), summary)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        resolve_locations(tx, &c, &mut jobs)?;
        jobs.sort_by_key(|j| keys.iter().position(|(id, _)| *id == j.id));
        Ok(jobs)
    }
}
