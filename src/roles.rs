//! Deterministic title classification, compatible with j1's v2 labels.
use regex::Regex;
use std::sync::LazyLock;

pub const ROLES: [&str; 16] = [
    "Software Engineer",
    "Backend Software Engineer",
    "Frontend Software Engineer",
    "Full Stack Software Engineer",
    "Infrastructure Software Engineer",
    "Distributed Systems Software Engineer",
    "Platform Engineer",
    "Site Reliability Engineer",
    "Machine Learning Engineer",
    "AI Engineer",
    "Data Engineer",
    "Mobile Software Engineer",
    "Security Engineer",
    "Developer Tools Engineer",
    "Forward Deployed Engineer",
    "Member of Technical Staff",
];

pub const DEFAULT: [usize; 11] = [0, 1, 2, 3, 11, 4, 5, 6, 9, 14, 15];

macro_rules! re {
    ($pattern:literal) => {{
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
        &*PATTERN
    }};
}

fn frontend_design(s: &str) -> bool {
    re!(r"^((senior|staff|principal|lead|junior|associate|founding|product|ux|ui|web|frontend)( ?/ ?| ))*design engineer\b").is_match(s)
}

fn specific(s: &str) -> Option<usize> {
    let role = if re!(r"\b(forward deployed|fde|deployed engineer)\b").is_match(s) {
        14
    } else if re!(r"\b(member of technical staff|mts)\b").is_match(s) {
        15
    } else if re!(r"\bdistributed systems\b").is_match(s) {
        5
    } else if re!(r"\b(developer (tools|productivity|experience|platform)|devtools|devx)\b")
        .is_match(s)
    {
        13
    } else if re!(r"\bsecur|\b(detection (and|&) response|iam)\b").is_match(s) {
        12
    } else if re!(r"\b(site reliability|sre|reliability engineer|production engineering)\b")
        .is_match(s)
    {
        7
    } else if re!(r"\bfullstack\b").is_match(s) {
        3
    } else if re!(r"\bbackend\b").is_match(s) {
        1
    } else if re!(r"\b(frontend|web engineer|ui engineer)\b").is_match(s) || frontend_design(s) {
        2
    } else if re!(r"\b(ios|android|mobile)\b").is_match(s) {
        11
    } else if re!(r"\b(data|analytics)\b")
        .is_match(&re!(r"\bdata cent(er|re)s?\b").replace_all(s, ""))
    {
        10
    } else if re!(
        r"\b(machine learning|ml|mlops|research engineer|rl|reinforcement learning|inference)\b"
    )
    .is_match(s)
    {
        8
    } else if re!(r"\b(ai|agents?|agentic|llms?)\b").is_match(s) {
        9
    } else if re!(r"\b(infrastructure|infra|storage|gpu|hpc|cloud|kernel|compute)\b").is_match(s) {
        4
    } else if re!(r"\b(platform|devops)\b").is_match(s) {
        6
    } else {
        return None;
    };
    Some(role)
}

pub fn classify(title: &str) -> Option<&'static str> {
    let lower = title.to_lowercase();
    let text = re!(r"[‐-―]").replace_all(&lower, "-");
    let text = re!(r"\bfull[\s-]?stack\b").replace_all(&text, "fullstack");
    let text = re!(r"\bback[\s-]?end\b").replace_all(&text, "backend");
    let text = re!(r"\bfront[\s-]?end\b").replace_all(&text, "frontend");
    let text = re!(r"\bsr\.?\s").replace_all(&text, "senior ");
    let text = re!(r"\s+").replace_all(&text, " ");
    let text = text.trim();
    if re!(r"\b(managers?|director|head of|vp|rvp|chief|recruiter|leader)\b|.\blead\b")
        .is_match(text)
    {
        return None;
    }
    let end = re!(r"[,;:(]|\s-|-\s|\.\s")
        .find(text)
        .map_or(text.len(), |m| m.start());
    let head = text[..end].trim();
    if !re!(r"\b(engineers?|developer|programmer|swe|sre|fde|member of technical staff|mts|intern|internship)\b").is_match(head)
        || re!(r"\b(mechanical|mechatronics?|electrical|electronics|rf|radio frequency|hardware|avionics|aocs|ait|thermal|structur\w*|optical|optomechanical|manufacturing|industrial|quality|composite|ewis|harness|satellite|guidance|safety|broadcast|test|validation|verification|sales|solutions|customer|support|field|value|partner|legal|gtm|applications engineer|documentation|education|developer relations|developer advocate|devrel|mission delivery|it|network|grc|operations|salesforce|architect|integrations engineer)\b").is_match(head)
        || re!(r"^((senior|staff|lead|principal) )?(systems?|production) engineer$").is_match(head)
        || (re!(r"\b(rtl|physical design|ic|asic|soc|silicon|analog|mixed[- ]signal|photonics?|package design|pcb|fpga|dft|mask|layout|aerostructures|propulsion|softgoods)\b").is_match(head)
            && !re!(r"\bsoftware\b").is_match(head)) {
        return None;
    }
    let generic = re!(r"\bsoftware\b.*\b(engineer|engineering|developer)\b|\b(swe|developer|programmer|(product|growth|founding|embedded( linux| software)?) engineer)\b").is_match(head);
    if !generic && re!(r"\bdesign engineer\b").is_match(head) && !frontend_design(head) {
        return None;
    }
    if let Some(index) = specific(head) {
        return Some(ROLES[index]);
    }
    generic.then(|| ROLES[specific(&text[head.len()..]).unwrap_or(0)])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_catalog_labels() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/titles.json")).unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert!(cases.len() >= 1600);
        let errors: Vec<_> = cases
            .iter()
            .filter_map(|c| {
                let title = c["title"].as_str().unwrap();
                let expected = c["role"].as_str();
                let actual = classify(title);
                (actual != expected).then_some((title, expected, actual))
            })
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
    }
}
