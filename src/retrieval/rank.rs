//! Context-aware evidence for one posting, then a bounded comparison
//! of the terms that distinguish the eligible postings from one another.
mod distinct;
use super::{Document, SKILLS, Source, TOPICS, level, signals, skill_keys, words};
use crate::{
    matching::Local,
    profile::{Profile, Style},
    qualifications,
};
use aho_corasick::{AhoCorasick, AhoCorasickKind};
pub use distinct::compare;

mod sections;
use sections::{Section, begins};
mod backend;
pub(crate) use backend::backend_duties;
pub(crate) use sections::feedback_words;

struct Signal {
    label: String,
    literal: bool,
    value: f64,
    target: bool,
}

#[derive(Clone, Copy)]
enum Hit {
    Signal(usize),
    Preference(usize),
    Term { index: usize, from_work: bool },
}

pub struct Ranker {
    matcher: AhoCorasick,
    hits: Vec<Hit>,
    signals: Vec<Signal>,
    goals: Local,
    style: Style,
    level: usize,
    years: Option<u8>,
    salary: Option<u32>,
    places: Vec<String>,
    sponsorship: bool,
    preferences: usize,
    weights: Vec<f64>,
}

/// Scores are internal ordering features, never probabilities or AI reviews.
#[derive(Clone, Debug)]
pub struct Relevance {
    terms: Vec<(usize, f64)>,
    pub distinctive: f64,
    pub work: f64,
    pub evidence: f64,
    pub focus: f64,
    pub seniority: f64,
    pub style_conflict: bool,
    pub pay_conflict: bool,
    pub sponsorship_check: bool,
    pub place: bool,
    pub shortfall: u8,
    pub described: bool,
    pub overlap: Vec<String>,
    pub excerpt: Option<String>,
    pub preferences: Vec<f64>,
}

impl Relevance {
    pub fn points(&self) -> f64 {
        30. * self.work
            + 26. * self.evidence
            + 5. * self.focus
            + 6. * self.seniority
            + 30. * self.distinctive
            + self.preference_points()
    }

    pub fn preference_points(&self) -> f64 {
        (if self.described { 3. } else { 0. }) + if self.place { 5. } else { 0. }
            - if self.style_conflict || self.pay_conflict || self.sponsorship_check {
                36.
            } else {
                0.
            }
            - 4. * f64::from(self.shortfall.min(3))
    }

    /// Preserve the evidence locally in the reader. A local fit must not
    /// masquerade as a model score or a verified blocker.
    pub(crate) fn into_fit(self) -> crate::matching::Fit {
        let note = if !self.described {
            "Title only · No description cached".to_owned()
        } else if !self.overlap.is_empty() {
            format!(
                "Shared signals · {}",
                self.overlap[..self.overlap.len().min(3)].join(", ")
            )
        } else if self.excerpt.is_some() {
            "Related work in your profile".into()
        } else if self.work >= 0.99 {
            "Target role".into()
        } else {
            "Check the job requirements".into()
        };
        let check = self.cautions().map(str::to_owned).collect();
        crate::matching::Fit {
            requirement: self.excerpt,
            overlap: self.overlap,
            note,
            check,
            ..Default::default()
        }
    }

    fn cautions(&self) -> impl Iterator<Item = &'static str> + use<> {
        [
            self.pay_conflict
                .then_some("Listed pay is below your minimum"),
            self.sponsorship_check
                .then_some("Check sponsorship restrictions"),
            self.style_conflict
                .then_some("Work arrangement differs from your preference"),
            (self.shortfall > 0).then_some("Check the years of experience required"),
        ]
        .into_iter()
        .flatten()
    }

    pub(crate) fn caution(&self) -> Option<&'static str> {
        self.cautions().next()
    }
}

impl Ranker {
    pub fn new(p: &Profile) -> Self {
        Self::with_preferences(p, &[])
    }

