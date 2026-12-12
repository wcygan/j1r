use crate::{
    MINUTE,
    model::{self, Event, Listing, Observation, Page, Posting, Scan, Write},
    roles,
    store::{Claim, Store, gap},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug)]
pub enum Fetch {
    Read { page: Page, etag: Option<String> },
    Unchanged,
    Failed(Failure),
}

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub status: Option<u16>,
    pub retry_after: i64,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: None,
            retry_after: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Complete,
    Unchanged,
    More,
    Short,
    Failed,
    Superseded,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Unchanged => "unchanged",
            Self::More => "more",
            Self::Short => "short",
            Self::Failed => "failed",
            Self::Superseded => "superseded",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub source: String,
    pub outcome: Outcome,
    pub seen: usize,
    pub inserted: usize,
    pub updated: usize,
    pub reopened: usize,
    pub closed: usize,
    pub ignored: usize,
    pub error: Option<String>,
}

impl Report {
    pub fn changes(&self) -> usize {
        self.inserted + self.updated + self.reopened + self.closed
    }
    fn new(claim: &Claim) -> Self {
        Self {
            source: claim.id.clone(),
            outcome: Outcome::Superseded,
            seen: 0,
            inserted: 0,
            updated: 0,
            reopened: 0,
            closed: 0,
            ignored: 0,
            error: None,
        }
    }
}

struct Prepared<'a> {
    job: &'a Posting,
    digest: blake3::Hash,
    body: String,
    role: Option<&'static str>,
}

fn prepare<'a>(claim: &Claim, page: &'a Page) -> Result<Vec<Prepared<'a>>> {
    if let Some(next) = page.next {
        ensure!(next > claim.cursor, "Board cursor did not advance");
    }
    let mut keys = HashSet::new();
    page.jobs
        .iter()
        .map(|job| {
            ensure!(
                !job.key.trim().is_empty() && !job.title.trim().is_empty(),
                "Missing listing ID or title"
            );
            ensure!(
                keys.insert(&job.key),
                "Duplicate listing ID on a single page"
            );
            let url = url::Url::parse(&job.detail.url).context("Invalid listing URL")?;
            ensure!(
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.has_host(),
                "Expected an HTTPS posting link without credentials"
            );
            let body = serde_json::to_string(&job.detail)?;
            let role = roles::classify(&job.title);
            // Workday gives a relative day, which stops advancing at "30+ days".
            let absolute_date = if claim.parts().0 == "workday" {
                None
            } else {
                job.posted
            };
            let digest = blake3::hash(&serde_json::to_vec(&(
                &job.title,
                absolute_date,
                job.arrangement,
                job.us,
                job.internship,
                &job.detail,
                role,
            ))?);
            Ok(Prepared {
                job,
                digest,
                role,
                body,
            })
        })
        .collect()
}

fn write_present(
    db: &Connection,
    source: &str,
    row: &Prepared<'_>,
    now: i64,
    report: &mut Report,
) -> Result<()> {
    let j = row.job;
    if j.posted.is_some_and(|t| t < now - model::MAX_AGE) {
        report.ignored += 1;
        return Ok(());
    }
    let stored = db
        .prepare_cached(
            "SELECT id,closed IS NOT NULL,missed,digest FROM jobs WHERE source=? AND external=?",
        )?
        .query_row(params![source, j.key], |r| {
            let listing = if r.get::<_, bool>(1)? {
                Listing::Closed
            } else {
                Listing::Listed { missed: r.get(2)? }
            };
            Ok((
                r.get::<_, i64>(0)?,
                listing,
                r.get_ref(3)?.as_blob()? != row.digest.as_bytes(),
            ))
        })
        .optional()?
        .unwrap_or((0, Listing::New, true));
    let (id, state, changed) = stored;
    let action = model::observe(state, Observation::Present { changed });
    match action {
        Write::None => return Ok(()),
        Write::ClearMiss | Write::Reopen { revised: false } => {
            if state == Listing::Closed {
                report.reopened += 1;
            }
            db.execute("UPDATE jobs SET closed=NULL, missed=0 WHERE id=?", [id])?;
            return Ok(());
        }
        Write::Revise => report.updated += 1,
        Write::Reopen { revised: true } => report.reopened += 1,
        Write::Insert => report.inserted += 1,
        Write::Close | Write::Miss => unreachable!("observed a present listing"),
    }
    let id: i64 = db.prepare_cached(
        "INSERT INTO jobs (source, external, digest, title, title_key, location, role, arrangement, us, internship, posted, first_seen)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(source,external) DO UPDATE SET digest=excluded.digest,title=excluded.title,
           title_key=excluded.title_key,location=excluded.location,role=excluded.role,arrangement=excluded.arrangement,
           us=excluded.us,internship=excluded.internship,posted=excluded.posted,revision=jobs.revision+1,
           closed=NULL,missed=0 RETURNING id")?.query_row(params![source, j.key, row.digest.as_bytes().as_slice(),
            j.title, j.title.to_lowercase(), j.detail.locations.first().map_or("", String::as_str), row.role,
            j.arrangement.as_str(), j.us, j.internship, j.posted,now], |r|r.get(0))?;
    db.prepare_cached("INSERT INTO details (job,body) VALUES(?,?)
        ON CONFLICT(job) DO UPDATE SET body=excluded.body,extra=NULL,fetch_until=NULL,fetch_error=NULL")?
        .execute(params![id,row.body])?;
    Ok(())
}

