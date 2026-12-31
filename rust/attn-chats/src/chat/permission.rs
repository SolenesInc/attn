use attn_adapters::chatdef::{self, permission_mode};
use attn_harness::chatlog::{
    Add, AdmitRequest, Batch, Change, Conflict, Data, Notice, NoticeEvent, PickChange,
    RequestCommand,
};
use attn_harness::{Error, cause};
use attn_rt::pausepoint;

use super::model::{hide_notice, pick_id, pick_notice};
use super::switch::switching;
use super::{Harness, Step};
use crate::points;

/// The name of a mode as people read it, empty for one that attn does not know.
fn mode_name(mode: &str) -> &'static str {
    match mode {
        permission_mode::ACCEPT_EDITS => "Accept edits",
        permission_mode::AUTO => "Auto",
        permission_mode::YOLO => "YOLO",
        _ => "",
    }
}

impl Harness {
    pub async fn permission_mode(
        &self,
        session: &str,
        request: &str,
        mode: &str,
    ) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        if let Some(existing) = chat.log().request(request).await? {
            return existing.into_result();
        }
        let name = &self.def().harness.display_name;
        let offered = self.def().permission_modes();
        if !offered.contains(&mode) {
            let names: Vec<&str> = offered.into_iter().map(mode_name).collect();
            let (mode, names) = (mode_name(mode), names.join(" or "));
            let err: Error = format!("{name} has no {mode}: pick {names}").into();
            return chat
                .refuse_request(request, RequestCommand::PermissionMode, err)
                .await;
        }
        let id = pick_id("mode");
        let who = self.person().await;
        loop {
            let head = chat.log().head().await?;
            if let Some(to) = chat.leaves_for(&head) {
                let err = switching(session, to);
                return chat
                    .refuse_request(request, RequestCommand::PermissionMode, err)
                    .await;
            }
            let current = self
                .def()
                .permission_mode(head.desired.permission_mode.as_str());
            if current == mode {
                return chat
                    .done_request(request, RequestCommand::PermissionMode)
                    .await;
            }
            let confirmed = match head.mode_pick.open && !head.mode_pick.before.is_empty() {
                true => self.def().permission_mode(head.mode_pick.before.as_str()),
                false => current,
            };
            let mut next = chat.desired_from(&head).await;
            next.permission_mode = attn_protocol::ChatPermissionMode::from_wire(mode);
            let (entry, pick) = if head.mode_pick.open && mode == confirmed {
                let notice = head.open_journal().is_some().then(String::new);
                (
                    hide_notice(head.mode_pick.open_notice(), chat.now()),
                    PickChange::OpenMode {
                        notice,
                        before: attn_protocol::ChatPermissionMode::from_wire(confirmed),
                        expected: Some(head.mode_pick.clone()),
                    },
                )
            } else {
                let (by, from, to) = (&who.name, mode_name(confirmed), mode_name(mode));
                let notice = Notice {
                    event: NoticeEvent::INFO,
                    text: format!("{by} switched from {from} to {to}"),
                    author: Some(who.clone()),
                    at: chat.now(),
                    ..Notice::default()
                };
                let agent_differs = self.def().modes.get(confirmed) != self.def().modes.get(mode);
                let (change, notice_id) =
                    pick_notice(head.mode_pick.open_notice(), id.clone(), notice);
                let pick = match agent_differs || head.mode_pick.open {
                    true => PickChange::OpenMode {
                        notice: Some(notice_id),
                        before: attn_protocol::ChatPermissionMode::from_wire(confirmed),
                        expected: Some(head.mode_pick.clone()),
                    },
                    false => PickChange::ClearFailure,
                };
                (Some(change), pick)
            };
            let batch = Batch {
                entries: entry.into_iter().collect(),
                desired: Some(next),
                desired_expected_gen: Some(head.desired_gen),
                picks: vec![pick],
                request: (!request.is_empty())
                    .then(|| AdmitRequest::done(request, RequestCommand::PermissionMode)),
                ..Batch::default()
            };
            pausepoint::at(points::CHAT_MODE_PICK_COMMITTING).await;
            match chat.log().commit_request(batch).await {
                Err(err) if cause::<Conflict>(&*err).is_some() => {}
                Ok((_, outcome)) => {
                    if !outcome.is_existing() {
                        chat.clear_start_refusal();
                        chat.sync_pick_failure().await;
                    }
                    return outcome.request().into_result();
                }
                Err(err) => return Err(err),
            }
        }
    }
}

