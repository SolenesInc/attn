//! The marks that the user puts on a plan on a phone, and what the agent answers to each.

use std::sync::Arc;

use attn_foundation::command::{Caller, CommandError, RefusalCode, ReviewReplyArgs, Then};
use attn_foundation::who::Address;
use attn_garden::inbox::{FILE_COMMENT, Item};
use attn_links::homegateway::*;
use attn_protocol::ReviewReplyResult;
use attn_rt::CancelCtx;
use attn_rt::golang::{filepath, parse_rfc3339, tolerant_text};
use attn_store::{Kind, PlanMark, PlanReview, SentPlanMark};
use attn_transcript::prompts::render_text;

use crate::prelude::*;
use attnd_base::documents::annotations::code_fence;
use attnd_base::phones::home_gateway_commands::{plan_get_unread, plan_review_send_unread};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const PLANS_API: i64 = 60;

const MAX_ID: usize = 64;

pub fn register(f: &mut Features) {
    f.gateway(
        "plan_get",
        plan_get_unread,
        |d, conn, asked: HomeGatewayPlanGet| async move {
            let life = d.life.clone();
            life.go("homeGatewayPlanGet", async move {
                let read = d.phone_reads_plan(&conn.phone.profile_id, &asked.plan);
                let result = read.await.unwrap_or_else(|err| HomeGatewayPlanRead {
                    error: Some(err),
                    ..HomeGatewayPlanRead::new()
                });
                let _ = conn
                    .send(&HomeGatewayPlanRead {
                        request_id: asked.request_id,
                        ..result
                    })
                    .await;
            });
            Ok(())
        },
    );
    f.gateway(
        "plan_review_send",
        plan_review_send_unread,
        |d, conn, asked: HomeGatewayPlanReviewSend| async move {
            let life = d.life.clone();
            life.go("homeGatewayPlanReviewSend", async move {
                let request_id = asked.request_id.clone();
                let sent = d.phone_sends_marks(&conn.phone.profile_id, asked).await;
                let (sent_to, error) = match sent {
                    Ok(to) => (to, None),
                    Err(err) => (String::new(), Some(err)),
                };
                let _ = conn
                    .send(&HomeGatewayPlanReviewSendResult {
                        request_id,
                        sent_to,
                        error,
                        ..HomeGatewayPlanReviewSendResult::new()
                    })
                    .await;
            });
            Ok(())
        },
    );
    f.catalog("review reply", Daemon::run_review_reply);
}

pub enum Plan {
    Seed { id: String, title: String },
    Note { path: String, file: String },
}

impl Plan {
    fn key(&self) -> String {
        match self {
            Plan::Seed { id, .. } => format!("seed:{id}"),
            Plan::Note { path, .. } => format!("note:{path}"),
        }
    }
}

fn plan_of_key(key: &str) -> HomeGatewayPlan {
    let part = |kind| key.strip_prefix(kind).map(str::to_owned);
    HomeGatewayPlan {
        seed_id: part("seed:"),
        note: part("note:"),
    }
}

pub struct Receiver {
    to: Address,
    name: String,
}

fn mark_for_phone(sent: SentPlanMark) -> HomeGatewaySentPlanMark {
    let SentPlanMark {
        mark,
        answer,
        needs_user,
    } = sent;
    HomeGatewaySentPlanMark {
        mark: HomeGatewayPlanMark {
            id: mark.id,
            kind: mark.kind,
            quote: mark.quote,
            line: mark.line,
            text: mark.text,
        },
        answer,
        needs_user,
    }
}

fn review_for_phone(review: PlanReview) -> HomeGatewayPlanReview {
    HomeGatewayPlanReview {
        sent_at: parse_rfc3339(&review.sent_at)
            .map(Into::into)
            .unwrap_or_default(),
        text: review.text,
        marks: review.marks.into_iter().map(mark_for_phone).collect(),
    }
}

fn marks_of(asked: Vec<HomeGatewayPlanMark>) -> Result<Vec<PlanMark>, String> {
    if asked.is_empty() {
        return Err("there are no marks to send".to_owned());
    }
    let read = |mark: HomeGatewayPlanMark| {
        if mark.id.is_empty() || mark.id.len() > MAX_ID {
            return Err(format!("a mark needs an id of 1 to {MAX_ID} bytes"));
        }
        let kinds = [
            HOME_GATEWAY_PLAN_MARK_KIND_CHANGE,
            HOME_GATEWAY_PLAN_MARK_KIND_REMOVE,
            HOME_GATEWAY_PLAN_MARK_KIND_QUESTION,
        ];
        if !kinds.contains(&mark.kind.as_str()) {
            return Err(format!("this home knows no mark of the kind {}", mark.kind));
        }
        Ok(PlanMark {
            id: mark.id,
            kind: mark.kind,
            quote: mark.quote,
            line: mark.line,
            text: mark.text.trim().to_owned(),
        })
    };
    let mut marks = asked.into_iter().map(read).collect::<Result<Vec<_>, _>>()?;
    marks.sort_by_key(|mark| mark.line);
    Ok(marks)
}

