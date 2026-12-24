use std::fmt;

use serde::{Deserialize, Serialize};

use super::manifest::{MANIFEST_NAME, Refusal, codes};

/// Keeps a module's folder from running. The file is a path in the folder; the file and the line are empty when unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    pub file: String,
    pub line: i64,
    pub text: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.file.as_str(), self.line) {
            ("", _) => to.write_str(&self.text),
            (file, 0) => write!(to, "{file}: {}", self.text),
            (file, line) => write!(to, "{file}:{line}: {}", self.text),
        }
    }
}

pub(crate) fn refused_for(
    code: &'static str,
    reason: &str,
    separator: &str,
    problems: Vec<Problem>,
) -> Refusal {
    let lines: Vec<String> = problems.iter().map(Problem::to_string).collect();
    Refusal {
        code,
        message: format!("{reason}{}", lines.join(separator)),
        problems,
    }
}

pub(crate) fn bad_manifest(problems: Vec<Problem>) -> Refusal {
    refused_for(codes::BAD_MANIFEST, "", "; ", problems)
}

pub(crate) fn in_manifest(texts: Vec<String>) -> Vec<Problem> {
    let problem = |text| Problem {
        file: MANIFEST_NAME.into(),
        line: 0,
        text,
    };
    texts.into_iter().map(problem).collect()
}

/// What an error says is wrong with a folder: each problem of a refusal that lists them, or the error itself.
pub(crate) fn problems_of(err: &super::manifest::Error) -> Vec<Problem> {
    match err {
        super::manifest::Error::Refused(refusal) if !refusal.problems.is_empty() => {
            refusal.problems.clone()
        }
        other => vec![Problem {
            text: other.to_string(),
            ..Problem::default()
        }],
    }
}
