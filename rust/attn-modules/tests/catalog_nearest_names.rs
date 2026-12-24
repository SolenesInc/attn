use attn_modules::catalog::nearest_names;
use serde::Deserialize;

#[derive(Deserialize)]
struct Corpus {
    names: Vec<String>,
    near: Vec<Near>,
}

#[derive(Deserialize)]
struct Near {
    query: String,
    want: Option<Vec<String>>,
}

#[test]
fn nearest_names_are_those_go_finds() {
    let corpus = include_str!("../../../internal/catalog/testdata/nearest_names.json");
    let corpus: Corpus = serde_json::from_str(corpus).unwrap();
    assert!(!corpus.near.is_empty());
    for Near { query, want } in corpus.near {
        let near = nearest_names(&query, &corpus.names, 10);
        assert_eq!(near, want.unwrap_or_default(), "near {query:?}");
    }
}
