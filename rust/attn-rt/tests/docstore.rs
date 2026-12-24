#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod world;

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::docstore::{
    self, Change, Collection, DocError, DocStore, DocumentsMemo, EXPECT_ABSENT, Filter, Options,
    Query, Schema, Sort, Write, Written,
};
use attn_rt::golang;
use serde_json::{Value, json};
use world::{World, soon, still_clock};

const SPACE: &str = "test/space";
const NOTES: &str = "notes";

struct Docs(Arc<DocStore>);

impl Docs {
    async fn open(world: &World, fields: &[(&str, &str)], text: &[&str]) -> Docs {
        let docs = Docs(Arc::new(DocStore::new(Options {
            db: world.open(),
            clock: still_clock(),
            logf: Arc::new(|_| {}),
            check: |_, _, _, _| Ok(()),
        })));
        docs.define(fields, text).await;
        docs
    }

    async fn define(&self, fields: &[(&str, &str)], text: &[&str]) -> bool {
        let schema = Schema::declare(SPACE, NOTES, fields, text).unwrap();
        self.0.define(schema).await.unwrap()
    }

    async fn notes(&self) -> Collection {
        self.0.collection(SPACE, NOTES).await.unwrap()
    }

    async fn put(&self, id: &str, body: Value) -> Written {
        self.0.commit(put(id, body)).await.unwrap()
    }

    async fn head(&self) -> i64 {
        self.0.read(SPACE, NOTES, "none").await.unwrap().as_of_seq
    }
}

fn put(id: &str, body: Value) -> Write {
    Write {
        namespace: SPACE.into(),
        collection: NOTES.into(),
        id: id.into(),
        change: Change::Put(body.to_string()),
        expected: None,
    }
}

type Revisions = BTreeMap<String, i64>;

async fn remembered(
    docs: &DocStore,
    memo: &DocumentsMemo<Revisions>,
    of: &Collection,
) -> Revisions {
    let read = || async {
        let all = docs.all(of).await?;
        Ok(all.into_iter().map(|doc| (doc.id, doc.rev)).collect())
    };
    let refresh = |mut kept: Revisions, written: Vec<String>| async {
        let found = docs.by_id(of, written).await?;
        kept.extend(found.into_values().map(|doc| (doc.id, doc.rev)));
        Ok(kept)
    };
    docs.remember(memo, of, read, refresh).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_memo_filled_while_a_write_commits_never_keeps_the_row_from_before_it() {
    let world = World::new();
    let docs = Docs::open(&world, &[], &[]).await;
    let of = docs.notes().await;
    let memo = Arc::new(DocumentsMemo::default());
    let over = Arc::new(AtomicBool::new(false));
    let filling: Vec<_> = (0..3)
        .map(|_| {
            let (docs, of) = (docs.0.clone(), of.clone());
            let (memo, over) = (memo.clone(), over.clone());
            tokio::spawn(async move {
                while !over.load(Relaxed) {
                    remembered(&docs, &memo, &of).await;
                }
            })
        })
        .collect();
    let mut stale = Vec::new();
    for _ in 0..500 {
        let written = docs.put("one", json!({})).await.rev;
        let kept = remembered(&docs.0, &memo, &of).await;
        let kept = kept.get("one").copied();
        if kept != Some(written) {
            stale.push((written, kept));
        }
    }
    over.store(true, Relaxed);
    for filler in filling {
        soon("a filler to end", filler).await.unwrap();
    }
    assert!(
        stale.is_empty(),
        "{} of 500 writes had returned when the memo still gave an older revision, the first (written, given): {:?}",
        stale.len(),
        stale[0]
    );
}

#[tokio::test]
async fn a_write_during_the_read_of_a_memo_is_in_what_it_returns() {
    let world = World::new();
    let docs = Docs::open(&world, &[], &[]).await;
    let of = docs.notes().await;
    let memo = DocumentsMemo::default();
    let read = || async {
        docs.put("during", json!({})).await;
        Ok(vec!["before".to_string()])
    };
    let refresh = |mut kept: Vec<String>, written: Vec<String>| async {
        kept.extend(written);
        Ok(kept)
    };
    let kept = docs.0.remember(&memo, &of, read, refresh).await.unwrap();
    assert_eq!(kept, ["before", "during"]);
}

#[tokio::test]
async fn writes_that_go_together_are_all_there_or_none_is() {
    let world = World::new();
    let docs = Docs::open(&world, &[], &[]).await;
    docs.put("taken", json!({"by": "first"})).await;
    let before = docs.head().await;
    let taken = Write {
        expected: Some(EXPECT_ABSENT),
        ..put("taken", json!({"by": "second"}))
    };
    let refused = docs
        .0
        .commit_all(vec![put("new", json!({})), taken], SystemTime::now())
        .await;
    assert!(matches!(refused, Err(DocError::Conflict(_))), "{refused:?}");
    let stored = docs.0.all(&docs.notes().await).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].body, r#"{"by":"first"}"#);
    assert_eq!(docs.head().await, before, "a refused write left an event");
}

