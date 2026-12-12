//! Each provider produces the same page of postings. Network failure,
//! a malformed document, and a successful empty board have distinct outcomes.
mod http;
mod pages;
mod single;
mod text;
mod walk;
pub use http::Reader;
pub use text::us_location;

use crate::{model::Page, store::Claim};
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashSet;

pub fn parse(claim: &Claim, body: &str) -> Result<Page> {
    let (ats, board) = claim.parts();
    let cursor = claim.cursor;
    let carry = claim.carry.as_deref();
    let mut page = match (ats, cursor) {
        ("google", _) => pages::google(cursor, body)?,
        ("meta", 0) => walk::meta_start(body)?,
        ("rippling", 1..) if body.trim_start().starts_with('<') => {
            walk::rippling_document(cursor, carry, body)?
        }
        _ => {
            let v: serde_json::Value = serde_json::from_str(body).context("Expected JSON")?;
            match ats {
                "ashby" | "greenhouse" | "lever" | "workable" | "gem" => {
                    single::parse(ats, board, &v)?
                }
                "amazon" => pages::amazon(cursor, &v)?,
                "jibe" => pages::jibe(board, cursor, &v)?,
                "smartrecruiters" => pages::smart(board, cursor, &v)?,
                "eightfold" | "microsoft" => {
                    pages::eightfold(board, cursor, &v, ats == "microsoft")?
                }
                "workday" => walk::workday(board, cursor, carry, &v, claim.started)?,
                "rippling" => walk::rippling(cursor, carry, &v)?,
                "meta" if cursor == 1 => walk::meta(&v)?,
                _ => bail!("Unknown board or page: {ats}"),
            }
        }
    };
    let mut ids = HashSet::new();
    for j in &mut page.jobs {
        ensure!(
            !j.key.is_empty() && !j.title.is_empty(),
            "Missing listing ID or title"
        );
        ensure!(
            ids.insert(j.key.clone()),
            "Duplicate ID in provider response"
        );
        text::complete(j);
    }
    Ok(page)
}

pub fn has_detail(source: &str) -> bool {
    source.starts_with("smartrecruiters:") || source.starts_with("workday:")
}

pub fn format_count(n: usize) -> String {
    text::money(n as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claim(id: &str, cursor: u32, carry: Option<String>) -> Claim {
        Claim {
            id: id.to_string(),
            cursor,
            carry,
            attempt: 1,
            started: 1_792_560_000_000,
            etag: None,
        }
    }
    #[test]
    fn hidden_and_blank_are_distinct() {
        let c = claim("ashby:test", 0, None);
        let p=parse(&c,&json!({"jobs":[{"id":"1","title":"  ","jobUrl":"https://example.org/1"},{"isListed":false}]}).to_string()).unwrap();
        assert_eq!(p.jobs[0].title, "Untitled role");
        assert_eq!(p.jobs.len(), 1);
        assert!(
            parse(
                &c,
                r#"{"jobs":[{"id":"42","jobUrl":"https://example.org"}]}"#
            )
            .is_err()
        );
    }
    #[test]
    fn malformed_is_never_empty() {
        for source in [
            "ashby:x",
            "greenhouse:x",
            "lever:x",
            "gem:x",
            "workable:x",
            "amazon:x",
            "smartrecruiters:x",
            "google:x",
            "microsoft:x",
            "meta:x",
            "jibe:x",
            "rippling:x",
            "workday:x",
            "eightfold:x",
        ] {
            assert!(parse(&claim(source, 0, None), "{}").is_err(), "{source}");
        }
        let q = claim("greenhouse:test", 0, None);
        assert!(parse(&q, r#"{"jobs":[],"meta":{"total":2}}"#).is_err());
        assert!(parse(&q, r#"{"jobs":[]}"#).unwrap().jobs.is_empty());
    }
    #[test]
    fn original_greenhouse_publication_is_preserved() {
        let p=parse(&claim("greenhouse:test",0,None),&json!({"jobs":[{"id":4,"title":"Engineer","absolute_url":"https://example.org","updated_at":"2026-04-04T00:00:00Z","first_published":"2026-01-01T00:00:00Z"}]}).to_string()).unwrap();
        assert_eq!(p.jobs[0].posted, Some(1767225600000));
    }
    #[test]
    fn fallback_data_and_page_drift_are_distinct() {
        assert!(
            parse(
                &claim("microsoft:microsoft.com", 0, None),
                r#"{"status":200,"metadata":{"isFallback":true},"data":{"count":0,"positions":[]}}"#
            )
            .is_err()
        );
        assert!(
            parse(
                &claim("smartrecruiters:LinkedIn", 100, None),
                r#"{"offset":0,"totalFound":0,"content":[]}"#
            )
            .is_err()
        );
        assert!(
            parse(
                &claim("amazon:software-development", 0, None),
                r#"{"hits":10000,"jobs":[]}"#
            )
            .is_err()
        );
    }
    #[test]
    fn smart_description_is_readable() {
        let s = include_str!("../../tests/fixtures/smartrecruiters/linkedin-detail.json");
        let description = pages::smart_detail(&serde_json::from_str(s).unwrap()).unwrap();
        assert!(description.contains("## ") && description.len() > 200);
    }
}
