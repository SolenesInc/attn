use std::time::SystemTime;

use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Doing, Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;

/// What the user wants of one paragraph of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanMark {
    pub id: String,
    pub kind: String,
    pub quote: String,
    pub line: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentPlanMark {
    #[serde(flatten)]
    pub mark: PlanMark,
    pub answer: Option<String>,
    pub needs_user: bool,
}

/// The marks that the user last sent on a plan, and the text they were made on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanReview {
    pub text: String,
    pub sent_at: String,
    pub marks: Vec<SentPlanMark>,
}

fn stored(row: &Row<'_>) -> rusqlite::Result<(String, String, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

fn review_in(db: &Connection, profile: &str, plan: &str) -> Result<Option<PlanReview>> {
    let row = db
        .one(
            "SELECT text, sent_at, marks_json FROM plan_reviews WHERE profile_id = ? AND plan = ?",
            [profile, plan],
            stored,
        )
        .optional()
        .doing(|| "failed to read a plan's review")?;
    row.map(|(text, sent_at, marks)| {
        Ok(PlanReview {
            text,
            sent_at,
            marks: serde_json::from_str(&marks).doing(|| "a plan's stored marks are corrupt")?,
        })
    })
    .transpose()
}

fn unanswered(mark: &PlanMark) -> SentPlanMark {
    SentPlanMark {
        mark: mark.clone(),
        answer: None,
        needs_user: false,
    }
}

/// The review after more marks: the open one with them added, or a new one when every mark has its answer.
/// The new one keeps each mark that still needs the user. The marks that the user settles go away.
fn with_marks(
    before: Option<PlanReview>,
    text: String,
    sent_at: String,
    marks: &[PlanMark],
    settles: &[String],
) -> PlanReview {
    let is_new = |mark: &&PlanMark| {
        let known = before.iter().flat_map(|review| &review.marks);
        !known.into_iter().any(|sent| sent.mark.id == mark.id)
    };
    let new: Vec<SentPlanMark> = marks.iter().filter(is_new).map(unanswered).collect();
    match before {
        Some(review) if new.is_empty() => review,
        Some(mut review) if review.marks.iter().any(|sent| sent.answer.is_none()) => {
            review.marks.retain(|sent| !settles.contains(&sent.mark.id));
            review.marks.extend(new);
            review.sent_at = sent_at;
            review
        }
        before => {
            let known = before.into_iter().flat_map(|review| review.marks);
            let mut kept: Vec<SentPlanMark> = known
                .filter(|sent| sent.needs_user && !settles.contains(&sent.mark.id))
                .collect();
            kept.extend(new);
            PlanReview {
                text,
                sent_at,
                marks: kept,
            }
        }
    }
}

impl Store {
    pub async fn plan_review(&self, profile: &str, plan: &str) -> Result<Option<PlanReview>> {
        let (profile, plan) = (profile.to_owned(), plan.to_owned());
        self.0
            .read(move |files| review_in(files.home(), &profile, &plan))
            .await
    }

    /// Keeps the marks that the user sent on a plan. Marks that it holds already change nothing.
    pub async fn send_plan_marks(
        &self,
        profile: &str,
        plan: &str,
        text: String,
        marks: Vec<PlanMark>,
        settles: Vec<String>,
        now: SystemTime,
    ) -> Result<()> {
        let (profile, plan) = (profile.to_owned(), plan.to_owned());
        self.0
            .locked(move |files| {
                let tx = files.begin().doing(|| "failed to begin a plan's review")?;
                let before = review_in(&tx, &profile, &plan)?;
                let review = with_marks(before, text, golang::rfc3339(now), &marks, &settles);
                tx.exec(
                    "INSERT INTO plan_reviews (profile_id, plan, text, marks_json, sent_at) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT(profile_id, plan) DO UPDATE SET
                         text = excluded.text, marks_json = excluded.marks_json, sent_at = excluded.sent_at",
                    params![profile, plan, review.text, serde_json::to_string(&review.marks)?, review.sent_at],
                )
                .doing(|| "failed to save a plan's review")?;
                tx.commit().doing(|| "failed to commit a plan's review")
            })
            .await
    }

    /// Answers a mark, and says which plan it is on.
    pub async fn answer_plan_mark(
        &self,
        profile: &str,
        id: &str,
        answer: &str,
        needs_user: bool,
    ) -> Result<String> {
        let (profile, id, answer) = (profile.to_owned(), id.to_owned(), answer.to_owned());
        self.0
            .locked(move |files| {
                let tx = files.begin().doing(|| "failed to begin a mark's answer")?;
                let gone = || StoreError::of(Kind::NoPlanMark, "no such mark");
                let plan: String = tx
                    .one(
                        "SELECT plan FROM plan_reviews WHERE profile_id = ? AND EXISTS
                             (SELECT 1 FROM json_each(marks_json) WHERE json_extract(value, '$.id') = ?)",
                        [&profile, &id],
                        |row| row.get(0),
                    )
                    .optional()
                    .doing(|| "failed to find a mark")?
                    .ok_or_else(gone)?;
                let mut review = review_in(&tx, &profile, &plan)?.ok_or_else(gone)?;
                for sent in review.marks.iter_mut().filter(|sent| sent.mark.id == id) {
                    sent.answer = Some(answer.clone());
                    sent.needs_user = needs_user;
                }
                tx.exec(
                    "UPDATE plan_reviews SET marks_json = ? WHERE profile_id = ? AND plan = ?",
                    params![serde_json::to_string(&review.marks)?, profile, plan],
                )
                .doing(|| "failed to save a mark's answer")?;
                tx.commit().doing(|| "failed to commit a mark's answer")?;
                Ok(plan)
            })
            .await
    }
}