#[tokio::test]
async fn a_fenced_store_takes_no_write_until_the_fence_is_lifted() {
    let world = World::new();
    let docs = Docs::open(&world, &[], &[]).await;
    docs.0.fence(true);
    let refused = docs.0.commit(put("one", json!({}))).await;
    assert_eq!(refused, Err(DocError::Fenced));
    let schema = Schema::declare(SPACE, "more", &[], &[]).unwrap();
    assert_eq!(docs.0.define(schema).await, Err(DocError::Fenced));
    let removed = docs.0.undefine(SPACE, NOTES).await;
    assert_eq!(removed, Err(DocError::Fenced));
    docs.0.fence(false);
    docs.put("one", json!({})).await;
}

#[tokio::test]
async fn a_filter_finds_a_number_with_as_many_digits_as_a_float_holds() {
    let world = World::new();
    let docs = Docs::open(&world, &[("n", "number")], &[]).await;
    for digits in [
        "0.1234567890123456",
        "51.24817837550540",
        "1.0000000000000002",
        "8.988465674311581e307",
    ] {
        let write = Write {
            change: Change::Put(format!(r#"{{"n":{digits}}}"#)),
            ..put("one", json!({}))
        };
        docs.0.commit(write).await.unwrap();
        let query = Query {
            namespace: SPACE.into(),
            collection: NOTES.into(),
            filters: vec![Filter {
                field: "n".into(),
                op: "eq".into(),
                value: serde_json::from_str(digits).unwrap(),
            }],
            ..Default::default()
        };
        assert_eq!(
            docs.0.query(query).await.unwrap().documents.len(),
            1,
            "{digits}"
        );
        assert_eq!(
            serde_json::from_str::<f64>(digits).unwrap(),
            digits.parse::<f64>().unwrap()
        );
    }
}

#[test]
fn a_body_go_cannot_decode_is_refused() {
    let nested = |depth: usize| format!(r#"{{"a":{}{}}}"#, "[".repeat(depth), "]".repeat(depth));
    let refusal = |body: &str| docstore::validate_body(body).map_err(|err| err.to_string());
    for (body, why) in [
        (
            r#"{"a\"1e999":[1, -2e999]}"#,
            "json: cannot unmarshal number -2e999 into Go value of type float64",
        ),
        (&nested(10_000), "exceeded max depth"),
    ] {
        let why = format!("docstore: document body is not valid JSON: {why}");
        assert_eq!(refusal(body), Err(why));
    }
    for body in [
        r#"{"a\\":"1e999","b":1.7976931348623157e308}"#,
        &nested(9_999),
    ] {
        assert_eq!(refusal(body), Ok(()));
    }
}

#[tokio::test]
async fn a_search_hands_back_a_key_that_a_document_carries_as_a_number() {
    let world = World::new();
    let docs = Docs::open(&world, &[("key", "string")], &["title"]).await;
    docs.put("whole", json!({"key": 7, "title": "dashboard"}))
        .await;
    docs.put("part", json!({"key": 2.5, "title": "dashboard"}))
        .await;
    let words = docstore::words("dashboard");
    let found = docs.0.match_text(SPACE, NOTES, words, Some("key".into()));
    let mut keys: Vec<_> = found
        .await
        .unwrap()
        .into_iter()
        .map(|hit| hit.key)
        .collect();
    keys.sort();
    assert_eq!(keys, ["2.5", "7"]);
}

#[tokio::test]
async fn text_is_found_by_word_and_quoted_where_it_stands_also_after_a_new_declaration() {
    let world = World::new();
    let docs = Docs::open(&world, &[("key", "string")], &["title", "body"]).await;
    docs.put(
        "a",
        json!({"key": "k-a", "title": "Crème TestARefusedDashboard", "body": "the dashboard"}),
    )
    .await;
    docs.put("b", json!({"key": "k-b", "title": "Something else"}))
        .await;
    docs.put("gone", json!({"key": "k-c", "title": "dashboard"}))
        .await;
    docs.put("gone", json!({"key": "k-c", "title": "nothing"}))
        .await;
    for redeclared in [false, true] {
        if redeclared {
            let fields = [("key", "string"), ("size", "number")];
            assert!(docs.define(&fields, &["title", "body"]).await);
        }
        let words = docstore::words("dashboard");
        let found = docs
            .0
            .match_text(SPACE, NOTES, words.clone(), Some("key".into()))
            .await
            .unwrap();
        let found: Vec<_> = found
            .iter()
            .map(|hit| (&hit.id[..], &hit.key[..], &hit.carries[..]))
            .collect();
        assert_eq!(found, [("a", "k-a", &[vec![true], vec![true]][..])]);
        let quotes = docs
            .0
            .text_spans(SPACE, NOTES, vec!["a".into(), "b".into()], words)
            .await
            .unwrap();
        assert_eq!(quotes.len(), 1);
        let quoted = |field: usize| {
            let (start, end) = quotes["a"].spans[field][0];
            &quotes["a"].text[field][start..end]
        };
        assert_eq!(
            (quoted(0), quoted(1)),
            ("TestARefusedDashboard", "dashboard")
        );
    }
}

/// xorshift64, so a failure names the seed that repeats it.
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    fn one_of<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len() as u64) as usize]
    }
}