    /// Preferences are normalized whole terms, with leading and trailing spaces.
    pub(crate) fn with_preferences(p: &Profile, topics: &[&str]) -> Self {
        let mut cleaned = p.clone();
        let facts = &mut cleaned.facts;
        for value in [
            &mut facts.experience,
            &mut facts.summary,
            &mut facts.projects,
        ] {
            *value = crate::profile::remove_contact_details(value);
        }
        let p = &cleaned;
        let goals = words(&p.goals.roles);
        let mut terms = signals(p);
        let mut unique = std::collections::HashSet::new();
        terms.retain(|term| unique.insert(term.keys.first().cloned()));
        // A confirmed résumé can contain technical evidence in its work
        // history even if no separate skills field was imported.
        let sections = [
            (Source::Experience, words(&p.facts.experience)),
            (Source::Projects, words(&p.facts.projects)),
            (Source::Summary, words(&p.facts.summary)),
        ];
        for name in SKILLS {
            let keys = skill_keys(words(name));
            if terms.iter().any(|t| t.keys.contains(&keys[0])) {
                continue;
            }
            if let Some((source, _)) = sections
                .iter()
                .find(|(_, s)| keys.iter().any(|key| s.contains(key)))
            {
                terms.push(super::Signal {
                    label: name.to_string(),
                    source: *source,
                    line: 0,
                    keys,
                });
            }
        }
        // A skill may include a parenthetic list of versions or tools.
        // The part before the parenthesis is a useful, independent title hit.
        for term in &mut terms {
            if let Some((base, _)) = term.label.split_once('(')
                && base.trim().len() >= 3
            {
                term.keys.push(words(base));
            }
        }
        let mut patterns = vec![];
        let mut hits = vec![];
        let mut signals = vec![];
        for term in terms {
            let concept = TOPICS.iter().any(|(name, _)| *name == term.label);
            let target = concept && term.keys.iter().any(|s| goals.contains(s));
            let value = match term.source {
                Source::Experience => 1.,
                Source::Projects => 0.8,
                Source::Summary => 0.75,
                Source::Skills => 0.6,
                Source::Target => 0.,
            } * if concept { 0.55 } else { 1. };
            for key in term.keys {
                if !key.trim().is_empty() {
                    patterns.push(key);
                    hits.push(Hit::Signal(signals.len()));
                }
            }
            signals.push(Signal {
                label: term.label,
                literal: !concept,
                value,
                target,
            });
        }
        for (i, key) in topics.iter().enumerate() {
            patterns.push(key.to_string());
            hits.push(Hit::Preference(i));
            for (canonical, variant) in [
                (" senior ", " sr "),
                (" backend ", " back end "),
                (" frontend ", " front end "),
                (" fullstack ", " full stack "),
            ] {
                if key.contains(canonical) {
                    patterns.push(key.replace(canonical, variant));
                    hits.push(Hit::Preference(i));
                }
            }
        }
        let mut weights = vec![];
        for term in distinct::vocabulary(p, &sections) {
            for key in term.aliases {
                patterns.push(key);
                hits.push(Hit::Term {
                    index: weights.len(),
                    from_work: term.from_work,
                });
            }
            weights.push(term.weight);
        }
        // Linear scan across all whole terms at once, including overlapping
        // phrases and adjacent skills that share a boundary space.
        let matcher = AhoCorasick::builder()
            .kind(Some(AhoCorasickKind::ContiguousNFA))
            .build(patterns)
            .expect("bounded skill and preference vocabulary");
        Self {
            matcher,
            hits,
            signals,
            weights,
            goals: Local::new(p),
            style: p.goals.style,
            level: p.goals.level,
            years: qualifications::stated_years(p),
            preferences: topics.len(),
            salary: p.goals.floor(),
            sponsorship: p.goals.sponsorship == Some(true),
            places: p
                .goals
                .places
                .split([',', ';', '\n'])
                .map(words)
                .filter(|s| s.trim().len() >= 3)
                .take(20)
                .collect(),
        }
    }

