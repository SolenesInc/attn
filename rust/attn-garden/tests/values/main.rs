#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod crew;
mod events;
mod layouts;
mod seeds;

use std::collections::BTreeMap;
use std::fmt::Display;

use attn_rt::golang::quote;
use serde::de::DeserializeOwned;

type Answers = BTreeMap<String, String>;

struct Go {
    values: BTreeMap<String, Answers>,
}

impl Go {
    fn read(package: &str) -> Go {
        let values = include_str!("../../testdata/values.json");
        let mut values: BTreeMap<String, Answers> = serde_json::from_str(values).unwrap();
        values.retain(|name, _| name.starts_with(package));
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
            (!same(&got, &want)).then(|| {
                let (got, want) = first_difference(&got, &want);
                format!("{}\n  here: {got}\n  Go:   {want}", cut(&question, 3000))
            })
        });
        let wrong: Vec<String> = wrong.collect();
        assert!(
            wrong.is_empty(),
            "{name}: {} of {asked} differ:\n{}",
            wrong.len(),
            wrong[..wrong.len().min(5)].join("\n")
        );
    }

    fn all_asked(self) {
        let left: Vec<_> = self.values.keys().collect();
        assert!(left.is_empty(), "nothing here answers {left:?}");
    }
}

fn cut(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}

fn first_difference<'a>(got: &'a str, want: &'a str) -> (&'a str, &'a str) {
    let lines = got.lines().zip(want.lines());
    let (got, want) = lines
        .into_iter()
        .find(|(got, want)| got != want)
        .unwrap_or((got, want));
    (cut(got, 2500), cut(want, 2500))
}

/// Go writes a list that holds nothing as null, and Rust as [].
fn but_for_null_lists(here: &str, go: &str) -> bool {
    here == go || here == go.replace("\":null", "\":[]")
}

fn read<T: DeserializeOwned>(question: &str) -> T {
    serde_json::from_str(question).unwrap_or_else(|err| panic!("{question}: {err}"))
}

fn two(question: &str) -> (&str, &str) {
    question.split_once('|').unwrap()
}

fn told<T: Display>(answer: Result<T, impl Display>) -> String {
    match answer {
        Ok(answer) => answer.to_string(),
        Err(err) => format!("error: {err}"),
    }
}

/// Go's %v of a list.
fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| item.to_string()).collect();
    format!("[{}]", items.join(" "))
}

/// Go's %q of a list.
fn quoted<T: AsRef<str>>(items: impl IntoIterator<Item = T>) -> String {
    list(items.into_iter().map(|item| quote(item.as_ref())))
}

fn counting(prefix: &'static str) -> impl FnMut() -> String {
    let mut made = 0;
    move || {
        made += 1;
        format!("{prefix}{made}")
    }
}