fn close_missing(
    db: &Connection,
    source: &str,
    paged: bool,
    current: &HashSet<&str>,
    now: i64,
    report: &mut Report,
) -> Result<()> {
    let mut stmt = db.prepare_cached("SELECT id, missed, external FROM jobs j WHERE source=? AND closed IS NULL
        AND (?=0 OR NOT EXISTS(SELECT 1 FROM observed o WHERE o.source=j.source AND o.external=j.external))")?;
    let missing = stmt
        .query_map(params![source, paged], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, missed, key) in missing {
        if !paged && current.contains(key.as_str()) {
            continue;
        }
        match model::observe(Listing::Listed { missed }, Observation::Missing { paged }) {
            Write::Miss => {
                db.prepare_cached("UPDATE jobs SET missed=1 WHERE id=?")?
                    .execute([id])?;
            }
            Write::Close => {
                db.prepare_cached("UPDATE jobs SET closed=?,missed=0 WHERE id=?")?
                    .execute(params![now, id])?;
                report.closed += 1;
            }
            _ => unreachable!("absent current listing"),
        }
    }
    Ok(())
}

struct Walk {
    start: i64,
    slot: i64,
    quiet: u32,
    changes: usize,
    failures: u32,
    client_errors: u32,
    until: i64,
    expected: Option<u32>,
    seen: usize,
}

impl Store {
    /// Parse and hash before taking the write lock. A malformed page enters
    /// backoff with all previously committed pages intact.
    pub fn finish(&mut self, claim: &Claim, fetch: Fetch, now: i64) -> Result<Report> {
        let prepared = match &fetch {
            Fetch::Read { page, .. } => match prepare(claim, page) {
                Ok(rows) => rows,
                Err(e) => {
                    return self.finish(
                        claim,
                        Fetch::Failed(Failure::new(format!("Invalid page: {e:#}"))),
                        now,
                    );
                }
            },
            Fetch::Unchanged if claim.etag.is_none() || claim.cursor != 0 => {
                return self.finish(
                    claim,
                    Fetch::Failed(Failure::new("Unexpected HTTP 304")),
                    now,
                );
            }
            _ => vec![],
        };
        let mut report = Report::new(claim);
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let walk = tx.query_row(
            "SELECT coalesce(walk_start,last_start),slot,quiet,changes,failures,client_errors,lease_until,expected,seen
            FROM sources WHERE id=? AND attempt=? AND cursor=? AND enabled=1",
            params![claim.id,claim.attempt,claim.cursor], |r| Ok(Walk {
                start:r.get(0)?,slot:r.get(1)?,quiet:r.get(2)?,changes:r.get(3)?,failures:r.get(4)?,
                client_errors:r.get(5)?,until:r.get(6)?,expected:r.get(7)?,seen:r.get(8)?,
            })).optional()?;
        let Some(walk) = walk else {
            return Ok(report);
        };
        let state = Scan::Reading {
            attempt: claim.attempt,
            until: walk.until,
        };
        if !matches!(
            state.transition(
                Event::Finish {
                    attempt: claim.attempt,
                    due: now
                },
                now
            ),
            Scan::Waiting { .. }
        ) {
            return Ok(report);
        }
        let id = &claim.id;
        match &fetch {
            Fetch::Failed(failure) => {
                let provider = claim.parts().0;
                let rate = failure.status == Some(429)
                    || (failure.status == Some(403)
                        && matches!(provider, "eightfold" | "microsoft" | "meta"));
                let pause = rate && (gap(provider) > 0 || failure.status == Some(429));
                let client = if !rate && matches!(failure.status, Some(400..=499)) {
                    walk.client_errors + 1
                } else {
                    0
                };
                let delay = model::backoff(
                    walk.failures,
                    rate && provider == "eightfold",
                    failure.retry_after,
                );
                let due = now.saturating_add(delay);
                let blocked = if rate || failure.retry_after > 0 {
                    due
                } else {
                    0
                };
                if pause {
                    tx.execute(
                        "UPDATE providers SET blocked_until=max(blocked_until,?) WHERE id=?",
                        params![due, provider],
                    )?;
                }
                report.outcome = Outcome::Failed;
                let mut message: String = failure.message.chars().take(400).collect();
                if client >= 24 {
                    message.push_str(" · Paused after 24 client errors");
                }
                tx.execute("UPDATE sources SET attempt=NULL,lease_until=NULL,requested=0,failures=failures+1,
                    client_errors=?,enabled=?,due=?,blocked_until=?,error=? WHERE id=?",
                    params![client,client<24,due,blocked,message,id])?;
                if client >= 24 {
                    Self::reset_walk(&tx, id)?;
                }
                report.error = Some(message);
            }
            Fetch::Unchanged => {
                report.outcome = Outcome::Unchanged;
                let due = model::next_due(walk.start, now, walk.slot, 0);
                tx.execute(
                    "UPDATE sources SET attempt=NULL,lease_until=NULL,requested=0,due=?,last_ok=?,
                    failures=0,blocked_until=0,client_errors=0,error=NULL WHERE id=?",
                    params![due, now, id],
                )?;
            }
            Fetch::Read { page, etag } => {
                let paged = claim.cursor > 0 || page.next.is_some();
                let mut ids = HashSet::with_capacity(if paged { 0 } else { prepared.len() });
                let mut seen = if claim.cursor == 0 { 0 } else { walk.seen };
                for row in &prepared {
                    if paged {
                        seen += tx
                            .prepare_cached(
                                "INSERT OR IGNORE INTO observed(source,external) VALUES(?,?)",
                            )?
                            .execute(params![id, row.job.key])?;
                    } else {
                        ids.insert(row.job.key.as_str());
                        seen += 1;
                    }
                    write_present(&tx, id, row, now, &mut report)?;
                }
                report.seen = seen;
                let expected = page.total.or(walk.expected);
                if let Some(next) = page.next {
                    report.outcome = Outcome::More;
                    tx.execute("UPDATE sources SET attempt=NULL,lease_until=NULL,cursor=?,carry=coalesce(?,carry),
                        walk_start=?,pages=pages+1,changes=changes+?,seen=?,expected=?,due=?,etag=NULL,
                        failures=0,client_errors=0,blocked_until=0,error=NULL WHERE id=?",
                        params![next,page.carry,walk.start,report.changes(),seen,expected,now,id])?;
                } else {
                    let short =
                        expected.is_some_and(|count| (seen as u64) * 10 < u64::from(count) * 9);
                    if short {
                        report.outcome = Outcome::Short;
                        report.error = Some(format!(
                            "Incomplete board: {seen} of {} listings. Kept previous jobs.",
                            expected.unwrap()
                        ));
                    } else {
                        report.outcome = Outcome::Complete;
                        close_missing(&tx, id, paged, &ids, now, &mut report)?;
                    }
                    let quiet = if !short && paged && walk.changes + report.changes() == 0 {
                        (walk.quiet + 1).min(3)
                    } else {
                        0
                    };
                    let due = if short {
                        now + 5 * MINUTE
                    } else {
                        model::next_due(walk.start, now, walk.slot, quiet)
                    };
                    let tag = if paged || short {
                        None
                    } else {
                        etag.as_deref()
                    };
                    tx.execute("UPDATE sources SET attempt=NULL,lease_until=NULL,requested=0,cursor=0,carry=NULL,
                        walk_start=NULL,pages=0,changes=0,seen=?,expected=?,quiet=?,due=?,etag=?,
                        last_ok=CASE WHEN ? THEN last_ok ELSE ? END,failures=?,client_errors=0,blocked_until=0,error=?
                        WHERE id=?",params![seen,expected,quiet,due,tag,short,now,short,report.error,id])?;
                    if paged {
                        tx.execute("DELETE FROM observed WHERE source=?", [id])?;
                    }
                }
                if report.changes() > 0 {
                    tx.execute(
                        "UPDATE sources SET listed=listed+?-? WHERE id=?",
                        params![report.inserted + report.reopened, report.closed, id],
                    )?;
                    tx.execute("UPDATE meta SET generation=generation+1", [])?;
                }
            }
        }
        tx.execute(
            "UPDATE attempts SET outcome=?,ended=?,message=?,seen=?,changed=? WHERE id=?",
            params![
                report.outcome.label(),
                now,
                report.error,
                report.seen,
                report.changes(),
                claim.attempt
            ],
        )?;
        tx.commit()?;
        Ok(report)
    }
}