    fn scan(
        &self,
        raw: &str,
        s: &str,
        strength: f64,
        evidence: &mut [f64],
        preferences: &mut [f64],
        terms: &mut [f64],
    ) -> f64 {
        if strength == 0. {
            return 0.;
        }
        let mut best: f64 = 0.;
        for m in self.matcher.find_overlapping_iter(s) {
            let term = &s[m.start()..m.end()];
            let before = &s[..m.start()];
            let after = &s[m.end()..];
            if before.ends_with(" no experience with")
                || after.starts_with("experience is not required ")
                || after.starts_with("experience not required ")
                || after.starts_with("is not required ")
                || (term == " performance "
                    && (begins(
                        after,
                        &[
                            "bonus ",
                            "based pay ",
                            "culture ",
                            "reviews ",
                            "management ",
                            "incentive ",
                        ],
                    ) || before.ends_with("high") && after.starts_with("team ")))
                || (matches!(term, " payment " | " payments ")
                    && (before.ends_with("sign on")
                        || before.ends_with("signing bonus")
                        || after.starts_with("during the ")))
                || (term == " go "
                    && (!raw.contains("Go")
                        || begins(
                            after,
                            &[
                                "to market ",
                                "beyond ",
                                "live ",
                                "the extra ",
                                "to ",
                                "above ",
                            ],
                        )))
            {
                continue;
            }
            let signal = if [
                " work with",
                " collaborate with",
                " partner with",
                " alongside",
                " work closely with",
                " collaborate with the",
                " partner with the",
                " work with the",
                " working with the",
            ]
            .iter()
            .any(|p| before.ends_with(p))
                && begins(after, &["engineers ", "teams ", "team ", "developers "])
            {
                0.20
            } else {
                strength
            };
            let slot = match self.hits[m.pattern().as_usize()] {
                Hit::Signal(i) => {
                    if signal >= 0.7 {
                        best = best.max(signal * self.signals[i].value);
                    }
                    &mut evidence[i]
                }
                Hit::Preference(i) => &mut preferences[i],
                Hit::Term { index, from_work } if signal >= 0.7 => {
                    // Select a supporting excerpt if there is no stronger
                    // literal skill. This does not change the ranking.
                    if from_work {
                        best = best.max(signal * 0.2);
                    }
                    &mut terms[index]
                }
                Hit::Term { .. } => continue,
            };
            *slot = slot.max(signal);
        }
        best
    }

    pub fn rank(&self, doc: &Document<'_>) -> Relevance {
        self.rank_with(doc, &[], &[])
    }