impl Step {
    pub fn permission_mode(&self) -> &'static str {
        let picked = self.desired.permission_mode.as_str();
        self.chat.h.def().permission_mode(picked)
    }

    pub fn desired_agent_mode(&self) -> &'static str {
        let modes = &self.chat.h.def().modes;
        modes
            .get(self.permission_mode())
            .copied()
            .unwrap_or_default()
    }

    pub fn pending_permission_mode(&mut self) -> Option<&'static str> {
        if self
            .batch
            .picks
            .iter()
            .any(|pick| matches!(pick, PickChange::RefuseMode { .. }))
        {
            return None;
        }
        let mode = self.desired_agent_mode();
        if mode.is_empty() || mode == self.applied.agent_mode {
            if self.head.mode_pick.open && !mode.is_empty() {
                let pick_gen = self.head.mode_pick.generation;
                let chat_mode = self.permission_mode();
                self.confirm_permission_mode(mode, pick_gen, chat_mode, true);
            }
            return None;
        }
        if !self.head.mode_pick.open
            && self.applied.mode_tried_gen == Some(self.head.mode_pick.generation)
        {
            return None;
        }
        Some(mode)
    }

    pub fn confirm_permission_mode(
        &mut self,
        agent_mode: &str,
        pick_gen: i64,
        chat_mode: &str,
        final_step: bool,
    ) {
        let mut applied = self.applied.clone();
        applied.agent_mode = agent_mode.into();
        applied.mode_tried_gen = None;
        self.batch.picks.push(PickChange::ConfirmMode {
            pick_gen,
            mode: attn_protocol::ChatPermissionMode::from_wire(chat_mode),
            final_step,
        });
        if self.head.mode_pick.open {
            if self.head.mode_pick.generation == pick_gen {
                if final_step {
                    self.head.mode_pick.close();
                }
            } else if pick_gen < self.head.mode_pick.generation && !chat_mode.is_empty() {
                self.head.mode_pick.before =
                    attn_protocol::ChatPermissionMode::from_wire(chat_mode);
            }
        }
        self.set_applied(applied);
    }

    fn permission_mode_tried(&mut self) {
        let mut applied = self.applied.clone();
        applied.mode_tried_gen = Some(self.head.mode_pick.generation);
        self.set_applied(applied);
    }

    pub fn permission_mode_refusal_text(&self, reason: &str) -> String {
        let name = &self.chat.h.def().harness.display_name;
        let mode = mode_name(self.permission_mode());
        format!("{name} did not switch to {mode}: {reason}")
    }

    pub fn close_mode_pick(&mut self, pick_gen: i64) {
        if !self.head.mode_pick.open || self.head.mode_pick.generation != pick_gen {
            return;
        }
        self.head.mode_pick.close();
        self.batch.picks.push(PickChange::ConfirmMode {
            pick_gen,
            mode: attn_protocol::ChatPermissionMode::default(),
            final_step: true,
        });
    }

    pub fn permission_mode_refused(
        &mut self,
        id: &str,
        at: i64,
        reason: &str,
        pick_gen: i64,
        attempted: &str,
    ) {
        if self.head.mode_pick.generation != pick_gen {
            return;
        }
        let text = self.permission_mode_refusal_text(reason);
        if self.head.mode_pick.open {
            if !self.head.mode_pick.before.is_empty() {
                self.desired.permission_mode = self.head.mode_pick.before.clone();
            }
            if attempted == self.desired_agent_mode() {
                self.permission_mode_tried();
            }
            self.head.mode_pick.close();
            self.batch.picks.push(PickChange::RefuseMode {
                pick_gen,
                actual: None,
                reason: reason.into(),
                text,
                at,
            });
            return;
        }
        self.permission_mode_tried();
        if let Some(actual) = self
            .chat
            .h
            .def()
            .wider_permission_mode(&self.applied.agent_mode, self.permission_mode())
        {
            let actual = attn_protocol::ChatPermissionMode::from_wire(actual);
            self.desired.permission_mode = actual.clone();
            self.batch.picks.push(PickChange::RefuseMode {
                pick_gen,
                actual: Some(actual),
                reason: reason.into(),
                text,
                at,
            });
            return;
        }
        let notice = Notice {
            event: NoticeEvent::INFO,
            text,
            at,
            ..Notice::default()
        };
        self.change(Change::Add(Add {
            id: format!("mode/{id}"),
            data: Data::Notice(notice),
        }));
    }
}

/// What a switch says of the picked mode when the harness that it goes to has none like it.
pub(super) fn mode_after_switch(picked: &str, to: &str) -> String {
    let Some(def) = chatdef::of(to) else {
        return String::new();
    };
    let uses = def.permission_mode(picked);
    if picked.is_empty() || uses == picked {
        return String::new();
    }
    let (name, picked, uses) = (
        &def.harness.display_name,
        mode_name(picked),
        mode_name(uses),
    );
    format!(". {name} has no {picked}, so this chat uses {uses}")
}
