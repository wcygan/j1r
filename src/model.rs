use crate::{DAY, HOUR, MINUTE, SECOND};
use serde::{Deserialize, Serialize};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arrangement {
    Remote,
    Hybrid,
    Onsite,
    #[default]
    Unknown,
}

impl Arrangement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Remote => "remote",
            Self::Hybrid => "hybrid",
            Self::Onsite => "onsite",
            Self::Unknown => "unknown",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Remote => "Remote",
            Self::Hybrid => "Hybrid",
            Self::Onsite => "On-site",
            Self::Unknown => "Unspecified",
        }
    }
    pub fn from_str_or_unknown(s: &str) -> Self {
        match s {
            "remote" => Self::Remote,
            "hybrid" => Self::Hybrid,
            "onsite" => Self::Onsite,
            _ => Self::Unknown,
        }
    }
}

/// Only normalized data is hashed. An employer's response order and noisy
/// counters are deliberately excluded from revision identity.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Posting {
    pub key: String,
    pub title: String,
    pub posted: Option<i64>,
    pub arrangement: Arrangement,
    pub us: Option<bool>,
    pub internship: bool,
    pub detail: Detail,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Detail {
    pub url: String,
    pub locations: Vec<String>,
    pub department: String,
    pub team: String,
    pub employment: String,
    pub description: String,
    pub salary: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Page {
    pub jobs: Vec<Posting>,
    pub next: Option<u32>,
    pub total: Option<u32>,
    pub carry: Option<String>,
}

pub const MAX_AGE: i64 = 365 * DAY;
pub const CLOSED_AGE: i64 = 120 * DAY;
pub const STALE: i64 = 7 * DAY;
pub const LEASE: i64 = 100 * SECOND;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    New,
    Listed { missed: bool },
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    Present { changed: bool },
    Missing { paged: bool },
    Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    None,
    Insert,
    Revise,
    Reopen { revised: bool },
    Miss,
    Close,
    ClearMiss,
}

pub fn observe(state: Listing, event: Observation) -> Write {
    use Listing::*;
    use Observation::*;
    match (state, event) {
        (_, Incomplete) | (Closed | New, Missing { .. }) => Write::None,
        (Listed { missed: false }, Missing { paged: true }) => Write::Miss,
        (Listed { .. }, Missing { .. }) => Write::Close,
        (New, Present { .. }) => Write::Insert,
        (Closed, Present { changed }) => Write::Reopen { revised: changed },
        (Listed { .. }, Present { changed: true }) => Write::Revise,
        (Listed { missed: true }, Present { changed: false }) => Write::ClearMiss,
        (Listed { missed: false }, Present { changed: false }) => Write::None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    Paused,
    Waiting { due: i64 },
    Reading { attempt: i64, until: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Request,
    Claim(i64),
    Finish { attempt: i64, due: i64 },
    Disable,
    Enable,
}

impl Scan {
    /// A late completion cannot take over an expired, replaced or paused read.
    pub fn transition(self, event: Event, now: i64) -> Self {
        use Event::*;
        use Scan::*;
        match (self, event) {
            (_, Disable) => Paused,
            (Paused, Enable) | (Waiting { .. }, Request) => Waiting { due: now },
            (Paused, _) | (_, Enable) | (Reading { .. }, Request) => self,
            (Waiting { due }, Claim(attempt)) if due <= now => Reading {
                attempt,
                until: now + LEASE,
            },
            (Reading { until, .. }, Claim(attempt)) if until <= now => Reading {
                attempt,
                until: now + LEASE,
            },
            (
                Reading { attempt, until },
                Finish {
                    attempt: owner,
                    due,
                },
            ) if until > now && owner == attempt => Waiting { due },
            (_, Claim(_) | Finish { .. }) => self,
        }
    }
}

/// Quiet multi-page walks cost many requests. Back off to 2/4/6 hours;
/// every other successful read returns to its next hour slot.
pub fn next_due(start: i64, now: i64, slot: i64, quiet: u32) -> i64 {
    let hours = (1_i64 << quiet.min(3)).min(6);
    let aligned = start - (start - slot).rem_euclid(HOUR);
    (aligned + hours * HOUR).max(now)
}

pub fn backoff(failures: u32, short_rate_limit: bool, retry_after: i64) -> i64 {
    let initial = if short_rate_limit {
        45 * SECOND
    } else {
        5 * MINUTE
    };
    (initial * (1 << failures.min(7)))
        .min(HOUR)
        .max(retry_after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_transition_table() {
        use Listing::*;
        use Observation::*;
        use Write::*;
        let events = [
            Present { changed: false },
            Present { changed: true },
            Missing { paged: false },
            Missing { paged: true },
            Incomplete,
        ];
        for (state, expected) in [
            (New, [Insert, Insert, None, None, None]),
            (Listed { missed: false }, [None, Revise, Close, Miss, None]),
            (
                Listed { missed: true },
                [ClearMiss, Revise, Close, Close, None],
            ),
            (
                Closed,
                [
                    Reopen { revised: false },
                    Reopen { revised: true },
                    None,
                    None,
                    None,
                ],
            ),
        ] {
            assert_eq!(events.map(|e| observe(state, e)), expected);
        }
    }

    #[test]
    fn scan_transition_table() {
        use Event::*;
        use Scan::*;
        let now = 1000;
        let ready = Waiting { due: now };
        let later = Waiting { due: 2000 };
        let live = Reading {
            attempt: 1,
            until: now + 1,
        };
        let expired = Reading {
            attempt: 1,
            until: now,
        };
        let new = Reading {
            attempt: 2,
            until: now + LEASE,
        };
        let actions = [
            Request,
            Claim(2),
            Finish {
                attempt: 1,
                due: 2000,
            },
            Finish {
                attempt: 2,
                due: 2000,
            },
            Disable,
            Enable,
        ];
        for (state, expected) in [
            (Paused, [Paused, Paused, Paused, Paused, Paused, ready]),
            (ready, [ready, new, ready, ready, Paused, ready]),
            (later, [ready, later, later, later, Paused, later]),
            (live, [live, live, later, live, Paused, live]),
            (expired, [expired, new, expired, expired, Paused, expired]),
        ] {
            assert_eq!(actions.map(|e| state.transition(e, now)), expected);
        }
    }

    #[test]
    fn cadence_is_bounded() {
        assert_eq!(next_due(12, 110, 100, 0), 110);
        assert_eq!(next_due(120, 150, 100, 0), HOUR + 100);
        assert_eq!(next_due(120, 150, 100, 8), 6 * HOUR + 100);
        assert_eq!(backoff(0, true, 0), 45 * SECOND);
        assert_eq!(backoff(10, false, 0), HOUR);
        assert_eq!(backoff(10, true, 3 * HOUR), 3 * HOUR);
    }
}
