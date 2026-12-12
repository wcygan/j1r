use crate::model::{Arrangement, Posting};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn text(v: &Value) -> String {
    squash(v.as_str().unwrap_or(""))
}
pub fn raw(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub fn req(v: &Value, key: &str) -> Result<String> {
    let s = text(&v[key]);
    ensure!(!s.is_empty(), "Missing or empty {key}");
    Ok(s)
}
pub fn num(v: &Value) -> Result<u32> {
    let n = v.as_u64().context("Expected a nonnegative count")?;
    ensure!(n <= 5_000_000, "Unreasonable board size");
    Ok(n as u32)
}
pub fn array(v: &Value) -> Result<&[Value]> {
    Ok(v.as_array().context("Expected a list of postings")?)
}
pub fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
pub fn id(v: &Value) -> Result<String> {
    let n = v.as_u64().context("Missing numeric posting ID")?;
    ensure!(n > 0, "Invalid posting ID");
    Ok(n.to_string())
}
pub fn slug(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
pub fn or(s: String, fallback: impl FnOnce() -> String) -> String {
    if s.is_empty() { fallback() } else { s }
}

pub fn unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out = vec![];
    for s in values {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}
pub fn date(v: &Value) -> Option<i64> {
    let s = text(v);
    if let Ok(dt) = DateTime::parse_from_rfc3339(&s)
        .or_else(|_| DateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S%.f%z"))
    {
        return Some(dt.timestamp_millis());
    }
    for format in ["%Y-%m-%d", "%B %e, %Y", "%b %e, %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(&s, format) {
            return Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
        }
    }
    None
}
pub fn seconds(v: &Value) -> Option<i64> {
    v.as_i64().filter(|s| *s > 0)?.checked_mul(1000)
}
pub fn is_us(country: &str) -> bool {
    matches!(
        country
            .trim()
            .to_ascii_lowercase()
            .replace('.', "")
            .as_str(),
        "us" | "usa" | "united states" | "united states of america"
    )
}

pub fn us_location(l: &str) -> bool {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(united states|usa|u\.s\.?|new york|nyc|san francisco|sf|bay area|seattle|boston|austin|los angeles|chicago|denver|washington,? d\.?c\.?)\b").unwrap()
    });
    static CODES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bUS\b|,\s*(A[KLRZ]|C[AOT]|D[CE]|FL|GA|HI|I[ADLN]|K[SY]|LA|M[ADEINOST]|N[CDEHJMVY]|O[HKR]|PA|RI|S[CD]|T[NX]|UT|V[AT]|W[AIVY])\b").unwrap()
    });
    WORDS.is_match(l) || CODES.is_match(l)
}

pub fn us(countries: impl IntoIterator<Item = String>, locations: &[String]) -> Option<bool> {
    let mut known = false;
    for country in countries {
        if is_us(&country) {
            return Some(true);
        }
        if !country.is_empty() {
            known = true;
        }
    }
    if known {
        return Some(false);
    }
    locations.iter().any(|l| us_location(l)).then_some(true)
}

pub fn arrangement(kind: &str, location: &str) -> Arrangement {
    static REMOTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(remote|remotely|virtual)\b").unwrap());
    static HYBRID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bhybrid\b").unwrap());
    match kind.to_ascii_lowercase().as_str() {
        "remote" | "remote_local" | "virtual" => Arrangement::Remote,
        "hybrid" => Arrangement::Hybrid,
        "onsite" | "on-site" | "in_office" | "on_site" => Arrangement::Onsite,
        _ if REMOTE.is_match(location) => Arrangement::Remote,
        _ if HYBRID.is_match(location) => Arrangement::Hybrid,
        _ => Arrangement::Unknown,
    }
}
pub fn listing(key: String, title: String, url: String) -> Posting {
    Posting {
        key,
        title,
        detail: crate::model::Detail {
            url,
            ..Default::default()
        },
        ..Default::default()
    }
}
pub fn complete(j: &mut Posting) {
    static INTERN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bintern(ship)?s?\b").unwrap());
    j.internship |= INTERN.is_match(&j.title) || INTERN.is_match(&j.detail.employment);
    if j.us.is_none() {
        j.us = us([], &j.detail.locations);
    }
    if j.arrangement == Arrangement::Unknown {
        j.arrangement = arrangement("", j.detail.locations.first().map_or("", String::as_str));
    }
}

