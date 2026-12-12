use super::text::*;
use crate::model::{Arrangement, Page};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

pub fn amazon(cursor: u32, v: &Value) -> Result<Page> {
    ensure!(text(&v["error"]).is_empty(), "Amazon returned an error");
    let total = num(&v["hits"])?;
    ensure!(
        total < 10_000,
        "Category reaches Amazon's 10,000 result limit"
    );
    let rows = if total == 0 && v["jobs"].is_null() {
        &[][..]
    } else {
        array(&v["jobs"])?
    };
    let mut jobs = vec![];
    for row in rows {
        let path = req(row, "job_path")?;
        ensure!(
            path.starts_with('/') && !path.starts_with("//"),
            "Invalid Amazon job path"
        );
        let mut j = listing(
            req(row, "id_icims")?,
            req(row, "title")?,
            format!("https://www.amazon.jobs{path}"),
        );
        let places = items(&row["locations"])
            .iter()
            .filter_map(|p| serde_json::from_str::<Value>(raw(p)).ok())
            .collect::<Vec<_>>();
        j.detail.locations = unique(
            std::iter::once(text(&row["normalized_location"]))
                .chain(places.iter().map(|p| text(&p["normalizedLocation"]))),
        );
        if j.detail.locations.is_empty() {
            j.detail.locations = unique([text(&row["location"])]);
        }
        j.us = us(
            std::iter::once(text(&row["country_code"]))
                .chain(places.iter().map(|p| text(&p["normalizedCountryCode"]))),
            &j.detail.locations,
        );
        let types = places.iter().map(|p| raw(&p["type"])).collect::<Vec<_>>();
        j.arrangement = if types.contains(&"VIRTUAL") {
            Arrangement::Remote
        } else if types.contains(&"HYBRID") {
            Arrangement::Hybrid
        } else if !types.is_empty() && types.iter().all(|&t| t == "ONSITE") {
            Arrangement::Onsite
        } else {
            arrangement("", raw(&row["location"]))
        };
        j.posted = date(&row["posted_date"]);
        j.detail.department = text(&row["job_category"]);
        j.detail.employment = text(&row["job_schedule_type"]);
        j.detail.description = combine([
            html(&row["description"]),
            section("Basic qualifications", html(&row["basic_qualifications"])),
            section(
                "Preferred qualifications",
                html(&row["preferred_qualifications"]),
            ),
        ]);
        jobs.push(j);
    }
    Ok(Page {
        next: (!jobs.is_empty() && cursor + 100 < total).then_some(cursor + 100),
        jobs,
        total: Some(total),
        carry: None,
    })
}

pub fn jibe(board: &str, cursor: u32, v: &Value) -> Result<Page> {
    let total = num(&v["totalCount"])?;
    let mut jobs = vec![];
    for entry in array(&v["jobs"])? {
        let row = &entry["data"];
        let id = req(row, "req_id")?;
        let mut j = listing(
            id.clone(),
            req(row, "title")?,
            format!("https://{board}/jobs/{}", slug(&id)),
        );
        j.detail.locations = unique(raw(&row["full_location"]).split(';').map(squash));
        if j.detail.locations.is_empty() {
            j.detail.locations = unique([text(&row["location_name"])]);
        }
        j.arrangement = arrangement(
            "",
            &format!(
                "{} {}",
                raw(&row["location_name"]),
                raw(&row["full_location"])
            ),
        );
        j.us = us(
            std::iter::once(text(&row["country_code"])).chain(
                items(&row["additional_locations"])
                    .iter()
                    .map(|p| text(&p["country_code"])),
            ),
            &j.detail.locations,
        );
        j.detail.department = or(text(&row["department"]), || {
            text(&row["categories"][0]["name"])
        });
        j.detail.employment = text(&row["employment_type"]);
        j.detail.description = html(&row["description"]);
        j.posted = date(&row["posted_date"]);
        jobs.push(j);
    }
    Ok(Page {
        next: (!jobs.is_empty() && (cursor + 1) * 100 < total).then_some(cursor + 1),
        total: Some(total),
        jobs,
        carry: None,
    })
}

pub fn smart(board: &str, cursor: u32, v: &Value) -> Result<Page> {
    ensure!(num(&v["offset"])? == cursor, "Offset mismatch");
    let total = num(&v["totalFound"])?;
    let mut jobs = vec![];
    for row in array(&v["content"])? {
        let id = req(row, "id")?;
        let mut j = listing(
            id.clone(),
            req(row, "name")?,
            format!(
                "https://jobs.smartrecruiters.com/{}/{}",
                slug(board),
                slug(&id)
            ),
        );
        let l = &row["location"];
        let display = or(text(&l["fullLocation"]), || {
            unique([text(&l["city"]), text(&l["region"]), text(&l["country"])]).join(", ")
        });
        let mut parts: Vec<String> = vec![];
        for p in display.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if !parts.iter().any(|s| s.eq_ignore_ascii_case(p)) {
                parts.push(p.into());
            }
        }
        j.detail.locations = unique([parts.join(", ")]);
        j.us = us([text(&l["country"])], &j.detail.locations);
        j.arrangement = if l["hybrid"] == true {
            Arrangement::Hybrid
        } else if l["remote"] == true {
            Arrangement::Remote
        } else if l["remote"] == false && l["hybrid"] == false {
            Arrangement::Onsite
        } else {
            Arrangement::Unknown
        };
        j.posted = date(&row["releasedDate"]);
        j.detail.department = text(&row["department"]["label"]);
        j.detail.employment = text(&row["typeOfEmployment"]["label"]);
        j.internship = raw(&row["typeOfEmployment"]["id"]).eq_ignore_ascii_case("intern");
        jobs.push(j);
    }
    Ok(Page {
        next: (!jobs.is_empty() && cursor + 100 < total).then_some(cursor + 100),
        jobs,
        total: Some(total),
        carry: None,
    })
}

