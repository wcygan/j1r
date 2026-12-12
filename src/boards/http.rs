use super::{pages, parse, single, text::slug, walk};
use crate::{
    catalog::BY_ID,
    publish::{Failure, Fetch},
    store::Claim,
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    StatusCode,
    blocking::{Client, RequestBuilder},
    header,
};
use serde_json::json;
use std::{
    io::Read,
    time::{Duration, SystemTime},
};

const MAX_BYTES: u64 = 96 * 1024 * 1024;

#[derive(Clone)]
pub struct Reader {
    client: Client,
    microsoft: Client,
}

fn client(cookies: bool) -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!(
            "j1r/",
            env!("CARGO_PKG_VERSION"),
            " (local job board reader)"
        ))
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(5))
        .cookie_store(cookies)
        .build()?)
}

impl Reader {
    pub fn new() -> Result<Self> {
        Ok(Self {
            client: client(false)?,
            microsoft: client(true)?,
        })
    }

    fn request(&self, c: &Claim) -> Result<RequestBuilder> {
        let (ats, board) = c.parts();
        let cursor = c.cursor;
        let carry = c.carry.as_deref();
        let slug = slug(board);
        let http = &self.client;
        let req = match ats {
            "ashby" => http.get(format!(
                "https://api.ashbyhq.com/posting-api/job-board/{slug}?includeCompensation=true"
            )),
            "greenhouse" => {
                let feed = super::text::slug(single::greenhouse_feed(board));
                http.get(format!(
                    "https://boards-api.greenhouse.io/v1/boards/{feed}/jobs?content=true&pay_transparency=true"
                ))
            }
            "lever" => http.get(format!("https://api.lever.co/v0/postings/{slug}?mode=json")),
            "workable" => http.get(format!(
                "https://apply.workable.com/api/v1/widget/accounts/{slug}?details=true"
            )),
            "gem" => http.post("https://jobs.gem.com/api/public/graphql")
                .json(&json!({"query":single::GEM_QUERY,"variables":{"boardId":board}})),
            "amazon" => http.get(format!(
                "https://www.amazon.jobs/en/search.json?category%5B%5D={slug}&result_limit=100&offset={cursor}&sort=recent"
            )),
            "google" => http.get(format!("{}?sort_by=date&page={}",pages::GOOGLE,cursor+1))
                .header(header::ACCEPT,"text/html"),
            "jibe" => http.get(format!("https://{board}/api/jobs?limit=100&page={}",cursor+1)),
            "smartrecruiters" => http.get(format!(
                "https://api.smartrecruiters.com/v1/companies/{slug}/postings?limit=100&offset={cursor}&destination=PUBLIC"
            )),
            "workday" => {
                let (url, body) = walk::workday_request(board,cursor,carry)?;
                http.post(url).json(&body)
            }
            "rippling" => http.get(walk::rippling_url(board,cursor,carry)?),
            "eightfold" => {
                let (site,domain) = board.trim_start_matches("v2:").split_once('/')
                    .context("Invalid Eightfold site")?;
                if board.starts_with("v2:") {
                    http.get(format!(
                        "https://{site}/api/apply/v2/jobs?domain={domain}&profile=&location=&query=&start={cursor}&sort_by=old"
                    ))
                } else {
                    http.get(format!(
                        "https://{site}/api/pcsx/search?domain={domain}&query=&location=&start={cursor}"
                    ))
                }
            }
            "microsoft" => self.microsoft.get(format!(
                "https://apply.careers.microsoft.com/api/pcsx/search?domain={slug}&query=&location=&start={cursor}&sort_by=timestamp"
            )),
            "meta" if cursor == 0 => http.get("https://www.metacareers.com/jobsearch/")
                .header(header::ACCEPT,"text/html"),
            "meta" => {
                let token = carry.context("Missing Meta page context")?;
                let name = "CareersJobSearchResultsV2DataQuery";
                let variables = json!({"isLoggedIn":false,"viewasUserID":null,"search_input":{
                    "q":null,"divisions":[],"offices":[],"roles":[],"leadership_levels":[],
                    "saved_jobs":[],"saved_searches":[],"sub_teams":[],"teams":[],"is_leadership":false,
                    "is_remote_only":false,"sort_by_new":false,"page":1,"results_per_page":null
                }}).to_string();
                http.post("https://www.metacareers.com/api/graphql/")
                    .header("x-fb-lsd", token)
                    .header("x-fb-friendly-name", name)
                    .form(&[
                        ("av","0"),("__user","0"),("__a","1"),("lsd",token),
                        ("fb_api_caller_class","RelayModern"),("fb_api_req_friendly_name",name),
                        ("variables",&variables),("server_timestamps","true"),("doc_id","27129360303422352")
                    ])
            }
            _ => bail!("No collector for {ats}"),
        };
        Ok(req)
    }

