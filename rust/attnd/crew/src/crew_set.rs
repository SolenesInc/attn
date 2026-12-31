use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_garden::crew::{Bytes, COLLECTION_MEMBERS, Member, NAMESPACE, parse_icon, parse_icon_svg};
use attn_harness::harness::Kind;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{CrewSetMessage, CrewSetResultMessage, HarnessModel, ProfileRef, SessionID};
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};
use attn_rt::{CancelCtx, files};

use crate::chief_member::crew_alias;
use crate::crew_paths::resolve_crew_recorded_dir;
use crate::launch_desktops::store_launch_setting;
use crate::prelude::*;
use attnd_base::crew::crew_set::SetMember;
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::plugins::harness_models::ModelScope;

pub(super) const CHANGED_SINCE_READ: &str =
    "the member changed after it was read; reconcile the returned revision and retry";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::crew_set_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &CrewSetMessage| {
            Box::pin(async move {
                let (client, session) = (
                    profile_asked(&m.profile_id),
                    m.source_session_id.as_ref().map(SessionID::as_str),
                );
                d.require_crew_request(profile, client, session, &m.member)
                    .await?;
                let setting = m.launch_desktop_setting.as_ref();
                let desktop = setting.and_then(|setting| setting.desktop_id.as_deref());
                d.require_desktop_in_profile(profile, desktop.unwrap_or_default())
                    .await
            })
        }),
        Recovery::Served,
        Rules {
            refuses: Some(
                |d: &Daemon, client: &Arc<WsClient>, m: &CrewSetMessage, refusal: &Refusal| {
                    let refused = CrewSetResultMessage {
                        request_id: m.request_id.clone().unwrap_or_default(),
                        error: Some(refusal.reason().into()),
                        ..CrewSetResultMessage::new()
                    };
                    d.send_to_client(client, &refused);
                },
            ),
            ..Rules::default()
        },
    );
}

pub(super) fn changes_launch(asked: &CrewSetMessage) -> bool {
    asked.cwd.is_some()
        || asked.agent.is_some()
        || asked.kind.is_some()
        || asked.model.is_some()
        || asked.effort.is_some()
        || asked.awareness_dirs.is_some()
        || asked.clear_awareness_dirs.is_some()
        || asked.notebook_root.is_some()
        || asked.launch_desktop.is_some()
        || asked.launch_desktop_name.is_some()
        || asked.launch_desktop_setting.is_some()
        || asked.icon.is_some()
        || asked.icon_svg.is_some()
}

fn invalid(why: impl Into<String>) -> HandlerError {
    RefusedError::new(REFUSAL_INVALID_INPUT, why).into()
}

fn signed_out(model: &HarnessModel) -> bool {
    model.access == attn_protocol::ModelCapabilitySupport::Unsupported
}