pub fn smart_detail(v: &Value) -> Result<String> {
    let sections = &v["jobAd"]["sections"];
    ensure!(sections.is_object(), "Missing job description sections");
    Ok(combine(
        [
            "jobDescription",
            "qualifications",
            "additionalInformation",
            "companyDescription",
        ]
        .map(|name| {
            let s = &sections[name];
            section(&text(&s["title"]), html(&s["text"]))
        }),
    ))
}

pub fn eightfold(board: &str, cursor: u32, v: &Value, microsoft: bool) -> Result<Page> {
    let v2 = board.starts_with("v2:");
    let site = if microsoft {
        "apply.careers.microsoft.com"
    } else {
        board
            .trim_start_matches("v2:")
            .split_once('/')
            .context("Invalid Eightfold board")?
            .0
    };
    let data = if v2 {
        v
    } else {
        ensure!(
            v["status"] == 200
                && text(&v["error"]["message"]).is_empty()
                && v["metadata"]["isFallback"] != true,
            "Provider returned an error or fallback page"
        );
        &v["data"]
    };
    let total = num(&data["count"])?;
    let rows = array(&data["positions"])?;
    ensure!(
        !rows.is_empty() || cursor >= total,
        "Prematurely empty result at {cursor}/{total}"
    );
    let mut jobs = vec![];
    let origin = url::Url::parse(&format!("https://{site}/"))?;
    for row in rows {
        let key = id(&row["id"])?;
        let default_path = format!("/careers/job/{key}");
        let path = text(
            &row[if v2 {
                "canonicalPositionUrl"
            } else {
                "positionUrl"
            }],
        );
        if microsoft {
            ensure!(path == default_path, "Unexpected Microsoft job path");
        }
        let url = origin.join(&or(path, || default_path))?;
        ensure!(url.host_str() == Some(site), "Off-site job link");
        let mut j = listing(key, req(row, "name")?, url.into());
        j.posted = seconds(&row[if v2 { "t_create" } else { "postedTs" }]);
        let standard = unique(items(&row["standardizedLocations"]).iter().map(text));
        let raw_places = unique(items(&row["locations"]).iter().map(text));
        j.detail.locations = if (microsoft && !standard.is_empty()) || raw_places.is_empty() {
            standard.clone()
        } else {
            raw_places
        };
        if j.detail.locations.is_empty() {
            j.detail.locations = unique([text(&row["location"])]);
        }
        let places = if standard.is_empty() {
            &j.detail.locations
        } else {
            &standard
        };
        let countries = places
            .iter()
            .map(|s| s.rsplit(',').next().unwrap().trim().to_string())
            .collect::<Vec<_>>();
        j.us = if countries.iter().any(|s| is_us(s)) {
            Some(true)
        } else if !countries.is_empty()
            && countries
                .iter()
                .all(|s| s.len() == 2 && s.chars().all(|c| c.is_ascii_uppercase()))
        {
            Some(false)
        } else {
            us([], places)
        };
        j.arrangement = arrangement(
            raw(&row[if v2 {
                "work_location_option"
            } else {
                "workLocationOption"
            }]),
            &j.detail.locations.join(" "),
        );
        // Microsoft supplied "onsite" even on positions advertised as remote.
        // Its listing feed reliably establishes only explicit remote or hybrid.
        if microsoft && j.arrangement == Arrangement::Onsite {
            j.arrangement = arrangement("", &j.detail.locations.join(" "));
        }
        j.detail.department = text(&row["department"]);
        j.detail.team = text(&row["business_unit"]);
        jobs.push(j);
    }
    let end = cursor + jobs.len() as u32;
    Ok(Page {
        jobs,
        next: (end < total).then_some(end),
        total: Some(total),
        carry: None,
    })
}

pub const GOOGLE: &str = "https://www.google.com/about/careers/applications/jobs/results/";
pub fn google(cursor: u32, body: &str) -> Result<Page> {
    let script = body
        .split_once("key: 'ds:1'")
        .and_then(|(_, s)| s.split_once("data:"))
        .context("Missing Google careers results")?
        .1;
    // Parse just the first JSON value. Ignore the script's non-JSON suffix.
    let v = serde_json::Deserializer::from_str(script)
        .into_iter::<Value>()
        .next()
        .context("Missing Google data")??;
    let total = num(&v[2])?;
    ensure!(
        v[3] == 20 && total <= 10000,
        "Google page size or count changed"
    );
    let rows = if total == 0 && v[0].is_null() {
        &[][..]
    } else {
        array(&v[0])?
    };
    let mut jobs = vec![];
    for row in rows {
        let id = text(&row[0]);
        ensure!(!id.is_empty(), "Missing Google ID");
        let mut j = listing(id.clone(), text(&row[1]), format!("{GOOGLE}{}", slug(&id)));
        let locations = array(&row[9])?;
        j.detail.locations = unique(locations.iter().map(|l| text(&l[0])));
        j.us = us(locations.iter().map(|l| text(&l[5])), &j.detail.locations);
        j.internship = row[20] == 5;
        j.posted = seconds(&row[12][0]);
        if row[16] == 1 {
            j.arrangement = Arrangement::Remote;
        }
        j.detail.description = combine([
            html(&row[10][1]),
            section("Responsibilities", html(&row[3][1])),
            html(&row[4][1]),
        ]);
        j.detail.department = text(&row[7]);
        jobs.push(j);
    }
    Ok(Page {
        next: (!jobs.is_empty() && (cursor + 1) * 20 < total).then_some(cursor + 1),
        jobs,
        total: Some(total),
        carry: None,
    })
}
