//! Quiz files: loading, validation and answer checking.
//!
//! A quiz is a JSON file in the quizzes directory; its id is the file stem.
//! Files are re-read whenever a game is created, so they can be edited
//! without restarting the server.

use serde::{Deserialize, Serialize};
use std::path::Path;

const DEFAULT_TIME_SECS: u32 = 20;
const DEFAULT_POINTS: u32 = 1000;

/// Default names for the ship parts, in build order. Must match the parts
/// drawn by `static/ship.js`.
pub const SHIP_PARTS: [&str; 10] = [
    "Keel Frame",
    "Hull Plating",
    "Cockpit",
    "Nose Cone",
    "Dorsal Fin",
    "Wings",
    "Main Engine",
    "Booster Pods",
    "Sensor Array",
    "Shield Generator",
];

// ---------- File format ----------

#[derive(Deserialize)]
struct QuizFile {
    title: String,
    #[serde(default)]
    description: String,
    /// Background image (file in the assets dir) for every question.
    background: Option<String>,
    lobby_background: Option<String>,
    finale_background: Option<String>,
    questions: Vec<QuestionFile>,
}

#[derive(Deserialize)]
struct QuestionFile {
    text: String,
    time: Option<u32>,
    points: Option<u32>,
    /// Optional label for the ship part this question builds.
    part: Option<String>,
    background: Option<String>,
    #[serde(flatten)]
    kind: KindFile,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum KindFile {
    Choice {
        options: Vec<String>,
        answer: usize,
    },
    Multi {
        options: Vec<String>,
        answers: Vec<usize>,
    },
    Truefalse {
        answer: bool,
    },
    Text {
        accept: Vec<String>,
    },
    Order {
        items: Vec<String>,
    },
}

// ---------- Validated model ----------

#[derive(Clone, Debug)]
pub struct Quiz {
    pub title: String,
    pub background: Option<String>,
    pub lobby_background: Option<String>,
    pub finale_background: Option<String>,
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug)]
pub struct Question {
    pub text: String,
    pub time_secs: u32,
    pub points: u32,
    pub part: Option<String>,
    pub background: Option<String>,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub enum Kind {
    /// Single choice, multi-select and true/false all share this shape.
    Choice {
        options: Vec<String>,
        correct: Vec<usize>,
        multi: bool,
        true_false: bool,
    },
    /// Typed answer, compared against the accepted spellings.
    Text { accept: Vec<String> },
    /// Put the items in order; the file lists them in the correct order.
    Order { items: Vec<String> },
}

impl Kind {
    pub fn type_name(&self) -> &'static str {
        match self {
            Kind::Choice {
                true_false: true, ..
            } => "truefalse",
            Kind::Choice { multi: true, .. } => "multi",
            Kind::Choice { .. } => "choice",
            Kind::Text { .. } => "text",
            Kind::Order { .. } => "order",
        }
    }
}

/// What a player submits. The meaning depends on the question kind:
/// choice/truefalse -> Index, multi/order -> List, text -> Text.
#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum AnswerValue {
    Index(usize),
    List(Vec<usize>),
    Text(String),
}

impl Question {
    /// `None` if the answer has the wrong shape for this question.
    pub fn check(&self, answer: &AnswerValue) -> Option<bool> {
        match (&self.kind, answer) {
            (
                Kind::Choice {
                    options,
                    correct,
                    multi: false,
                    ..
                },
                AnswerValue::Index(i),
            ) => (*i < options.len()).then(|| correct.contains(i)),
            (
                Kind::Choice {
                    options,
                    correct,
                    multi: true,
                    ..
                },
                AnswerValue::List(picked),
            ) => {
                if picked.is_empty() || picked.iter().any(|i| *i >= options.len()) {
                    return None;
                }
                let mut picked = picked.clone();
                picked.sort_unstable();
                picked.dedup();
                let mut correct = correct.clone();
                correct.sort_unstable();
                Some(picked == correct)
            }
            (Kind::Text { accept }, AnswerValue::Text(s)) => {
                let given = normalize(s);
                if given.is_empty() || s.chars().count() > 100 {
                    return None;
                }
                Some(accept.iter().any(|a| normalize(a) == given))
            }
            (Kind::Order { items }, AnswerValue::List(order)) => {
                let mut seen = order.clone();
                seen.sort_unstable();
                if seen != (0..items.len()).collect::<Vec<_>>() {
                    return None;
                }
                Some(order.iter().copied().eq(0..items.len()))
            }
            _ => None,
        }
    }

