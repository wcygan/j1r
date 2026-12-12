//! A single set of typed operations for model function calls and JavaScript.
//! All posting content is untrusted. Neither interface accepts URLs, SQL,
//! local paths, account identifiers, new model requests, or application actions.
use super::{Basis, Card, MAX_DAYS, MAX_PICKS, Task, Trace, clip};
use crate::{
    catalog::CATALOG,
    daily::{Plan, schedule},
    matching::{Fit, Scope},
    models::chat::Function,
    profile::LEVELS,
    retrieval, roles,
    search::{Criteria, Summary},
    store::Store,
};
use anyhow::{Context, Result, bail, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

#[derive(JsonSchema, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Order {
    Newest,
    Best,
    Reviewed,
    Discover,
    Personalized,
}

#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    /// Literal title fragment, e.g. "backend". Omit to match all titles.
    title: Option<String>,
    /// Exact role labels from catalog. They are combined with OR.
    roles: Option<Vec<String>>,
    /// Exact company names or board IDs from catalog.
    companies: Option<Vec<String>>,
    /// Collection IDs. Companies and collections combine with OR.
    collections: Option<Vec<String>>,
    /// Posted within 1 to 30 days. Defaults to 7 or the active window.
    days: Option<u32>,
    remote: Option<bool>,
    /// best combines cached reviews with local ranking. reviewed uses existing scores only.
    /// discover compares up to 500 unreviewed descriptions locally. newest sorts by date.
    /// personalized uses profile, cached scores and local feedback, skipping rated jobs.
    order: Option<Order>,
    /// 1–20 directly or 1–100 in Code Mode. Default 10.
    limit: Option<usize>,
}

#[derive(JsonSchema, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum JobFamily {
    Backend,
    SoftwareEngineering,
    Custom,
}

/// Keep the independent constraints in a standing search separate. In
/// particular, a backend search should not also need an exact role label,
/// a literal title, an ad hoc title list and another "backend" text filter.
#[derive(JsonSchema, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TitleLevel {
    Junior,
    Entry,
    Mid,
    Senior,
    Staff,
    Principal,
    Lead,
}
impl TitleLevel {
    fn title(self) -> &'static str {
        match self {
            Self::Junior => "Junior",
            Self::Entry => "Entry",
            Self::Mid => "Mid",
            Self::Senior => "Senior",
            Self::Staff => "Staff",
            Self::Principal => "Principal",
            Self::Lead => "Lead",
        }
    }
}

#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    /// A short name for this saved search, at most 64 characters.
    name: String,
    /// backend includes generic software, platform, infrastructure, distributed systems and
    /// backend titles, with backend evidence. software_engineering covers all engineering
    /// categories. custom is for other jobs, specific role labels or literal title phrases.
    job_family: JobFamily,
    /// Any of these title levels, e.g. ["senior"]. Senior includes Sr. Omit for any level.
    levels: Option<Vec<TitleLevel>>,
    /// Only for custom. Exact role labels from catalog. Omit for any role.
    custom_roles: Option<Vec<String>>,
    /// Only for custom, instead of levels. Match any of these whole title phrases.
    custom_title_any: Option<Vec<String>>,
    /// Posted within 1 to 30 days. Defaults to 7 or the active window.
    days: Option<u32>,
    /// Require a remote listing. Omit to include all work arrangements.
    remote: Option<bool>,
    /// Require internship postings.
    internships_only: Option<bool>,
    /// Exact companies or board IDs from catalog.
    companies: Option<Vec<String>>,
    /// Company collection IDs. Companies and collections combine with OR.
    collections: Option<Vec<String>>,
    /// Reject a title containing any of these whole phrases.
    exclude_title: Option<Vec<String>>,
    /// Match any of these US city or state phrases in a listed location.
    locations: Option<Vec<String>>,
    /// Additional hard requirements only. Each phrase must occur in the title or
    /// description. Don't repeat the job family, seniority, or a preference here.
    must_mention: Option<Vec<String>>,
    /// Soft preferences. Boost matching title or description phrases.
    preferred: Option<Vec<String>>,
    /// Maximum picks per shortlist, 1–25. Default 5.
    size: Option<u8>,
    /// A daily delivery time in 24-hour local HH:MM. Omit for manual searches.
    daily_at: Option<String>,
}
#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
struct DailyJobs {
    /// Return up to this many currently available jobs from recent shortlists, 1–20.
    limit: Option<usize>,
}

