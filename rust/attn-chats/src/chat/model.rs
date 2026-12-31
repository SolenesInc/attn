use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_harness::chatlog::{
    self, Add, AdmitRequest, Applied, Batch, Change, Data, Desired, FailureKind, Head, Model,
    NEWEST, Notice, NoticeEvent, PickChange, RequestCommand, SlashCommand,
};
use attn_harness::harness::{Choice, LaunchRequest, ModelGiven};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, random};

use super::switch::switching;
use super::{Chat, Harness};

/// What the chat runs on, or is to run on.
pub(super) fn pick_notice(
    existing: Option<&str>,
    fresh_id: String,
    notice: Notice,
) -> (Change, String) {
    if let Some(id) = existing {
        let id = id.to_string();
        (
            Change::Set {
                id: id.clone(),
                data: Data::Notice(notice),
            },
            id,
        )
    } else {
        (
            Change::Add(Add {
                id: fresh_id.clone(),
                data: Data::Notice(notice),
            }),
            fresh_id,
        )
    }
}

pub(super) fn hide_notice(existing: Option<&str>, at: i64) -> Option<Change> {
    existing.map(|id| Change::Set {
        id: id.to_string(),
        data: Data::Notice(Notice {
            event: NoticeEvent::HIDDEN,
            at,
            ..Notice::default()
        }),
    })
}

fn model_of(desired: &Desired, applied: &Applied) -> Option<Model> {
    if desired.harness.is_empty() {
        return (!applied.harness.is_empty()).then(|| Model {
            harness: applied.harness.clone(),
            id: applied.model.clone(),
            effort: applied.effort.clone(),
        });
    }
    let same = applied.harness == desired.harness;
    let or_applied = |want: &str, has: &str| match want.is_empty() && same {
        true => has.to_string(),
        false => want.to_string(),
    };
    Some(Model {
        harness: desired.harness.clone(),
        id: or_applied(desired.model.id(), &applied.model),
        effort: or_applied(&desired.effort, &applied.effort),
    })
}

pub(super) fn running_model(head: &Head) -> Option<Model> {
    if head.model_pick.open {
        if let Some(before) = head
            .picked_before
            .as_ref()
            .filter(|b| !b.harness.is_empty())
        {
            return model_of(before, &head.applied);
        }
        if !head.applied.harness.is_empty() {
            return Some(Model {
                harness: head.applied.harness.clone(),
                id: head.applied.model.clone(),
                effort: head.applied.effort.clone(),
            });
        }
    }
    from_model(head)
}

pub(super) fn from_model(head: &Head) -> Option<Model> {
    model_of(&head.desired, &head.applied)
}

pub(super) async fn commands_of(
    log: &chatlog::Chat,
    harness: &str,
) -> Result<Vec<SlashCommand>, Error> {
    let mut marks = log.marks(NEWEST).await?;
    if marks.desired.harness.is_empty() {
        marks.desired.harness = marks.applied.harness;
    }
    let active = marks.desired.harness;
    let conflicts = |one: &str, other: &str| !one.is_empty() && !other.is_empty() && one != other;
    if conflicts(&active, harness) {
        return Ok(Vec::new());
    }
    let listed = marks
        .entries
        .iter()
        .rev()
        .find_map(|entry| match &*entry.data {
            Data::Notice(Notice {
                event,
                commands: Some(commands),
                ..
            }) if *event == NoticeEvent::COMMANDS && !conflicts(&commands.harness, &active) => {
                Some(commands)
            }
            _ => None,
        });
    let own = listed.filter(|commands| !conflicts(&commands.harness, harness));
    Ok(own
        .map(|commands| commands.items.clone())
        .unwrap_or_default())
}

pub(super) fn pick_id(kind: &str) -> String {
    format!("{kind}/{}", random::hex(8))
}

impl Chat {
    pub(super) async fn names_command(&self, text: &str) -> Result<bool, Error> {
        let Some(named) = text.strip_prefix('/') else {
            return Ok(false);
        };
        let name = named.split_whitespace().next().unwrap_or_default();
        let commands = commands_of(&self.log, self.h.id()).await?;
        Ok(commands.iter().any(|command| command.name == name))
    }