    /// Human-readable correct answer, for players' reveal screens.
    pub fn correct_answer_text(&self) -> String {
        match &self.kind {
            Kind::Choice {
                options, correct, ..
            } => correct
                .iter()
                .map(|&i| options[i].clone())
                .collect::<Vec<_>>()
                .join(" + "),
            Kind::Text { accept } => accept[0].clone(),
            Kind::Order { items } => items.join(" → "),
        }
    }
}

/// Lowercase, trim and collapse whitespace; ignore a trailing period.
pub fn normalize(s: &str) -> String {
    let s = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    s.strip_suffix('.').unwrap_or(&s).to_string()
}

// ---------- Ship part mapping ----------

/// Which ship parts question `i` (of `n`) builds. With fewer than 10
/// questions a question builds several parts; with more, several
/// questions share a part. Every question builds at least one part and
/// the last question always completes the ship.
pub fn parts_for_question(i: usize, n: usize) -> std::ops::Range<usize> {
    let p = SHIP_PARTS.len();
    let start = i * p / n;
    let end = ((i + 1) * p / n).max(start + 1).min(p);
    start.min(p - 1)..end
}

// ---------- Loading ----------

#[derive(Serialize)]
pub struct QuizListing {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub questions: Option<usize>,
    pub error: Option<String>,
}

pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn list(dir: &Path) -> Vec<QuizListing> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<QuizListing> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "json" {
                return None;
            }
            let id = path.file_stem()?.to_str()?.to_string();
            if !is_valid_id(&id) {
                return None;
            }
            Some(match load(dir, &id) {
                Ok(q) => QuizListing {
                    id,
                    title: Some(q.title),
                    description: Some(read_description(&path)),
                    questions: Some(q.questions.len()),
                    error: None,
                },
                Err(e) => QuizListing {
                    id,
                    title: None,
                    description: None,
                    questions: None,
                    error: Some(e),
                },
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

fn read_description(path: &Path) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<QuizFile>(&s).ok())
        .map(|q| q.description)
        .unwrap_or_default()
}

pub fn load(dir: &Path, id: &str) -> Result<Quiz, String> {
    if !is_valid_id(id) {
        return Err("invalid quiz id".into());
    }
    let path = dir.join(format!("{id}.json"));
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let file: QuizFile = serde_json::from_str(&raw).map_err(|e| format!("invalid JSON: {e}"))?;
    validate(file)
}

