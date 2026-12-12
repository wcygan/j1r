//! The optional Daily backend filter. This never changes the fit score.
use super::sections::{Section, begins};
use crate::retrieval::words;
use regex::Regex;
use std::sync::LazyLock;

static SUBJECT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" (?:back ?end|server side|microservices?) ").unwrap());
static SERVICE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" (?:apis?|services?|distributed systems) ").unwrap());
static DIRECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r" (?:work(?:ing)? on|focus(?:ed| is)? on|leaning towards|years of experience with)(?: the)?$",
        r"| work across(?: the stack from| product)?$",
        r"| as (?:a|an)(?: (?:sr|senior|staff|principal|junior|lead|software)){0,2}$",
    )).unwrap()
});

#[derive(PartialEq, Eq)]
enum Context {
    Direct,
    Mention,
    Incidental,
}

/// Compare "build and operate APIs" with "build a test suite for APIs".
/// Stop at a client, collaboration or testing phrase. Never carry an action
/// across a sentence boundary.
fn context(before: &str) -> Context {
    let mut work = false;
    let mut tokens = before.split_whitespace().rev().take(9).peekable();
    while let Some(word) = tokens.next() {
        match word {
            // "large-scale distributed systems" and "microservices at scale"
            // describe size, not who does the work.
            "scale" if matches!(tokens.peek(), Some(&("large" | "massive" | "web" | "at"))) => {
                continue;
            }
            "not" | "no" | "without" | "never" | "optional" | "bonus" => {
                return Context::Incidental;
            }
            "collaborate" | "collaborating" | "collaboration" | "partner" | "partnering"
            | "alongside" | "consume" | "consuming" | "integrate" | "integrating"
            | "integration" | "automation" | "tests" | "testing" | "test" | "client" | "ui"
            | "frontend" => {
                return if work {
                    Context::Direct
                } else {
                    Context::Incidental
                };
            }
            "build" | "building" | "built" | "own" | "owning" | "ownership" | "design"
            | "designing" | "ship" | "shipping" | "write" | "writing" | "implement"
            | "implementing" | "architect" | "architecting" | "develop" | "developing"
            | "maintain" | "maintaining" | "run" | "running" | "scale" | "scaling" | "operate"
            | "operating" | "optimize" | "optimizing" | "improve" | "improving" => work = true,
            _ => {}
        }
    }
    if work {
        Context::Direct
    } else {
        Context::Mention
    }
}

/// Accept direct work or qualifications. A weaker mention needs corroboration
/// from a duty such as developing services elsewhere in the same posting.
pub(crate) fn backend_duties(body: &str) -> bool {
    let mut section = Section::General;
    let mut mention = false;
    let mut duty = false;
    let body = body.replace("Sr. ", "Sr ").replace("Jr. ", "Jr ");
    for part in body.split(['\n', '•', '.', ';', '!']) {
        let s = words(part.trim_start_matches([' ', '#']));
        if begins(
            &s,
            &[
                " desirable experience ",
                " preferred experience ",
                " optional skills ",
            ],
        ) {
            section = Section::Preferred;
        }
        if section == Section::Preferred
            && begins(&s, &[" we are looking for ", " we re looking for "])
        {
            continue;
        }
        if section.strength(&s) < 0.7 {
            continue;
        }
        for m in SUBJECT.find_iter(&s) {
            let before = &s[..m.start()];
            let after = &s[m.end()..];
            if begins(
                after,
                &[
                    "engineering team ",
                    "team ",
                    "teams ",
                    "developers ",
                    "engineers ",
                    "tests ",
                    "testing ",
                    "experience is not required ",
                    "experience not required ",
                    "is optional ",
                    "development is not required ",
                    "development experience is not required ",
                ],
            ) {
                continue;
            }
            match context(before) {
                Context::Incidental => continue,
                Context::Direct => return true,
                Context::Mention => {
                    if DIRECT.is_match(before)
                        || begins(
                            after,
                            &["development ", "engineering ", "experience ", "expertise "],
                        )
                    {
                        return true;
                    }
                    mention = true;
                }
            }
        }
        duty = duty
            || SERVICE
                .find_iter(&s)
                .any(|m| context(&s[..m.start()]) == Context::Direct);
        if mention && duty {
            return true;
        }
    }
    false
}