fn flag(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn mark_text(at: usize, mark: &PlanMark) -> String {
    let values = [
        ("index", (at + 1).to_string()),
        (
            "remove",
            flag(mark.kind == HOME_GATEWAY_PLAN_MARK_KIND_REMOVE).to_owned(),
        ),
        (
            "question",
            flag(mark.kind == HOME_GATEWAY_PLAN_MARK_KIND_QUESTION).to_owned(),
        ),
        ("id", mark.id.clone()),
        ("line", mark.line.to_string()),
        ("fence", code_fence(&mark.quote)),
        ("quote", mark.quote.clone()),
        ("comment", mark.text.replace('\n', "\n> ")),
    ];
    let values: Vec<(&str, &str)> = values.iter().map(|(name, v)| (*name, v.as_str())).collect();
    render_text("annotation-markdown", "plan-mark", &values)
}

fn marks_text(plan: &Plan, marks: &[PlanMark]) -> String {
    let entries: String = marks
        .iter()
        .enumerate()
        .map(|(at, mark)| mark_text(at, mark))
        .collect();
    let (seed, title, path) = match plan {
        Plan::Seed { id, title } => (id.as_str(), title.as_str(), ""),
        Plan::Note { file, .. } => ("", "", file.as_str()),
    };
    let values = [
        ("seed", flag(!seed.is_empty())),
        ("seed_id", seed),
        ("has_title", flag(!title.is_empty())),
        ("title", title),
        ("path", path),
        ("machine", ""),
        ("count", &marks.len().to_string()),
        ("singular", flag(marks.len() == 1)),
        ("entries", &entries),
    ];
    render_text("annotation-markdown", "plan", &values)
}

#[methods]
impl Daemon {
    async fn plan_named(
        self: &Arc<Self>,
        profile: &str,
        asked: &HomeGatewayPlan,
    ) -> Result<Plan, String> {
        match (&asked.seed_id, &asked.note) {
            (Some(id), None) => {
                let missing = || format!("no seed {id}");
                let (seed, _) = self.read_seed(id).await.map_err(|_| missing())?;
                if seed.profile_id != profile {
                    return Err(missing());
                }
                Ok(Plan::Seed {
                    id: seed.id,
                    title: seed.title,
                })
            }
            (None, Some(note)) => {
                let address = self.notebook_link(profile, "", note).await;
                let found = address.map_err(|err| err.to_string())?.notebook_file;
                let path = found.ok_or("the Notebook holds no such note")?.path;
                if !path.to_lowercase().ends_with(".md") {
                    return Err("a phone marks seeds and Markdown notes only".to_owned());
                }
                let root = self.notebook_root(profile).await?;
                Ok(Plan::Note {
                    file: filepath::join(&[&root, &path]),
                    path,
                })
            }
            _ => Err("a plan is either a seed or a note".to_owned()),
        }
    }

    async fn plan_text(&self, profile: &str, plan: &Plan) -> Result<String, String> {
        match plan {
            Plan::Seed { id, .. } => {
                let body = self.read_seed_body(id).await;
                body.map_err(|err| err.to_string())
            }
            Plan::Note { file, .. } => {
                let bytes = self.read_markdown_for(profile, file).await?;
                Ok(tolerant_text(&bytes).into_owned())
            }
        }
    }

    /// The tender of the seed while somebody reads its mail, else the Chief.
    async fn plan_receiver(&self, profile: &str, plan: &Plan) -> Result<Receiver, String> {
        if let Plan::Seed { id, title } = plan
            && self.why_no_tender_reads(id, "").await.is_none()
        {
            let to = Address::tender_of(id.clone());
            let name = self.addressee_name(&to).await;
            return Ok(Receiver {
                to,
                name: name.unwrap_or_else(|| format!("the tender of “{title}”")),
            });
        }
        let chief = self.note_comment_receiver(profile).await?;
        Ok(Receiver {
            to: chief.party.address(),
            name: chief.name,
        })
    }

    async fn phone_reads_plan(
        self: &Arc<Self>,
        profile: &str,
        asked: &HomeGatewayPlan,
    ) -> Result<HomeGatewayPlanRead, String> {
        let plan = self.plan_named(profile, asked).await?;
        let review = self.store.plan_review(profile, &plan.key()).await;
        let review = review.map_err(|err| err.to_string())?;
        let text = self.plan_text(profile, &plan).await?;
        let (goes_to, no_receiver) = match self.plan_receiver(profile, &plan).await {
            Ok(receiver) => (receiver.name, None),
            Err(why) => (String::new(), Some(why)),
        };
        Ok(HomeGatewayPlanRead {
            title: match plan {
                Plan::Seed { title, .. } => title,
                Plan::Note { path, .. } => path,
            },
            text,
            goes_to,
            no_receiver,
            review: review.map(review_for_phone),
            ..HomeGatewayPlanRead::new()
        })
    }

    async fn phone_sends_marks(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayPlanReviewSend,
    ) -> Result<String, String> {
        if asked.id.is_empty() || asked.id.len() > MAX_ID {
            return Err(format!("a review needs an id of 1 to {MAX_ID} bytes"));
        }
        let item_id = format!("plan-review:{}", asked.id);
        let delivered = self.store.inbox_items_by_id(vec![item_id.clone()]).await;
        if let Some(item) = delivered.map_err(|err| err.to_string())?.first() {
            return Ok(self.addressee_name(&item.to).await.unwrap_or_default());
        }
        let marks = marks_of(asked.marks)?;
        let plan = self.plan_named(profile, &asked.plan).await?;
        let receiver = self.plan_receiver(profile, &plan).await?;
        let text = marks_text(&plan, &marks);
        let key = plan.key();
        let now = self.clock.wall();
        let kept = self
            .store
            .send_plan_marks(profile, &key, asked.text, marks, asked.settles, now);
        kept.await.map_err(|err| err.to_string())?;
        let item = Item {
            id: item_id,
            to: receiver.to.clone(),
            kind: FILE_COMMENT.into(),
            source: match plan {
                Plan::Seed { id, .. } => id,
                Plan::Note { file, .. } => file,
            },
            text,
            hint: String::new(),
            key: String::new(),
            notice: None,
        };
        let sent = self.send_to_inbox(item).await;
        sent.map_err(|err| err.to_string())?;
        if let Some(holder) = self.inbox_holder(&receiver.to).await
            && holder.state != attn_protocol::SessionState::PendingApproval
        {
            self.hand_back_turn(holder.id.as_str()).await;
        }
        self.tell_phones_of_marks(profile, &key);
        Ok(receiver.name)
    }

    fn tell_phones_of_marks(&self, profile: &str, key: &str) {
        let conns = self.phones.conns.0.lock().clone();
        let showing = conns
            .into_iter()
            .filter(|conn| conn.phone.profile_id == profile && conn.api() >= PLANS_API);
        for conn in showing {
            let changed = HomeGatewayPlanReviewChanged {
                plan: plan_of_key(key),
                ..HomeGatewayPlanReviewChanged::new()
            };
            self.life.go("homeGatewayPlanReviewChanged", async move {
                let _ = conn.send(&changed).await;
            });
        }
    }

    async fn run_review_reply(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: ReviewReplyArgs,
    ) -> Result<Then, CommandError> {
        let text = args.text.trim();
        if text.is_empty() {
            return Err(CommandError::usage(
                "the answer is empty. Pass it with {text} \"<answer>\"",
            ));
        }
        let profile = match caller.profile.is_empty() {
            false => caller.profile.clone(),
            true => {
                let of = self.store.session_profile_id(&caller.session).await;
                of.map_err(|err| CommandError::internal("review reply", err))?
                    .into_inner()
            }
        };
        let answered =
            self.store
                .answer_plan_mark(&profile, args.mark.trim(), text, args.needs_user);
        let plan = answered.await.map_err(|err| match err.is(Kind::NoPlanMark) {
            true => CommandError::refuse(
                RefusalCode::NoMark,
                format!(
                    "no plan of this profile holds the mark {}. The user may have sent newer marks",
                    args.mark
                ),
            ),
            false => CommandError::internal("review reply", err),
        })?;
        self.tell_phones_of_marks(&profile, &plan);
        Then::answer(&ReviewReplyResult {
            mark: args.mark,
            needs_user: args.needs_user,
        })
    }
}
