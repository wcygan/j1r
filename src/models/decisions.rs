//! Provider-independent closed questions. System One calls a boolean "noul".
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct Batch {
    pub state: Value,
    pub questions: BTreeMap<String, Question>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Question {
    Score {
        instructions: String,
        criteria: Vec<String>,
    },
    Choice {
        instructions: String,
        criteria: BTreeMap<String, String>,
    },
    #[serde(rename = "noul")]
    Bool {
        instructions: String,
        criteria: BTreeMap<bool, String>,
    },
}

pub type Answers = BTreeMap<String, Answer>;

#[derive(Deserialize, Serialize, Clone, PartialEq, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Answer {
    Score {
        score: f64,
        confidence: f64,
    },
    Choice {
        choice: String,
        probabilities: BTreeMap<String, f64>,
    },
    #[serde(rename = "noul")]
    Bool {
        noul: f64,
    },
}

impl Answer {
    /// A tie is not evidence, regardless of the reported label.
    pub fn winner(&self) -> Option<(&str, f64)> {
        let Self::Choice { probabilities, .. } = self else {
            return None;
        };
        let (id, &p) = probabilities.iter().max_by(|a, b| a.1.total_cmp(b.1))?;
        (p > 0. && !probabilities.iter().any(|(key, &x)| key != id && x == p)).then_some((id, p))
    }
}

impl Batch {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.state.is_object() && !self.questions.is_empty(),
            "Empty decision request"
        );
        for (id, q) in &self.questions {
            let n = match q {
                Question::Score { criteria, .. } => criteria.len(),
                Question::Choice { criteria, .. } => criteria.len(),
                Question::Bool { criteria, .. } => criteria.len(),
            };
            ensure!(!id.is_empty() && n >= 2, "Invalid decision request");
        }
        Ok(())
    }
    pub fn read(&self, value: Value) -> Result<Answers> {
        self.validate()?;
        let mut answers: Answers = serde_json::from_value(value)
            .map_err(|_| anyhow::anyhow!("Unreadable decision response"))?;
        let valid = |v: &f64| (0.0..=1.0).contains(v);
        ensure!(
            answers.len() == self.questions.len(),
            "Decision count mismatch"
        );
        for (id, q) in &self.questions {
            match (q, answers.get_mut(id)) {
                (Question::Score { criteria, .. }, Some(Answer::Score { score, confidence }))
                    if valid(confidence) && (0.0..=(criteria.len() - 1) as f64).contains(score) => {
                }
                (Question::Bool { .. }, Some(Answer::Bool { noul })) if valid(noul) => (),
                (
                    Question::Choice { criteria, .. },
                    Some(Answer::Choice {
                        probabilities,
                        choice,
                    }),
                ) => {
                    probabilities.retain(|k, _| criteria.contains_key(k));
                    ensure!(
                        !probabilities.is_empty() && probabilities.values().all(valid),
                        "Invalid choice probabilities"
                    );
                    *choice = probabilities
                        .iter()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .unwrap()
                        .0
                        .clone();
                }
                _ => bail!("Incomplete or out-of-range decision response"),
            }
        }
        Ok(answers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn validate_offered_choices_and_abstain_on_ties() {
        let b = Batch {
            state: json!({}),
            questions: [(
                "q".into(),
                Question::Choice {
                    instructions: "which".into(),
                    criteria: [("a".into(), "A".into()), ("b".into(), "B".into())].into(),
                },
            )]
            .into(),
        };
        let read = |p| b.read(json!({"q":{"type":"choice","choice":"b","probabilities":p}}));
        assert_eq!(
            read(json!({"a":0.9,"b":0.1,"trap":1})).unwrap()["q"].winner(),
            Some(("a", 0.9))
        );
        assert_eq!(read(json!({"a":0.5,"b":0.5})).unwrap()["q"].winner(), None);
        assert!(read(json!({"trap":1})).is_err());
        assert!(read(json!({"a":2})).is_err());
        assert!(b.read(json!({})).is_err());
    }
}
