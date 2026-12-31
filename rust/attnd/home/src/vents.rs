//! Vents: what an agent says went wrong while it worked, kept for the user and sent on only when they choose.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_foundation::setting::Stage;
use attn_foundation::who::Actor;
use attn_foundation::{setting, shortid};
use attn_garden::garden::{Ask, Verb};
use attn_machine::analytics::{Build, RECORD_LINE_LIMIT, Record, Stream, VENT_TEXT_LIMIT};
use attn_machine::jobs::{Failure, HandlerConfig, Job, encode};
use attn_protocol::go_values::{REFUSAL_LIMIT, REFUSAL_WRONG_STATE};
use attn_protocol::{
    PlantVentSeedMessage, PlantVentSeedResultMessage, Seed, Session, SessionID,
    SetVentDismissedMessage, SetVentDismissedResultMessage, SetVentKindMessage,
    SetVentKindResultMessage, SetVentSendMessage, SetVentSendResultMessage, UnplantVentSeedMessage,
    UnplantVentSeedResultMessage, Vent as ShownVent, VentContext, VentKind, VentSend,
    VentWithdrawResult,
};
use attn_rt::bus::Event;
use attn_rt::golang::{parse_rfc3339, quote, rfc3339, rfc3339_nano};
use attn_rt::receive::{Beside, Denied, From, Holds, Recovery, Rules, within_profile};
use attn_rt::{CancelCtx, golang};
use attn_store::{AddVentError, Kind, StoreError, Vent};
use serde::Serialize;
use serde_json::{Map, json};

use crate::prelude::*;
use attnd_base::daemon::facts::VENT_CHANGED;
use attnd_base::garden::beds::PlantedFrom;
use attnd_base::garden::planting::NewSeed;
use attnd_base::garden::transitions::MoveAsked;
use attnd_base::home::vents::{VENTS_UPDATED, VentLaunch};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const PRUNE: &str = "vents_prune";

// Go's own numbers, unmeasured there too.
const PRUNE_EVERY: Duration = Duration::from_secs(60 * 60);

const PRUNE_TIMEOUT: Duration = Duration::from_secs(60);

const RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

const SEED_TITLE_CHARS: usize = 100;

const UNPLANT_REASON: &str = "Planted from a vent by mistake";

macro_rules! vent_command {
    ($f:expr, $run:expr, $way:expr, $message:ty, $result:ident) => {
        $f.commands.app(
            $run,
            $way,
            within_profile(|d: &Daemon, profile, m: &$message| {
                Box::pin(d.require_vent_in_profile(profile, &m.vent_id))
            }),
            Recovery::Served,
            Rules {
                refuses: Some(|d, client, m: &$message, refusal| {
                    let result = $result {
                        request_id: m.request_id.clone(),
                        vent_id: m.vent_id.clone(),
                        error: Some(refusal.reason().into()),
                        ..$result::new()
                    };
                    d.send_to_client(client, &result);
                }),
                ..Rules::default()
            },
        );
    };
}

pub fn register(f: &mut Features) {
    vent_command!(
        f,
        Daemon::handle_set_vent_send,
        Beside,
        SetVentSendMessage,
        SetVentSendResultMessage
    );
    vent_command!(
        f,
        Daemon::handle_set_vent_kind,
        Beside,
        SetVentKindMessage,
        SetVentKindResultMessage
    );
    vent_command!(
        f,
        Daemon::handle_set_vent_dismissed,
        Holds,
        SetVentDismissedMessage,
        SetVentDismissedResultMessage
    );
    vent_command!(
        f,
        Daemon::handle_plant_vent_seed,
        Holds,
        PlantVentSeedMessage,
        PlantVentSeedResultMessage
    );
    vent_command!(
        f,
        Daemon::handle_unplant_vent_seed,
        Holds,
        UnplantVentSeedMessage,
        UnplantVentSeedResultMessage
    );
    f.cron(
        PRUNE,
        Runs::AtHome,
        |_| Some(PRUNE_EVERY),
        HandlerConfig {
            timeout: PRUNE_TIMEOUT,
            ..HandlerConfig::default()
        },
        Daemon::prune_vents,
    );
    f.snapshot(VENTS_UPDATED, |d, profile| async move {
        let vents = json!(d.shown_vents(&profile).await);
        Ok(Map::from_iter([
            ("profile_id".into(), json!(profile)),
            ("vents".into(), vents),
        ]))
    });
    f.first_screen(|d, profile| async move {
        let vents = d.shown_vents(&profile).await;
        let shown = (!vents.is_empty()).then(|| ("vents".into(), json!(vents)));
        Ok(shown.into_iter().collect())
    });
    f.projections.on([VENT_CHANGED], |d, _| async move {
        d.project_snapshot(VENTS_UPDATED).await;
    });
}

