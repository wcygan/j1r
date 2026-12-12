use super::text::*;
use crate::model::{Arrangement, Page, Posting};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

pub const GEM_QUERY: &str = "query Board($boardId: String!) {
  oatsExternalJobPostings(boardId: $boardId) { jobPostings {
    extId title descriptionHtml firstPublishedTsSec isUnlistedExternally
    locations { name isoCountry }
    job { locationType employmentType department { name } }
    jobPostSectionHtml { introHtml outroHtml }
  } }
  jobBoardExternal(vanityUrlPath: $boardId) { id }
}";

pub fn parse(provider: &str, board: &str, v: &Value) -> Result<Page> {
    let mut jobs = Vec::new();
    match provider {
        "ashby" => {
            for j in array(&v["jobs"])? {
                ensure!(
                    j["isListed"].is_null() || j["isListed"].is_boolean(),
                    "Invalid listing visibility"
                );
                if j["isListed"] != false {
                    jobs.push(ashby(j)?);
                }
            }
        }
        "greenhouse" => {
            let entries = array(&v["jobs"])?;
            if let Some(total) = v["meta"]["total"].as_u64() {
                ensure!(
                    total == entries.len() as u64,
                    "Greenhouse returned an incomplete list"
                );
            }
            for j in entries {
                if matches!(board, "spacex" | "xai") {
                    // Two logical employers publish on one Greenhouse board.
                    // Allocate a multi-program job once, preferring SpaceXSI.
                    let program = items(&j["metadata"])
                        .iter()
                        .find(|m| m["name"] == "Program")
                        .context("SpaceX listing without a Program field")?;
                    let programs = array(&program["value"])?;
                    let si = programs.iter().any(|label| label == "SpaceXSI");
                    if si != (board == "xai") {
                        continue;
                    }
                }
                jobs.push(greenhouse(greenhouse_feed(board), j)?);
            }
            if board == "xai" && !entries.is_empty() {
                ensure!(
                    !jobs.is_empty(),
                    "SpaceXSI tag missing from the shared board"
                );
            }
        }
        "lever" => {
            for j in array(v)? {
                jobs.push(lever(j)?);
            }
        }
        "workable" => {
            let mut by_code = BTreeMap::<String, Vec<&Value>>::new();
            for row in array(&v["jobs"])? {
                by_code.entry(req(row, "shortcode")?).or_default().push(row);
            }
            for (code, entries) in by_code {
                jobs.push(workable(code, &entries)?);
            }
        }
        "gem" => {
            ensure!(
                v.get("errors").is_none() || v["errors"].as_array().is_some_and(Vec::is_empty),
                "Gem returned partial data"
            );
            req(&v["data"]["jobBoardExternal"], "id")?;
            for j in array(&v["data"]["oatsExternalJobPostings"]["jobPostings"])? {
                if j["isUnlistedExternally"] != true {
                    jobs.push(gem(board, j)?);
                }
            }
        }
        _ => anyhow::bail!("Unsupported board {provider}"),
    }
    Ok(Page {
        jobs,
        ..Default::default()
    })
}

fn ashby(v: &Value) -> Result<Posting> {
    let title = squash(v["title"].as_str().context("Missing Ashby title")?);
    let mut j = listing(
        req(v, "id")?,
        or(title, || "Untitled role".into()),
        req(v, "jobUrl")?,
    );
    j.posted = date(&v["publishedAt"]);
    let mut countries = vec![];
    let mut places = vec![];
    for l in std::iter::once(v).chain(items(&v["secondaryLocations"])) {
        places.push(text(&l["location"]));
        countries.push(text(&l["address"]["postalAddress"]["addressCountry"]));
    }
    j.detail.locations = unique(places);
    j.us = us(countries, &j.detail.locations);
    j.arrangement = arrangement(raw(&v["workplaceType"]), raw(&v["location"]));
    if j.arrangement == Arrangement::Unknown {
        j.arrangement = match v["isRemote"].as_bool() {
            Some(true) => Arrangement::Remote,
            Some(false) => Arrangement::Onsite,
            None => Arrangement::Unknown,
        };
    }
    j.detail.employment = text(&v["employmentType"]);
    j.detail.department = text(&v["department"]);
    j.detail.team = text(&v["team"]);
    j.detail.description = or(html(&v["descriptionHtml"]), || {
        plain(&v["descriptionPlain"])
    });
    let pay = &v["compensation"];
    let tiers = items(&pay["compensationTiers"]);
    let mut rates = vec![];
    let mut add = |components: &Value, label: &str| {
        for c in items(components)
            .iter()
            .filter(|c| c["compensationType"] == "Salary")
        {
            let interval = match raw(&c["interval"]) {
                "1 YEAR" => "year",
                "1 MONTH" => "month",
                "1 WEEK" => "week",
                "1 HOUR" => "hour",
                _ => continue,
            };
            if let Some(s) = salary(
                raw(&c["currencyCode"]),
                c["minValue"].as_f64(),
                c["maxValue"].as_f64(),
                interval,
                label,
            ) {
                rates.push(s);
            }
        }
    };
    if tiers.is_empty() {
        add(&pay["summaryComponents"], "");
    }
    for tier in tiers {
        add(&tier["components"], raw(&tier["title"]));
    }
    j.detail.salary = unique(rates);
    Ok(j)
}