    pub fn fetch(&self, c: &Claim) -> Fetch {
        self.read_page(c).unwrap_or_else(Fetch::Failed)
    }

    fn read_page(&self, c: &Claim) -> Result<Fetch, Failure> {
        let mut request = self.request(c).map_err(|e| Failure::new(e.to_string()))?;
        let careers = BY_ID.get(c.id.as_str()).and_then(|s| s.careers.as_deref());
        if let Some(tag) = c
            .etag
            .as_deref()
            .filter(|_| c.cursor == 0 && careers.is_none())
        {
            request = request.header(header::IF_NONE_MATCH, tag);
        }
        let result = read(request);
        let (body, etag) = match result {
            Err(err) if c.parts().0 == "rippling" && c.cursor > 0 && err.status == Some(404) => {
                ("null".into(), None)
            }
            Err(err) if c.id == "ashby:cursor" && err.status == Some(404) => {
                if let Some(base) = careers
                    && let Some((index, _)) = read(self.client.get(base))?
                    && single::cursor_reports_empty(&index)
                {
                    return Ok(Fetch::Read {
                        page: crate::model::Page {
                            total: Some(0),
                            ..Default::default()
                        },
                        etag: None,
                    });
                }
                return Err(err);
            }
            Err(err) => return Err(err),
            Ok(None) => return Ok(Fetch::Unchanged),
            Ok(Some(pair)) => pair,
        };
        let mut page = parse(c, &body).map_err(|e| {
            Failure::new(format!(
                "Could not parse {} page {}: {e:#}",
                c.parts().0,
                c.cursor
            ))
        })?;
        if let Some(base) = careers {
            let index = read(self.client.get(base))?
                .ok_or_else(|| Failure::new("Unexpected empty careers index"))?;
            single::careers(&mut page, base, &index.0);
        }
        Ok(Fetch::Read {
            page,
            etag: if careers.is_some() { None } else { etag },
        })
    }

    pub fn description(
        &self,
        provider: &str,
        board: &str,
        key: &str,
        posting: &str,
    ) -> Result<String, Failure> {
        let url = match provider {
            "smartrecruiters" => format!(
                "https://api.smartrecruiters.com/v1/companies/{}/postings/{}",
                slug(board),
                slug(key)
            ),
            "workday" => walk::workday_detail_url(board, key, posting)
                .map_err(|e| Failure::new(e.to_string()))?,
            _ => return Err(Failure::new("No detail endpoint for this board")),
        };
        let (body, _) =
            read(self.client.get(url))?.ok_or_else(|| Failure::new("Unexpected empty detail"))?;
        let parse_detail = || -> Result<String> {
            let v: serde_json::Value = serde_json::from_str(&body)?;
            let description = if provider == "workday" {
                walk::workday_detail(key, &v)?
            } else {
                ensure!(v["id"] == key, "Unexpected description ID");
                pages::smart_detail(&v)?
            };
            ensure!(!description.is_empty(), "Empty description");
            Ok(description)
        };
        parse_detail().map_err(|e| Failure::new(format!("Invalid job details: {e}")))
    }
}

fn read(req: RequestBuilder) -> Result<Option<(String, Option<String>)>, Failure> {
    let response = req.send().map_err(|e| {
        Failure::new(if e.is_timeout() {
            "Request timed out".to_string()
        } else {
            format!("Network error: {:#}", e.without_url())
        })
    })?;
    if response.status() == StatusCode::NOT_MODIFIED {
        return Ok(None);
    }
    if !response.status().is_success() {
        let retry_after = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|s| s.to_str().ok())
            .map(|s| retry_delay(s, SystemTime::now()))
            .unwrap_or(0);
        return Err(Failure {
            message: format!("HTTP {}", response.status()),
            status: Some(response.status().as_u16()),
            retry_after,
        });
    }
    let tag = response
        .headers()
        .get(header::ETAG)
        .and_then(|s| s.to_str().ok())
        .map(str::to_owned);
    let mut bytes = Vec::new();
    response
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Failure::new(format!("Could not read response: {e}")))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Failure::new("Response exceeds 96 MiB"));
    }
    let data = String::from_utf8(bytes).map_err(|_| Failure::new("Response was not UTF-8"))?;
    Ok(Some((data, tag)))
}

fn retry_delay(s: &str, now: SystemTime) -> i64 {
    if let Ok(seconds) = s.trim().parse::<u64>() {
        return seconds.saturating_mul(1000).min(i64::MAX as u64) as i64;
    }
    httpdate::parse_http_date(s)
        .ok()
        .and_then(|t| t.duration_since(now).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_dates_and_seconds() {
        let now = SystemTime::UNIX_EPOCH;
        assert_eq!(retry_delay("45", now), 45000);
        assert_eq!(retry_delay("Thu, 01 Jan 1970 00:01:00 GMT", now), 60000);
        assert_eq!(retry_delay("-1", now), 0);
    }
}
