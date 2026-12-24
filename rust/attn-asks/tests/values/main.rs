//! Go printed what these compare with: internal/rustvalues writes testdata/values.json.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod ask;
mod automation;
mod homemove;
mod reading;
mod review;

use std::collections::BTreeMap;
use std::fmt::Display;

use serde::de::DeserializeOwned;

const VALUES: &str = include_str!("../../testdata/values.json");

type Answers = BTreeMap<String, String>;

struct Go {
    values: BTreeMap<String, Answers>,
}

impl Go {
    fn read(package: &str) -> Go {
        let mut values: BTreeMap<String, Answers> = serde_json::from_str(VALUES).unwrap();
        values.retain(|name, _| name.split(' ').next() == Some(package));
        Go { values }
    }

    fn agrees(&mut self, name: &str, answer: impl Fn(&str) -> String) {
        self.agrees_by(name, answer, |here, go| here == go);
    }

    fn agrees_by(
        &mut self,
        name: &str,
        answer: impl Fn(&str) -> String,
        same: impl Fn(&str, &str) -> bool,
    ) {
        let questions = self.values.remove(name);
        let questions = questions.unwrap_or_else(|| panic!("Go prints no {name}"));
        let asked = questions.len();
        let wrong = questions.into_iter().filter_map(|(question, want)| {
            let got = answer(&question);
            let told = || format!("{question:?}\n  here: {got:?}\n  Go:   {want:?}");
            (!same(&got, &want)).then(told)
        });
        let wrong: Vec<String> = wrong.collect();
        assert!(
            wrong.is_empty(),
            "{name}: {} of {asked} differ:\n{}",
            wrong.len(),
            wrong[..wrong.len().min(12)].join("\n")
        );
    }

    fn all_asked(self) {
        let left: Vec<_> = self.values.keys().collect();
        assert!(left.is_empty(), "nothing here answers {left:?}");
    }
}

fn read<T: DeserializeOwned>(question: &str) -> T {
    serde_json::from_str(question).unwrap_or_else(|err| panic!("{question}: {err}"))
}

fn told<T: Display>(answer: Result<T, impl Display>) -> String {
    match answer {
        Ok(answer) => answer.to_string(),
        Err(err) => format!("error: {err}"),
    }
}
