use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_garden::crew;
use attn_protocol::{
    CrewRenameMessage, CrewRenameResult, CrewRenameResultMessage, ProfileRef, SessionID,
};
use attn_rt::bus::Event;
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};

use crate::crew_home::crew_home_named_for;
use crate::prelude::*;
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::daemon::facts::CREW_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::crew_rename_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &CrewRenameMessage| {
            Box::pin(d.require_crew_request(
                profile,
                profile_asked(&m.profile_id),
                m.source_session_id.as_ref().map(SessionID::as_str),
                &m.member,
            ))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(
                |d: &Daemon, client: &Arc<WsClient>, m: &CrewRenameMessage, refusal: &Refusal| {
                    let refused = CrewRenameResultMessage {
                        request_id: m.request_id.clone().unwrap_or_default(),
                        error: Some(refusal.reason().into()),
                        ..CrewRenameResultMessage::new()
                    };
                    d.send_to_client(client, &refused);
                },
            ),
            ..Rules::default()
        },
    );
}

pub struct Renaming {
    previous: String,
    moved_home: Option<String>,
    home_moves_at_start: bool,
}

#[methods]
impl Daemon {
    async fn crew_rename_app(self: Arc<Self>, from: From<Self>, m: CrewRenameMessage) {
        let asker = CrewAsker {
            session: m
                .source_session_id
                .map(SessionID::into_inner)
                .unwrap_or_default(),
            profile: ProfileRef::new(&from.profile),
        };
        let renamed = self.crew_rename(&asker, &m.member, &m.name).await;
        let mut answer = CrewRenameResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            success: renamed.is_ok(),
            ..CrewRenameResultMessage::new()
        };
        match renamed {
            Ok(renamed) => answer.result = Some(renamed),
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    pub(super) async fn crew_rename(
        self: &Arc<Self>,
        asker: &CrewAsker,
        named: &str,
        name: &str,
    ) -> Result<CrewRenameResult, HandlerError> {
        let member = self.crew_asked_member(asker, named).await?;
        let _starting = self.crew.starts.lock().await;
        let name = name.trim();
        match member.chief {
            true => crew::validate_chief_name(name)?,
            false => crew::validate_name(name)?,
        }
        let renamed = self.rename_crew_member(&member.id, name).await?;
        self.publish_arrangement_changed(&member.profile_id).await;
        self.logf(&format!(
            "crew: member {} renamed from {} to {name}",
            member.id, renamed.previous
        ));
        let mut result = CrewRenameResult {
            member: member.id.clone(),
            name: name.into(),
            previous_name: renamed.previous,
            home_dir: renamed.moved_home,
            home_moves_at_start: renamed.home_moves_at_start.then_some(true),
            session_id: None,
        };
        if self.crew_binding_live(&member).await {
            let session = member.binding_session;
            match self.rename_session(session.as_str(), name, "").await {
                Ok(()) => result.session_id = Some(session),
                Err(err) => self.logf(&format!(
                    "crew: {name}'s session {session} keeps its label: {err}"
                )),
            }
        }
        Ok(result)
    }

    async fn rename_crew_member(&self, key: &str, name: &str) -> Result<Renaming, HandlerError> {
        let member = self.crew_member(key).await?;
        let home_fits = member.in_data_dir() || crew_home_named_for(&member.home, name);
        if home_fits || self.crew_binding_live(&member).await {
            let updated = vec![Event::new(CREW_UPDATED, &member.id)];
            let previous = self
                .store
                .rename_crew_member(&member.id, name, updated)
                .await?;
            self.announce_committed().await;
            return Ok(Renaming {
                previous,
                moved_home: None,
                home_moves_at_start: !home_fits,
            });
        }
        let holder = self.crew_member_in(&member.profile_id, name).await?;
        if let Some(holder) = holder.filter(|holder| holder.id != member.id) {
            return Err(format!(
                "the name {} is already taken by {} in this profile",
                quote(name),
                holder.name
            )
            .into());
        }
        let parent = filepath::dir(&member.home);
        let moved = self
            .relocate_crew_home(&member, &parent, name, Some(name))
            .await?;
        Ok(Renaming {
            previous: moved.previous_name,
            moved_home: Some(moved.member.home),
            home_moves_at_start: false,
        })
    }
}