pub fn greenhouse_feed(board: &str) -> &str {
    if board == "xai" { "spacex" } else { board }
}

// A missing feed is not evidence of an empty board. Require the employer's
// explicit empty-state text and reject documents that also advertise roles.
pub fn cursor_reports_empty(html: &str) -> bool {
    html.contains(r#"aria-label="no open positions""#)
        && html.contains(">No open positions at this time.</p>")
        && !html.contains("jobs.ashbyhq.com/")
        && !html.contains(r#"href="/careers/"#)
}

/// Several Ashby customers host their own pages. Resolve only slugs linked
/// to an exact posting ID, otherwise show the company's careers index.
pub fn careers(page: &mut Page, base: &str, index: &str) {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#""jobUrl":"https://jobs\.ashbyhq\.com/[^"/]+/([^"/]+)"|"urlSlug":"([^"]+)""#)
            .unwrap()
    });
    let clean = index.replace("\\\"", "\"");
    let mut current = None;
    let mut slugs = HashMap::new();
    for c in MARK.captures_iter(&clean) {
        if let Some(key) = c.get(1) {
            current = Some(key.as_str());
        } else if let (Some(key), Some(path)) = (current.take(), c.get(2)) {
            slugs.entry(key).or_insert(path.as_str());
        }
    }
    for job in &mut page.jobs {
        job.detail.url = slugs
            .get(job.key.as_str())
            .map_or_else(|| base.to_string(), |s| format!("{base}/{}", slug(s)));
    }
}

fn greenhouse(board: &str, v: &Value) -> Result<Posting> {
    let key = id(&v["id"])?;
    let link = req(v, "absolute_url")?;
    let url = if link.starts_with("https://") {
        link
    } else {
        format!(
            "https://job-boards.greenhouse.io/{}/jobs/{key}",
            slug(board)
        )
    };
    let mut j = listing(key, req(v, "title")?, url);
    j.posted = date(&v["first_published"]);
    j.detail.locations = unique(
        std::iter::once(text(&v["location"]["name"]))
            .chain(items(&v["offices"]).iter().map(|o| text(&o["name"]))),
    );
    j.detail.description = html(&v["content"]);
    j.detail.department = text(&v["departments"][0]["name"]);
    static OTHER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(ote|on[- ]target|total (comp|compensation|cash)|commission|bonus|equity)\b",
        )
        .unwrap()
    });
    for r in items(&v["pay_input_ranges"]) {
        let label = text(&r["title"]);
        if OTHER.is_match(&label) {
            continue;
        }
        let low = r["min_cents"].as_f64().map(|x| x / 100.);
        let high = r["max_cents"].as_f64().map(|x| x / 100.);
        let words = format!("{label} {}", text(&r["blurb"])).to_lowercase();
        let period = if words.contains("hour") || words.contains("/hr") {
            "hour"
        } else if words.contains("month") {
            "month"
        } else if words.contains("year")
            || words.contains("annual")
            || words.contains("salary")
            || low.or(high).is_some_and(|n| n >= 20_000.)
        {
            "year"
        } else if high.or(low).is_some_and(|n| n <= 500.) {
            "hour"
        } else {
            continue;
        };
        if let Some(rate) = salary(raw(&r["currency_type"]), low, high, period, &label) {
            j.detail.salary.push(rate);
        }
    }
    Ok(j)
}

fn lever(v: &Value) -> Result<Posting> {
    let mut j = listing(req(v, "id")?, req(v, "text")?, req(v, "hostedUrl")?);
    j.posted = v["createdAt"].as_i64().filter(|x| *x > 0);
    let c = &v["categories"];
    j.detail.locations = unique(
        std::iter::once(text(&c["location"])).chain(items(&c["allLocations"]).iter().map(text)),
    );
    j.us = us([text(&v["country"])], &j.detail.locations);
    j.arrangement = arrangement(raw(&v["workplaceType"]), raw(&c["location"]));
    j.detail.department = text(&c["department"]);
    j.detail.team = text(&c["team"]);
    j.detail.employment = text(&c["commitment"]);
    let intro = or(html(&v["description"]), || plain(&v["descriptionPlain"]));
    let end = or(html(&v["additional"]), || plain(&v["additionalPlain"]));
    let lists = items(&v["lists"])
        .iter()
        .map(|l| section(&text(&l["text"]), html(&l["content"])));
    j.detail.description = combine(std::iter::once(intro).chain(lists).chain([end]));
    let pay = &v["salaryRange"];
    let period = match raw(&pay["interval"]) {
        "per-year-salary" => "year",
        "per-month-salary" => "month",
        "bi-month-salary" => "half month",
        "bi-week-salary" => "2 weeks",
        "per-week-salary" => "week",
        "per-hour-wage" => "hour",
        _ => "",
    };
    if let Some(rate) = salary(
        raw(&pay["currency"]),
        pay["min"].as_f64(),
        pay["max"].as_f64(),
        period,
        "",
    ) {
        j.detail.salary.push(rate);
    }
    Ok(j)
}