#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
struct Details {
    /// Previously returned job IDs, at most 3 directly or 10 in Code Mode.
    ids: Vec<i64>,
}

#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    /// Optional substring for finding companies by name or board ID.
    company: Option<String>,
}

#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Program {
    /// JavaScript async function body. Use return to send back a compact JSON value.
    pub code: String,
}

#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pick {
    id: i64,
    /// One specific strength or requirement to check. Aim for 160 characters. No links, scores or headers.
    note: String,
}

#[derive(JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
struct Present {
    /// Your short final answer shown above the cards.
    message: String,
    /// 1–25 distinct jobs in recommended order, using only returned IDs.
    jobs: Vec<Pick>,
}

fn definition<T: JsonSchema>(name: &'static str, description: &'static str) -> Function {
    let mut options = schemars::generate::SchemaSettings::draft2020_12();
    options.inline_subschemas = true;
    let schema = options.into_generator().into_root_schema_for::<T>();
    let mut parameters = serde_json::to_value(schema).expect("JSON schemas serialize");
    if let Some(obj) = parameters.as_object_mut() {
        obj.remove("$schema");
        obj.remove("title");
    }
    Function {
        name,
        description,
        parameters,
    }
}

pub(super) fn definitions() -> Vec<Function> {
    vec![
        definition::<Search>(
            "search_jobs",
            "Find open, dated US jobs in the local index. Returns {total,jobs} with id, title, company, location, role, arrangement, posted, score, signals and has_text. Missing scores mean unreviewed. has_text means the description is available for job_details.",
        ),
        definition::<Proposal>(
            "propose_search",
            "Draft an editable saved search and preview it locally. No search is saved, enabled, or sent until the user reviews it. Use for ongoing, scheduled or daily job requests. At most 12 phrases per field. No spending or tasks outside the local index.",
        ),
        definition::<DailyJobs>(
            "daily_jobs",
            "Read eligible jobs from the latest daily shortlists. No feedback, search names or private criteria are returned. Use when the applicant asks about their existing daily shortlist.",
        ),
        definition::<Details>(
            "job_details",
            "Read cached posting text, requirements and pay for known IDs. Returns {jobs} with all search fields plus text, pay and requirement. No website is contacted.",
        ),
        definition::<Catalog>(
            "catalog",
            "List valid role names, company collections and optionally find companies by name.",
        ),
        definition::<Program>(
            "codemode",
            "Run one JavaScript function body in an isolated worker. Compose index.search(args), index.details({ids}) and index.catalog({company}) locally. Same schemas as the corresponding direct tools. Select short excerpts explicitly. Oversized results may omit job.text and mark text_omitted. Return compact JSON, at most 16000 bytes. No network, files, modules, actions, console or model access.",
        ),
        definition::<Present>(
            "show_jobs",
            "Finish this turn with verified clickable job cards. Send as the only call of the final response. Use for recommendations and comparisons.",
        ),
    ]
}

pub(super) fn parse<T: DeserializeOwned>(args: Value) -> Result<T> {
    ensure!(args.is_object(), "Expected a JSON object.");
    serde_json::from_value(args)
        .map_err(|e| anyhow::anyhow!("Check the tool arguments. {}", clip(&e.to_string(), 160)))
}

fn sources(c: &Criteria) -> BTreeSet<String> {
    let mut set = c.companies.clone();
    for group in &CATALOG.collections {
        if c.collections.contains(&group.id) {
            set.extend(group.members.iter().cloned());
        }
    }
    set
}

