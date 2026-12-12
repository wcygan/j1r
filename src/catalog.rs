use anyhow::{Result, ensure};
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Debug, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub careers: Option<String>,
    pub logo: Option<(usize, usize)>,
}

impl Source {
    pub fn parts(&self) -> (&str, &str) {
        self.id.split_once(':').expect("built-in provider:board")
    }
}

#[derive(Debug, Deserialize)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub group: String,
    pub description: String,
    pub members: Vec<String>,
}

#[derive(Deserialize)]
pub struct Catalog {
    pub sources: Vec<Source>,
    pub collections: Vec<Collection>,
}

pub static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog.json")).expect("built-in catalog")
});

pub static BY_ID: LazyLock<HashMap<&'static str, &'static Source>> =
    LazyLock::new(|| CATALOG.sources.iter().map(|s| (s.id.as_str(), s)).collect());

pub fn display_name(ats: &str) -> &str {
    match ats {
        "ashby" => "Ashby",
        "greenhouse" => "Greenhouse",
        "lever" => "Lever",
        "workable" => "Workable",
        "gem" => "Gem",
        "amazon" => "Amazon",
        "google" => "Google",
        "meta" => "Meta",
        "workday" => "Workday",
        "eightfold" => "Eightfold",
        "jibe" => "Jibe",
        "rippling" => "Rippling",
        "microsoft" => "Microsoft",
        "smartrecruiters" => "SmartRecruiters",
        other => other,
    }
}

pub const ADDABLE: [&str; 7] = [
    "ashby",
    "greenhouse",
    "lever",
    "workable",
    "gem",
    "smartrecruiters",
    "rippling",
];

pub fn validate_custom(id: &str, name: &str) -> Result<()> {
    let (ats, board) = id.split_once(':').unwrap_or_default();
    ensure!(
        ADDABLE.contains(&ats),
        "Use provider:board with one of {}",
        ADDABLE.join(", ")
    );
    ensure!(
        !board.is_empty()
            && board.len() <= 120
            && board.chars().any(|c| c.is_ascii_alphanumeric())
            && board
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "Enter a board slug, for example linear"
    );
    ensure!(
        !name.trim().is_empty() && name.len() <= 160 && !name.chars().any(char::is_control),
        "Enter a company name"
    );
    Ok(())
}

#[cfg(feature = "desktop")]
pub fn logo(id: &str) -> Option<&'static [u8]> {
    let (start, len) = BY_ID.get(id)?.logo?;
    include_bytes!("../assets/logos.bin").get(start..start + len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_members_resolve() {
        assert_eq!(BY_ID.len(), CATALOG.sources.len());
        assert_eq!(BY_ID.len(), 1162);
        assert_eq!(CATALOG.collections.len(), 49);
        for c in &CATALOG.collections {
            assert!(!c.members.is_empty());
            for m in &c.members {
                assert!(BY_ID.contains_key(m.as_str()), "{m}");
            }
        }
        for s in &CATALOG.sources {
            assert_ne!(display_name(s.parts().0), s.parts().0);
            #[cfg(feature = "desktop")]
            if s.logo.is_some() {
                assert!(logo(&s.id).unwrap().starts_with(b"\x89PNG"));
            }
        }
        assert!(validate_custom("ashby:../private", "Example").is_err());
        assert!(validate_custom("workday:example.org", "Example").is_err());
        assert!(validate_custom("lever:open-company", "Example").is_ok());
    }
}
