//! Providers whose second request depends on the first response. The
//! serialized plan travels with the page cursor across restarts.
use super::text::*;
use crate::{
    DAY, HOUR,
    model::{Arrangement, Page},
};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};

#[derive(Serialize, Deserialize)]
struct Plan {
    total: u32,
    families: Vec<(String, u32)>,
}

impl Plan {
    fn from(carry: Option<&str>) -> Result<Self> {
        Ok(serde_json::from_str(
            carry.context("Workday needs its first page")?,
        )?)
    }
    fn family(&self, cursor: u32) -> Result<(usize, &str, u32, u32)> {
        let mut offset = cursor.checked_sub(1).context("Invalid family offset")?;
        for (i, (id, count)) in self.families.iter().enumerate() {
            if offset < *count {
                return Ok((i, id, offset, *count));
            }
            offset -= count;
        }
        bail!("Workday cursor exceeds plan")
    }
}

pub fn workday_request(board: &str, cursor: u32, carry: Option<&str>) -> Result<(String, Value)> {
    let (host, rest) = board.split_once('/').context("Missing tenant")?;
    let (tenant, site) = rest.split_once('/').context("Missing site")?;
    let url = format!(
        "https://{host}/wday/cxs/{}/{}/jobs",
        slug(tenant),
        slug(site)
    );
    let mut offset = cursor;
    let mut facets = json!({});
    if cursor > 0 {
        let plan = Plan::from(carry)?;
        if !plan.families.is_empty() {
            let (_, id, index, _) = plan.family(cursor)?;
            offset = index;
            facets = json!({"jobFamilyGroup":[id]});
        }
    }
    Ok((
        url,
        json!({"appliedFacets":facets,"limit":20,"offset":offset,"searchText":""}),
    ))
}

fn workday_date(label: &str, now: i64) -> Option<i64> {
    let label = label.to_lowercase();
    let back = match label.as_str() {
        "posted today" => 0,
        "posted yesterday" | "yesterday" => 1,
        _ => label
            .strip_prefix("posted ")?
            .split_once(" day")?
            .0
            .trim_end_matches('+')
            .parse::<u32>()
            .ok()?,
    };
    Some((now - 8 * HOUR).div_euclid(DAY) * DAY - i64::from(back) * DAY)
}

fn workday_prefix(board: &str) -> Result<String> {
    let (host, boards) = board.split_once('/').context("Missing Workday host")?;
    let site = boards.split_once('/').context("Missing Workday site")?.1;
    let prefix = if host.ends_with(".myworkdaysite.com") {
        format!("https://{host}/recruiting/{boards}")
    } else {
        format!("https://{host}/{site}")
    };
    Ok(prefix)
}
static WORKDAY_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/job(/[^/?#\s\\]+){1,2}$").unwrap());

pub fn workday_detail_url(board: &str, key: &str, posting: &str) -> Result<String> {
    let prefix = workday_prefix(board)?;
    let path = posting
        .strip_prefix(&prefix)
        .context("Unexpected Workday board")?;
    ensure!(
        WORKDAY_PATH.is_match(path) && path.rsplit('/').next() == Some(key),
        "Unexpected Workday listing path"
    );
    let (host, tenant_site) = board.split_once('/').context("Missing Workday host")?;
    Ok(format!("https://{host}/wday/cxs/{tenant_site}{path}"))
}

pub fn workday_detail(key: &str, v: &Value) -> Result<String> {
    let info = &v["jobPostingInfo"];
    let url = req(info, "externalUrl")?;
    ensure!(
        url.rsplit('/').next() == Some(key),
        "Unexpected Workday description ID"
    );
    Ok(html(&info["jobDescription"]))
}

pub fn workday(board: &str, cursor: u32, carry: Option<&str>, v: &Value, now: i64) -> Result<Page> {
    static STATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(alabama|alaska|arizona|arkansas|california|colorado|connecticut|delaware|florida|georgia|hawaii|idaho|illinois|indiana|iowa|kansas|kentucky|louisiana|maine|maryland|massachusetts|michigan|minnesota|mississippi|missouri|montana|nebraska|nevada|new hampshire|new jersey|new mexico|new york|north carolina|north dakota|ohio|oklahoma|oregon|pennsylvania|rhode island|south carolina|south dakota|tennessee|texas|utah|vermont|virginia|wisconsin|wyoming)\b").unwrap()
    });
    let total = num(&v["total"])?;
    let rows = array(&v["jobPostings"])?;
    let plan = if cursor > 0 {
        Plan::from(carry)?
    } else if total < 2000 {
        Plan {
            total,
            families: vec![],
        }
    } else {
        let group = items(&v["facets"])
            .iter()
            .find(|g| g["facetParameter"] == "jobFamilyGroup")
            .context("Board at 2,000 limit without job families")?;
        let mut families = vec![];
        let mut actual = 0u32;
        for f in array(&group["values"])? {
            let n = num(&f["count"])?;
            ensure!(
                (1..2000).contains(&n),
                "Workday family outside search limit"
            );
            actual = actual.checked_add(n).context("Invalid family counts")?;
            families.push((req(f, "id")?, n));
        }
        ensure!(
            !families.is_empty() && actual <= 5_000_000,
            "Invalid Workday plan"
        );
        Plan {
            total: actual,
            families,
        }
    };
    let prefix = workday_prefix(board)?;
    let mut jobs = vec![];
    for row in rows {
        ensure!(row.is_object(), "Invalid Workday result");
        if text(&row["title"]).is_empty() && text(&row["externalPath"]).is_empty() {
            continue;
        }
        let path = req(row, "externalPath")?;
        ensure!(WORKDAY_PATH.is_match(&path), "Invalid Workday path");
        let mut j = listing(
            path.rsplit('/').next().unwrap().into(),
            req(row, "title")?,
            format!("{prefix}{path}"),
        );
        let place = text(&row["locationsText"]);
        let kind = text(&row["remoteType"]).to_lowercase();
        j.arrangement = if kind.contains("remote") {
            Arrangement::Remote
        } else if kind.contains("hybrid") {
            Arrangement::Hybrid
        } else if kind.replace('-', "").contains("onsite") {
            Arrangement::Onsite
        } else {
            arrangement("", &place)
        };
        if STATE.is_match(&place) {
            j.us = Some(true);
        }
        j.detail.locations = unique([place]);
        j.posted = workday_date(&text(&row["postedOn"]), now);
        j.detail.employment = text(&row["timeType"]);
        jobs.push(j);
    }
    let next = if plan.families.is_empty() {
        (rows.len() == 20 && cursor + 20 < plan.total).then_some(cursor + 20)
    } else if cursor == 0 {
        Some(1)
    } else {
        let (i, _, offset, count) = plan.family(cursor)?;
        if rows.len() == 20 && offset + 20 < count {
            Some(cursor + 20)
        } else {
            (i + 1 < plan.families.len()).then_some(cursor - offset + count)
        }
    };
    Ok(Page {
        jobs,
        next,
        total: Some(plan.total),
        carry: if cursor == 0 {
            Some(serde_json::to_string(&plan)?)
        } else {
            None
        },
    })
}