fn workable(code: String, rows: &[&Value]) -> Result<Posting> {
    let first = rows[0];
    let mut j = listing(code, req(first, "title")?, req(first, "url")?);
    let mut places = vec![];
    let mut countries = vec![];
    for row in rows {
        for field in [
            "title",
            "url",
            "department",
            "employment_type",
            "published_on",
            "description",
            "telecommuting",
        ] {
            ensure!(
                row[field] == first[field],
                "Workable returned conflicting listings"
            );
        }
        let locations = items(&row["locations"]);
        let locations = if locations.is_empty() {
            std::slice::from_ref(*row)
        } else {
            locations
        };
        for l in locations.iter().filter(|l| l["hidden"] != true) {
            places.push(
                unique([
                    text(&l["city"]),
                    or(text(&l["region"]), || text(&l["state"])),
                    text(&l["country"]),
                ])
                .join(", "),
            );
            countries.push(or(text(&l["countryCode"]), || text(&l["country"])));
        }
    }
    j.detail.locations = unique(places);
    j.us = us(countries, &j.detail.locations);
    if first["telecommuting"] == true {
        j.arrangement = Arrangement::Remote;
    }
    j.posted = date(&first["published_on"]);
    j.detail.description = html(&first["description"]);
    j.detail.department = text(&first["department"]);
    j.detail.employment = text(&first["employment_type"]);
    Ok(j)
}

fn gem(board: &str, v: &Value) -> Result<Posting> {
    let key = req(v, "extId")?;
    ensure!(
        key.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')),
        "Invalid Gem ID"
    );
    let mut j = listing(
        key.clone(),
        req(v, "title")?,
        format!("https://jobs.gem.com/{}/{key}", slug(board)),
    );
    let info = &v["job"];
    j.posted = seconds(&v["firstPublishedTsSec"]);
    let loc = items(&v["locations"]);
    j.detail.locations = unique(loc.iter().map(|l| text(&l["name"])));
    j.us = us(
        loc.iter().map(|l| text(&l["isoCountry"])),
        &j.detail.locations,
    );
    j.arrangement = arrangement(raw(&info["locationType"]), "");
    let section = &v["jobPostSectionHtml"];
    j.detail.description = combine([
        html(&section["introHtml"]),
        html(&v["descriptionHtml"]),
        html(&section["outroHtml"]),
    ]);
    j.detail.department = text(&info["department"]["name"]);
    j.detail.employment = text(&info["employmentType"]).replace('_', " ");
    Ok(j)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_spacex_feed_is_partitioned_by_program() {
        let posting = |id, programs: Value| {
            json!({
                "id":id,"title":"Engineer",
                "absolute_url":format!("https://boards.greenhouse.io/spacex/jobs/{id}"),
                "metadata":[{"name":"Program","value":programs}]
            })
        };
        let page = json!({"meta":{"total":3},"jobs":[
            posting(1,json!(["Corporate"])),
            posting(2,json!(["SpaceXSI"])),
            posting(3,json!(["Starlink","SpaceXSI"]))]});
        let keys = |slug| {
            parse("greenhouse", slug, &page)
                .unwrap()
                .jobs
                .into_iter()
                .map(|j| j.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys("spacex"), ["1"]);
        assert_eq!(keys("xai"), ["2", "3"]);
        let no_program = json!({"jobs":[posting(1,Value::Null)]});
        assert!(parse("greenhouse", "xai", &no_program).is_err());
        let missing_tag = json!({"jobs":[posting(1,json!(["Other"]))]});
        assert!(parse("greenhouse", "xai", &missing_tag).is_err());
    }

    #[test]
    fn empty_careers_page_requires_an_unambiguous_message() {
        let empty =
            r#"<div aria-label="no open positions"><p>No open positions at this time.</p></div>"#;
        assert!(cursor_reports_empty(empty));
        assert!(!cursor_reports_empty("Not found"));
        assert!(!cursor_reports_empty(&format!(
            r#"{empty}<a href="/careers/engineer">Engineer</a>"#
        )));
    }
}
