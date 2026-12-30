use attn_documents::attndoc::{
    self, BlockOp, Doc, EditError, Guard, ParseOutcome, PatchOp, ProjectOpts, json, *,
};
use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Vector {
    kind: String,
    doc: String,
    other: String,
    ops: Option<Box<RawValue>>,
    server: Option<Box<RawValue>>,
    flag: bool,
    old: String,
    new: String,
    offset: i64,
    want_doc: String,
    want_ops: Option<Box<RawValue>>,
    want_text: String,
    want_texts: Vec<String>,
    want_err: String,
}

#[derive(Debug, Default, PartialEq)]
struct Answer {
    doc: String,
    ops: String,
    text: String,
    texts: Vec<String>,
    err: String,
}

fn raw(ops: &Option<Box<RawValue>>) -> &str {
    ops.as_ref().map_or("", |ops| ops.get())
}

fn doc(text: &str) -> Doc {
    parse_strict(text).expect("Go's document parses")
}

fn planned(doc: &Doc, ops: Result<Vec<BlockOp>, EditError>) -> Answer {
    let applied = ops.and_then(|ops| Ok(apply_ops(doc, &ops)?));
    match applied {
        Ok((next, committed)) => Answer {
            doc: marshal_canonical(&next).expect("an edited document can be written"),
            ops: encode_ops_json(&committed),
            ..Answer::default()
        },
        Err(err) => Answer {
            err: err.to_string(),
            ..Answer::default()
        },
    }
}

/// Applying a join records its source block. Before that, Rust always holds one, and Go only some of the time.
fn without_unrecorded_sources(ops: &str, go: &str) -> String {
    let parse = |ops| serde_json::from_str::<Vec<serde_json::Value>>(ops).expect("ops are a list");
    let mut ops = parse(ops);
    for (op, go) in ops.iter_mut().zip(parse(go)) {
        if let Some(fields) = op.as_object_mut()
            && (go.get("source").is_none() || go["source_id"] == go["target_id"])
        {
            fields.remove("source");
        }
    }
    serde_json::Value::Array(ops).to_string()
}

/// Go's JSON reader has its own words.
fn is_of_the_reader(detail: &str) -> bool {
    [
        "invalid character",
        "invalid escape sequence",
        "unexpected end of JSON input",
        "unexpected EOF",
        "cannot unmarshal",
    ]
    .iter()
    .any(|words| detail.contains(words))
}

