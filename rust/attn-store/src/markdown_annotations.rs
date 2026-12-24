use std::collections::HashMap;
use std::time::SystemTime;

use attn_protocol::MarkdownAnnotation;
use attn_rt::golang;
use rusqlite::{OptionalExtension, params};

use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownAnnotationDraft {
    pub host: String,
    pub path: String,
    pub annotations: String,
    pub generation: i64,
    pub updated_at: String,
}

fn rewrite_draft(
    files: &Files,
    host: &str,
    path: &str,
    now: SystemTime,
    rewrite: impl FnOnce(Vec<MarkdownAnnotation>) -> Vec<MarkdownAnnotation>,
) -> Result<(Vec<MarkdownAnnotation>, i64)> {
    let tx = files
        .begin()
        .doing(|| "failed to begin annotation draft change")?;
    let row: Option<(String, i64, i64)> = tx
        .one(
            "SELECT annotations_json, generation, tombstone_generation FROM markdown_annotation_drafts WHERE host = ? AND path = ?",
            [host, path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .doing(|| "failed to read annotation draft")?;
    let (stored, generation, tombstone) = row.unwrap_or_else(|| ("[]".into(), 0, 0));
    let current = generation.max(tombstone);
    let marks: Option<Vec<Option<MarkdownAnnotation>>> =
        attn_rt::gojson::parse(stored.as_bytes()).doing(|| "stored annotation draft is corrupt")?;
    let marks: Vec<MarkdownAnnotation> = marks
        .into_iter()
        .flatten()
        .map(Option::unwrap_or_default)
        .collect();
    let before = golang::json(&marks)?;
    let rewritten = rewrite(marks.clone());
    let after = golang::json(&rewritten).doing(|| "failed to encode annotation draft")?;
    if before == after {
        return Ok((marks, current));
    }
    tx.exec(
        "
		INSERT INTO markdown_annotation_drafts (host, path, annotations_json, generation, tombstone_generation, updated_at)
		VALUES (?, ?, ?, ?, 0, ?)
		ON CONFLICT(host, path) DO UPDATE SET
			annotations_json = excluded.annotations_json,
			generation = excluded.generation,
			updated_at = excluded.updated_at
	",
        params![host, path, after, current + 1, golang::rfc3339(now)],
    )
    .doing(|| "failed to save annotation draft")?;
    tx.commit()
        .doing(|| "failed to commit annotation draft change")?;
    Ok((rewritten, current + 1))
}

fn without_ids(mut marks: Vec<MarkdownAnnotation>, ids: &[String]) -> Vec<MarkdownAnnotation> {
    marks.retain(|mark| !ids.contains(&mark.id));
    marks
}

fn with_upserts(
    mut marks: Vec<MarkdownAnnotation>,
    upserts: Vec<MarkdownAnnotation>,
) -> Vec<MarkdownAnnotation> {
    for mut upsert in upserts {
        upsert.answer = None;
        match marks.iter_mut().find(|mark| mark.id == upsert.id) {
            Some(mark) => {
                upsert.answer = mark.answer.take();
                *mark = upsert;
            }
            None => marks.push(upsert),
        }
    }
    marks
}

fn without_delivered(
    mut marks: Vec<MarkdownAnnotation>,
    sent: &[MarkdownAnnotation],
) -> Vec<MarkdownAnnotation> {
    let sent: HashMap<&str, &MarkdownAnnotation> =
        sent.iter().map(|mark| (mark.id.as_str(), mark)).collect();
    marks.retain(|mark| {
        let delivered = sent.get(mark.id.as_str());
        !delivered.is_some_and(|delivered| same_feedback(mark, delivered))
    });
    marks
}

fn same_feedback(a: &MarkdownAnnotation, b: &MarkdownAnnotation) -> bool {
    fn text(of: &Option<String>) -> &str {
        of.as_deref().unwrap_or_default()
    }
    a.r#type == b.r#type
        && text(&a.text) == text(&b.text)
        && text(&a.quick_label_id) == text(&b.quick_label_id)
        && text(&a.answer) == text(&b.answer)
        && text(&a.edit_was) == text(&b.edit_was)
        && a.edit_after_head.unwrap_or_default() == b.edit_after_head.unwrap_or_default()
        && a.edit_before_head.unwrap_or_default() == b.edit_before_head.unwrap_or_default()
        && text(&a.edit_now) == text(&b.edit_now)
}

impl Store {
    pub async fn get_markdown_annotation_draft(
        &self,
        host: &str,
        path: &str,
    ) -> Result<MarkdownAnnotationDraft> {
        let (host, path) = (host.to_string(), path.to_string());
        self.0
            .locked(move |files| {
                let row: Option<(String, i64, i64, String)> = files
                    .home()
                    .one(
                        "SELECT annotations_json, generation, tombstone_generation, updated_at FROM markdown_annotation_drafts WHERE host = ? AND path = ?",
                        [&host, &path],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .optional()
                    .doing(|| "failed to get markdown_annotation_drafts draft")?;
                let (annotations, generation, tombstone, updated_at) =
                    row.unwrap_or_else(|| ("[]".into(), 0, 0, String::new()));
                Ok(MarkdownAnnotationDraft {
                    host,
                    path,
                    annotations,
                    generation: generation.max(tombstone),
                    updated_at,
                })
            })
            .await
    }

    /// The marks of the file after the change, and the draft's generation.
    pub async fn change_markdown_annotations(
        &self,
        host: &str,
        path: &str,
        upserts: Vec<MarkdownAnnotation>,
        removed_ids: Vec<String>,
        now: SystemTime,
    ) -> Result<(Vec<MarkdownAnnotation>, i64)> {
        let (host, path) = (host.to_string(), path.to_string());
        self.0
            .locked(move |files| {
                rewrite_draft(files, &host, &path, now, |marks| {
                    with_upserts(without_ids(marks, &removed_ids), upserts)
                })
            })
            .await
    }

    /// Drops the marks that were sent and have not changed since.
    pub async fn spend_markdown_annotations(
        &self,
        host: &str,
        path: &str,
        sent: Vec<MarkdownAnnotation>,
        now: SystemTime,
    ) -> Result<(Vec<MarkdownAnnotation>, i64)> {
        let (host, path) = (host.to_string(), path.to_string());
        self.0
            .locked(move |files| {
                rewrite_draft(files, &host, &path, now, |marks| {
                    without_delivered(marks, &sent)
                })
            })
            .await
    }

    pub async fn answer_markdown_question(
        &self,
        host: &str,
        path: &str,
        id: &str,
        answer: &str,
        now: SystemTime,
    ) -> Result<i64> {
        let (host, path) = (host.to_string(), path.to_string());
        let (id, answer) = (id.to_string(), answer.to_string());
        self.0
            .locked(move |files| {
                let mut asked = false;
                let (_, generation) = rewrite_draft(files, &host, &path, now, |mut marks| {
                    let question =
                        |mark: &&mut MarkdownAnnotation| mark.id == id && mark.r#type == "question";
                    if let Some(mark) = marks.iter_mut().find(question) {
                        asked = true;
                        mark.answer = Some(answer);
                    }
                    marks
                })?;
                match asked {
                    true => Ok(generation),
                    false => Err(StoreError::of(Kind::NoQuestion, "no such question")),
                }
            })
            .await
    }
}
