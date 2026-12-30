//! The answers recorded in internal/prreadiness/testdata.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::time::SystemTime;

use attn_git::prreadiness::{
    Cursor, Mode, Observation, advance, parse_mode, parse_own_comments, preserve_feedback_cursor,
    validate_config,
};
use attn_rt::golang::{json, parse_rfc3339};
use serde::Deserialize;
use serde_json::value::RawValue;

const CORPUS: &str = include_str!("../../../internal/prreadiness/testdata/corpus.jsonl");

#[derive(Deserialize)]
struct Look {
    observation: Observation,
    viewer_authored: bool,
    of_viewer: Vec<String>,
    now: String,
    transition: Box<RawValue>,
}

#[derive(Deserialize)]
struct Watch {
    mode: String,
    reviewer: String,
    own_comments: String,
    looks: Vec<Look>,
    preserved: Box<RawValue>,
}

#[derive(Deserialize)]
struct Parse {
    parse_mode: String,
    parse_own_comments: String,
    validate: String,
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    value: String,
    parse: Option<Parse>,
    watch: Option<Watch>,
}

#[test]
fn each_look_gives_what_go_gives() {
    for (number, line) in CORPUS.lines().enumerate() {
        let line: Line = serde_json::from_str(line).unwrap();
        if let Some(parse) = line.parse {
            let value = &line.value[..];
            let mode = parse_mode(value).map(|mode| mode.as_str().to_string());
            assert_eq!(mode.unwrap_or_else(|err| err.to_string()), parse.parse_mode);
            let own = parse_own_comments(value).map(|own| own.as_str().to_string());
            assert_eq!(
                own.unwrap_or_else(|err| err.to_string()),
                parse.parse_own_comments
            );
            let valid = validate_config(&Mode::stored(value), " x ").map(|()| "ok".to_string());
            assert_eq!(valid.unwrap_or_else(|err| err.to_string()), parse.validate);
        }
        if let Some(watch) = line.watch {
            follow(number + 1, watch);
        }
    }
}

fn follow(line: usize, watch: Watch) {
    let mode = Mode::stored(&watch.mode);
    let own_comments = parse_own_comments(&watch.own_comments).unwrap();
    let mut cursor = Cursor::default();
    for (at, look) in watch.looks.into_iter().enumerate() {
        let mut observation = look.observation;
        observation.viewer_authored = look.viewer_authored;
        let of_viewer = |id: &String| look.of_viewer.contains(id);
        for item in &mut observation.feedback {
            item.by_viewer = of_viewer(&item.id);
        }
        for thread in &mut observation.threads {
            thread.by_viewer = of_viewer(&thread.id);
        }
        let now: SystemTime = parse_rfc3339(&look.now).unwrap();
        let next = advance(
            &cursor,
            &observation,
            &mode,
            &watch.reviewer,
            own_comments,
            now,
        );
        let gave = json(&next).unwrap();
        assert_eq!(gave, look.transition.get(), "line {line}, look {at}");
        cursor = serde_json::from_str(&json(&next.cursor).unwrap()).unwrap();
        assert_eq!(
            cursor, next.cursor,
            "line {line}, look {at}: a stored cursor"
        );
    }
    let preserved = json(&preserve_feedback_cursor(&cursor)).unwrap();
    assert_eq!(preserved, watch.preserved.get(), "line {line}");
}
