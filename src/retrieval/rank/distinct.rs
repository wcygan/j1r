//! Local term specificity in the current eligible pool. Skill and role
//! fragments can distinguish "data platform" from a generic "platform"
//! without letting repeated ad copy dominate the score.
use super::{Relevance, SKILLS, Source, skill_keys, words};
use crate::profile::{Profile, contact};
use std::{
    collections::{BTreeSet, HashMap},
    sync::LazyLock,
};

const MAX_TERMS: usize = 512;

// Keep local work-history terms on a technical allowlist. The input can
// also contain names, employers, addresses and other arbitrary prose.
// Each line groups spellings of one term, e.g. "query queries".
static TASKS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("tasks.txt")
        .lines()
        .flat_map(|line| line.split_ascii_whitespace().map(move |word| (word, line)))
        .collect()
});

pub(super) struct Term {
    pub aliases: Vec<String>,
    pub weight: f64,
    pub from_work: bool,
}

fn distinct_keys(token: &str) -> Vec<String> {
    if let Some(row) = TASKS.get(token) {
        row.split_ascii_whitespace()
            .map(|w| format!(" {w} "))
            .collect()
    } else {
        skill_keys(format!(" {token} "))
    }
}

/// Build in deterministic order. Cached evidence uses these ordinals within
/// one confirmed profile revision. Never use arbitrary résumé words or names
/// as lookup keys. Include recognized technologies in the work history.
pub(super) fn vocabulary(p: &Profile, sections: &[(Source, String)]) -> Vec<Term> {
    let mut keys = BTreeSet::new();
    for field in [&p.goals.roles, &p.facts.skills] {
        for phrase in field.split([',', ';', '\n', '|']).take(100) {
            if phrase.len() > 150 || contact(phrase) {
                continue;
            }
            let normalized = words(phrase);
            let mut previous = None;
            for token in normalized.split_whitespace() {
                if token.len() < 2 || token.len() > 45 || !token.chars().any(char::is_alphabetic) {
                    previous = None;
                    continue;
                }
                keys.insert(distinct_keys(token));
                if let Some(last) = previous {
                    keys.insert(vec![format!(" {last} {token} ")]);
                }
                previous = Some(token);
            }
        }
    }
    for name in SKILLS {
        let aliases = skill_keys(words(name));
        if sections
            .iter()
            .any(|(_, s)| aliases.iter().any(|k| s.contains(k)))
        {
            keys.insert(aliases);
        }
    }
    let mut tasks = BTreeSet::new();
    for (source, field) in sections {
        if *source == Source::Summary {
            continue;
        }
        for token in field.split_ascii_whitespace() {
            if TASKS.contains_key(token) {
                tasks.insert(distinct_keys(token));
            }
        }
    }
    // Declared terms and known technologies take precedence. A task
    // mentioned only in work or a project gets a smaller contribution.
    keys.iter()
        .map(|k| (k, false))
        .chain(tasks.difference(&keys).map(|k| (k, true)))
        .take(MAX_TERMS)
        .map(|(key, from_work)| {
            let count = sections
                .iter()
                .flat_map(|(_, s)| key.iter().map(move |k| s.matches(k).take(4).count()))
                .sum::<usize>()
                .min(4);
            let importance = if from_work { 0.6 } else { 1.0 };
            Term {
                aliases: key.clone(),
                weight: importance * (1. + 0.5 * (1. + count as f64).ln()),
                from_work,
            }
        })
        .collect()
}

/// Recompute document frequencies *after* hard filters. Only sparse numeric
/// term matches are needed. No further database reads or model requests.
pub fn compare<'a>(fits: impl IntoIterator<Item = &'a mut Relevance>) {
    let mut fits: Vec<_> = fits.into_iter().collect();
    let n = fits.len() as f64;
    let mut idf = [0_f64; MAX_TERMS];
    for r in &fits {
        for &(term, _) in &r.terms {
            idf[term] += 1.;
        }
    }
    for df in &mut idf {
        if *df > 0. {
            *df = ((n + 1.) / (*df + 1.)).ln().powf(1.5);
        }
    }
    // With only one shared word a stray hit must not take the whole
    // budget. The floor corresponds to three distinctive words.
    let mut peak = 3. * (n + 1.).ln().powf(1.5);
    for r in &mut fits {
        r.distinctive = r.terms.iter().map(|&(term, v)| v * idf[term]).sum();
        peak = peak.max(r.distinctive);
    }
    for r in fits {
        r.distinctive /= peak;
    }
}