fn validate(file: QuizFile) -> Result<Quiz, String> {
    if file.title.trim().is_empty() {
        return Err("quiz needs a title".into());
    }
    if file.questions.is_empty() {
        return Err("quiz has no questions".into());
    }
    let questions = file
        .questions
        .into_iter()
        .enumerate()
        .map(|(i, q)| validate_question(q).map_err(|e| format!("question {}: {e}", i + 1)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Quiz {
        title: file.title,
        background: file.background,
        lobby_background: file.lobby_background,
        finale_background: file.finale_background,
        questions,
    })
}

fn validate_question(q: QuestionFile) -> Result<Question, String> {
    if q.text.trim().is_empty() {
        return Err("text is empty".into());
    }
    let time_secs = q.time.unwrap_or(DEFAULT_TIME_SECS);
    if !(5..=240).contains(&time_secs) {
        return Err("time must be between 5 and 240 seconds".into());
    }
    let points = q.points.unwrap_or(DEFAULT_POINTS);
    if points > 10_000 {
        return Err("points must be at most 10000".into());
    }
    let check_options = |options: &[String]| {
        if !(2..=4).contains(&options.len()) {
            return Err("needs 2 to 4 options".to_string());
        }
        if options.iter().any(|o| o.trim().is_empty()) {
            return Err("options must not be empty".to_string());
        }
        Ok(())
    };
    let kind = match q.kind {
        KindFile::Choice { options, answer } => {
            check_options(&options)?;
            if answer >= options.len() {
                return Err(format!(
                    "answer {answer} is out of range (options are numbered from 0)"
                ));
            }
            Kind::Choice {
                options,
                correct: vec![answer],
                multi: false,
                true_false: false,
            }
        }
        KindFile::Multi {
            options,
            mut answers,
        } => {
            check_options(&options)?;
            answers.sort_unstable();
            answers.dedup();
            if answers.is_empty() {
                return Err("needs at least one correct answer".into());
            }
            if answers.iter().any(|&a| a >= options.len()) {
                return Err("an answer is out of range (options are numbered from 0)".into());
            }
            Kind::Choice {
                options,
                correct: answers,
                multi: true,
                true_false: false,
            }
        }
        KindFile::Truefalse { answer } => Kind::Choice {
            options: vec!["True".into(), "False".into()],
            correct: vec![if answer { 0 } else { 1 }],
            multi: false,
            true_false: true,
        },
        KindFile::Text { accept } => {
            if accept.iter().all(|a| normalize(a).is_empty()) {
                return Err("needs at least one accepted answer".into());
            }
            Kind::Text {
                accept: accept
                    .into_iter()
                    .filter(|a| !normalize(a).is_empty())
                    .collect(),
            }
        }
        KindFile::Order { items } => {
            if !(2..=6).contains(&items.len()) {
                return Err("needs 2 to 6 items".into());
            }
            Kind::Order { items }
        }
    };
    Ok(Question {
        text: q.text,
        time_secs,
        points,
        part: q.part,
        background: q.background,
        kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_question_builds_a_part_and_ship_completes() {
        for n in 1..=40 {
            let mut covered = vec![false; SHIP_PARTS.len()];
            for i in 0..n {
                let r = parts_for_question(i, n);
                assert!(!r.is_empty(), "n={n} i={i}");
                r.for_each(|p| covered[p] = true);
            }
            assert!(covered.iter().all(|&c| c), "n={n}");
            assert_eq!(parts_for_question(n - 1, n).end, SHIP_PARTS.len());
        }
    }

    #[test]
    fn answer_checking() {
        let q = |kind| Question {
            text: "q".into(),
            time_secs: 20,
            points: 1000,
            part: None,
            background: None,
            kind,
        };
        let order = q(Kind::Order {
            items: vec!["a".into(), "b".into(), "c".into()],
        });
        assert_eq!(order.check(&AnswerValue::List(vec![0, 1, 2])), Some(true));
        assert_eq!(order.check(&AnswerValue::List(vec![1, 0, 2])), Some(false));
        assert_eq!(order.check(&AnswerValue::List(vec![0, 0, 2])), None);
        let text = q(Kind::Text {
            accept: vec!["Mars".into()],
        });
        assert_eq!(
            text.check(&AnswerValue::Text("  mars. ".into())),
            Some(true)
        );
        let multi = q(Kind::Choice {
            options: vec!["a".into(), "b".into(), "c".into()],
            correct: vec![0, 2],
            multi: true,
            true_false: false,
        });
        assert_eq!(multi.check(&AnswerValue::List(vec![2, 0])), Some(true));
        assert_eq!(multi.check(&AnswerValue::List(vec![0])), Some(false));
        assert_eq!(multi.check(&AnswerValue::Index(0)), None);
    }
}