fn answer(v: &Vector) -> Answer {
    let guard = Guard {
        allow_delete: v.flag,
    };
    match v.kind.as_str() {
        "parse" => match parse_tolerant(&v.doc) {
            ParseOutcome::RawFallback { reason, detail } => Answer {
                err: reason.as_str().to_owned(),
                text: detail,
                ..Answer::default()
            },
            ParseOutcome::Parsed { doc, repaired_ids } => Answer {
                doc: marshal_canonical(&doc).expect("a parsed document can be written"),
                texts: repaired_ids
                    .iter()
                    .map(|repair| format!("{} {}", repair.old_id, repair.new_id))
                    .collect(),
                ..Answer::default()
            },
        },
        "apply" => planned(
            &doc(&v.doc),
            decode_ops_json(raw(&v.ops)).map_err(EditError::from),
        ),
        "transform" => {
            let decode = |ops| decode_ops_json(raw(ops)).expect("Go's ops decode");
            let transformed = transform_ops(&decode(&v.ops), &decode(&v.server), v.flag);
            Answer {
                ops: encode_ops_json(&transformed),
                ..Answer::default()
            }
        }
        "doc_diff" => {
            let from = doc(&v.doc);
            planned(&from, Ok(plan_doc_diff(&from, &doc(&v.other))))
        }
        "str_replace" => {
            let doc = doc(&v.doc);
            planned(&doc, plan_str_replace(&doc, &v.old, &v.new, guard))
        }
        "whole_doc" => {
            let doc = doc(&v.doc);
            planned(&doc, plan_whole_doc_diff(&doc, &v.new, guard))
        }
        "patch" => {
            let doc = doc(&v.doc);
            let patches = json::Value::parse(raw(&v.ops)).expect("Go's patches parse");
            let patches: Result<Vec<PatchOp>, EditError> = patches
                .as_array()
                .expect("patches are a list")
                .iter()
                .map(PatchOp::decode)
                .collect();
            planned(
                &doc,
                patches.and_then(|patches| plan_patch(&doc, &patches, guard)),
            )
        }
        "project" => {
            let opts = ProjectOpts {
                blocks: v.flag,
                section: v.old.clone(),
            };
            match project_markdown(&doc(&v.doc), &opts) {
                Ok(projection) => Answer {
                    text: projection.markdown,
                    texts: projection.block_ids,
                    ..Answer::default()
                },
                Err(err) => Answer {
                    err: err.to_string(),
                    ..Answer::default()
                },
            }
        }
        "merge" => {
            let (merged, ids) = merge_two_way_conflict(&doc(&v.doc), &doc(&v.other));
            Answer {
                doc: marshal_canonical(&merged).expect("a merged document can be written"),
                text: merged.has_sync_conflict().to_string(),
                texts: ids,
                ..Answer::default()
            }
        }
        "read" => {
            let doc = doc(&v.doc);
            let mut texts = vec![attndoc::title(&doc), plain_text(&doc)];
            texts.extend(doc_links(&doc));
            Answer {
                text: stamp(&doc).expect("a parsed document has a stamp"),
                texts,
                ..Answer::default()
            }
        }
        "offset" => {
            let text = |offset: Result<usize, String>| match offset {
                Ok(offset) => offset.to_string(),
                Err(err) => err,
            };
            Answer {
                texts: vec![
                    text(utf8_to_utf16_offset(&v.old, v.offset)),
                    text(utf16_to_utf8_offset(&v.old, v.offset)),
                ],
                ..Answer::default()
            }
        }
        other => panic!("unknown vector {other}"),
    }
}

#[test]
fn every_edit_is_as_go_makes_it() {
    let path = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/attndoc/testdata/edit-vectors.json");
    let vectors: Vec<Vector> = {
        #[expect(
            clippy::disallowed_methods,
            reason = "test code exercises runtime and filesystem primitives directly"
        )]
        let text = std::fs::read_to_string(path).expect("Go's vectors are there");
        serde_json::from_str(&text).expect("Go's vectors parse")
    };
    assert!(vectors.len() > 300);
    let mut differ = 0;
    for (i, v) in vectors.iter().enumerate() {
        let mut want = Answer {
            doc: v.want_doc.clone(),
            ops: raw(&v.want_ops).to_owned(),
            text: v.want_text.clone(),
            texts: v.want_texts.clone(),
            err: v.want_err.clone(),
        };
        let escaped = concat!("\\", "ufffd");
        want.doc = want.doc.replace(escaped, "\u{fffd}");
        want.ops = want.ops.replace(escaped, "\u{fffd}");
        let mut got = answer(v);
        if v.kind == "transform" && got.ops != want.ops {
            got.ops = without_unrecorded_sources(&got.ops, &want.ops);
            want.ops = without_unrecorded_sources(&want.ops, &want.ops);
        }
        if v.kind == "parse" && is_of_the_reader(&want.text) {
            got.text.clone_from(&want.text);
        }
        let refused_below_zero = !want.err.is_empty() && got.err.contains(" -1 out of range");
        if got != want && !refused_below_zero {
            differ += 1;
            if differ <= 4 {
                eprintln!(
                    "vector {i} {}\n doc {}\n other {}\n ops {}\n server {}\n flag {} old {:?} new {:?} offset {}\n got  {got:?}\n want {want:?}\n",
                    v.kind,
                    v.doc,
                    v.other,
                    raw(&v.ops),
                    raw(&v.server),
                    v.flag,
                    v.old,
                    v.new,
                    v.offset
                );
            }
        }
    }
    assert_eq!(differ, 0, "of {} vectors", vectors.len());
}
