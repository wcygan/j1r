//! A narrow metadata pass followed by at most 500 cached descriptions.
//! A confirmed profile, classifier results and feedback are all optional.
use super::{Pick, Plan, Report, Store, feedback::Learned};
use crate::{
    DAY,
    matching::{Local, PAGE_LIMIT, Scope},
    profile::Profile,
    retrieval::{self, Document, words},
};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(super) struct Checkpoint {
    high: i64,
    changed: i64,
    checked: i64,
}
impl Checkpoint {
    fn snapshot(db: &Connection, checked: i64) -> Result<Self> {
        Ok(db.query_row(
            "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name='jobs'),0),
            coalesce((SELECT seq FROM sqlite_sequence WHERE name='daily_changes'),0)",
            [],
            |r| {
                Ok(Self {
                    high: r.get(0)?,
                    changed: r.get(1)?,
                    checked,
                })
            },
        )?)
    }
    fn read(db: &Connection, search: i64) -> Result<Option<Self>> {
        Ok(db
            .query_row(
                "SELECT high_id, changed, checked FROM daily_cursor WHERE search=?",
                [search],
                |r| {
                    Ok(Self {
                        high: r.get(0)?,
                        changed: r.get(1)?,
                        checked: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }
    pub fn save(self, db: &Connection, search: i64) -> Result<()> {
        db.execute(
            "INSERT OR REPLACE INTO daily_cursor(search,high_id,changed,checked) VALUES(?,?,?,?)",
            params![search, self.high, self.changed, self.checked],
        )?;
        Ok(())
    }
}

pub(super) struct Batch {
    pub report: Report,
    pub checkpoint: Checkpoint,
    pub feedback_version: i64,
    pub unreviewed: Vec<(i64, i64)>,
}

fn text(s: &str) -> String {
    normalize(words(s))
}

fn normalize(tokens: String) -> String {
    tokens
        .replace(" sr ", " senior ")
        .replace(" back end ", " backend ")
        .replace(" front end ", " frontend ")
        .replace(" full stack ", " fullstack ")
}

fn backend_mention(field: &str) -> bool {
    [
        " backend ",
        " server side ",
        " microservices ",
        " microservice ",
    ]
    .into_iter()
    .any(|term| field.contains(term))
}

fn backend_title(title: &str) -> bool {
    // Back-end physical design is also a hardware discipline.
    backend_mention(title)
        && ![
            " qa ",
            " sdet ",
            " test ",
            " testing ",
            " cad ",
            " asic ",
            " physical design ",
            " silicon ",
            " fpga ",
        ]
        .iter()
        .any(|t| title.contains(t))
}

struct Terms<'a>(Vec<(&'a str, String)>);
impl<'a> Terms<'a> {
    fn new(terms: &'a [String]) -> Self {
        let mut out = Vec::new();
        for term in terms {
            let canonical = text(term);
            if !out.iter().any(|(_, key)| *key == canonical) {
                out.push((term.as_str(), canonical));
            }
        }
        Self(out)
    }
    fn any(&self, field: &str) -> bool {
        self.0.iter().any(|(_, k)| field.contains(k))
    }
    fn hits(&self, field: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter_map(|(raw, k)| field.contains(k).then_some(*raw))
            .collect()
    }
}

pub(super) fn rank(
    db: &Connection,
    profile: Option<i64>,
    plan: &Plan,
    search: Option<i64>,
    at: i64,
    limit: usize,
) -> Result<Batch> {
    let p: Profile = match profile {
        Some(id) => serde_json::from_str(&db.query_row(
            "SELECT document FROM profile_revisions WHERE id=?",
            [id],
            |r| r.get::<_, String>(0),
        )?)?,
        None => Profile::default(),
    };
    let learned = Learned::load(db, profile)?;
    let feedback_version = db.query_row("SELECT generation FROM daily_state", [], |r| r.get(0))?;
    let mut report = Report {
        signals: learned.count,
        ..Default::default()
    };
    let filter = &plan.criteria;
    let local = Local::new(&p);
    let (title_any, exclude, places, required, preferred) = (
        Terms::new(&plan.title_any),
        Terms::new(&plan.exclude_title),
        Terms::new(&plan.locations),
        Terms::new(&plan.required),
        Terms::new(&plan.preferred),
    );
    let checkpoint = Checkpoint::snapshot(db, at)?;
    let previous = search
        .map(|id| Checkpoint::read(db, id))
        .transpose()?
        .flatten();
    let query = filter.query(at)?;
    let mut predicate = query.predicate;
    let mut args = query.args;
    if learned.count > 0 {
        predicate.push_str(" AND NOT EXISTS(SELECT 1 FROM daily_feedback f WHERE f.profile IS ? AND f.job=jobs.id)");
        args.push(Value::from(profile));
    }
    let needs_text = plan.backend_only || !plan.required.is_empty();
    let title_filters = !plan.title_any.is_empty() || !plan.exclude_title.is_empty();
    let plain = !title_filters && plan.locations.is_empty();
    let mut table = query.table;
    // For ordinary filters, count on the covering title index. Resolve
    // revisions and descriptions only for IDs within this check's delta.
    let mut revised = HashSet::new();
    if let Some(prev) = previous {
        if plain {
            report.eligible = db
                .prepare_cached(&format!("SELECT count(*) FROM {table} WHERE {predicate}"))?
                .query_row(params_from_iter(&args), |r| r.get(0))?;
            predicate.push_str(
                " AND id IN (
                SELECT id FROM jobs WHERE id>?
                UNION SELECT job FROM daily_changes WHERE seq>? AND (detail=0 OR ?)
                UNION SELECT id FROM jobs INDEXED BY title_search WHERE sort_at>? AND sort_at<=?)",
            );
            args.extend([
                Value::Integer(prev.high),
                Value::Integer(prev.changed),
                Value::Integer(i64::from(needs_text)),
                Value::Integer(prev.checked),
                Value::Integer(at),
            ]);
            table = "jobs NOT INDEXED";
        } else if checkpoint.changed > prev.changed {
            let mut q =
                db.prepare_cached("SELECT job FROM daily_changes WHERE seq>? AND (detail=0 OR ?)")?;
            revised = q
                .query_map(params![prev.changed, needs_text], |r| r.get(0))?
                .collect::<rusqlite::Result<HashSet<i64>>>()?;
        }
    }
    let mut pool = vec![];
    let mut revisions = HashSet::new();
    {
        let sql = format!(
            "SELECT id,title_key,role,arrangement,sort_at,{} FROM {table} WHERE {predicate}",
            if plan.locations.is_empty() {
                "NULL"
            } else {
                "location"
            }
        );
        let mut q = db.prepare_cached(&sql)?;
        let mut rows = q.query(params_from_iter(args))?;
        let mut locations =
            db.prepare_cached("SELECT json_extract(body,'$.locations') FROM details WHERE job=?")?;
        while let Some(r) = rows.next()? {
            let id = r.get::<_, i64>(0)?;
            let key = r.get_ref(1)?.as_str()?;
            let title = if title_filters || needs_text || !plan.preferred.is_empty() {
                text(key)
            } else {
                String::new()
            };
            if (!plan.title_any.is_empty() && !title_any.any(&title)) || exclude.any(&title) {
                continue;
            }
            if !plan.locations.is_empty() {
                let primary = r.get_ref(5)?.as_str()?;
                if !places.any(&text(primary)) || !crate::boards::us_location(primary) {
                    let all: Vec<String> = serde_json::from_str(
                        &locations.query_row([id], |r| r.get::<_, String>(0))?,
                    )?;
                    if !all.iter().any(|l| {
                        (all.len() == 1 || crate::boards::us_location(l)) && places.any(&text(l))
                    }) {
                        continue;
                    }
                }
            }
            if previous.is_none() || !plain {
                report.eligible += 1;
            }
            let posted = r.get::<_, i64>(4)?;
            if previous.is_some_and(|prev| id <= prev.high && posted <= prev.checked) {
                if !plain && !revised.contains(&id) {
                    continue;
                }
                revisions.insert(id);
                report.changed += 1;
            } else {
                report.new += 1;
            }
            let role = r.get_ref(2)?.as_str_or_null()?;
            let style = r.get_ref(3)?.as_str()?;
            let priority = local.priority_key(key, role, style)
                + 25 * preferred.hits(&title).len() as i32
                + 40 * required.hits(&title).len() as i32
                + 40 * i32::from(plan.backend_only && backend_title(&title));
            pool.push((priority, posted, id));
        }
    }
    if pool.len() > PAGE_LIMIT {
        pool.select_nth_unstable_by(PAGE_LIMIT, |a, b| b.cmp(a));
        pool.truncate(PAGE_LIMIT);
    }
    pool.sort_unstable_by(|a, b| b.cmp(a));
    let mut version = db.prepare_cached("SELECT revision FROM jobs WHERE id=?")?;
    let keys = pool
        .into_iter()
        .map(|(_, _, id)| version.query_row([id], |r| Ok((id, r.get::<_, i64>(0)?))))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut jobs = Vec::new();
    for chunk in keys.chunks(100) {
        jobs.extend(Store::agent_rows_in(db, filter, chunk, at)?);
    }
    report.inspected = jobs.len();
    let mut bodies = HashMap::with_capacity(jobs.len());
    let mut reader = retrieval::PostingReader::new(db, &p)?;
    for j in &jobs {
        let text = reader.read(j.id)?;
        if !text.description.trim().is_empty() {
            report.described += 1;
        }
        bodies.insert(j.id, text);
    }
    jobs.retain(|j| {
        if !needs_text {
            return true;
        }
        // Match within each field. A phrase cannot start at the end of a
        // title and finish in the first sentence of the description.
        let title = text(&j.title);
        let description = &bodies[&j.id].description;
        let backend_title = plan.backend_only && backend_title(&title);
        if required.0.is_empty() && backend_title {
            return true;
        }
        let body = normalize(retrieval::work_words(description));
        if plan.backend_only
            && !backend_title
            && !(backend_mention(&body) && retrieval::backend_duties(description))
        {
            return false;
        }
        required
            .0
            .iter()
            .all(|(_, key)| title.contains(key) || body.contains(key))
    });
    report.qualified = jobs.len();
    let mut fits = HashMap::new();
    if let Some(profile) = profile {
        let model = super::store::classifier(db)?;
        fits = Store::agent_fits_in(
            db,
            Scope {
                profile,
                model,
                reviewed_only: false,
            },
            &jobs,
        )?;
        report.reviewed = fits.len();
    }
    let terms: Vec<_> = preferred.0.iter().map(|(_, key)| key.as_str()).collect();
    let ranker = retrieval::Ranker::with_preferences(&p, &terms);
    let mut evidence: Vec<_> = jobs
        .iter()
        .map(|job| {
            let body = &bodies[&job.id];
            ranker.rank_with(
                &Document {
                    title: &job.title,
                    role: job.role.as_deref(),
                    style: job.arrangement.as_str(),
                    description: &body.description,
                },
                &body.locations,
                &body.pay,
            )
        })
        .collect();
    retrieval::compare(&mut evidence);
    let mut ranked = vec![];
    for (job, w) in jobs.into_iter().zip(evidence) {
        let at_job = job.date();
        let title_only = !w.described;
        let fit = fits.get(&job.id);
        let review = fit.and_then(|f| f.score);
        let (adjustment, feedback) = learned.adjustment(&job, &bodies[&job.id].description);
        let mut matched: Vec<_> = preferred
            .0
            .iter()
            .zip(&w.preferences)
            .filter_map(|((label, _), &strength)| (strength > 0.).then_some((*label, strength)))
            .collect();
        matched.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut reasons = vec![];
        let fresh = (1. - (at - at_job) as f64 / (DAY * i64::from(filter.days.unwrap())) as f64)
            .clamp(0., 1.);
        let mut points = 10. * fresh
            + f64::from(adjustment)
            + 6. * matched.iter().take(4).map(|m| m.1).sum::<f64>();
        if profile.is_some() {
            points += 0.65 * w.points();
        }
        if let Some(score) = review {
            points += (f64::from(score) - 60.) * 0.46;
        }
        if fit.is_some_and(|f| !f.conflicts.is_empty()) {
            points -= 32.;
            reasons.push("Check requirements".to_string());
        } else if let Some(reason) = w.caution() {
            reasons.push(reason.into());
        }
        if let Some(signal) = feedback {
            reasons.push(signal);
        }
        let topics: Vec<_> = matched.iter().filter(|x| x.1 >= 0.7).map(|x| x.0).collect();
        if !topics.is_empty() {
            reasons.push(format!(
                "Matches {}",
                topics
                    .iter()
                    .take(3)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !plan.required.is_empty() {
            reasons.push(format!(
                "Mentions {}",
                plan.required
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !w.overlap.is_empty() {
            reasons.push(format!(
                "Profile overlap · {}",
                w.overlap
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        } else if w.work >= 0.99 {
            reasons.push("Target role".into());
        }
        if reasons.is_empty() {
            reasons.push("Matches your filters".into());
        }
        let changed = revisions.contains(&job.id);
        ranked.push((
            points,
            Pick {
                job,
                changed,
                reasons,
                adjustment,
                review,
                title_only,
                stale: false,
            },
        ));
    }
    ranked.sort_by(|(sa, a), (sb, b)| {
        sb.total_cmp(sa)
            .then_with(|| b.job.date().cmp(&a.job.date()))
            .then_with(|| b.job.id.cmp(&a.job.id))
    });
    let unreviewed = ranked
        .iter()
        .filter(|(_, p)| !p.title_only && p.review.is_none())
        .map(|(_, p)| (p.job.id, p.job.revision))
        .take(crate::matching::GROUP)
        .collect();
    // Diversify without losing good jobs in a single-company search.
    let mut unique = HashSet::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut overflow = vec![];
    for (_, pick) in ranked {
        let j = &pick.job;
        if !unique.insert((j.company.clone(), text(&j.title), text(&j.location))) {
            continue;
        }
        let count = counts.entry(j.company.clone()).or_default();
        *count += 1;
        if *count <= 2 {
            report.picks.push(pick);
        } else {
            overflow.push(pick);
        }
        if report.picks.len() == limit {
            break;
        }
    }
    report
        .picks
        .extend(overflow.into_iter().take(limit - report.picks.len()));
    Ok(Batch {
        report,
        checkpoint,
        feedback_version,
        unreviewed,
    })
}