fn changed(id: &str) -> Vec<Event> {
    vec![Event::new(VENT_CHANGED, id)]
}

#[methods]
impl Daemon {
    async fn require_vent_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied> {
        let id = id.trim();
        if id.is_empty() {
            return Ok(());
        }
        match self
            .store
            .across_profiles("vent profile guard checks vent ownership")
            .vent(id)
            .await
        {
            Ok(vent) if !vent.profile_id.is_empty() && vent.profile_id != selected => Err(Denied {
                reason: format!("no vent {id}"),
                refusal: None,
            }),
            _ => Ok(()),
        }
    }

    pub async fn launch_vent_intent(&self, session: &str) -> VentLaunch {
        if let Some(intent) = self.store.launch_intent(session).await {
            return VentLaunch {
                vent: intent.vent,
                tool_vents: intent.tool_vents,
                experimental: intent.experimental,
            };
        }
        let vent = self.analytics_enabled();
        VentLaunch {
            vent,
            tool_vents: vent && self.on(&setting::ANALYTICS_TOOL_VENTS),
            experimental: self.experimental_settings_on().await,
        }
    }

    async fn experimental_settings_on(&self) -> Vec<String> {
        let mut on = Vec::new();
        for spec in setting::all().filter(|spec| spec.info.stage == Stage::Experimental) {
            let value = self.setting_value(spec, &spec.key, None::<&BTreeMap<_, _>>, "");
            if setting::parse_bool(&value.await) {
                on.push(spec.key.to_string());
            }
        }
        on
    }

    pub(super) async fn vent(
        &self,
        session: &str,
        kind: &str,
        text: &str,
    ) -> Result<ShownVent, HandlerError> {
        let vent = self.record_vent(session, kind, text).await?;
        Ok(shown(self.share_vent(vent).await))
    }

    /// Tells the maintainers of a fault that the daemon found in itself. The text must name nothing of the user.
    pub async fn vent_own_fault(&self, profile: &str, text: &str) {
        if !self.enrollment_status().is_home() || !self.analytics_enabled() {
            return;
        }
        let id = shortid::new("v-");
        let vent = Vent {
            profile_id: profile.into(),
            kind: VentKind::Attn,
            text: text.into(),
            turn: id.clone(),
            context: VentContext {
                session_label: "attn".into(),
                build: self.analytics_build(),
                ..VentContext::default()
            },
            created_at: Some(self.clock.wall()),
            id,
            ..Vent::default()
        };
        match self.store.add_vent(vent.clone(), changed(&vent.id)).await {
            Ok(()) => {
                self.share_vent(vent).await;
            }
            Err(err) => self.logf(&format!("vent of the daemon: {err}")),
        }
    }

    async fn share_vent(&self, mut vent: Vent) -> Vent {
        if vent.kind == VentKind::Attn
            && self.analytics_sharing()
            && self.on(&setting::ANALYTICS_SHARE_VENTS)
        {
            match self.queue_vent_record(&vent, Vec::new()).await {
                Ok(()) => vent.queued = true,
                Err(err) => {
                    self.logf(&format!("vent {}: queueing its record: {err}", vent.id));
                }
            }
        }
        self.announce_committed().await;
        vent
    }

    async fn queue_vent_record(&self, vent: &Vent, facts: Vec<Event>) -> Result<(), String> {
        let id = &vent.id;
        if vent.kind != VentKind::Attn {
            return Err(format!(
                "vent {id} is about the agent's other tools, so it stays on this machine. File it under attn first if it is about attn"
            ));
        }
        let record = record_of(vent).map_err(|err| err.to_string())?;
        let line = golang::json(&record).map_err(|err| err.to_string())?;
        if line.len() > RECORD_LINE_LIMIT {
            return Err(format!(
                "vent {id} cannot be sent: attn-ingest takes records of up to {RECORD_LINE_LIMIT} bytes, and this vent's record is {}",
                line.len()
            ));
        }
        let build = vent.context.build.clone();
        match self.store.queue_vent_record(id, record, build, facts).await {
            Err(err) if err.is(Kind::VentSent) => Err(format!("vent {id} was already sent")),
            Err(err) => Err(err.to_string()),
            Ok(false) if vent.withdrawn_at.is_some() => Err(format!(
                "vent {id} was withdrawn by its agent, so there is nothing to send"
            )),
            Ok(_) => Ok(()),
        }
    }

