//! Recorded board replies only. These tests never contact a provider.
use j1r::{boards::parse, model::Page, store::Claim};
use serde_json::Value;
use std::{fs, io::Read};

fn fixture(name: &str) -> String {
    let bytes = fs::read(format!("tests/fixtures/{name}")).unwrap();
    if name.ends_with(".gz") {
        let mut s = String::new();
        flate2::read::GzDecoder::new(&bytes[..])
            .read_to_string(&mut s)
            .unwrap();
        s
    } else {
        String::from_utf8(bytes).unwrap()
    }
}
fn claim(id: &str, cursor: u32, carry: Option<String>) -> Claim {
    Claim {
        id: id.into(),
        cursor,
        carry,
        attempt: 1,
        started: 1_792_560_000_000,
        etag: None,
    }
}
fn load(id: &str, file: &str) -> Page {
    let p = parse(&claim(id, 0, None), &fixture(file)).unwrap_or_else(|e| panic!("{file} {e:#}"));
    for j in &p.jobs {
        assert!(j.detail.url.starts_with("https://"), "{id}/{}", j.key);
        assert!(!j.key.is_empty() && !j.title.is_empty());
    }
    p
}
#[test]
fn single_response_boards() {
    for (id, file, count) in [
        ("ashby:context", "ashby/context.json.gz", 4),
        ("ashby:modal", "ashby/modal.json.gz", 43),
        ("greenhouse:armada", "greenhouse/armada.json.gz", 39),
        ("lever:advocate", "lever/advocate.json.gz", 4),
        ("workable:jiffyshirts", "workable/jiffyshirts.json", 1),
        ("workable:inthwhitespace", "workable/inthwhitespace.json", 2),
        ("gem:retool", "gem/retool.trimmed.json", 4),
    ] {
        let p = load(id, file);
        assert_eq!(p.jobs.len(), count, "{file}");
        assert!(
            p.jobs.iter().any(|j| !j.detail.description.is_empty()),
            "{file}"
        );
        assert_eq!(p.next, None);
    }
}
#[test]
fn paged_envelopes() {
    for (id, file, count) in [
        (
            "jibe:careers.docusign.com",
            "jibe/docusign-page-1.json.gz",
            25,
        ),
        (
            "eightfold:jobs.dolby.com/dolby.com",
            "eightfold/jobs.dolby.com-dolby.com-0.json",
            10,
        ),
        (
            "eightfold:v2:explore.jobs.netflix.net/netflix.com",
            "eightfold/v2-explore.jobs.netflix.net-netflix.com-0.json",
            10,
        ),
        ("microsoft:microsoft.com", "microsoft/page-0.json", 3),
        (
            "smartrecruiters:Experian",
            "smartrecruiters/experian-page.json",
            6,
        ),
    ] {
        let p = load(id, file);
        assert_eq!(p.jobs.len(), count, "{file}");
        assert!(p.total.unwrap() >= count as u32);
        if id.starts_with("microsoft:") {
            assert!(
                p.jobs
                    .iter()
                    .all(|j| j.arrangement != j1r::model::Arrangement::Onsite)
            );
        }
        if id.starts_with("jibe:") {
            assert!(p.jobs[0].posted.is_some());
        }
    }
    let g = load("google:google", "google/results-page.html");
    assert!(g.jobs.len() >= 2);
    assert!(g.jobs[0].detail.description.len() > 150);
    let a: Value =
        serde_json::from_str(&fixture("amazon/software-development-pages.json")).unwrap();
    for v in a["pages"].as_array().unwrap() {
        let p = parse(
            &claim("amazon:software-development", 0, None),
            &v.to_string(),
        )
        .unwrap();
        assert_eq!(p.jobs.len(), 2);
        assert!(p.jobs[0].posted.is_some());
    }
}
#[test]
fn workday_handles_families_and_relative_dates() {
    let p = load(
        "workday:turo.wd1.myworkdayjobs.com/turo/Turo",
        "workday/turo-page-0.json.gz",
    );
    assert_eq!(p.next, Some(20));
    assert_eq!(p.total, Some(45));
    assert!(p.jobs.iter().any(|j| j.posted.is_some()));
    let large = load(
        "workday:nvidia.wd5.myworkdayjobs.com/nvidia/NVIDIAExternalCareerSite",
        "workday/nvidia-page-0.json.gz",
    );
    assert_eq!(large.next, Some(1));
    assert!(large.total.unwrap() > 2000);
    assert!(large.carry.is_some());
}
#[test]
fn rippling_resumes_its_list_and_checks_detail_identity() {
    let v: Value = serde_json::from_str(&fixture("rippling/mytra-sample.json")).unwrap();
    let mut c = claim("rippling:mytra", 0, None);
    let list = parse(&c, &v["page"].to_string()).unwrap();
    c.carry = list.carry;
    assert_eq!(list.next, Some(1));
    for i in 1..=5 {
        c.cursor = i;
        let id = v["page"]["items"][i as usize - 1]["id"].as_str().unwrap();
        let p = parse(&c, &v["details"][id].to_string()).unwrap();
        assert_eq!(p.jobs[0].key, id);
        let data =
            serde_json::json!({"props":{"pageProps":{"apiData":{"jobPost":v["details"][id]}}}});
        let html = format!(
            r#"<html><script id="__NEXT_DATA__" type="application/json">{data}</script></html>"#
        );
        let parsed = parse(&c, &html).unwrap();
        assert_eq!(
            parsed.jobs[0].detail.description,
            p.jobs[0].detail.description
        );
        assert_eq!(p.next, (i < 5).then_some(i + 1));
        assert!(!p.jobs[0].detail.description.is_empty());
    }
    assert!(parse(&c, r#"{"uuid":"not-the-listed-id"}"#).is_err());
}
#[test]
fn meta_rejects_partial_data() {
    let page = load("meta:meta", "meta/search-page.html");
    assert_eq!(page.carry.as_deref(), Some("synthetic_test_token"));
    let c = claim("meta:meta", 1, page.carry);
    assert_eq!(
        parse(&c, &fixture("meta/results.json")).unwrap().jobs.len(),
        7
    );
    assert!(parse(&c, &fixture("meta/results-errors.json")).is_err());
}
