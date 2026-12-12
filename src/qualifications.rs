//! Locally derived job evidence. Model answers and this policy have
//! independent versions. Neither an ambiguous minimum nor a missing claim
//! justifies discarding a match.
use crate::profile::Profile;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

static YEARS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b([1-9][0-9]?|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve)\s*(?:\+|or more|[-–]\s*[0-9]+)?\s+years?\b"
).unwrap()
});
fn number(s: &str) -> Option<u8> {
    s.parse::<u8>().ok().or_else(|| {
        [
            "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
            "eleven", "twelve",
        ]
        .iter()
        .position(|name| s.eq_ignore_ascii_case(name))
        .map(|x| x as u8 + 1)
    })
}
/// Only a direct statement in the profile summary. Internships, overlapping
/// positions and missing dates make summing date intervals unreliable.
pub fn stated_years(p: &Profile) -> Option<u8> {
    let s = &p.facts.summary;
    let found = YEARS.captures(s)?;
    let before = s[..found.get(0)?.start()].trim().to_lowercase();
    if !(before.is_empty()
        || [
            "with",
            "over",
            "nearly",
            "engineer,",
            "experience:",
            "developer,",
        ]
        .iter()
        .any(|w| before.ends_with(w)))
    {
        return None;
    }
    number(&found[1])
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub years: Option<u8>,
    #[serde(default)]
    pub alternatives: bool,
    pub requirement: Option<String>,
}
pub fn analyze(body: &str) -> Evidence {
    inspect(body, true)
}

/// Local ranking already has its own excerpt. Keep the same required-year
/// policy, including section transitions, but skip unrelated line searches.
pub(crate) fn required_years(body: &str) -> Option<u8> {
    inspect(body, false).years
}

fn inspect(body: &str, quote: bool) -> Evidence {
    static SOFTWARE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(software|backend|back[ -]end|programming|industry experience|professional experience|engineering experience)\b"
    ).unwrap()
    });
    static REQUIRED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(experience (?:designing|building|developing|with|in|operating)|hands-on|proven experience|proficiency|must have|strong knowledge)\b"
    ).unwrap()
    });
    let mut years = None;
    let mut alternatives = false;
    let mut requirement = None;
    let mut best = 0;
    let mut optional = false;
    for line in body.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let line = line.trim_start_matches(['•', '-', '*', ' ']);
        let l = line.to_lowercase();
        if l.len() < 75 {
            if [
                "preferred qualifications",
                "nice to have",
                "nice-to-have",
                "bonus points",
                "helpful, but",
                "preferred skills",
            ]
            .iter()
            .any(|s| l.starts_with(s))
            {
                optional = true;
            }
            if [
                "minimum qualifications",
                "required",
                "requirements",
                "must have",
                "what you bring",
            ]
            .iter()
            .any(|s| l.starts_with(s))
            {
                optional = false;
            }
        }
        // Every match of YEARS contains "year". Even when we only need
        // years, process the preceding headings to track optional sections.
        if !quote && !l.contains("year") {
            continue;
        }
        if optional
            || [
                "preferred",
                "is a plus",
                "would be a plus",
                "a bonus",
                "nice to have",
                "helpful, but",
                "bonus points",
                "benefits",
                "salary",
                "paid time off",
                "compensation",
                "founded",
                "equal opportunity",
            ]
            .iter()
            .any(|s| l.contains(s))
        {
            continue;
        }
        // A degree can substitute for experience. Comparing the lowest
        // threshold to a summary assumes an applicant qualifies for it.
        let mut mentions = YEARS.captures_iter(line).peekable();
        if mentions.peek().is_some()
            && (l.starts_with("or ")
                || l.contains(" or a degree")
                || l.contains(" degree ")
                || l.contains("bachelor")
                || l.contains("master’s")
                || l.contains("master's"))
        {
            alternatives = true;
        }
        for cap in mentions {
            let after = line[cap.get(0).unwrap().end()..]
                .chars()
                .take(95)
                .collect::<String>();
            if SOFTWARE.is_match(&after)
                && let Some(n) = number(&cap[1])
                && n <= 30
            {
                if years.is_some_and(|v| v != n) {
                    alternatives = true;
                }
                years = Some(n);
            }
        }
        if !quote || !(28..=290).contains(&line.len()) || !REQUIRED.is_match(line) {
            continue;
        }
        let relevance = 1
            + usize::from(l.contains("production"))
            + usize::from(l.contains("proven"))
            + usize::from(l.contains("backend"))
            + usize::from(l.contains("distributed"));
        if relevance > best {
            best = relevance;
            requirement = Some(line.to_owned());
        }
    }
    Evidence {
        years: years.filter(|_| !alternatives),
        alternatives,
        requirement,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimum_excludes_history_and_preferred_experience() {
        let e = analyze(
            "Founded 12 years ago.\n• Six or more years of professional software development experience\nPreferred qualifications\n9+ years of software engineering",
        );
        assert_eq!(e.years, Some(6));
        assert_eq!(analyze("4 years of community service").years, None);
        assert_eq!(
            analyze(
                "6+ years of software engineering OR a degree AND 5+ years in software development"
            )
            .years,
            None
        );
        assert!(analyze("6 years in software engineering\nOR Bachelor's Degree and 4+ years in software development").alternatives);
        assert_eq!(analyze("5 years of experience with software development\n3 years of experience building distributed storage").years,Some(5));
        assert_eq!(analyze("5–8 years of industry experience").years, Some(5));
    }
    #[test]
    fn local_tenure_tracks_review_even_across_skipped_headings() {
        for (posting, years) in [
            ("Preferred qualifications\n6+ years in software", None),
            (
                "Nice to have\n8 years in software\nRequirements\nFive YEARS of backend experience",
                Some(5),
            ),
            ("1+ years of software or a degree", None),
            (
                "3 years of software engineering\n5 years of backend experience",
                None,
            ),
            (
                "Founded 25 years ago.\n• 4–6 years of professional experience",
                Some(4),
            ),
            ("Must have experience with databases.", None),
        ] {
            assert_eq!(analyze(posting).years, years);
            assert_eq!(required_years(posting), years);
        }
    }
    #[test]
    fn summary_requires_explicit_tenure() {
        let mut p = Profile::default();
        p.facts.summary = "Developer with 5 years building services".into();
        assert_eq!(stated_years(&p), Some(5));
        p.facts.summary = "Improved latency over the last 4 years".into();
        assert_eq!(stated_years(&p), None);
    }
}
