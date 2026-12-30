use attn_adapters::chatdef::{self, permission_mode};
use attn_harness::chatlog::{
    Add, AdmitRequest, Batch, Change, Conflict, Data, Notice, NoticeEvent, PickChange,
    RequestCommand,
};
use attn_harness::{Error, cause};

use super::model::{hide_notice, pick_id, pick_notice};
use super::switch::switching;
use super::{Harness, Step};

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
            let current = self.def().permission_mode(&head.desired.permission_mode);
            if current == mode {
                return chat
                    .done_request(request, RequestCommand::PermissionMode)
                    .await;
            }
            let confirmed = match head.mode_pick.open && !head.applied.permission_mode.is_empty() {
                true => self.def().permission_mode(&head.applied.permission_mode),
                false => current,
            };
            let mut next = chat.desired_from(&head).await;
            next.permission_mode = mode.into();
            let (entry, pick) = if head.mode_pick.open && mode == confirmed {
                let notice = head.open_journal().is_some().then(String::new);
                (
                    hide_notice(&head.mode_pick, chat.now()),
                    PickChange::OpenMode {
                        notice,
                        before: confirmed.into(),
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
                let (change, notice_id) = pick_notice(&head.mode_pick, id.clone(), notice);
                let pick = match agent_differs || head.mode_pick.open {
                    true => PickChange::OpenMode {
                        notice: Some(notice_id),
                        before: confirmed.into(),
                    },
                    false => PickChange::ClearFailure,
                };
                (Some(change), pick)
            };
            let batch = Batch {
                entries: entry.into_iter().collect(),
                desired: Some(next),
                desired_expected_gen: Some(head.desired_gen),
                pick: Some(pick),
                request: (!request.is_empty())
                    .then(|| AdmitRequest::done(request, RequestCommand::PermissionMode)),
                ..Batch::default()
            };
            match chat.log().commit_request(batch).await {
                Err(err) if cause::<Conflict>(&*err).is_some() => {}
                Ok((_, outcome)) => {
                    if !outcome.is_existing() {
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
        let picked = &self.desired.permission_mode;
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
        if matches!(self.batch.pick, Some(PickChange::RefuseMode { .. })) {
            return None;
        }
        let mode = self.desired_agent_mode();
        if mode.is_empty() || mode == self.applied.agent_mode {
            if self.head.mode_pick.open && !mode.is_empty() {
                self.confirm_permission_mode(mode, true);
            }
            return None;
        }
        if !self.head.mode_pick.open && mode == self.applied.mode_tried {
            return None;
        }
        Some(mode)
    }

    pub fn confirm_permission_mode(&mut self, agent_mode: &str, final_step: bool) {
        let mut applied = self.applied.clone();
        applied.agent_mode = agent_mode.into();
        self.apply_permission_mode(applied, final_step);
    }

    pub fn apply_permission_mode(
        &mut self,
        mut applied: attn_harness::chatlog::Applied,
        final_step: bool,
    ) {
        applied.mode_tried.clear();
        if final_step {
            applied.permission_mode = self.permission_mode().into();
            if self.head.mode_pick.open {
                self.batch.pick = Some(PickChange::ConfirmMode(self.head.mode_pick.generation));
            }
        }
        self.set_applied(applied);
    }

    pub fn permission_mode_tried(&mut self, agent_mode: &str) {
        let mut applied = self.applied.clone();
        applied.mode_tried = agent_mode.into();
        self.set_applied(applied);
    }

    pub fn permission_mode_refused(&mut self, id: &str, at: i64, reason: &str, pick_gen: i64) {
        if self.head.mode_pick.generation != pick_gen {
            return;
        }
        let name = &self.chat.h.def().harness.display_name;
        let mode = mode_name(self.permission_mode());
        let text = format!("{name} did not switch to {mode}: {reason}");
        if self.head.mode_pick.open {
            self.desired.permission_mode = self.applied.permission_mode.clone();
            self.batch.pick = Some(PickChange::RefuseMode {
                pick_gen,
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