type Listed = (String, Vec<String>, Vec<String>);

fn rippling_list(carry: Option<&str>) -> Result<Vec<Listed>> {
    Ok(serde_json::from_str(
        carry.context("Rippling needs its first page")?,
    )?)
}

pub fn rippling_url(board: &str, cursor: u32, carry: Option<&str>) -> Result<String> {
    let base = format!("https://ats.rippling.com/api/v2/board/{}/jobs", slug(board));
    if cursor == 0 {
        return Ok(format!(
            "{base}?groupJobsByLocation=true&pageSize=1000&page=0"
        ));
    }
    let list = rippling_list(carry)?;
    let entry = list
        .get((cursor - 1) as usize)
        .context("Invalid detail cursor")?;
    Ok(format!(
        "https://ats.rippling.com/{}/jobs/{}",
        slug(board),
        slug(&entry.0)
    ))
}

/// The old JSON details endpoint disappeared. The same jobPost fields are
/// still present in the public listing document. Never store the full page.
pub fn rippling_document(cursor: u32, carry: Option<&str>, body: &str) -> Result<Page> {
    let script = body
        .split_once(r#"id="__NEXT_DATA__""#)
        .and_then(|(_, tail)| tail.split_once('>'))
        .and_then(|(_, tail)| tail.split_once("</script>"))
        .context("Missing Rippling job data")?
        .0;
    let next: Value = serde_json::from_str(script)?;
    let job = next
        .pointer("/props/pageProps/apiData/jobPost")
        .filter(|j| j.is_object())
        .context("Missing public job post")?;
    rippling(cursor, carry, job)
}

pub fn rippling(cursor: u32, carry: Option<&str>, v: &Value) -> Result<Page> {
    if cursor == 0 {
        ensure!(
            num(&v["totalPages"])? <= 1,
            "Rippling exceeded the 1,000 listing limit"
        );
        let mut list: Vec<Listed> = vec![];
        let mut seen = HashSet::new();
        for row in array(&v["items"])? {
            let key = req(row, "id")?;
            ensure!(seen.insert(key.clone()), "Duplicate Rippling ID");
            let codes =
                |field: &str| unique(items(&row["locations"]).iter().map(|p| text(&p[field])));
            list.push((key, codes("countryCode"), codes("workplaceType")));
        }
        let total = num(&v["totalItems"])?;
        ensure!(list.len() == total as usize, "Incomplete Rippling list");
        return Ok(Page {
            jobs: vec![],
            next: (total > 0).then_some(1),
            total: Some(total),
            carry: Some(serde_json::to_string(&list)?),
        });
    }
    let list = rippling_list(carry)?;
    let (id, countries, kinds) = list
        .get(cursor as usize - 1)
        .context("Missing Rippling listing")?;
    let mut jobs = vec![];
    if !v.is_null() {
        ensure!(req(v, "uuid")? == *id, "Rippling detail ID mismatch");
        let mut j = listing(
            id.clone(),
            req(v, "name")?,
            req(v, "url")?.trim_end_matches('/').to_string(),
        );
        j.posted = date(&v["createdOn"]);
        j.detail.locations = unique(items(&v["workLocations"]).iter().map(text));
        j.us = us(countries.iter().cloned(), &j.detail.locations);
        j.arrangement = if kinds.iter().any(|k| k == "REMOTE") {
            Arrangement::Remote
        } else if kinds.iter().any(|k| k == "HYBRID") {
            Arrangement::Hybrid
        } else if !kinds.is_empty() && kinds.iter().all(|k| k == "ON_SITE") {
            Arrangement::Onsite
        } else {
            Arrangement::Unknown
        };
        j.detail.description = combine([
            html(&v["description"]["role"]),
            html(&v["description"]["company"]),
        ]);
        j.detail.department = or(text(&v["department"]["base_department"]), || {
            text(&v["department"]["name"])
        });
        j.detail.employment = text(&v["employmentType"]["id"]);
        for r in items(&v["payRangeDetails"]) {
            let period = match raw(&r["frequency"]) {
                "YEAR" => "year",
                "MONTH" => "month",
                "WEEK" => "week",
                "HOUR" => "hour",
                _ => continue,
            };
            if let Some(s) = salary(
                raw(&r["currency"]),
                r["rangeStart"].as_f64(),
                r["rangeEnd"].as_f64(),
                period,
                raw(&r["location"]),
            ) {
                j.detail.salary.push(s);
            }
        }
        jobs.push(j);
    }
    Ok(Page {
        jobs,
        next: ((cursor as usize) < list.len()).then_some(cursor + 1),
        total: Some(list.len() as u32),
        carry: None,
    })
}

pub fn meta_start(body: &str) -> Result<Page> {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""LSD",\[\],\{"token":"([A-Za-z0-9_-]{8,64})""#).unwrap());
    let token = TOKEN.captures(body).context("Missing careers page data")?;
    Ok(Page {
        carry: Some(token[1].to_owned()),
        next: Some(1),
        ..Page::default()
    })
}

pub fn meta(v: &Value) -> Result<Page> {
    ensure!(v.get("errors").is_none(), "Meta returned a query error");
    let data = &v["data"]["job_search_with_featured_jobs_v2"];
    let all = array(&data["all_jobs"])?;
    let mut seen = HashSet::new();
    let mut jobs = vec![];
    for (i, row) in all.iter().chain(items(&data["featured_jobs"])).enumerate() {
        let key = req(row, "id")?;
        ensure!(key.bytes().all(|c| c.is_ascii_digit()), "Invalid Meta ID");
        if !seen.insert(key.clone()) && i >= all.len() {
            continue;
        }
        let mut j = listing(
            key.clone(),
            req(row, "title")?,
            format!("https://www.metacareers.com/profile/job_details/{key}/"),
        );
        j.detail.locations = unique(items(&row["locations"]).iter().map(text));
        j.arrangement = arrangement("", &j.detail.locations.join(" "));
        j.detail.department = text(&row["teams"][0]);
        j.detail.team = text(&row["sub_teams"][0]);
        j.internship = items(&row["teams"])
            .iter()
            .any(|t| raw(t).to_lowercase().contains("internship"));
        jobs.push(j);
    }
    Ok(Page {
        jobs,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workday_detail_requires_the_matching_board_and_listing() {
        let board = "test.wd1.myworkdayjobs.com/test/external";
        let link = "https://test.wd1.myworkdayjobs.com/external/job/Chicago/Engineer_R3";
        assert_eq!(
            workday_detail_url(board, "Engineer_R3", link).unwrap(),
            "https://test.wd1.myworkdayjobs.com/wday/cxs/test/external/job/Chicago/Engineer_R3"
        );
        assert!(
            workday_detail_url(
                board,
                "Engineer_R3",
                "https://example.org/job/Chicago/Engineer_R3"
            )
            .is_err()
        );
        assert!(workday_detail_url(board, "Engineer_R2", link).is_err());
        let result = json!({"jobPostingInfo":{"externalUrl":link,"jobDescription":"<p>Distributed systems</p>"}});
        assert_eq!(
            workday_detail("Engineer_R3", &result).unwrap(),
            "Distributed systems"
        );
        assert!(workday_detail("Engineer_R2", &result).is_err());
    }
}