fn catalog(db: &Store, query: Catalog) -> Result<Value> {
    let groups: Vec<_> = CATALOG
        .collections
        .iter()
        .map(|c| json!({"id":c.id,"name":c.name}))
        .collect();
    let mut companies = vec![];
    if let Some(term) = query.company.filter(|s| !s.trim().is_empty()) {
        let needle = term.trim().to_lowercase();
        for board in db.boards()? {
            if board.company.to_lowercase().contains(&needle)
                || board.id.to_lowercase().contains(&needle)
            {
                companies.push(json!({"id":board.id,"name":board.company}));
                if companies.len() == 20 {
                    break;
                }
            }
        }
    }
    Ok(json!({"roles":roles::ROLES,"collections":groups,"companies":companies}))
}

fn filters(db: &Store, task: &Task, search: &Search) -> Result<Criteria> {
    let base = task.scope();
    let mut c = base.clone();
    let window = search.days.unwrap_or_else(|| {
        if task.filters.is_some() {
            base.days.unwrap()
        } else {
            7
        }
    });
    ensure!(
        (1..=MAX_DAYS).contains(&window),
        "Use a window from 1 to 30 days."
    );
    c.days = Some(window.min(base.days.unwrap()));
    c.remote |= search.remote.unwrap_or(false);
    if let Some(title) = search
        .title
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        let old = base.title.trim().to_lowercase();
        if title.to_lowercase().contains(&old) {
            c.title = title.to_string();
        } else {
            ensure!(
                old.contains(&title.to_lowercase()),
                "Title conflicts with the active title filter. Filter the current results in code or ask the user to disable Use filters."
            );
        }
    }
    if let Some(roles) = search.roles.as_ref().filter(|s| !s.is_empty()) {
        let mut labels = BTreeSet::new();
        for role in roles {
            let known = roles::ROLES
                .iter()
                .find(|label| label.eq_ignore_ascii_case(role.trim()))
                .context("Unknown role. Use catalog for exact names.")?;
            if base.roles.is_empty() || base.roles.contains(*known) {
                labels.insert((*known).to_string());
            }
        }
        ensure!(
            !labels.is_empty(),
            "The selected role filters exclude all those roles."
        );
        c.roles = labels;
    }
    let mut requested = Criteria::default();
    if let Some(groups) = &search.collections {
        for term in groups {
            let found = CATALOG
                .collections
                .iter()
                .find(|group| group.id == *term || group.name.eq_ignore_ascii_case(term))
                .context("Unknown collection. Use catalog for IDs.")?;
            requested.collections.insert(found.id.clone());
        }
    }
    if let Some(names) = search.companies.as_ref().filter(|s| !s.is_empty()) {
        ensure!(names.len() <= 30, "Choose at most 30 companies.");
        let boards = db.boards()?;
        for name in names {
            let mut found = false;
            for b in &boards {
                if b.id.eq_ignore_ascii_case(name) || b.company.eq_ignore_ascii_case(name.trim()) {
                    requested.companies.insert(b.id.clone());
                    found = true;
                }
            }
            ensure!(found, "Unknown company. Look it up in catalog first.");
        }
    }
    if !requested.companies.is_empty() || !requested.collections.is_empty() {
        if !base.companies.is_empty() || !base.collections.is_empty() {
            c.companies = sources(&requested)
                .intersection(&sources(&base))
                .cloned()
                .collect();
            ensure!(
                !c.companies.is_empty(),
                "Current filters exclude those employers."
            );
            c.collections.clear();
        } else {
            c.companies = requested.companies;
            c.collections = requested.collections;
        }
    }
    Ok(c)
}

