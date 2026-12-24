use attn_livedoc::{Op, Splice, diff, transform_both};
use serde::Deserialize;

const CORPUS: &str = include_str!("../../../internal/livedoc/testdata/transform-vectors.json");

#[derive(Deserialize)]
struct Corpus {
    transforms: Vec<Transformed>,
    diffs: Vec<Diffed>,
}

#[derive(Deserialize)]
struct Transformed {
    a: Op,
    b: Op,
    a_after_b: Op,
    b_after_a: Op,
}

#[derive(Deserialize)]
struct Diffed {
    a: String,
    b: String,
    splices: Option<Vec<Splice>>,
}

fn corpus() -> Corpus {
    serde_json::from_str(CORPUS).expect("the corpus parses")
}

#[test]
fn diff_answers_as_the_daemon_for_every_case_in_the_corpus() {
    let cases = corpus().diffs;
    let differ: Vec<String> = cases
        .iter()
        .filter(|c| diff(&c.a, &c.b) != c.splices.clone().unwrap_or_default())
        .map(|c| format!("{:?} to {:?}: {:?}", c.a, c.b, diff(&c.a, &c.b)))
        .collect();
    assert!(
        differ.is_empty(),
        "{} of {} diffs differ, the first: {:.600}",
        differ.len(),
        cases.len(),
        differ[0]
    );
}

#[test]
fn transform_answers_as_the_daemon_for_every_case_in_the_corpus() {
    for (i, t) in corpus().transforms.iter().enumerate() {
        assert_eq!(t.a.transform(&t.b), t.a_after_b, "transform {i}: a after b");
        assert_eq!(t.b.transform(&t.a), t.b_after_a, "transform {i}: b after a");
        let both = transform_both(&t.a.splices, &t.b.splices, t.a.client < t.b.client);
        assert_eq!(
            both,
            (t.a_after_b.splices.clone(), t.b_after_a.splices.clone()),
            "transform {i}: both at once"
        );
    }
}