    /// Confirmed preferences stay local. A place match gives a small boost.
    /// A missing place, unknown range or unstated sponsorship is neutral.
    pub fn rank_with(&self, doc: &Document<'_>, locations: &[String], pay: &[String]) -> Relevance {
        let place = !self.places.is_empty()
            && locations.iter().any(|location| {
                // In a multi-country posting, only boost a matched US location.
                if locations.len() > 1 && !crate::boards::us_location(location) {
                    return false;
                }
                let label = words(location);
                self.places.iter().any(|s| label.contains(s))
            });
        let pay_conflict = self.salary.is_some_and(|floor| {
            crate::matching::top_annual_pay(pay).is_some_and(|top| top < floor)
        });
        let mut sponsorship_check = false;
        let mut preferences = vec![0.; self.preferences];
        let mut hits = vec![0.; self.signals.len()];
        let mut terms = vec![0.; self.weights.len()];
        let title = words(doc.title);
        self.scan(
            doc.title,
            &title,
            1.,
            &mut hits,
            &mut preferences,
            &mut terms,
        );
        for v in &mut terms {
            *v *= 1.8;
        }
        let focus = self
            .signals
            .iter()
            .zip(&hits)
            .filter(|(s, h)| s.literal && **h > 0. && s.value > 0.)
            .count()
            .min(2) as f64
            / 2.;
        let mut stated_level = level(doc.title);
        let mut quote = (0., None);
        let mut may_have_years = false;
        let mut section = Section::General;
        for line in doc
            .description
            .split(['\n', '•'])
            .filter(|line| !line.is_empty())
        {
            let s = words(line);
            may_have_years |= s.contains(" year");
            if self.sponsorship
                && s.contains(" sponsor")
                && (s.contains(" visa")
                    || s.contains(" work authorization ")
                    || s.contains(" employment ")
                    || s.contains(" immigration ")
                    || s.contains(" work permit "))
                && !s.contains(" no visa sponsorship restrictions ")
                && [
                    " unable to sponsor ",
                    " cannot sponsor ",
                    " do not sponsor ",
                    " does not sponsor ",
                    " no visa sponsorship ",
                    " will not sponsor ",
                    " sponsorship is not available ",
                    " do not offer visa sponsorship ",
                    " cannot provide visa sponsorship ",
                ]
                .iter()
                .any(|phrase| s.contains(phrase))
            {
                sponsorship_check = true;
            }
            let strength = section.strength(&s);
            if stated_level.is_none()
                && begins(
                    &s,
                    &[
                        " as a senior ",
                        " as a staff ",
                        " as a principal ",
                        " we re hiring a senior ",
                        " we are looking for a senior ",
                        " we are hiring a senior ",
                    ],
                )
            {
                stated_level = level(&s);
            }
            let score = self.scan(line, &s, strength, &mut hits, &mut preferences, &mut terms);
            let line = line.trim_start_matches(['*', '-', '#', ' ']).trim();
            if score > quote.0 && (22..=260).contains(&line.len()) {
                quote = (score, Some(line));
            }
        }
        let mut work = self.goals.occupation(doc.title, doc.role);
        let mut matched = vec![];
        for (term, hit) in self.signals.iter().zip(hits) {
            if hit > 0. {
                // A broad title can describe specialist work. An incidental
                // mention in another occupation shouldn't override its title.
                if term.target
                    && hit >= 0.7
                    && (doc.role == Some("Software Engineer")
                        || (doc.role.is_none() && title.contains(" software engineer ")))
                {
                    work = work.max(0.70);
                }
                if term.value > 0. {
                    matched.push((hit * term.value, &term.label, hit >= 0.7));
                }
            }
        }
        matched.sort_by(|a, b| b.0.total_cmp(&a.0));
        let support: f64 = matched.iter().take(10).map(|x| x.0).sum();
        let evidence = support / (support + 5.);
        let seniority = match stated_level {
            _ if self.level == 0 => 0.65,
            Some(l) if l == self.level => 1.,
            Some(5)
                if self.level == 4
                    && (title.contains(" senior staff ") || title.contains(" sr staff "))
                    && doc.title.contains('/') =>
            {
                1.
            }
            Some(l) if l.abs_diff(self.level) == 1 => 0.45,
            Some(_) => 0.,
            None => 0.65,
        };
        let style_conflict = !matches!(doc.style, "" | "unknown") && !self.style.accepts(doc.style);
        let shortfall = self
            .years
            .filter(|_| may_have_years)
            .and_then(|years| {
                qualifications::required_years(doc.description).map(|n| n.saturating_sub(years))
            })
            .unwrap_or_default();
        Relevance {
            work,
            evidence,
            focus,
            seniority,
            style_conflict,
            shortfall,
            preferences,
            distinctive: 0.,
            terms: terms
                .into_iter()
                .enumerate()
                .filter_map(|(i, h)| (h > 0.).then_some((i, h * self.weights[i])))
                .collect(),
            pay_conflict,
            sponsorship_check,
            place,
            excerpt: quote.1.map(str::to_string),
            described: !doc.description.trim().is_empty(),
            overlap: matched
                .into_iter()
                .filter(|m| m.2)
                .take(5)
                .map(|x| x.1.clone())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests;
