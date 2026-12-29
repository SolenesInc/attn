use std::time::Duration;

use attn_protocol::{GardenSearchMessage, GardenSearchResultMessage};
use attn_testworld::{App, Client, World};
use serde_json::{Value, json};

const PAGE: i64 = 2;

#[test]
fn reading_on_after_a_seed_misses_none_and_repeats_none_while_seeds_open_and_close() {
    for words in ["", "letter"] {
        let mut w = World::new(&[]);
        let (app, cli) = (w.app(), w.client());
        let mut letters: Vec<String> = (["one", "two", "three", "four", "five"].iter())
            .map(|name| closed_letter(&w, &cli, name))
            .collect();
        letters.sort();

        let first = page(&app, words, None);
        assert_eq!(first.total, 5, "{words:?}");
        let had = ids(&first);
        closed_letter(&w, &cli, "started meanwhile");
        let last = had.last().unwrap();
        let _: Value = cli.run("seed replant", json!({"seed": last}));

        let mut read = had.clone();
        while let next = ids(&page(&app, words, read.last()))
            && !next.is_empty()
        {
            read.extend(next);
        }
        read.sort();
        if !words.is_empty() {
            read.dedup();
            read.retain(|id| letters.contains(id));
        }
        assert_eq!(
            read, letters,
            "{words:?}: the seeds that were closed at the first page"
        );

        let mut again: Vec<String> = Vec::new();
        while let next = page(&app, words, again.last())
            && !next.hits.is_empty()
        {
            assert_eq!(next.total, 5, "{words:?}: total counts every page");
            again.extend(ids(&next));
        }
        let in_one = search(&app, words, None, 200);
        assert_eq!(again, ids(&in_one), "{words:?}: the pages are the list");
        assert!(!again.contains(last), "{words:?}: an open seed is not read");
    }
}

#[test]
fn reading_on_after_a_seed_that_the_garden_lacks_is_refused_by_its_id() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    closed_letter(&w, &cli, "one");
    let refused = app.request(
        &asked("", Some(&"s-nosuch".to_owned()), PAGE),
        "garden_search_result",
        |_: &GardenSearchResultMessage| true,
    );
    assert!(!refused.success);
    assert_eq!(refused.error.as_deref(), Some("no seed \"s-nosuch\""));
}

fn closed_letter(w: &World, cli: &Client, name: &str) -> String {
    let planted: Value = cli.run("seed plant", json!({"title": format!("Letter {name}")}));
    let id = planted["id"].as_str().unwrap().to_owned();
    let _: Value = cli.run("seed harvest", json!({"seed": id, "reason": "sent"}));
    w.advance(Duration::from_secs(1));
    id
}

fn asked(words: &str, after: Option<&String>, limit: i64) -> GardenSearchMessage {
    GardenSearchMessage {
        request_id: format!("{words}|{after:?}|{limit}"),
        terms: Some(words.split_whitespace().map(str::to_owned).collect()),
        is: Some(vec!["closed".into()]),
        after: after.cloned(),
        limit: Some(limit),
        ..GardenSearchMessage::new()
    }
}

fn search(app: &App, words: &str, after: Option<&String>, limit: i64) -> GardenSearchResultMessage {
    let command = asked(words, after, limit);
    let found = app.request(
        &command,
        "garden_search_result",
        |found: &GardenSearchResultMessage| found.request_id == command.request_id,
    );
    assert!(found.success, "{:?}", found.error);
    found
}

fn page(app: &App, words: &str, after: Option<&String>) -> GardenSearchResultMessage {
    search(app, words, after, PAGE)
}

fn ids(found: &GardenSearchResultMessage) -> Vec<String> {
    found.hits.iter().map(|hit| hit.seed.id.clone()).collect()
}