#[derive(Debug)]
struct Note {
    id: String,
    fields: BTreeMap<&'static str, Value>,
    at: SystemTime,
}

const FIELDS: [(&str, &str); 3] = [("name", "string"), ("size", "number"), ("done", "bool")];

fn sample(dice: &mut Dice, field: &str) -> Value {
    match field {
        "name" => dice
            .one_of(&[json!(""), json!("a"), json!("B"), json!("é"), json!("10")])
            .clone(),
        "size" => dice
            .one_of(&[json!(-1), json!(0), json!(0.5), json!(9), json!(10)])
            .clone(),
        "done" => json!(dice.below(2) == 1),
        _ => json!(golang::rfc3339(moment(dice))),
    }
}

fn moment(dice: &mut Dice) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000 + dice.below(3))
}

fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::String(a), Value::String(b)) => a.cmp(b),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        _ => a.as_f64().partial_cmp(&b.as_f64()).unwrap(),
    }
}

impl Note {
    fn value(&self, field: &str) -> Value {
        match self.fields.get(field) {
            Some(value) => value.clone(),
            None if field.ends_with("_at") => json!(golang::rfc3339(self.at)),
            None => Value::Null,
        }
    }

    fn passes(&self, filter: &Filter) -> bool {
        let value = self.value(&filter.field);
        let order = compare(&value, &filter.value);
        !value.is_null()
            && match &filter.op[..] {
                "eq" => order.is_eq(),
                "lt" => order.is_lt(),
                "lte" => order.is_le(),
                "gt" => order.is_gt(),
                _ => order.is_ge(),
            }
    }
}

fn answer_plainly(notes: &[Note], query: &Query) -> Vec<String> {
    let order = |a: &Note, b: &Note| match &query.sort {
        None => a.id.cmp(&b.id),
        Some(sort) => {
            let order = compare(&a.value(&sort.field), &b.value(&sort.field)).then(a.id.cmp(&b.id));
            if sort.desc { order.reverse() } else { order }
        }
    };
    let anchor = notes.iter().find(|note| note.id == query.after);
    let mut found: Vec<&Note> = notes
        .iter()
        .filter(|note| query.filters.iter().all(|filter| note.passes(filter)))
        .filter(|note| anchor.is_none_or(|anchor| order(note, anchor).is_gt()))
        .collect();
    found.sort_by(|a, b| order(a, b));
    found.truncate(query.limit as usize);
    found.into_iter().map(|note| note.id.clone()).collect()
}

