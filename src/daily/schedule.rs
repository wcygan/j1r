//! Time and scheduling policy. A check is pure local work up to the single
//! commit, so a crash leaves the same check due. No external effect to replay.
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone};

pub fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

pub fn minute(s: &str) -> Result<u16> {
    let (h, m) = s
        .trim()
        .split_once(':')
        .context("Enter a local time like 08:30.")?;
    ensure!(
        (1..=2).contains(&h.len())
            && m.len() == 2
            && h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit()),
        "Enter a local time like 08:30."
    );
    let (h, m): (u16, u16) = (h.parse()?, m.parse()?);
    ensure!(h < 24 && m < 60, "Use a time from 00:00 to 23:59.");
    Ok(h * 60 + m)
}

/// Earliest occurrence on a repeated hour. For a skipped minute, advance
/// to the first valid wall time. Never dispatch a second run on a fold.
fn next_in<T: TimeZone>(tz: &T, after: i64, minute: u16) -> Result<i64> {
    let local = DateTime::from_timestamp_millis(after)
        .context("Invalid timestamp")?
        .with_timezone(tz);
    let time = NaiveTime::from_num_seconds_from_midnight_opt(u32::from(minute) * 60, 0)
        .context("Invalid daily time")?;
    let mut date = local.date_naive();
    for _ in 0..3 {
        let start = date.and_time(time);
        for offset in 0..1440 {
            let Some(candidate) = start.checked_add_signed(Duration::minutes(offset)) else {
                break;
            };
            if candidate.date() != date {
                break;
            }
            // Local may order ambiguous answers by UTC offset. Compare the
            // actual instants so the first wall-clock occurrence always wins.
            let stamp = match tz.from_local_datetime(&candidate) {
                chrono::LocalResult::None => continue,
                chrono::LocalResult::Single(t) => t.timestamp_millis(),
                chrono::LocalResult::Ambiguous(a, b) => {
                    a.timestamp_millis().min(b.timestamp_millis())
                }
            };
            if stamp > after {
                return Ok(stamp);
            }
            break;
        }
        date = date.succ_opt().context("Date out of range")?;
    }
    anyhow::bail!("Could not schedule that time in this time zone.")
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Schedule {
    Manual,
    Paused { minute: u16 },
    Active { minute: u16, since: i64 },
}
#[derive(Clone, Copy, Debug)]
pub enum Event {
    Pause,
    Resume,
    Check,
    Due,
}

impl Schedule {
    pub fn start(minute: Option<u16>, at: i64) -> Self {
        minute.map_or(Self::Manual, |minute| Self::Active { minute, since: at })
    }
    pub fn next(self) -> Result<Option<i64>> {
        match self {
            Self::Active { minute, since } => next_in(&Local, since, minute).map(Some),
            _ => Ok(None),
        }
    }
    pub fn transition(self, event: Event, at: i64) -> Result<Option<Self>> {
        use Schedule::*;
        Ok(match (self, event) {
            (Active { minute, .. }, Event::Pause) => Some(Paused { minute }),
            (Paused { minute }, Event::Resume) => Some(Active { minute, since: at }),
            (Active { minute, .. }, Event::Check | Event::Due)
                if self.next()?.is_some_and(|next| next <= at) =>
            {
                // Catching up at 07:59 on an 08:00 schedule must not
                // replace that shortlist with an empty one a minute later.
                let next = next_in(&Local, at, minute)?;
                let date = |ts| {
                    DateTime::from_timestamp_millis(ts)
                        .map(|stamp| stamp.with_timezone(&Local).date_naive())
                };
                let since = if date(next) == date(at) { next } else { at };
                Some(Active { minute, since })
            }
            (_, Event::Check) => Some(self),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    #[test]
    fn all_states_and_events_have_defined_results() {
        use Schedule::*;
        let live = Active {
            minute: 500,
            since: 0,
        };
        let paused = Paused { minute: 500 };
        let due = live.next().unwrap().unwrap();
        for (s, pause, resume) in [
            (Manual, None, None),
            (paused, None, Some(live)),
            (live, Some(paused), None),
        ] {
            assert_eq!(s.transition(Event::Pause, 0).unwrap(), pause);
            assert_eq!(s.transition(Event::Resume, 0).unwrap(), resume);
            assert_eq!(s.transition(Event::Check, due - 1).unwrap(), Some(s));
            assert_eq!(s.transition(Event::Due, due - 1).unwrap(), None);
            let advanced = Active {
                minute: 500,
                since: due,
            };
            assert_eq!(
                s.transition(Event::Due, due).unwrap(),
                (s == live).then_some(advanced)
            );
            assert_eq!(
                s.transition(Event::Check, due).unwrap(),
                Some(if s == live { advanced } else { s })
            );
        }
        let late = due + 4 * crate::DAY;
        let caught_up = live.transition(Event::Due, late).unwrap().unwrap();
        assert!(caught_up.next().unwrap().unwrap() > late);
        assert!(caught_up.transition(Event::Due, late).unwrap().is_none());
        assert_eq!(next_in(&Utc, 0, 0).unwrap(), crate::DAY);
    }
    #[test]
    fn times_are_local_minutes() {
        for m in 0..1440 {
            assert_eq!(minute(&clock(m)).unwrap(), m);
        }
        for bad in ["2400", "00:60", "24:00", "7:-1", "7:0", "10:00 pm", "+1:20"] {
            assert!(minute(bad).is_err());
        }
    }
}