fn lines(s: &str) -> String {
    let mut out = String::new();
    let mut paragraph = false;
    for line in s.lines() {
        let line = squash(line);
        if line.is_empty() {
            paragraph = true;
            continue;
        }
        if !out.is_empty() && !out.ends_with("•") {
            if paragraph {
                out.push('\n');
            }
            out.push('\n');
        }
        if out.ends_with("•") {
            out.push(' ');
        }
        out.push_str(&line);
        paragraph = false;
    }
    out
}

pub fn plain(v: &Value) -> String {
    lines(raw(v))
}

/// Store text with paragraph breaks, section headings and bullets. Nothing
/// from the remote document is executed or rendered as HTML.
pub fn html(v: &Value) -> String {
    html_str(raw(v))
}
pub fn html_str(s: &str) -> String {
    static HIDDEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<script\b[^>]*>.*?</script\s*>|<style\b[^>]*>.*?</style\s*>|<!--.*?-->")
            .unwrap()
    });
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?[a-z][a-z0-9]*)\b[^>]*>").unwrap());
    let decoded = html_escape::decode_html_entities(s);
    let clean = HIDDEN.replace_all(&decoded, "");
    let result = TAG.replace_all(&clean, |c: &regex::Captures<'_>| {
        match c[1].to_ascii_lowercase().as_str() {
            "br" | "/tr" => "\n",
            "li" => "\n• ",
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "\n\n## ",
            "/h1" | "/h2" | "/h3" | "/h4" | "/h5" | "/h6" | "/p" | "p" | "div" | "/div" | "ul"
            | "/ul" | "ol" | "/ol" | "/blockquote" => "\n\n",
            "/td" => " ",
            _ => "",
        }
    });
    lines(&html_escape::decode_html_entities(&result))
}
pub fn section(title: &str, body: String) -> String {
    if body.is_empty() || title.is_empty() {
        body
    } else {
        format!("## {title}\n\n{body}")
    }
}
pub fn combine(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn money(x: f64) -> String {
    let digits = format!("{:.0}", x);
    let mut s = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',');
        }
        s.push(c);
    }
    s
}

pub fn salary(
    currency: &str,
    min: Option<f64>,
    max: Option<f64>,
    interval: &str,
    label: &str,
) -> Option<String> {
    if currency.len() != 3
        || !currency.bytes().all(|c| c.is_ascii_uppercase())
        || interval.is_empty()
    {
        return None;
    }
    let valid = |x: &f64| x.is_finite() && *x > 0.;
    let range = match (min.filter(valid), max.filter(valid)) {
        (Some(a), Some(b)) if a < b => format!("{} – {}", money(a), money(b)),
        (Some(a), Some(b)) if a == b => money(a),
        (Some(a), None) => format!("from {}", money(a)),
        (None, Some(b)) => format!("up to {}", money(b)),
        _ => return None,
    };
    let label = if label.is_empty() {
        String::new()
    } else {
        format!(" · {label}")
    };
    Some(format!("{currency} {range} / {interval}{label}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readable_safe_text() {
        let source = "&lt;h2&gt;About &amp;amp; team&lt;/h2&gt;<style>drop</style><p>Hello, <b>world</b>.</p><ul><li>One</li><li>Two</li></ul><script>alert(1)</script>";
        assert_eq!(
            html_str(source),
            "## About & team\n\nHello, world.\n\n• One\n• Two"
        );
        assert_eq!(
            salary("USD", Some(100000.), Some(155000.), "year", ""),
            Some("USD 100,000 – 155,000 / year".into())
        );
        assert!(salary("USD", Some(200.), Some(100.), "hour", "").is_none());
    }
}