#[tokio::test]
async fn every_query_answers_what_reading_all_the_documents_would() {
    let world = World::new();
    let docs = Docs::open(&world, &FIELDS, &[]).await;
    let fields = ["name", "size", "done", "created_at", "updated_at"];
    for seed in 1..=30 {
        let mut dice = Dice(seed);
        let mut notes = Vec::new();
        for n in 0..12 {
            let mut fields = BTreeMap::new();
            for (field, _) in FIELDS {
                match dice.below(5) {
                    0 => {}
                    1 => _ = fields.insert(field, Value::Null),
                    _ => _ = fields.insert(field, sample(&mut dice, field)),
                }
            }
            let (id, at) = (format!("n{n}"), moment(&mut dice));
            let write = put(&id, json!(fields));
            docs.0.commit_all(vec![write], at).await.unwrap();
            notes.push(Note { id, fields, at });
        }
        for _ in 0..60 {
            let filters = (0..dice.below(3))
                .map(|_| {
                    let field = *dice.one_of(&fields);
                    Filter {
                        field: field.into(),
                        op: dice.one_of(&["eq", "lt", "lte", "gt", "gte"]).to_string(),
                        value: sample(&mut dice, field),
                    }
                })
                .collect();
            let sort = (dice.below(4) > 0).then(|| Sort {
                field: dice.one_of(&fields).to_string(),
                desc: dice.below(2) == 1,
            });
            let query = Query {
                namespace: SPACE.into(),
                collection: NOTES.into(),
                filters,
                sort,
                limit: 1 + dice.below(12) as i64,
                after: match dice.below(2) {
                    0 => String::new(),
                    _ => dice.one_of(&notes).id.clone(),
                },
            };
            let read = docs.0.query(query.clone()).await.unwrap();
            let read: Vec<_> = read.documents.into_iter().map(|doc| doc.id).collect();
            assert_eq!(
                read,
                answer_plainly(&notes, &query),
                "seed {seed}: {query:?} over {notes:?}"
            );
        }
        for note in notes {
            let delete = Write {
                change: Change::Delete,
                ..put(&note.id, Value::Null)
            };
            docs.0.commit(delete).await.unwrap();
        }
    }
}

#[test]
fn an_identifier_gives_its_words_and_their_parts() {
    for (text, words) in [
        ("Callout disconnect", &["callout", "disconnect"][..]),
        (
            "TestARefusedDashboard",
            &["testarefuseddashboard", "test", "a", "refused", "dashboard"],
        ),
        ("HTTPServer", &["httpserver", "http", "server"]),
        ("branch_changed", &["branch", "changed"]),
        (
            "parse2HTTPServer42",
            &["parse2httpserver42", "parse2", "http", "server42"],
        ),
        (
            "ÉlanÜber café 東京42",
            &["élanüber", "élan", "über", "café", "東京42"],
        ),
        (
            "HTTP HTTPServer server server",
            &["http", "httpserver", "server"],
        ),
        (
            "snake_HTTPServer",
            &["snake", "httpserver", "http", "server"],
        ),
        ("word, words. 123", &["word", "words", "123"]),
        ("İstanbul", &["istanbul"]),
        ("___ + -", &[]),
    ] {
        assert_eq!(docstore::words(text), words, "{text}");
    }
}

/// The full-text index splits words by its own rules, so every word a search asks for must be one it holds.
#[tokio::test]
async fn every_word_of_a_text_is_found_in_it_and_quoted_from_it() {
    let world = World::new();
    let docs = Docs::open(&world, &[], &["title"]).await;
    for (n, text) in [
        "Callout disconnect",
        "TestARefusedDashboard",
        "branch_changed",
        "parse2HTTPServer42",
        "ÉlanÜber café 東京42",
        "HTTP HTTPServer server server",
        "snake_HTTPServer",
        "landmine—decision",
        "say “quoted” here",
        "step →deploy",
        "C1–C3",
        "⌘K",
        "attn’s",
        "Über alles",
        "İstanbul visible",
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("t{n}");
        docs.put(&id, json!({"title": text})).await;
        for word in docstore::words(text) {
            let quotes = docs
                .0
                .text_spans(SPACE, NOTES, vec![id.clone()], vec![word.clone()])
                .await
                .unwrap();
            let quote = quotes
                .get(&id)
                .unwrap_or_else(|| panic!("{text:?} is not found by its word {word:?}"));
            let shown: Vec<_> = quote.spans[0]
                .iter()
                .map(|&(start, end)| docstore::words(&text[start..end]))
                .collect();
            assert!(
                shown.iter().flatten().any(|shown| shown.starts_with(&word)),
                "{text:?} quotes {shown:?} for {word:?}"
            );
        }
    }
}
