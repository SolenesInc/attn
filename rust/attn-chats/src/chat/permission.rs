use attn_adapters::chatdef::{self, permission_mode};
use attn_harness::chatlog::{
    Add, AdmitRequest, Batch, Change, Conflict, Data, Notice, NoticeEvent, RequestCommand,
};
use attn_harness::{Error, cause};

use super::model::pick_id;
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
            let mut next = chat.desired_from(&head).await;
            next.permission_mode = mode.into();
            let (by, from, to) = (&who.name, mode_name(current), mode_name(mode));
            let notice = Notice {
                event: NoticeEvent::INFO,
                text: format!("{by} switched from {from} to {to}"),
                author: Some(who.clone()),
                at: chat.now(),
                ..Notice::default()
            };
            let batch = Batch {
                entries: vec![Change::Add(Add {
                    id: id.clone(),
                    data: Data::Notice(notice),
                })],
                desired: Some(next),
                desired_expected_gen: Some(head.desired_gen),
                request: (!request.is_empty())
                    .then(|| AdmitRequest::done(request, RequestCommand::PermissionMode)),
                ..Batch::default()
            };
            match chat.log().commit_request(batch).await {
                Err(err) if cause::<Conflict>(&*err).is_some() => {}
                Ok((_, outcome)) => return outcome.request().into_result(),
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

    /// Puts the agent in the chat's mode when it is not there, also while it works. Gives the agent's own word for the mode
    /// that the agent is to be asked for.
    pub fn sync_permission_mode(&mut self) -> Option<&'static str> {
        let modes = &self.chat.h.def().modes;
        let mode = modes.get(self.permission_mode()).copied();
        let mode = mode.unwrap_or_default();
        if mode == self.applied.agent_mode {
            return None;
        }
        let mut applied = self.applied.clone();
        applied.agent_mode = mode.into();
        self.set_applied(applied);
        Some(mode)
    }

    pub fn permission_mode_refused(&mut self, id: &str, at: i64, reason: &str) {
        let name = &self.chat.h.def().harness.display_name;
        let mode = mode_name(self.permission_mode());
        let notice = Notice {
            event: NoticeEvent::INFO,
            text: format!("{name} did not switch to {mode}: {reason}"),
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