    async fn unqueue_vent_record(&self, id: &str) -> Result<bool, String> {
        let _run = self.home.analytics.upload.run.lock().await;
        let unqueued = self.store.unqueue_vent_record(id, changed(id)).await;
        unqueued.map_err(|err| match err.kind() {
            Kind::VentSent => format!(
                "vent {id} was already sent to attn's maintainers, so it cannot be kept here"
            ),
            _ => err.to_string(),
        })
    }

    async fn handle_set_vent_send(self: Arc<Self>, from: From<Self>, m: SetVentSendMessage) {
        let done = self
            .set_vent_send(m.vent_id.trim(), m.send, &from.profile)
            .await;
        let result = SetVentSendResultMessage {
            request_id: m.request_id,
            vent_id: m.vent_id,
            success: done.is_ok(),
            error: done.err().map(|err| err.to_string()),
            ..SetVentSendResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn set_vent_send(&self, id: &str, send: bool, profile: &str) -> Result<(), String> {
        let vent = self.profile_vent(id, profile).await?;
        if send {
            if vent.queued {
                return Ok(());
            }
            self.queue_vent_record(&vent, changed(id)).await?;
        } else if !self.unqueue_vent_record(id).await? {
            return Ok(());
        }
        self.announce_committed().await;
        Ok(())
    }

    async fn handle_set_vent_kind(self: Arc<Self>, from: From<Self>, m: SetVentKindMessage) {
        let done = self
            .set_vent_kind(m.vent_id.trim(), m.kind.as_str(), &from.profile)
            .await;
        let result = SetVentKindResultMessage {
            request_id: m.request_id,
            vent_id: m.vent_id,
            success: done.is_ok(),
            error: done.err().map(|err| err.to_string()),
            ..SetVentKindResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn set_vent_kind(&self, id: &str, kind: &str, profile: &str) -> Result<(), HandlerError> {
        if VentKind::parse_known(kind).is_none() {
            return Err(format!("{} is not a vent kind: use attn or tools", quote(kind)).into());
        }
        self.profile_vent(id, profile).await?;
        let filed = {
            let _run = self.home.analytics.upload.run.lock().await;
            let store = self.store.for_profile(profile);
            store.set_vent_kind(id, kind, changed(id)).await
        };
        match filed {
            Err(err) if err.is(Kind::VentSent) => {
                let refusal = format!(
                    "vent {id} was already sent to attn's maintainers, so its kind stays attn"
                );
                Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into())
            }
            Err(err) => Err(err.into()),
            Ok(false) => Ok(()),
            Ok(true) => {
                self.announce_committed().await;
                Ok(())
            }
        }
    }

    async fn record_vent(
        &self,
        session_id: &str,
        kind: &str,
        text: &str,
    ) -> Result<Vent, HandlerError> {
        let session = match session_id {
            "" => None,
            id => {
                self.store
                    .across_profiles("vent recorder loads calling session to resolve its profile")
                    .session(id)
                    .await
            }
        };
        let Some(session) = session else {
            return Err(format!("session {} is not live in attn", quote(session_id)).into());
        };
        if !self.analytics_enabled() {
            return Err("usage analytics is off, so attn records no vents. Keep working".into());
        }
        let launch = self.launch_vent_intent(session_id).await;
        if !launch.vent {
            return Err("this session launched while usage analytics was off, so it cannot vent. Keep working".into());
        }
        let kind = match VentKind::parse_known(kind) {
            Some(VentKind::Attn) => VentKind::Attn,
            Some(VentKind::Tools)
                if self.on(&setting::ANALYTICS_TOOL_VENTS) && launch.tool_vents =>
            {
                VentKind::Tools
            }
            Some(VentKind::Tools) => {
                return Err(format!(
                    "tool vents are off for this session ({}), so it vents only about attn itself. Keep working",
                    setting::ANALYTICS_TOOL_VENTS.key
                )
                .into());
            }
            _ => {
                return Err(format!(
                    "{} is not a vent kind: a vent is about attn or about your other tools",
                    quote(kind)
                )
                .into());
            }
        };
        let text = text.trim();
        if text.is_empty() {
            return Err(
                "the vent is empty: say what happened, what you expected and what you did instead"
                    .into(),
            );
        }
        if text.len() > VENT_TEXT_LIMIT {
            return Err(format!(
                "the limit is {VENT_TEXT_LIMIT} bytes of text, and this vent has {}. Keep it to what happened, what you expected and what you did instead",
                text.len()
            )
            .into());
        }
        let vent = Vent {
            id: shortid::new("v-"),
            profile_id: session.profile_id.to_string(),
            session_id: SessionID::new(session_id),
            kind,
            text: text.into(),
            turn: self.vent_turn(session_id).await,
            context: self.vent_context(&session, launch.experimental).await,
            created_at: Some(self.clock.wall()),
            ..Vent::default()
        };
        match self.store.add_vent(vent.clone(), changed(&vent.id)).await {
            Ok(()) => Ok(vent),
            Err(AddVentError::TurnTaken(taken)) => {
                let refusal = format!(
                    "the limit is 1 vent per turn, and this turn already has {taken}. Withdraw it ({{attn vent withdraw {taken}}}) and send one vent that covers both"
                );
                Err(RefusedError::new(REFUSAL_LIMIT, refusal).into())
            }
            Err(AddVentError::Store(err)) => Err(err.into()),
        }
    }

    /// The turn that a session is in: when this daemon started, and the number of the session's run under it.
    async fn vent_turn(&self, session: &str) -> String {
        let started = self.run.get();
        let started = started.and_then(|run| parse_rfc3339(&run.this.started_at));
        let started = started.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        let run = self.session_runtime_view(session).await;
        let run = run.map(|view| view.run);
        format!(
            "{}:{}",
            started.unwrap_or_default().as_nanos(),
            run.unwrap_or_default()
        )
    }

    async fn vent_context(&self, session: &Session, experimental: Vec<String>) -> VentContext {
        let intent = self.store.launch_intent(session.id.as_str()).await;
        let models = self
            .session_models(session, &intent.unwrap_or_default())
            .await;
        let given = |text: String| Some(text).filter(|text| !text.is_empty());
        VentContext {
            session_label: session.label.clone(),
            harness: session.agent.clone(),
            build: self.analytics_build(),
            experimental,
            model: given(models.reported),
            model_requested: given(models.requested),
            seed_id: self.dispatch_crown(session.id.as_str()).await,
            transcript: self.inspectable_transcript(session).await,
            harness_version: given(self.harness_version(session).await),
        }
    }

    pub(super) async fn withdraw_vent(
        &self,
        session: &str,
        id: &str,
    ) -> Result<VentWithdrawResult, HandlerError> {
        let id = id.trim();
        let withdrawn = {
            let _run = self.home.analytics.upload.run.lock().await;
            let (session, now) = (SessionID::new(session), self.clock.wall());
            self.store
                .withdraw_vent(&session, id, now, changed(id))
                .await?
        };
        if !withdrawn {
            return Err(format!("{id} is not a vent this session can withdraw").into());
        }
        self.announce_committed().await;
        Ok(VentWithdrawResult { id: id.into() })
    }

    async fn handle_set_vent_dismissed(
        self: Arc<Self>,
        from: From<Self>,
        m: SetVentDismissedMessage,
    ) {
        let done = self
            .set_vent_dismissed(m.vent_id.trim(), m.dismissed, &from.profile)
            .await;
        let result = SetVentDismissedResultMessage {
            request_id: m.request_id,
            vent_id: m.vent_id,
            success: done.is_ok(),
            error: done.err().map(|err| err.to_string()),
            ..SetVentDismissedResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn profile_vent(&self, id: &str, profile: &str) -> Result<Vent, String> {
        let missing = || format!("no vent {id} in this profile");
        match self.store.for_profile(profile).vent(id).await {
            Ok(vent) if vent.profile_id == profile => Ok(vent),
            Ok(_) => Err(missing()),
            Err(err) if err.is(Kind::VentNotFound) => Err(missing()),
            Err(err) => Err(err.to_string()),
        }
    }

    async fn announce_vent_change(&self, made: Result<bool, StoreError>) -> Result<(), String> {
        if made.map_err(|err| err.to_string())? {
            self.announce_committed().await;
        }
        Ok(())
    }

    async fn set_vent_dismissed(
        &self,
        id: &str,
        dismissed: bool,
        profile: &str,
    ) -> Result<(), String> {
        self.profile_vent(id, profile).await?;
        let store = self.store.for_profile(profile);
        let made = store.set_vent_dismissed(id, dismissed, self.clock.wall(), changed(id));
        self.announce_vent_change(made.await).await
    }

    async fn handle_plant_vent_seed(self: Arc<Self>, from: From<Self>, m: PlantVentSeedMessage) {
        let id = m.vent_id.trim();
        let mut result = PlantVentSeedResultMessage {
            request_id: m.request_id,
            vent_id: m.vent_id.clone(),
            ..PlantVentSeedResultMessage::new()
        };
        match self.plant_vent_seed(id, &from.profile).await {
            Ok(seed) => {
                result.success = true;
                result.seed = Some(seed);
            }
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn plant_vent_seed(self: &Arc<Self>, id: &str, profile: &str) -> Result<Seed, String> {
        let vent = self.profile_vent(id, profile).await?;
        if vent.withdrawn_at.is_some() {
            return Err(format!(
                "vent {id} was withdrawn by its agent, so there is nothing to plant"
            ));
        }
        if !vent.planted_seed_id.is_empty() {
            return Err(format!(
                "vent {id} already planted seed {}",
                vent.planted_seed_id
            ));
        }
        let (title, body) = (seed_title(&vent.text), seed_body(&vent));
        let asked = NewSeed {
            title,
            body,
            from: PlantedFrom {
                profile_id: vent.profile_id.clone(),
                ..PlantedFrom::default()
            },
            ..NewSeed::default()
        };
        let planted = self
            .plant_seed(&CancelCtx::background(), asked, Some(Actor::USER))
            .await;
        let seed = planted.map_err(|err| format!("seed plant: {err}"))?.seed;
        let store = self.store.for_profile(profile);
        let linked = store.set_vent_planted(id, &seed.id, changed(id)).await;
        let linked = linked.map_err(|err| {
            format!(
                "planted {} but could not link it to vent {id}: {err}",
                seed.id
            )
        });
        if linked? {
            self.announce_committed().await;
        }
        Ok(seed)
    }

    async fn handle_unplant_vent_seed(
        self: Arc<Self>,
        from: From<Self>,
        m: UnplantVentSeedMessage,
    ) {
        let done = self
            .unplant_vent_seed(m.vent_id.trim(), &from.profile)
            .await;
        let result = UnplantVentSeedResultMessage {
            request_id: m.request_id,
            vent_id: m.vent_id,
            success: done.is_ok(),
            error: done.err().map(|err| err.to_string()),
            ..UnplantVentSeedResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn unplant_vent_seed(self: &Arc<Self>, id: &str, profile: &str) -> Result<(), String> {
        let vent = self.profile_vent(id, profile).await?;
        let seed = &vent.planted_seed_id;
        if seed.is_empty() {
            return Err(format!("vent {id} has no planted seed"));
        }
        let withered = self.move_seed(MoveAsked {
            id: seed,
            verb: Verb::Wither,
            ask: Ask {
                reason: UNPLANT_REASON.into(),
                ..Ask::default()
            },
            comment: "",
            expected: None,
        });
        let withered = withered.await;
        withered.map_err(|err| format!("withering {seed}: {err}"))?;
        let store = self.store.for_profile(profile);
        let made = store.clear_vent_planted(id, seed, changed(id)).await;
        self.announce_vent_change(made).await
    }

    pub(super) async fn announce_deleted_vents(&self, vents: &[Vent]) {
        if !vents.is_empty() {
            self.announce_committed().await;
        }
    }

    async fn shown_vents(&self, profile: &str) -> Vec<ShownVent> {
        if profile.is_empty() {
            return Vec::new();
        }
        match self.store.vents(profile).await {
            Ok(vents) => vents.into_iter().map(shown).collect(),
            Err(err) => {
                self.logf(&format!("vents snapshot for profile {profile}: {err}"));
                Vec::new()
            }
        }
    }

    async fn prune_vents(self: Arc<Self>, _: CancelCtx, _: Job) -> Result<String, Failure> {
        let before = self.clock.wall() - RETENTION;
        let pruned = self.store.prune_vents(before, VENT_CHANGED).await;
        let pruned = pruned.map_err(|err| format!("pruning vents: {err}"))?;
        self.announce_deleted_vents(&pruned).await;
        encode(&json!({"pruned": pruned.len()}))
    }
}

fn record_of(vent: &Vent) -> serde_json::Result<Record> {
    #[derive(Serialize)]
    struct Props<'a> {
        text: &'a str,
        harness: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        harness_version: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        model: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        model_requested: &'a str,
        turn: &'a str,
        experimental: &'a [String],
        build: &'a Build,
    }
    let context = &vent.context;
    let props = golang::json(&Props {
        text: &vent.text,
        harness: &context.harness,
        harness_version: context.harness_version.as_deref().unwrap_or_default(),
        model: context.model.as_deref().unwrap_or_default(),
        model_requested: context.model_requested.as_deref().unwrap_or_default(),
        turn: &vent.turn,
        experimental: &context.experimental,
        build: &context.build,
    })?;
    Ok(Record {
        stream: Stream(Stream::VENT.into()),
        seq: 0,
        name: "vent".into(),
        subject: String::new(),
        at: vent.created_at.unwrap_or(UNIX_EPOCH),
        bytes: 0,
        props: Some(props),
    })
}

/// The first line of the text, cut at a word when it is long.
fn seed_title(text: &str) -> String {
    let line = text.split('\n').next().unwrap_or_default().trim();
    let Some((end, _)) = line.char_indices().nth(SEED_TITLE_CHARS) else {
        return line.into();
    };
    let cut = &line[..end];
    let cut = match cut.rfind(' ') {
        Some(space) if space > cut.len() / 2 => &cut[..space],
        _ => cut,
    };
    format!("{cut}…")
}

fn joined<const N: usize>(parts: [&str; N], with: &str) -> String {
    let given: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    given.join(with)
}

fn seed_body(vent: &Vent) -> String {
    let context = &vent.context;
    let given = |text: &Option<String>| text.clone().unwrap_or_default();
    let mut agent = joined([&context.harness, &given(&context.harness_version)], " ");
    let model = model_label(&given(&context.model), &given(&context.model_requested));
    if !model.is_empty() {
        agent.push_str(&format!(" · {model}"));
    }
    let build = &context.build;
    let mut built = joined([&build.channel, &build.version, &build.commit], " ");
    if build.dirty {
        built.push_str(", uncommitted changes");
    }
    let mut lines = vec![
        vent.text.clone(),
        String::new(),
        "## Context".into(),
        String::new(),
        format!(
            "- Vent: {}, {}",
            vent.id,
            rfc3339(vent.created_at.unwrap_or(UNIX_EPOCH))
        ),
        format!("- Session: {}", context.session_label),
        format!("- Agent: {agent}"),
        format!("- Build: {built}"),
    ];
    let seed = given(&context.seed_id);
    if !seed.is_empty() {
        lines.push(format!("- Stake seed: {seed}"));
    }
    if !context.experimental.is_empty() {
        lines.push(format!(
            "- Experimental: {}",
            context.experimental.join(", ")
        ));
    }
    lines.join("\n")
}

fn model_label(reported: &str, requested: &str) -> String {
    if requested.is_empty() || requested == reported {
        reported.into()
    } else if reported.is_empty() {
        format!("requested {requested}")
    } else {
        format!("{reported} (requested {requested})")
    }
}

fn shown(vent: Vent) -> ShownVent {
    let send = match (vent.sent_at, vent.queued) {
        (Some(_), _) => Some(VentSend::Sent),
        (None, true) => Some(VentSend::Queued),
        (None, false) => None,
    };
    ShownVent {
        id: vent.id,
        session_id: vent.session_id,
        kind: vent.kind,
        text: vent.text,
        context: vent.context,
        created_at: rfc3339_nano(vent.created_at.unwrap_or(UNIX_EPOCH)),
        withdrawn_at: vent.withdrawn_at.map(rfc3339_nano),
        dismissed_at: vent.dismissed_at.map(rfc3339_nano),
        planted_seed_id: Some(vent.planted_seed_id).filter(|seed| !seed.is_empty()),
        send,
    }
}
