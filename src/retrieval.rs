//! Evidence-based retrieval for Jobs, Daily, review and agent discovery.
//! Local, deterministic and independent of the scoring model.
mod rank;
pub use rank::{Ranker, Relevance, compare};
pub(crate) use rank::{backend_duties, feedback_words};

use crate::{
    matching::{Local, Scope},
    profile::Profile,
    store::Store,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{CachedStatement, Connection, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

// Concepts are search aliases, not additional claims about an applicant.
pub(crate) const TOPICS: &[(&str, &[&str])] = &[
    (
        "Backend services",
        &[
            "backend",
            "back end",
            "server side",
            "microservices",
            "backend services",
        ],
    ),
    (
        "Distributed systems",
        &[
            "distributed systems",
            "distributed services",
            "distributed databases",
            "distributed system",
        ],
    ),
    ("APIs", &["api", "apis", "restful", "grpc", "graphql"]),
    (
        "Payments",
        &[
            "payment",
            "payments",
            "billing",
            "invoices",
            "invoice",
            "invoicing",
            "checkout",
            "transaction processing",
        ],
    ),
    (
        "Commerce",
        &[
            "commerce",
            "ecommerce",
            "e commerce",
            "subscriptions",
            "subscription",
            "ordering",
        ],
    ),
    (
        "Databases",
        &[
            "database",
            "databases",
            "relational database",
            "relational databases",
            "rdbms",
        ],
    ),
    (
        "Data migration",
        &["migration", "migrations", "cutover", "migrating"],
    ),
    (
        "Data pipelines",
        &[
            "data pipeline",
            "data pipelines",
            "batch processing",
            "spark",
            "etl",
            "data ingestion",
        ],
    ),
    (
        "Stream processing",
        &[
            "stream processing",
            "event streaming",
            "streaming data",
            "event driven",
            "real time processing",
            "flink",
        ],
    ),
    (
        "Consistency",
        &[
            "consistency",
            "transactional",
            "locking",
            "transactions",
            "replication",
        ],
    ),
    (
        "Performance",
        &[
            "latency",
            "throughput",
            "query optimization",
            "qps",
            "p95",
            "p99",
            "high scale",
            "large scale",
        ],
    ),
    (
        "Recommendations",
        &[
            "recommendations",
            "recommendation",
            "personalization",
            "ranking",
        ],
    ),
    (
        "Observability",
        &["observability", "tracing", "monitoring", "alerting"],
    ),
    (
        "Infrastructure",
        &[
            "infrastructure",
            "orchestration",
            "kubernetes",
            "terraform",
            "containers",
        ],
    ),
    (
        "Reliability",
        &[
            "reliability",
            "fault tolerance",
            "resilient",
            "zero downtime",
            "high availability",
        ],
    ),
    (
        "Developer tools",
        &[
            "developer tools",
            "developer productivity",
            "developer experience",
            "ci cd",
            "devtools",
        ],
    ),
    (
        "Machine learning",
        &[
            "machine learning",
            "model training",
            "deep learning",
            "pytorch",
        ],
    ),
    (
        "Security",
        &[
            "security",
            "authentication",
            "authorization",
            "cryptography",
        ],
    ),
    (
        "Frontend",
        &["frontend", "front end", "user interface", "react"],
    ),
    ("Mobile", &["mobile", "ios", "android", "swiftui"]),
];

/// Word boundaries distinguish Java and JavaScript, C and C++, Go and MongoDB.
pub(crate) fn words(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push(' ');
    let mut gap = true;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '+' || c == '#' {
            out.push(c.to_ascii_lowercase());
            gap = false;
        } else if !c.is_ascii() && c.is_alphanumeric() {
            out.extend(c.to_lowercase());
            gap = false;
        } else if !gap {
            out.push(' ');
            gap = true;
        }
    }
    if !gap {
        out.push(' ');
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Experience,
    Projects,
    Summary,
    Skills,
    Target,
}
impl Source {
    fn weight(self) -> f64 {
        match self {
            Self::Experience => 2.5,
            Self::Projects => 1.35,
            Self::Summary => 1.75,
            Self::Skills => 1.,
            Self::Target => 2.0,
        }
    }
}
#[derive(Serialize)]
pub struct Signal {
    pub label: String,
    pub source: Source,
    /// One-based reference to the corresponding profile section.
    pub line: usize,
    #[serde(skip)]
    keys: Vec<String>,
}
impl Signal {
    fn frequency(&self, s: &str) -> usize {
        self.keys
            .iter()
            .map(|k| s.matches(k).count())
            .max()
            .unwrap_or(0)
    }
}
fn skill_keys(key: String) -> Vec<String> {
    let aliases = match key.as_str() {
        " postgres " | " postgresql " => [" postgresql ", " postgres "],
        " kubernetes " | " k8s " => [" kubernetes ", " k8s "],
        " golang " | " go " => [" go ", " golang "],
        _ => return vec![key],
    };
    aliases.map(str::to_owned).into()
}

pub fn signals(p: &Profile) -> Vec<Signal> {
    let f = &p.facts;
    let sources = [
        (Source::Experience, &f.experience),
        (Source::Projects, &f.projects),
        (Source::Summary, &f.summary),
        (Source::Skills, &f.skills),
        (Source::Target, &p.goals.roles),
    ];
    let sections: Vec<_> = sources
        .into_iter()
        .flat_map(|(kind, v)| {
            v.lines()
                .enumerate()
                .map(move |(i, line)| (kind, i + 1, words(line)))
        })
        .collect();
    let mut seen = HashSet::new();
    let mut out = vec![];
    let mut add = |label: &str, keys: Vec<String>| {
        if keys.is_empty() || !seen.insert(words(label)) {
            return;
        }
        if let Some((source, line, _)) = sections
            .iter()
            .find(|(_, _, text)| keys.iter().any(|k| text.contains(k)))
        {
            out.push(Signal {
                label: label.into(),
                line: *line,
                source: *source,
                keys,
            });
        }
    };
    for (label, aliases) in TOPICS {
        add(label, aliases.iter().map(|s| words(s)).collect());
    }
    for entry in f.skills.split([',', ';', '\n', '|']).take(100) {
        let name = entry.rsplit(':').next().unwrap_or_default().trim();
        if !(1..=45).contains(&name.len())
            || !name.contains(char::is_alphanumeric)
            || crate::profile::contact(name)
        {
            continue;
        }
        add(name, skill_keys(words(name)));
    }
    out.sort_by(|a, b| {
        b.source
            .weight()
            .total_cmp(&a.source.weight())
            .then_with(|| a.line.cmp(&b.line))
    });
    out
}

#[derive(Default)]
pub struct Document<'a> {
    pub title: &'a str,
    pub role: Option<&'a str>,
    pub style: &'a str,
    pub description: &'a str,
}
pub struct Weight {
    pub lexical: f64,
    pub fused: f64,
    pub overlap: Vec<String>,
}
/// Normalize job text for work-related topics. Keep compensation and scam
/// notices out of payment-domain matches. The full posting stays intact.
pub(crate) fn work_words(s: &str) -> String {
    let mut description = words(s);
    if description.contains(" payment") {
        for phrase in [
            " sign on payment ",
            " sign on payments ",
            " signing bonus payment ",
            " signing bonus payments ",
            " payment during the application ",
            " payment during the interview ",
        ] {
            if description.contains(phrase) {
                description = description.replace(phrase, " ");
            }
        }
    }
    description
}

/// Offline benchmark control. BM25F over title and description followed by
/// reciprocal rank fusion with role/level/style order. Ties share a rank.
/// Production uses `Ranker` and recomputes specificity for each eligible pool.
pub fn score(p: &Profile, docs: &[Document<'_>]) -> Vec<Weight> {
    if docs.is_empty() {
        return vec![];
    }
    let local = Local::new(p);
    let terms = signals(p);
    let n = docs.len() as f64;
    let mut df = vec![0.; terms.len()];
    let mut length = [0.; 2];
    let mut frequencies = vec![];
    let mut priority = vec![];
    for doc in docs {
        priority.push(local.priority(doc.title, doc.role, doc.style) as f64);
        let fields = [words(doc.title), work_words(doc.description)];
        let lengths = fields
            .each_ref()
            .map(|s| s.split_whitespace().count() as f64);
        for i in 0..2 {
            length[i] += lengths[i];
        }
        let freq: Vec<_> = terms
            .iter()
            .enumerate()
            .filter_map(|(t, term)| {
                let hits = fields.each_ref().map(|s| term.frequency(s) as f64);
                if hits == [0., 0.] {
                    return None;
                }
                df[t] += 1.;
                Some((t, hits))
            })
            .collect();
        frequencies.push((lengths, freq));
    }
    let avg = length.map(|s| (s / n).max(1.));
    let mut weights: Vec<_> = frequencies
        .into_iter()
        .map(|(lengths, freq)| {
            let mut parts: Vec<_> = freq
                .into_iter()
                .map(|(t, hits)| {
                    let idf = (1. + (n - df[t] + 0.5) / (df[t] + 0.5)).ln();
                    let f = 3. * hits[0] / (0.7 + 0.3 * lengths[0] / avg[0])
                        + hits[1] / (0.35 + 0.65 * lengths[1] / avg[1]);
                    (terms[t].source.weight() * idf * (2.2 * f) / (1.2 + f), t)
                })
                .collect();
            parts.sort_by(|a, b| b.0.total_cmp(&a.0));
            Weight {
                lexical: parts.iter().map(|p| p.0).sum(),
                fused: 0.,
                overlap: parts
                    .iter()
                    .take(5)
                    .map(|(_, t)| terms[*t].label.clone())
                    .collect(),
            }
        })
        .collect();
    let mut order: Vec<_> = (0..docs.len()).collect();
    for (factor, scores) in [
        (2., priority),
        (1., weights.iter().map(|w| w.lexical).collect()),
    ] {
        order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
        let mut rank = 1;
        for (at, &idx) in order.iter().enumerate() {
            if at > 0 && scores[idx] != scores[order[at - 1]] {
                rank = at + 1;
            }
            weights[idx].fused += factor / (60. + rank as f64);
        }
    }
    for (weight, job) in weights.iter_mut().zip(docs) {
        if !matches!(job.style, "" | "unknown") && !p.goals.style.accepts(job.style) {
            weight.fused *= 0.65;
        }
    }
    weights
}

pub struct Shortlist {
    pub jobs: Vec<(i64, i64)>,
    pub labels: Vec<String>,
    pub examined: usize,
    pub(crate) overlap: HashMap<(i64, i64), Vec<String>>,
}

pub(crate) fn level(s: &str) -> Option<usize> {
    let text = words(s);
    [
        ("principal", 6),
        ("staff", 5),
        ("intern", 1),
        ("junior", 2),
        ("entry", 2),
        ("senior", 4),
        ("sr", 4),
        ("mid", 3),
    ]
    .into_iter()
    .find_map(|(part, id)| text.contains(&words(part)).then_some(id))
}
/// The same description bound and structured metadata for all ranking surfaces.
pub(crate) struct PostingText {
    pub description: String,
    pub locations: Vec<String>,
    pub pay: Vec<String>,
}
pub(crate) struct PostingReader<'a> {
    row: CachedStatement<'a>,
    pay: bool,
    places: bool,
}

impl<'a> PostingReader<'a> {
    pub fn new(db: &'a Connection, p: &Profile) -> Result<Self> {
        let row = db.prepare_cached(
            "SELECT substr(coalesce(extra,json_extract(body,'$.description'),''),1,9000),
             CASE WHEN ?2 THEN json_extract(body,'$.salary') END,
             CASE WHEN ?3 THEN json_extract(body,'$.locations') END FROM details WHERE job=?1",
        )?;
        Ok(Self {
            row,
            pay: p.goals.floor().is_some(),
            places: !p.goals.places.trim().is_empty(),
        })
    }
    pub fn read(&mut self, id: i64) -> Result<PostingText> {
        let mut rows = self.row.query(params![id, self.pay, self.places])?;
        let row = rows.next()?.context("Missing job details")?;
        let array = |i: usize| -> Result<Vec<String>> {
            Ok(row
                .get_ref(i)?
                .as_str_or_null()?
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default())
        };
        Ok(PostingText {
            description: row.get(0)?,
            pay: array(1)?,
            locations: array(2)?,
        })
    }
}

// At most one result page per connection. Profile revisions and job IDs are
// immutable, revisions change on edits, and an extra description can arrive
// once within a revision. No raw résumé or description is held in this cache.
#[derive(Default)]
pub(crate) struct Cache {
    profile: i64,
    entries: HashMap<(i64, i64, bool), Relevance>,
}

pub(crate) struct Candidate {
    pub key: (i64, i64),
    pub company: String,
    pub title: String,
    pub fit: Relevance,
    at: i64,
}

impl Store {
    /// Revalidate the whole pool, even on a cache hit. The caller owns the
    /// read transaction so a concurrent crawl cannot mix posting revisions.
    pub(crate) fn rank_candidates(
        &self,
        db: &rusqlite::Connection,
        scope: Scope,
        p: &Profile,
        ids: &[i64],
        obsolete: impl Fn() -> bool,
    ) -> Result<Option<Vec<Candidate>>> {
        ensure!(
            ids.len() <= crate::matching::PAGE_LIMIT,
            "Refresh the review list."
        );
        if ids.is_empty() {
            return Ok(Some(vec![]));
        }
        let mut query = db.prepare_cached(
            "SELECT j.id,j.revision,s.company,j.title,j.role,j.arrangement,j.sort_at,
                    d.extra IS NOT NULL
             FROM jobs j JOIN sources s ON s.id=j.source JOIN details d ON d.job=j.id
             WHERE j.id IN (SELECT value FROM json_each(?1)) AND j.closed IS NULL AND j.us=1
             AND NOT EXISTS(SELECT 1 FROM assessments WHERE profile=?2 AND job=j.id AND revision=j.revision AND model=?3 AND questions=?4)")?;
        let mut rows = query.query(params![
            serde_json::to_string(ids)?,
            scope.profile,
            scope.model.id(),
            crate::matching::QUESTIONS
        ])?;
        let mut details = PostingReader::new(db, p)?;
        let mut cache = self.local_fits.borrow_mut();
        if cache.profile != scope.profile {
            cache.entries.clear();
            cache.profile = scope.profile;
        }
        let mut ranker = None;
        let mut jobs = Vec::with_capacity(ids.len());
        let mut fresh = HashMap::with_capacity(ids.len());
        while let Some(r) = rows.next()? {
            if obsolete() {
                return Ok(None);
            }
            let key = (r.get(0)?, r.get(1)?);
            let title: String = r.get(3)?;
            let version = (key.0, key.1, r.get(7)?);
            let fit = if let Some(hit) = cache.entries.get(&version) {
                hit.clone()
            } else {
                let ranker = ranker.get_or_insert_with(|| Ranker::new(p));
                let body = details.read(key.0)?;
                ranker.rank_with(
                    &Document {
                        title: &title,
                        role: r.get_ref(4)?.as_str_or_null()?,
                        style: r.get_ref(5)?.as_str()?,
                        description: &body.description,
                    },
                    &body.locations,
                    &body.pay,
                )
            };
            fresh.insert(version, fit.clone());
            jobs.push(Candidate {
                key,
                company: r.get(2)?,
                title,
                fit,
                at: r.get(6)?,
            });
        }
        cache.entries = fresh;
        compare(jobs.iter_mut().map(|j| &mut j.fit));
        jobs.sort_unstable_by(|a, b| {
            b.fit
                .points()
                .total_cmp(&a.fit.points())
                .then_with(|| b.at.cmp(&a.at))
                .then_with(|| b.key.cmp(&a.key))
        });
        Ok(Some(jobs))
    }

    /// The interactive result list supplies a frozen, bounded set of IDs.
    pub fn shortlist(&self, scope: Scope, ids: &[i64]) -> Result<Shortlist> {
        let tx = self.db.unchecked_transaction()?;
        let p = super::matching::confirmed(&tx, scope.profile)?;
        let jobs = self
            .rank_candidates(&tx, scope, &p, ids, || false)?
            .context("Review interrupted")?;
        let examined = jobs.len();
        let mut chosen = Shortlist {
            jobs: vec![],
            labels: vec![],
            examined,
            overlap: HashMap::new(),
        };
        let mut seen = HashSet::new();
        let mut per_company: HashMap<&str, usize> = HashMap::new();
        for r in &jobs {
            let count = per_company.entry(&r.company).or_default();
            if *count >= 3 || !seen.insert((&r.company, words(&r.title))) {
                continue;
            }
            *count += 1;
            let w = &r.fit;
            let evidence = if !w.described {
                "Title only".to_owned()
            } else if let Some(reason) = w.caution() {
                reason.to_owned()
            } else if w.overlap.is_empty() {
                "Check description".to_owned()
            } else {
                w.overlap.join(", ")
            };
            chosen.jobs.push(r.key);
            chosen.overlap.insert(r.key, w.overlap.clone());
            chosen
                .labels
                .push(format!("{}  ·  {}  ·  {evidence}", r.title, r.company));
            if chosen.jobs.len() == 60 {
                break;
            }
        }
        Ok(chosen)
    }
}

/// Chat only receives topic labels from the curated vocabulary. Skills
/// typed into a profile may be arbitrary applicant text.
pub(crate) const SKILLS: &[&str] = &[
    "Rust",
    "Go",
    "Java",
    "Python",
    "C++",
    "C#",
    "Kotlin",
    "Scala",
    "Swift",
    "JavaScript",
    "TypeScript",
    "SQL",
    "Ruby",
    "PHP",
    "Elixir",
    "Clojure",
    "Node.js",
    "React",
    "Spring",
    "GraphQL",
    "gRPC",
    "Kafka",
    "Flink",
    "Spark",
    "PostgreSQL",
    "MySQL",
    "Redis",
    "DynamoDB",
    "MongoDB",
    "Cassandra",
    "Elasticsearch",
    "Snowflake",
    "Kubernetes",
    "Docker",
    "Terraform",
    "Linux",
    "AWS",
    "GCP",
    "Azure",
    "OpenTelemetry",
    "Prometheus",
    "Grafana",
    "Temporal",
];

pub(crate) fn public_signal(label: &str) -> Option<&'static str> {
    // Keep technical labels useful without exposing user-entered names.
    TOPICS
        .iter()
        .map(|(name, _)| *name)
        .chain(SKILLS.iter().copied())
        .find(|name| name.eq_ignore_ascii_case(label))
        .or_else(|| match label.to_ascii_lowercase().as_str() {
            "golang" => Some("Go"),
            "k8s" => Some("Kubernetes"),
            "postgres" => Some("PostgreSQL"),
            _ => None,
        })
}