#[methods]
impl Daemon {
    async fn crew_set_app(self: Arc<Self>, from: From<Self>, m: CrewSetMessage) {
        let request_id = m.request_id.clone().unwrap_or_default();
        let mut answer = CrewSetResultMessage::new();
        if request_id.trim().is_empty() {
            answer.error = Some("missing request id".into());
            self.send_to_client(&from.client, &answer);
            return;
        }
        answer.request_id = request_id;
        let asker = CrewAsker {
            session: m
                .source_session_id
                .clone()
                .map(SessionID::into_inner)
                .unwrap_or_default(),
            profile: ProfileRef::new(&from.profile),
        };
        match self.crew_set(&asker, &m).await {
            Ok(set) => {
                answer.success = !set.conflict;
                answer.conflict = set.conflict;
                answer.error = set.conflict.then(|| CHANGED_SINCE_READ.into());
                answer.member = Some(set.member);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    pub async fn crew_set(
        self: &Arc<Self>,
        asker: &CrewAsker,
        asked: &CrewSetMessage,
    ) -> Result<SetMember, HandlerError> {
        self.documents
            .collection(NAMESPACE, COLLECTION_MEMBERS)
            .await?;
        if asked.home.is_some() && changes_launch(asked) {
            return Err("--home is a change of its own; run it without other settings".into());
        }
        let key = self.crew_asked_member(asker, &asked.member).await?.id;
        loop {
            let _starting = match asked.notebook_root {
                Some(_) => Some(self.crew.starts.lock().await),
                None => None,
            };
            let (member, revision) = self.crew_member_record(&key).await?;
            if asked
                .expected_revision
                .is_some_and(|expected| expected != revision)
            {
                return Ok(self.set_member(&member, revision, true).await);
            }
            let mut setting = store_launch_setting(asked.launch_desktop_setting.as_ref());
            if let Some(reference) = &asked.launch_desktop {
                let item = Some(&member.name).filter(|name| !name.is_empty());
                let chosen = self.launch_desktop_from_ref(
                    &member.profile_id,
                    item.unwrap_or(&member.id),
                    reference,
                    asked.launch_desktop_name.as_deref(),
                );
                setting = Some(chosen.await?);
            }
            if let Some(home) = &asked.home {
                let (member, revision) = self.repoint_crew_home(member, revision, home).await?;
                return Ok(self.set_member(&member, revision, false).await);
            }
            let (before, mut expected) = (member.clone(), revision);
            let mut member = self.with_crew_settings(member, asked).await?;
            if let Some(root) = &asked.notebook_root {
                let (placed, revision) = self.place_chief_notebook(before, revision, root).await?;
                member.home = placed.home;
                if asked.cwd.is_none() {
                    member.cwd = placed.cwd;
                }
                if asked.awareness_dirs.is_none() && asked.clear_awareness_dirs != Some(true) {
                    member.awareness_dirs = placed.awareness_dirs;
                }
                expected = revision;
            }
            let shows_elsewhere = setting.is_some();
            let written = self
                .commit_crew_member(&member, expected, setting, Vec::new())
                .await;
            match written {
                Ok(revision) => {
                    self.announce_committed().await;
                    if shows_elsewhere {
                        self.publish_arrangement_changed(&member.profile_id).await;
                    }
                    return Ok(self.set_member(&member, revision, false).await);
                }
                Err(err) if !err.is(attn_store::Kind::Conflict) => return Err(err.into()),
                Err(_) if asked.expected_revision.is_some() => {
                    let (member, revision) = self.crew_member_record(&key).await?;
                    return Ok(self.set_member(&member, revision, true).await);
                }
                Err(_) => {}
            }
        }
    }

    async fn set_member(&self, member: &Member, revision: i64, conflict: bool) -> SetMember {
        SetMember {
            member: self.crew_member_wire(member, revision).await,
            conflict,
        }
    }

    async fn crew_recorded_dir(&self, dir: &str) -> Result<String, String> {
        let (data_root, dir) = (self.data_root_text(), dir.to_string());
        files::outside(move |fs| resolve_crew_recorded_dir(fs, &data_root, &dir)).await
    }

    async fn with_crew_settings(
        self: &Arc<Self>,
        mut member: Member,
        asked: &CrewSetMessage,
    ) -> Result<Member, HandlerError> {
        if let Some(cwd) = &asked.cwd {
            member.cwd = self.crew_recorded_dir(cwd).await?.into();
        }
        let ran_on = (member.harness(), member.session_kind().clone());
        let ran_model = member.model.clone();
        if let Some(agent) = &asked.agent {
            if agent.trim().is_empty() {
                return Err(invalid(format!(
                    "{} needs a harness; pick one with {{attn crew set {} --agent <harness>}}",
                    member.name,
                    crew_alias(&member)
                )));
            }
            member.agent = to_lower(agent).trim().into();
        }
        if let Some(kind) = &asked.kind {
            member.kind = kind.clone();
        }
        let moved = !equal_fold(&ran_on.0, &member.harness()) || ran_on.1 != *member.session_kind();
        if moved {
            member.model.clear();
            member.effort.clear();
        }
        if let Some(model) = &asked.model {
            member.model = model.trim().into();
        }
        if let Some(effort) = &asked.effort {
            member.effort = to_lower(effort).trim().into();
        }
        let given =
            |text: &Option<String>| text.as_ref().is_some_and(|text| !text.trim().is_empty());
        let selects = asked.agent.is_some()
            || asked.kind.is_some()
            || asked.model.is_some()
            || asked.effort.is_some();
        if selects {
            let require_available = asked.kind.is_some()
                || given(&asked.agent)
                || given(&asked.model)
                || given(&asked.effort);
            self.validate_crew_launch_selection(&member, require_available)
                .await?;
        }
        if (moved || member.model != ran_model)
            && let Some(kind) = Kind::from_wire(member.session_kind())
        {
            let target = LaunchTarget {
                host: String::new(),
                profile: member.profile_id.clone(),
                harness: member.harness(),
                kind,
            };
            self.accept_saved_model(&CancelCtx::background(), &target, &member.model)
                .await?;
        }
        self.draw_crew_icon(&mut member, asked).await?;
        if asked.clear_awareness_dirs == Some(true) {
            member.awareness_dirs.clear();
        } else if let Some(asked) = &asked.awareness_dirs {
            let mut dirs = Vec::with_capacity(asked.len());
            for dir in asked {
                let kept = member.awareness_dirs.contains(dir);
                let dir = match kept {
                    true => dir.clone(),
                    false => self.crew_recorded_dir(dir).await?,
                };
                if kept || !dir.is_empty() {
                    dirs.push(dir);
                }
            }
            member.awareness_dirs = dirs;
        }
        Ok(member)
    }

    async fn draw_crew_icon(
        &self,
        member: &mut Member,
        asked: &CrewSetMessage,
    ) -> Result<(), HandlerError> {
        match (&asked.icon, &asked.icon_svg) {
            (Some(_), Some(_)) => return Err(invalid("pass an icon or an SVG, not both")),
            (Some(icon), None) => {
                member.icon = parse_icon(icon).map_err(invalid)?;
                member.icon_svg.clear();
                member.icon_png = Default::default();
            }
            (None, Some(svg)) => {
                let svg = svg.clone();
                let drawing = files::outside(move |_| parse_icon_svg(&svg)).await;
                let drawing = drawing.map_err(invalid)?;
                member.icon.clear();
                member.icon_svg = drawing.svg;
                member.icon_png = Bytes(drawing.png);
            }
            (None, None) => {}
        }
        Ok(())
    }

    /// Refuses a harness, a model or an effort that the member could not start with.
    pub(super) async fn validate_crew_launch_selection(
        self: &Arc<Self>,
        member: &Member,
        require_available: bool,
    ) -> Result<(), HandlerError> {
        let agent = member.harness();
        let kind = Kind::from_wire(member.session_kind());
        let listed = self.delegation_harnesses().await.into_iter();
        let harness = listed.into_iter().find(|harness| harness.id == agent);
        let adapter = harness.and_then(|harness| match kind? {
            Kind::Terminal => harness.terminal,
            Kind::Chat => harness.chat,
        });
        let (Some(adapter), Some(kind)) = (adapter, kind) else {
            return Err(format!(
                "agent {} is not available; the harness catalog names what this daemon can launch",
                quote(&agent)
            )
            .into());
        };
        if require_available && !adapter.available() {
            return Err(format!(
                "agent {} is installed but its executable or driver is unavailable",
                quote(&agent)
            )
            .into());
        }
        let (model, effort) = (&member.model, &member.effort);
        self.validate_harness_model_effort(&agent, kind, model, effort)?;
        if model.is_empty() || !adapter.options.discovery || !adapter.available() {
            return Ok(());
        }
        let scope = ModelScope {
            profile: member.profile_id.clone(),
            harness: agent.clone(),
            kind: kind.as_str().into(),
        };
        let ctx = CancelCtx::background();
        let found = self.harness_model(&ctx, &scope, model, signed_out).await;
        let Ok(Some(found)) = found else {
            return Ok(());
        };
        if signed_out(&found) {
            return Err(format!("model {} is unavailable: {}", quote(model), found.detail).into());
        }
        let levels = &found.effort_levels;
        let takes_effort = found.effort_support
            != attn_protocol::ModelCapabilitySupport::Unsupported
            && (levels.is_empty() || levels.contains(effort));
        if !effort.is_empty() && !takes_effort {
            return Err(format!(
                "model {} does not support effort {}",
                quote(model),
                quote(effort)
            )
            .into());
        }
        Ok(())
    }
}