    pub(super) async fn init_desired(&self, req: &LaunchRequest) -> Result<(), Error> {
        let head = self.log.head().await?;
        let mode = &req.options.permission_mode;
        let id = self.h.id();
        let never_ran = head.journal.host.is_empty();
        let changes_harness = never_ran
            && head.leaving_for.is_none()
            && !head.desired.harness.is_empty()
            && head.desired.harness != *id;
        if !head.desired.harness.is_empty() && !changes_harness {
            if never_ran && !mode.is_empty() && *mode != head.desired.permission_mode {
                let desired = Desired {
                    permission_mode: mode.clone(),
                    ..head.desired
                };
                let batch = Batch {
                    desired: Some(desired),
                    ..Batch::default()
                };
                self.log.commit(batch).await?;
            }
            self.sync_desired().await?;
            return Ok(());
        }
        let desired = Desired {
            harness: id.clone(),
            model: req.options.model.clone(),
            effort: req.options.effort.clone(),
            instructions_version: self.instructions_version().await,
            tools_hash: self.tools_hash().await,
            permission_mode: mode.clone(),
            bot: self.is_bots_own().await,
        };
        let batch = Batch {
            leaving: changes_harness.then(|| Choice {
                harness: id.clone(),
                model: desired.model.id().into(),
                effort: desired.effort.clone(),
            }),
            desired: Some(desired),
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(())
    }
}

impl Harness {
    pub async fn model(
        &self,
        ctx: &CancelCtx,
        session: &str,
        request: &str,
        model: &str,
        effort: &str,
        given: ModelGiven,
    ) -> Result<String, Error> {
        let chat = self.held_chat(session).await?;
        if let Some(existing) = chat.log.request(request).await? {
            return existing.into_result().map(|()| model.to_string());
        }
        let id = self.id();
        let mut head = chat.log.head().await?;
        let leaves = chat.leaves_for(&head).cloned();
        let stays = leaves.is_some();
        if head.harness != *id {
            if let Some(to) = leaves {
                let err = switching(session, &to);
                return chat
                    .refuse_request(request, RequestCommand::Model, err)
                    .await
                    .map(|()| model.to_string());
            }
            if let Err(err) = chat.claim(ctx, None).await {
                return chat
                    .refuse_request(request, RequestCommand::Model, err)
                    .await
                    .map(|()| model.to_string());
            }
            head = chat.log.head().await?;
            if head.harness != *id {
                let err = chat.not_held(&head);
                return chat
                    .refuse_request(request, RequestCommand::Model, err)
                    .await
                    .map(|()| model.to_string());
            }
        }
        let offers = chat.mapper().offered(&head.agent_config);
        if let Some(offered) = &offers.models
            && given == ModelGiven::Picked
            && !model.is_empty()
            && !offered.iter().any(|known| known == model)
        {
            let name = &self.def().harness.display_name;
            let err: Error = format!("{name} offers no model {}", quote(model)).into();
            return chat
                .refuse_request_kind(
                    request,
                    RequestCommand::Model,
                    FailureKind::ModelNotOffered,
                    err,
                )
                .await
                .map(|()| model.to_string());
        }
        let (desired, applied) = (&head.desired, &head.applied);
        let model = if !model.is_empty() {
            model.to_string()
        } else if desired.harness == *id {
            desired.model.id().into()
        } else if applied.harness == *id && !applied.model.is_empty() {
            applied.model.clone()
        } else {
            offers.current
        };
        let same =
            desired.harness == *id && desired.model.id() == model && desired.effort == effort;
        if !stays && same {
            return chat
                .done_request(request, RequestCommand::Model)
                .await
                .map(|()| model);
        }
        let next = Desired {
            harness: id.clone(),
            model: LaunchModel::recorded(&model),
            effort: effort.into(),
            instructions_version: chat.instructions_version().await,
            tools_hash: chat.tools_hash().await,
            permission_mode: desired.permission_mode.clone(),
            bot: chat.is_bots_own().await,
        };
        let picked = Model {
            harness: id.clone(),
            id: model.clone(),
            effort: effort.into(),
        };
        let who = self.person().await;
        let running = running_model(&head);
        let back_to_running = head.model_pick.open
            && running.as_ref().is_some_and(|run| {
                run.harness == picked.harness
                    && (picked.id.is_empty() || run.id == picked.id)
                    && run.effort == picked.effort
            });
        let (entry, pick) = if back_to_running {
            (
                hide_notice(head.model_pick.open_notice(), chat.now()),
                PickChange::OpenModel(None),
            )
        } else {
            let from = running.filter(|from| from.harness != *id);
            let text = match &from {
                Some(from) => chat.switched(&who.name, Some(from), &picked).await,
                None => String::new(),
            };
            let asked = Notice {
                event: NoticeEvent::MODEL,
                author: Some(who),
                model: Some(picked),
                text,
                at: chat.now(),
                ..Notice::default()
            };
            let (change, notice_id) =
                pick_notice(head.model_pick.open_notice(), pick_id("model"), asked);
            (Some(change), PickChange::OpenModel(Some(notice_id)))
        };
        let batch = Batch {
            entries: entry.into_iter().collect(),
            desired: Some(next),
            stays,
            picks: vec![pick],
            request: (!request.is_empty())
                .then(|| AdmitRequest::done(request, RequestCommand::Model)),
            ..Batch::default()
        };
        let (_, outcome) = chat.log.commit_request(batch).await?;
        if outcome.is_existing() {
            return outcome.request().into_result().map(|()| model);
        }
        chat.clear_start_refusal();
        chat.sync_pick_failure().await;
        chat.sync_compact_timer(ctx).await;
        Ok(model)
    }
}
