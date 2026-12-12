//! Weight posting sections consistently in ranking and feedback.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    General,
    Work,
    Required,
    Preferred,
    Company,
    Other,
}

pub(super) fn begins(s: &str, choices: &[&str]) -> bool {
    choices.iter().any(|p| s.starts_with(p))
}

impl Section {
    pub(super) fn strength(&mut self, s: &str) -> f64 {
        if begins(
            s,
            &[
                " requirements ",
                " minimum qualifications ",
                " required qualifications ",
                " required skills ",
                " required proficiency ",
                " basic qualifications ",
                " what you bring ",
                " what you have ",
                " what we need ",
                " what we re looking for ",
                " who you are ",
                " qualifications ",
                " must have ",
            ],
        ) || s == " required "
        {
            *self = Self::Required;
        } else if begins(
            s,
            &[
                " preferred ",
                " desired qualifications ",
                " nice to have ",
                " nice to haves ",
                " bonus points ",
                " extra credit ",
            ],
        ) {
            *self = Self::Preferred;
        } else if begins(
            s,
            &[
                " responsibilities ",
                " key responsibilities ",
                " the role ",
                " about the role ",
                " about this role ",
                " what you ll do ",
                " what you will do ",
                " what you ll work on ",
                " your impact ",
                " how you ll ",
                " the opportunity ",
            ],
        ) {
            *self = Self::Work;
        } else if begins(
            s,
            &[
                " benefits ",
                " perks ",
                " compensation and benefits ",
                " total rewards ",
                " our culture ",
                " salary range ",
                " what we offer ",
                " equal opportunity ",
                " our benefits ",
            ],
        ) {
            *self = Self::Other;
        } else if begins(
            s,
            &[
                " about us ",
                " who we are ",
                " about the company ",
                " our mission ",
            ],
        ) {
            *self = Self::Company;
        }
        if begins(
            s,
            &[
                " you will ",
                " you ll ",
                " in this role ",
                " as a ",
                " as an ",
                " in this position ",
                " we are looking for ",
                " we re looking for ",
            ],
        ) {
            *self = Self::Work;
        }
        if *self == Self::Other
            || s.contains(" equal opportunity employer ")
            || s.contains(" during the application process ")
            || s.contains(" recruitment fraud ")
        {
            return 0.;
        }
        if *self == Self::Preferred
            || s.contains(" is a plus ")
            || s.contains(" is preferred ")
            || s.contains(" a nice to have ")
            || s.contains(" would be a bonus ")
        {
            return 0.25;
        }
        match self {
            Self::Required => 1.,
            Self::Work => 0.95,
            Self::Company => 0.2,
            _ if begins(
                s,
                &[
                    " experience with ",
                    " experience building ",
                    " proficiency ",
                    " proven experience ",
                    " build ",
                    " design ",
                    " develop ",
                    " maintain ",
                    " own ",
                ],
            ) =>
            {
                0.95
            }
            _ => 0.75,
        }
    }
}

/// Don't teach the feedback model that perks are job responsibilities.
pub(crate) fn feedback_words(body: &str) -> String {
    let mut section = Section::General;
    let mut out = String::new();
    for line in body.split(['\n', '•']).filter(|s| !s.is_empty()) {
        let s = crate::retrieval::work_words(line);
        if section.strength(&s) >= 0.7 {
            out.push_str(&s);
        }
    }
    out
}
