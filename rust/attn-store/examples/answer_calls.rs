//! Answers the made-up calls of `internal/enginecompare` on a folder's databases, one line of JSON for each:
//! answer_calls <folder> <requests> <answers>, with the statements of an empty mirror.db in MIRROR_STATEMENTS.
#![allow(clippy::disallowed_methods)]

#[path = "../tests/play/mod.rs"]
mod play;

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Asked {
    op: String,
    args: Vec<Value>,
}

#[tokio::main]
async fn main() {
    let given: Vec<String> = std::env::args().skip(1).collect();
    let [folder, requests, answers] = &given[..] else {
        panic!("answer_calls <folder> <requests> <answers>");
    };
    let mirror = std::env::var("MIRROR_STATEMENTS").expect("MIRROR_STATEMENTS");
    let mirror: Vec<String> = serde_json::from_str(&mirror).expect("MIRROR_STATEMENTS is a list");
    let mut world = play::World::open(Path::new(folder), &mirror);
    let mut out = BufWriter::new(File::create(answers).unwrap());
    for line in BufReader::new(File::open(requests).unwrap()).lines() {
        let asked: Asked = serde_json::from_str(&line.unwrap()).unwrap();
        let (answer, heard) = world.play(&asked.op, &asked.args).await;
        let heard = (!heard.is_empty()).then_some(heard);
        writeln!(out, "{}", json!({"answer": answer, "heard": heard})).unwrap();
    }
    world.close().await;
    out.flush().unwrap();
}