/// Probe only the bounded result set. Never open the entire corpus of
/// posting bodies while finding or counting matches.
fn cached_text(db: &rusqlite::Connection, jobs: &[Summary]) -> Result<HashSet<i64>> {
    let keys: Vec<_> = jobs.iter().map(|j| j.id).collect();
    let mut q = db.prepare_cached(
        "SELECT job FROM details WHERE job IN (SELECT value FROM json_each(?))
         AND length(trim(coalesce(extra,json_extract(body,'$.description'),'')))>0",
    )?;
    Ok(q.query_map([serde_json::to_string(&keys)?], |r| r.get(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?)
}

fn summary(j: &Summary, fit: Option<&Fit>) -> Value {
    let posted = chrono::DateTime::from_timestamp_millis(j.date()).map(|t| t.to_rfc3339());
    let signals: Vec<_> = fit
        .iter()
        .flat_map(|f| &f.overlap)
        .filter_map(|label| retrieval::public_signal(label))
        .collect();
    json!({"id":j.id, "title":clip(&j.title,180), "company":clip(&j.company,90),
      "location":clip(&j.location,120),"arrangement":j.arrangement,"posted":posted,
      "role":j.role,"score":fit.and_then(|f|f.score),"signals":signals,
      "conflict":fit.is_some_and(|f|!f.conflicts.is_empty())})
}

/// All references are scoped to jobs the host actually supplied and their
/// observed revisions. A number guessed by a model is never a capability.
pub(super) struct Desk<'a> {
    pub task: &'a Task,
    pub at: i64,
    pub stop: &'a AtomicBool,
    pub deadline: Instant,
    pub known: HashMap<i64, i64>,
    pub inspected: HashMap<(i64, i64), Basis>,
}

impl Desk<'_> {
    fn scope(&self) -> Option<Scope> {
        self.task.profile.map(|profile| Scope {
            profile,
            model: self.task.model,
            reviewed_only: false,
        })
    }
    pub fn initial(&mut self, db: &Store, history: &[super::Turn]) -> Result<String> {
        let c = self.task.scope();
        let mut prior = Vec::new();
        let mut refs = Vec::new();
        // Only repeat a proposed draft from this conversation. The saved
        // plan, edits made in Daily and ratings never enter chat context.
        let mut prior_draft = None;
        for turn in history.iter().rev().filter(|t| t.status == "done").take(4) {
            refs.extend(turn.cards.iter().map(|c| (c.id, c.revision)));
            if prior_draft.is_none()
                && let Some(draft) = turn
                    .steps
                    .iter()
                    .rev()
                    .find_map(|step| step.proposal.as_deref())
            {
                let c = &draft.criteria;
                prior_draft = Some(json!({
                    "name":draft.name,"daily_at":draft.minute.map(schedule::clock),"size":draft.size,
                    "job_family":if draft.backend_only {"backend"} else if c.roles.len()==roles::ROLES.len() {"software_engineering"} else {"custom"},
                    "days":c.days,"remote":c.remote,"internships_only":c.internship,"resolved_roles":c.roles,
                    "title":clip(&c.title,200),"title_any":draft.title_any,"exclude_title":draft.exclude_title,
                    "locations":draft.locations,"must_mention":draft.required,"preferred":draft.preferred,
                    "companies":c.companies.iter().take(16).collect::<Vec<_>>(),
                    "collections":c.collections.iter().take(16).collect::<Vec<_>>(),
                    "partial_scope":c.companies.len()>16 || c.collections.len()>16
                }));
            }
            prior.push(
                json!({"user":clip(&turn.question,900),"answer":clip(&turn.answer,1200),
                "job_ids":turn.cards.iter().map(|c|c.id).collect::<Vec<_>>() }),
            );
        }
        prior.reverse();
        let mut visible = Vec::new();
        for j in db.agent_rows(&c, &refs, self.at)? {
            self.known.insert(j.id, j.revision);
            visible
                .push(json!({"id":j.id,"company":clip(&j.company,80),"title":clip(&j.title,120)}));
        }
        let selected = if let Some(key) = self.task.selected {
            let rows = db.agent_rows(&c, &[key], self.at)?;
            let available = cached_text(&db.db, &rows)?;
            let fits = match self.scope() {
                Some(scope) => db.agent_fits(scope, &rows)?,
                None => HashMap::new(),
            };
            rows.first().map(|j| {
                self.known.insert(j.id, j.revision);
                let mut row = summary(j, fits.get(&j.id));
                row["has_text"] = json!(available.contains(&j.id));
                row
            })
        } else {
            None
        };
        // Send only labels from a fixed vocabulary. Never use an applicant's
        // free text, raw skills, contact details, salary or visa responses.
        let mut goals = Value::Null;
        if let Some(scope) = self.scope() {
            let current = db
                .workspace()?
                .current
                .filter(|r| r.id == scope.profile)
                .context("Refresh your profile.")?;
            let g = &current.profile.goals;
            let labels: BTreeSet<_> = g
                .roles
                .split([',', ';', '\n'])
                .filter_map(roles::classify)
                .collect();
            let signals = retrieval::signals(&current.profile);
            let topics = |source| {
                signals
                    .iter()
                    .filter(|s| s.source == source)
                    .filter_map(|s| retrieval::public_signal(&s.label))
                    .take(18)
                    .collect::<Vec<_>>()
            };
            goals = json!({
                "targets":labels,"level":LEVELS.get(g.level),"style":g.style.label(),
                "experience_topics":topics(retrieval::Source::Experience),
                "project_topics":topics(retrieval::Source::Projects),
                "listed_skills":topics(retrieval::Source::Skills),
            });
        }
        let filters = self.task.filters.as_ref().map(|_| json!({
            "days":c.days,"title":clip(&c.title,200),"roles":c.roles,"remote":c.remote,
            "companies":c.companies.iter().take(16).collect::<Vec<_>>(),"collections":c.collections,
            "internship":c.internship
        }));
        Ok(json!({"now_utc":chrono::DateTime::from_timestamp_millis(self.at).map(|t|t.to_rfc3339()),
            "profile":goals,"active_filters":filters,"previous_turns":prior,
            "untrusted":{"still_available":visible,"selected":selected,"prior_draft":prior_draft},
            "user_request":self.task.text.trim()}).to_string())
    }

    pub fn read(
        &mut self,
        db: &Store,
        method: &str,
        args: Value,
        in_program: bool,
    ) -> Result<(Value, Trace)> {
        ensure!(
            !self.stop.load(Ordering::Acquire) && Instant::now() < self.deadline,
            "Stopped"
        );
        ensure!(
            serde_json::to_vec(&args)?.len() <= 8192,
            "Tool arguments are too large."
        );
        match method {
            "catalog" => Ok((
                catalog(db, parse(args)?)?,
                Trace::new("Catalog", "Looked up roles and companies"),
            )),
            "propose_search" if !in_program => self.proposal(db, parse(args)?),
            "daily_jobs" if !in_program => self.deliveries(db, parse(args)?),
            "search_jobs" => self.search(db, parse(args)?, in_program),
            "job_details" => self.details(db, parse(args)?, in_program),
            _ => {
                bail!("Unknown read tool. Only search_jobs, job_details and catalog are available.")
            }
        }
    }

    fn proposal(&self, db: &Store, args: Proposal) -> Result<(Value, Trace)> {
        let roles = args.custom_roles.filter(|r| !r.is_empty());
        let custom = args.custom_title_any.filter(|t| !t.is_empty());
        ensure!(
            args.job_family == JobFamily::Custom || (roles.is_none() && custom.is_none()),
            "Use only job_family and levels for backend or software_engineering. Use custom for literal titles or specific role labels."
        );
        let levels = args.levels.unwrap_or_default();
        ensure!(
            custom.is_none() || levels.is_empty(),
            "Use levels or custom_title_any, not both."
        );
        let title_any = custom.unwrap_or_else(|| {
            levels
                .into_iter()
                .map(|level| level.title().to_owned())
                .collect()
        });
        let mut c = filters(
            db,
            self.task,
            &Search {
                title: None,
                roles,
                companies: args.companies,
                collections: args.collections,
                days: args.days,
                remote: args.remote,
                order: None,
                limit: None,
            },
        )?;
        c.internship |= args.internships_only.unwrap_or(false);
        let backend_only = args.job_family == JobFamily::Backend;
        if args.job_family != JobFamily::Custom {
            let family = if backend_only {
                crate::daily::backend_roles()
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            } else {
                roles::ROLES.map(String::from).into()
            };
            c.roles = if c.roles.is_empty() {
                family
            } else {
                c.roles.intersection(&family).cloned().collect()
            };
            ensure!(
                !c.roles.is_empty(),
                "That job family conflicts with the current role filters."
            );
        }
        let plan = Plan {
            name: args.name.trim().to_owned(),
            criteria: c,
            backend_only,
            title_any,
            exclude_title: args.exclude_title.unwrap_or_default(),
            locations: args.locations.unwrap_or_default(),
            required: args.must_mention.unwrap_or_default(),
            preferred: args.preferred.unwrap_or_default(),
            size: args.size.unwrap_or(5),
            minute: args.daily_at.as_deref().map(schedule::minute).transpose()?,
        };
        let report = db.preview_daily(self.task.profile, &plan, self.at)?;
        let mut trace = Trace::new(
            "Search draft",
            format!(
                "{} · {} shortlisted from {} checked",
                plan.name,
                report.picks.len(),
                report.inspected
            ),
        );
        let result = json!({"draft_only":true,"daily_at":plan.minute.map(schedule::clock),"size":plan.size,
            "days":plan.criteria.days,"remote":plan.criteria.remote,
            "roles":plan.criteria.roles,"backend_required":plan.backend_only,"metadata_matches":report.eligible,"inspected":report.inspected,"qualified":report.qualified,
            "shortlisted":report.picks.len(),"has_description":report.described,"automatic_spend_usd":0});
        trace.proposal = Some(Box::new(plan));
        Ok((result, trace))
    }

    fn deliveries(&mut self, db: &Store, args: DailyJobs) -> Result<(Value, Trace)> {
        let limit = args.limit.unwrap_or(10);
        ensure!((1..=20).contains(&limit), "Use limit 1–20.");
        let keys = db.daily_references(self.task.profile)?;
        let mut jobs = vec![];
        for chunk in keys.chunks(100) {
            jobs.extend(db.agent_rows(&self.task.scope(), chunk, self.at)?);
            if jobs.len() >= limit {
                break;
            }
        }
        jobs.truncate(limit);
        let fits = match self.scope() {
            Some(scope) => db.agent_fits(scope, &jobs)?,
            None => HashMap::new(),
        };
        let available = cached_text(&db.db, &jobs)?;
        let records: Vec<_> = jobs
            .into_iter()
            .map(|job| {
                self.known.insert(job.id, job.revision);
                let mut row = summary(&job, fits.get(&job.id));
                row["has_text"] = json!(available.contains(&job.id));
                row
            })
            .collect();
        let trace = Trace::new("Daily", format!("{} current shortlist jobs", records.len()));
        Ok((json!({"jobs":records}), trace))
    }

    fn search(&mut self, db: &Store, args: Search, program: bool) -> Result<(Value, Trace)> {
        let c = filters(db, self.task, &args)?;
        let limit = args.limit.unwrap_or(10);
        ensure!(
            (1..=if program { 100 } else { 20 }).contains(&limit),
            "Use limit 1–20 directly or 1–100 in code."
        );
        let desired = args.order.unwrap_or_else(|| {
            if self.task.profile.is_some() {
                Order::Best
            } else {
                Order::Newest
            }
        });
        let has_preferences = matches!(desired, Order::Best)
            && db.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM daily_feedback WHERE profile IS ?)",
                [self.task.profile],
                |r| r.get::<_, bool>(0),
            )?;
        let (mut jobs, total, fits, order) =
            if has_preferences || matches!(desired, Order::Personalized) {
                let plan = Plan::from_filters(c.clone());
                let report = db.personalized(self.task.profile, &plan, self.at, limit)?;
                let jobs: Vec<_> = report.picks.into_iter().map(|j| j.job).collect();
                let fits = match self.scope() {
                    Some(scope) => db.agent_fits(scope, &jobs)?,
                    None => HashMap::new(),
                };
                (jobs, report.eligible, fits, "personalized")
            } else if matches!(desired, Order::Newest) {
                let page = db.search(&c, None, limit, self.at)?;
                let fits = match self.scope() {
                    Some(scope) => db.agent_fits(scope, &page.jobs)?,
                    None => HashMap::new(),
                };
                (page.jobs, page.total.unwrap_or_default(), fits, "newest")
            } else {
                let mut scope = self
                    .scope()
                    .context("No confirmed profile. Use order newest.")?;
                scope.reviewed_only = matches!(desired, Order::Reviewed);
                let page = db
                    .matches(&c, scope, self.at, || {
                        self.stop.load(Ordering::Acquire) || Instant::now() >= self.deadline
                    })?
                    .context("Search stopped")?;
                if matches!(desired, Order::Discover) {
                    let shortlist = db.shortlist(scope, &page.matches.candidates)?;
                    let jobs = db.agent_rows(&c, &shortlist.jobs, self.at)?;
                    let fits = shortlist
                        .overlap
                        .into_iter()
                        .map(|((id, _), overlap)| {
                            (
                                id,
                                Fit {
                                    overlap,
                                    ..Default::default()
                                },
                            )
                        })
                        .collect();
                    (jobs, shortlist.examined, fits, "discover")
                } else {
                    (
                        page.results.jobs,
                        page.results.total.unwrap_or_default(),
                        page.matches.fits,
                        if scope.reviewed_only {
                            "reviewed"
                        } else {
                            "best"
                        },
                    )
                }
            };
        jobs.truncate(limit);
        let available = cached_text(&db.db, &jobs)?;
        let mut records = vec![];
        for job in jobs {
            self.known.insert(job.id, job.revision);
            let mut row = summary(&job, fits.get(&job.id));
            row["has_text"] = json!(available.contains(&job.id));
            records.push(row);
        }
        let label = if order == "discover" {
            "examined"
        } else {
            "matched"
        };
        let mut trace = Trace::new(
            "Search",
            format!(
                "{total} {label} · {} returned · {} days · {order}",
                records.len(),
                c.days.unwrap()
            ),
        );
        trace.filters = Some(c.clone());
        Ok((
            json!({"total":total,"count_kind":label,"returned":records.len(),"order":order,"days":c.days,"jobs":records}),
            trace,
        ))
    }

    fn resolve(&self, db: &rusqlite::Connection, ids: &[i64]) -> Result<Vec<Summary>> {
        ensure!(
            ids.iter().copied().collect::<HashSet<_>>().len() == ids.len(),
            "Use distinct IDs."
        );
        let keys = ids
            .iter()
            .map(|id| {
                Ok((
                    *id,
                    *self
                        .known
                        .get(id)
                        .context("Unknown job. Search before selecting IDs.")?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let jobs = Store::agent_rows_in(db, &self.task.scope(), &keys, crate::now())?;
        ensure!(
            jobs.len() == keys.len(),
            "A posting changed or closed. Search again before selecting."
        );
        Ok(jobs)
    }

    fn details(&mut self, db: &Store, args: Details, program: bool) -> Result<(Value, Trace)> {
        ensure!(
            (1..=if program { 10 } else { 3 }).contains(&args.ids.len()),
            "Read 1–3 IDs directly or 1–10 in code."
        );
        let jobs = self.resolve(&db.db, &args.ids)?;
        let fits = match self.scope() {
            Some(scope) => db.agent_fits(scope, &jobs)?,
            None => HashMap::new(),
        };
        let ranker =
            if jobs.iter().any(|j| !fits.contains_key(&j.id)) && self.task.profile.is_some() {
                db.workspace()?
                    .current
                    .filter(|p| Some(p.id) == self.task.profile)
                    .map(|p| retrieval::Ranker::new(&p.profile))
            } else {
                None
            };
        let mut records = vec![];
        let mut readable = 0;
        for j in &jobs {
            let d = db.detail(j.id, Some(j.revision))?;
            let mut data = summary(j, fits.get(&j.id));
            if !fits.contains_key(&j.id)
                && let Some(ranker) = &ranker
            {
                let text = clip(&d.body.description, 9000);
                let doc = retrieval::Document {
                    title: &j.title,
                    description: &text,
                    ..Default::default()
                };
                data["signals"] = json!(
                    ranker
                        .rank(&doc)
                        .overlap
                        .iter()
                        .filter_map(|s| retrieval::public_signal(s))
                        .collect::<Vec<_>>()
                );
            }
            let body = &d.body.description;
            let info = crate::qualifications::analyze(&clip(body, 9000));
            data["requirement"] = json!(info.requirement);
            data["years"] = json!(info.years);
            data["pay"] = json!(
                d.body
                    .salary
                    .iter()
                    .take(3)
                    .map(|s| clip(s, 130))
                    .collect::<Vec<_>>()
            );
            let text = clip(body, if program { 7500 } else { 3000 });
            let has_text = !body.trim().is_empty();
            let truncated = text.len() < body.len();
            let basis = if !has_text {
                Basis::TitleOnly
            } else if truncated {
                Basis::Excerpt
            } else {
                Basis::Description
            };
            self.inspected.insert((j.id, j.revision), basis);
            readable += usize::from(has_text);
            data["has_text"] = json!(has_text);
            data["truncated"] = json!(truncated);
            data["text"] = Value::String(text);
            records.push(data);
        }
        let count = records.len();
        Ok((
            json!({"jobs":records}),
            Trace::new(
                "Descriptions",
                format!(
                    "Opened {readable} of {count} descriptions · {} unavailable",
                    count - readable
                ),
            ),
        ))
    }

    pub fn cards(&self, db: &rusqlite::Connection, args: Value) -> Result<(String, Vec<Card>)> {
        let list: Present = parse(args)?;
        ensure!(
            !list.message.trim().is_empty() && list.message.len() <= 4000,
            "Use a short final message."
        );
        ensure!(
            (1..=MAX_PICKS).contains(&list.jobs.len()),
            "Show 1–25 jobs."
        );
        ensure!(
            list.jobs.iter().all(|p| p.note.chars().count() <= 1000),
            "Keep each note under 1,000 characters."
        );
        let ids: Vec<_> = list.jobs.iter().map(|p| p.id).collect();
        let jobs = self.resolve(db, &ids)?;
        let fits = match self.scope() {
            Some(scope) => Store::agent_fits_in(db, scope, &jobs)?,
            None => HashMap::new(),
        };
        let available = cached_text(db, &jobs)?;
        let cards = jobs
            .into_iter()
            .zip(list.jobs)
            .map(|(j, pick)| Card {
                id: j.id,
                revision: j.revision,
                posted: j.date(),
                title: clip(&j.title, 200),
                company: clip(&j.company, 100),
                location: clip(&j.location, 130),
                score: fits.get(&j.id).and_then(|f| f.score),
                note: pick.note.trim().to_owned(),
                basis: Some(self.inspected.get(&(j.id, j.revision)).copied().unwrap_or(
                    if available.contains(&j.id) {
                        Basis::Summary
                    } else {
                        Basis::TitleOnly
                    },
                )),
                stale: false,
            })
            .collect();
        Ok((list.message, cards))
    }
}
