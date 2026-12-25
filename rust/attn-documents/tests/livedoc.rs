use attn_documents::livedoc::{Document, Edit, Op, Splice, Suggestion, Thread, ThreadMessage};
use attn_rt::golang;
use serde::Deserialize;

const DOCUMENTS: &str = include_str!("../../../internal/livedoc/testdata/document-vectors.json");
const SCENARIOS: &str = include_str!("../../../internal/livedoc/testdata/transform-vectors.json");

#[derive(Deserialize)]
struct Vector {
    start: String,
    steps: Vec<Step>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Step {
    #[serde(rename = "do")]
    kind: String,
    id: String,
    op: Op,
    by: Edit,
    suggest: Option<Suggestion>,
    thread: Thread,
    message: ThreadMessage,
    flag: bool,
    threads: Vec<String>,
    drafts: Vec<String>,
    start: i64,
    end: i64,
    want_err: String,
    want_splices: Vec<Splice>,
    want_holds: bool,
    want_after: String,
}

fn written(document: &Document) -> String {
    golang::json(document).expect("a document can be written")
}

#[test]
fn every_change_leaves_the_document_that_go_leaves() {
    let vectors: Vec<Vector> = serde_json::from_str(DOCUMENTS).expect("Go's documents parse");
    for (i, vector) in vectors.iter().enumerate() {
        let mut document = Document::new(&vector.start);
        for (j, step) in vector.steps.iter().enumerate() {
            let (mut splices, mut holds) = (Vec::new(), false);
            let done = match step.kind.as_str() {
                "apply" => document.apply(&step.op, &step.by),
                "revert" => document.revert(&step.id).map(|made| splices = made),
                "review" => document.review(&step.id),
                "suggest" => document.suggest(step.suggest.clone().expect("a suggestion")),
                "dismiss" => {
                    document.dismiss(&step.id);
                    Ok(())
                }
                "open" => document.open_thread(step.thread.clone()),
                "reply" => document.reply_thread(&step.id, step.message.clone(), step.flag),
                "resolve" => document.resolve_thread(&step.id, step.flag),
                "publish" => {
                    document.publish_thread_drafts(&step.threads, &step.drafts);
                    Ok(())
                }
                "fit" => {
                    for thread in &mut document.threads {
                        (thread.start, thread.end) = (step.start, step.end);
                        thread.fit_anchor(&document.fragment.text);
                    }
                    Ok(())
                }
                "holds" => {
                    let (start, end) = (step.start as usize, step.end as usize);
                    holds = document.fragment.holds_user_text(start, end);
                    Ok(())
                }
                other => panic!("unknown step {other}"),
            };
            let at = format!("document {i} step {j} {}", step.kind);
            assert_eq!(done.err().unwrap_or_default(), step.want_err, "{at}");
            assert_eq!(splices, step.want_splices, "{at}");
            assert_eq!(holds, step.want_holds, "{at}");
            assert_eq!(written(&document), step.want_after, "{at}");
            let read = Document::read(&step.want_after).expect("a written document reads");
            assert_eq!(written(&read), step.want_after, "{at}");
        }
    }
}

#[derive(Deserialize)]
struct Scenarios {
    documents: Vec<Scenario>,
}

#[derive(Deserialize)]
struct Scenario {
    start: String,
    steps: Vec<ScenarioStep>,
}

#[derive(Deserialize)]
struct ScenarioStep {
    op: Option<Op>,
    by: Option<Edit>,
    revert: Option<String>,
    review: Option<String>,
    suggest: Option<Suggestion>,
    dismiss: Option<String>,
    #[serde(default)]
    fails: bool,
    #[serde(default)]
    splices: Vec<Splice>,
    after: Document,
}

#[test]
fn every_scenario_of_the_shared_corpus_ends_as_in_go() {
    let corpus: Scenarios = serde_json::from_str(SCENARIOS).expect("the corpus parses");
    for (i, scenario) in corpus.documents.iter().enumerate() {
        let mut document = Document::new(&scenario.start);
        for (j, step) in scenario.steps.iter().enumerate() {
            let mut splices = Vec::new();
            let done = if let Some(id) = &step.revert {
                document.revert(id).map(|made| splices = made)
            } else if let Some(id) = &step.review {
                document.review(id)
            } else if let Some(suggestion) = &step.suggest {
                document.suggest(suggestion.clone())
            } else if let Some(id) = &step.dismiss {
                document.dismiss(id);
                Ok(())
            } else {
                let (op, by) = (step.op.as_ref(), step.by.as_ref());
                document.apply(op.expect("an op"), by.expect("an edit"))
            };
            assert_eq!(done.is_err(), step.fails, "scenario {i} step {j}: {done:?}");
            assert_eq!(splices, step.splices, "scenario {i} step {j}");
            assert_eq!(document, step.after, "scenario {i} step {j}");
        }
    }
}

#[test]
fn removals_around_removals_read_back_at_any_depth() {
    const DEEP: usize = 500;
    let start = "a".repeat(DEEP) + &"b".repeat(DEEP);
    let mut document = Document::new(&start);
    for i in 0..DEEP {
        let around_the_last = Op {
            splices: vec![Splice {
                at: DEEP - i - 1,
                del: 2,
                ins: String::new(),
            }],
            ..Op::default()
        };
        let edit = Edit {
            id: format!("e{i}"),
            ..Edit::default()
        };
        document.apply(&around_the_last, &edit).expect("it fits");
    }
    assert_eq!(document.fragment.text, "");
    let text = written(&document);
    assert_eq!(text.matches("tombstones").count(), DEEP);
    let mut read = Document::read(&text).expect("it reads back");
    assert_eq!(written(&read), text);
    for i in (0..DEEP).rev() {
        read.revert(&format!("e{i}")).expect("it reverts");
    }
    assert_eq!(read, Document::new(&start));
}

#[test]
fn what_points_into_a_character_of_a_stored_document_no_longer_does() {
    let suggestion = |id: &str, start: usize, end: usize| {
        format!(
            r#"{{"id":"{id}","edit":"e","author":{{"kind":"user"}},"start":{start},"end":{end},"asked":"","state":"ready","mode":"insert-after"}}"#
        )
    };
    let thread = |id: &str, quote: &str, start: i64, end: i64| {
        format!(
            r#"{{"id":"{id}","start":{start},"end":{end},"quote":"{quote}","kind":"comment","messages":[]}}"#
        )
    };
    let suggestions = [
        suggestion("kept", 1, 4),
        suggestion("inside", 1, 2),
        suggestion("past", 4, 9),
        suggestion("backwards", 4, 1),
    ];
    let threads = [
        thread("kept", "z", 4, 5),
        thread("moved", "z", 2, 3),
        thread("lost", "y", 2, 3),
        thread("before", "a", -1, 1),
    ];
    let row = format!(
        r#"{{"text":"a�z\n","edits":{{}},"suggestions":[{}],"threads":[{}]}}"#,
        suggestions.join(","),
        threads.join(",")
    );
    let document = Document::read(&row).unwrap();
    let kept: Vec<&str> = document.suggestions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(kept, ["kept"]);
    let places = document
        .threads
        .iter()
        .map(|t| (t.id.as_str(), t.start, t.end, t.orphan));
    assert_eq!(
        places.collect::<Vec<_>>(),
        [
            ("kept", 4, 5, false),
            ("moved", 4, 5, false),
            ("lost", 0, 0, true),
            ("before", 0, 1, false),
        ]
    );
}

#[test]
fn marks_that_cut_a_character_of_a_stored_document_are_left_out() {
    let edit = |id: &str| {
        format!(
            r#""{id}":{{"id":"{id}","author":{{"kind":"agent","session_id":"s"}},"at":"2026-12-24T00:00:00Z"}}"#
        )
    };
    let row = format!(
        r#"{{"text":"�éx","spans":[{{"start":3,"end":4,"edit":"e1"}},{{"start":5,"end":6,"edit":"e2"}}],"tombstones":[{{"at":4,"edit":"e1","removed":{{"text":"y"}}}},{{"at":5,"edit":"e2","removed":{{"text":"é","tombstones":[{{"at":1,"edit":"e1","removed":{{"text":"z"}}}}]}}}}],"edits":{{{},{}}}}}"#,
        edit("e1"),
        edit("e2")
    );
    let mut document = Document::read(&row).unwrap();
    document.revert("e1").unwrap();
    assert_eq!(document.fragment.text, "�éx");
    document.revert("e2").unwrap();
    assert_eq!(document.fragment.text, "�éé");
}
