//! What the app and the control socket ask of the garden, and the answers in their messages.

use std::sync::Arc;

use attn_foundation::protocol::refusal_of;
use attn_foundation::who::Actor;
use attn_protocol::{
    GardenBed, GardenBedDeleteMessage, GardenBedDeleteResultMessage, GardenBedSaveMessage,
    GardenBedSaveResultMessage, GardenPlotGetMessage, GardenPlotReadMessage, GardenSearchMessage,
    GardenSearchResultMessage, GardenSeedsLookupMessage, GardenSeedsLookupResultMessage,
    GardenSeedsPageMessage, GardenSeedsPageResultMessage, ProfileID, ProfileRef,
    SeedAuthorizationMessage, SeedAuthorizationResult, SeedAuthorizationResultMessage,
    SeedBedSetMessage, SeedBedSetResultMessage, SeedCheckMessage, SeedCheckResult,
    SeedCheckResultMessage, SeedDocumentGetMessage, SeedDocumentGetResultMessage,
    SeedFileTransferMessage, SeedFileTransferResult, SeedFileTransferResultMessage,
    SeedNoteMessage, SeedNoteResult, SeedNoteResultMessage, SeedResumeMessage,
    SeedSendToChiefMessage, SeedSendToChiefResult, SeedSendToChiefResultMessage,
    SeedTransitionMessage, SeedTransitionResult, SeedTransitionResultMessage, SeedWaitEndMessage,
    SessionID,
};
use attn_rt::CancelGuard;
use attn_rt::receive::{Denied, From, Reply, SocketCaller, in_order_beside};
use attn_rt::socket::Conn;
use serde::Serialize;
use serde_json::json;

use crate::beds::BedPatch;
use crate::error::failure;
use crate::harvest_when::harvest_when_requested;
use crate::notes::linked_document;
use crate::places::Asker;
use crate::prelude::*;
use attnd_base::garden::error::{Error, Result};
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::scope::Scope;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const NO_PROFILE: &str = "no profile selected";

/// A message about one seed, which names it by id or by slug.
pub trait NamesSeed {
    const RESULT: &'static str;

    fn session(&self) -> Option<&SessionID>;
    fn request_id(&self) -> &str;
    /// The profile that the message names. None for a message that cannot name one.
    fn profile(&mut self) -> Option<&mut Option<ProfileRef>>;
    fn seed(&mut self) -> &mut String;
}

macro_rules! names_seed {
    ($message:ident, $result:literal, $profile:expr, $session:expr, $request:expr) => {
        impl NamesSeed for $message {
            const RESULT: &'static str = $result;

            fn session(&self) -> Option<&SessionID> {
                let session: fn(&$message) -> Option<&SessionID> = $session;
                session(self)
            }

            fn request_id(&self) -> &str {
                let request: fn(&$message) -> &str = $request;
                request(self)
            }

            fn profile(&mut self) -> Option<&mut Option<ProfileRef>> {
                let profile: fn(&mut $message) -> Option<&mut Option<ProfileRef>> = $profile;
                profile(self)
            }

            fn seed(&mut self) -> &mut String {
                &mut self.seed_id
            }
        }
    };
}

names_seed!(
    SeedTransitionMessage,
    "seed_transition_result",
    |m| Some(&mut m.profile_id),
    |m| m.source_session_id.as_ref(),
    |m| m.request_id.as_deref().unwrap_or_default()
);

names_seed!(
    SeedNoteMessage,
    "seed_note_result",
    |m| Some(&mut m.profile_id),
    |m| m.source_session_id.as_ref(),
    |m| m.request_id.as_deref().unwrap_or_default()
);

names_seed!(
    SeedCheckMessage,
    "seed_check_result",
    |m| Some(&mut m.profile_id),
    |m| m.source_session_id.as_ref(),
    |m| m.request_id.as_deref().unwrap_or_default()
);

names_seed!(
    SeedAuthorizationMessage,
    "seed_authorization_result",
    |m| Some(&mut m.profile_id),
    |m| m.source_session_id.as_ref(),
    |m| m.request_id.as_deref().unwrap_or_default()
);

names_seed!(
    SeedDocumentGetMessage,
    "seed_document_get_result",
    |m| Some(&mut m.profile_id),
    |m| m.source_session_id.as_ref(),
    |m| &m.request_id
);

names_seed!(
    SeedFileTransferMessage,
    "seed_file_transfer_result",
    |m| Some(&mut m.profile_id),
    |m| m.source_session_id.as_ref(),
    |m| m.request_id.as_deref().unwrap_or_default()
);

names_seed!(
    SeedSendToChiefMessage,
    "seed_send_to_chief_result",
    |m| Some(&mut m.profile_id),
    |m| m.source_session_id.as_ref(),
    |m| m.request_id.as_deref().unwrap_or_default()
);

names_seed!(
    SeedBedSetMessage,
    "seed_bed_set_result",
    |m| Some(&mut m.profile_id),
    |_| None,
    |m| &m.request_id
);

names_seed!(
    SeedResumeMessage,
    "seed_resume_result",
    |_| None,
    |m| m.source_session_id.as_ref(),
    |m| m.request_id.as_deref().unwrap_or_default()
);

names_seed!(
    SeedWaitEndMessage,
    "seed_wait_end_result",
    |_| None,
    |_| None,
    |m| &m.request_id
);

/// Why a socket command was refused, in the fields of Go's Response.
#[derive(Serialize)]
pub struct Refused {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    refusal: Option<&'static str>,
}

pub type Answer<T> = Reply<T, Refused>;

fn answer<T>(result: Result<T>) -> Answer<T> {
    Reply(result.map_err(|err| Refused {
        refusal: refusal_of(&err),
        error: err.to_string(),
    }))
}

/// The value and the error of a result message, of which one is set.
pub fn outcome<T>(result: Result<T>) -> (Option<T>, Option<String>) {
    match result {
        Ok(value) => (Some(value), None),
        Err(err) => (None, Some(err.to_string())),
    }
}

/// Cancels the work when its caller hangs up, and waits for it to end.
async fn until_hung_up<T>(
    conn: &mut Conn,
    connected: CancelGuard,
    work: impl Future<Output = T>,
) -> T {
    tokio::pin!(work);
    tokio::select! {
        biased;
        done = &mut work => done,
        () = conn.hung_up() => {
            connected.cancel();
            work.await
        }
    }
}

#[methods]
impl Daemon {
    /// Puts the profile of the caller and the id of the seed in the message, and answers with that profile. `selected`
    /// is the profile that an app shows, or the empty string.
    async fn scope_message(
        &self,
        m: &mut impl NamesSeed,
        selected: &str,
        archive: bool,
    ) -> Result<ProfileID> {
        let asked = Scope {
            session: m.session().map(SessionID::to_string).unwrap_or_default(),
            profile: m
                .profile()
                .and_then(|named| named.clone())
                .unwrap_or_default(),
            seed: m.seed().clone(),
            ..Scope::default()
        };
        let scope = self.scope(asked, selected, archive).await?;
        if let Some(named) = m.profile() {
            *named = Some(ProfileRef::new(scope.profile.as_str()));
        }
        *m.seed() = scope.seed;
        Ok(scope.profile)
    }

    /// Scopes the message of an app. When that fails, the app has its answer.
    pub async fn scoped_for_app<M: NamesSeed>(
        &self,
        from: &From<Self>,
        mut m: M,
        archive: bool,
    ) -> Option<(M, ProfileID)> {
        match self.scope_message(&mut m, &from.profile, archive).await {
            Ok(profile) => Some((m, profile)),
            Err(err) => {
                self.send_to_client(&from.client, &json!({"event": M::RESULT, "profile_id": from.profile, "request_id": m.request_id(), "success": false, "error": err.to_string()}));
                None
            }
        }
    }

    /// Scopes the message of a socket's caller, and answers with whom it acts for: the session that the message names,
    /// else the one whose terminal sent it.
    async fn scoped_for_socket<M: NamesSeed>(
        self: &Arc<Self>,
        caller: &SocketCaller,
        m: &mut M,
    ) -> Result<(Option<Actor>, ProfileID)> {
        let profile = self.scope_message(m, &caller.profile, false).await?;
        let named = m.session().map(|session| session.as_str().trim());
        let named = named.filter(|session| !session.is_empty());
        let session = named.unwrap_or(&caller.session);
        Ok((self.session_or_owner(session).await, profile))
    }

    pub async fn seed_transition_from_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SeedTransitionMessage,
    ) {
        let session = m.source_session_id.as_ref().map_or("", SessionID::as_str);
        let session = session.trim().to_string();
        if !harvest_when_requested(&m) || self.session_place(&session).await.outpost().is_empty() {
            return self.answer_seed_transition(from, m).await;
        }
        let order = self.session_order(&session);
        let (life, client) = (self.life.clone(), from.client.clone());
        let work = async move { self.answer_seed_transition(from, m).await };
        in_order_beside(&life, &client, &order, work).await;
    }

    async fn answer_seed_transition(self: &Arc<Self>, from: From<Self>, m: SeedTransitionMessage) {
        let Some((m, _)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let (seed, error) = outcome(self.move_for_app(&m, Actor::USER).await);
        let reply = SeedTransitionResultMessage {
            event: SeedTransitionMessage::RESULT.into(),
            request_id: m.request_id().into(),
            success: error.is_none(),
            seed,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_note_from_app(self: Arc<Self>, from: From<Self>, m: SeedNoteMessage) {
        let Some((m, _)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let asked = NewNote {
            body: &m.body,
            kind: m.kind.as_deref().unwrap_or_default(),
            document: m.document.as_ref().map(linked_document),
            attention_requested: m.ring.unwrap_or_default(),
            cause: SessionID::new(
                m.source_session_id
                    .as_ref()
                    .map_or("", SessionID::as_str)
                    .trim(),
            ),
        };
        let written = self
            .append_seed_note(&m.seed_id, Some(Actor::USER), asked)
            .await;
        let (note, error) = outcome(written);
        let reply = SeedNoteResultMessage {
            event: SeedNoteMessage::RESULT.into(),
            request_id: m.request_id().into(),
            success: error.is_none(),
            note,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_check_from_app(self: Arc<Self>, from: From<Self>, m: SeedCheckMessage) {
        let Some((m, profile)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let moved = self
            .move_check(self.life.ctx(), &m, profile.as_str(), Some(Actor::USER))
            .await;
        let (moved, error) = outcome(moved);
        let (seed, check_id) = moved.map(|moved| (moved.seed, moved.check_id)).unzip();
        let reply = SeedCheckResultMessage {
            event: SeedCheckMessage::RESULT.into(),
            request_id: m.request_id().into(),
            success: error.is_none(),
            seed,
            check_id,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_authorization_from_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SeedAuthorizationMessage,
    ) {
        let Some((m, _)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let (result, error) = outcome(self.seed_authorization(&m, Some(&Actor::USER)).await);
        let reply = SeedAuthorizationResultMessage {
            event: SeedAuthorizationMessage::RESULT.into(),
            request_id: m.request_id().into(),
            success: error.is_none(),
            result,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_document_get(self: Arc<Self>, from: From<Self>, m: SeedDocumentGetMessage) {
        let Some((m, _)) = self.scoped_for_app(&from, m, true).await else {
            return;
        };
        let (document, error) = outcome(self.seed_document(&m.seed_id, m.notes_limit).await);
        let reply = SeedDocumentGetResultMessage {
            event: SeedDocumentGetMessage::RESULT.into(),
            request_id: m.request_id,
            success: error.is_none(),
            document,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_file_transfer_from_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SeedFileTransferMessage,
    ) {
        let Some((m, _)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let user = Some(&Actor::USER);
        let transferred = self.transfer_seed_file(self.life.ctx(), &m, user).await;
        let (result, error) = outcome(transferred);
        let reply = SeedFileTransferResultMessage {
            event: SeedFileTransferMessage::RESULT.into(),
            request_id: m.request_id().into(),
            success: error.is_none(),
            result,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_send_to_chief_from_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SeedSendToChiefMessage,
    ) {
        let Some((m, _)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let sent = self.send_seed_to_chief(&m, &from.profile, Some(&Actor::USER));
        let (result, error) = outcome(sent.await);
        let reply = SeedSendToChiefResultMessage {
            event: SeedSendToChiefMessage::RESULT.into(),
            request_id: m.request_id().into(),
            success: error.is_none(),
            result,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn garden_seeds_page_get(
        self: Arc<Self>,
        from: From<Self>,
        m: GardenSeedsPageMessage,
    ) {
        let page = self.garden_seeds_page(&from.profile, &m).await;
        let error = page.as_ref().err().map(Error::to_string);
        let reply = GardenSeedsPageResultMessage {
            event: "garden_seeds_page_result".into(),
            request_id: m.request_id,
            success: error.is_none(),
            error,
            ..page.unwrap_or_default()
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn garden_seeds_lookup(
        self: Arc<Self>,
        from: From<Self>,
        m: GardenSeedsLookupMessage,
    ) {
        let slugs = m.slugs.unwrap_or_default();
        let found = match self.look_up_seeds(&from.profile, &m.ids, &slugs).await {
            Ok(found) => {
                let seeds = self.seeds_with_bodies(&found.read, &found.seeds).await;
                Ok((seeds, found.resolved_slugs))
            }
            Err(err) => Err(err),
        };
        let (found, error) = outcome(found);
        let (seeds, resolved_slugs) = found.unzip();
        let reply = GardenSeedsLookupResultMessage {
            event: "garden_seeds_lookup_result".into(),
            request_id: m.request_id,
            success: error.is_none(),
            seeds: seeds.unwrap_or_default(),
            resolved_slugs,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    /// Answers nothing when the garden cannot be read, so that the app keeps what it has.
    pub async fn garden_plot_get(self: Arc<Self>, from: From<Self>, m: GardenPlotGetMessage) {
        let read = match self.read_garden(&from.profile).await {
            Ok(read) => read,
            Err(err) => {
                return self.logf(&format!("garden: read the plot {}: {err}", m.seed_id));
            }
        };
        let plot = read.plots().in_plot(&m.seed_id);
        let plot: Vec<_> = plot.into_iter().cloned().collect();
        let seeds = self.seeds_without_bodies(&read, &plot).await;
        let reply = GardenPlotReadMessage {
            answers: Some(self.answers_of_seeds(&seeds).await),
            results: Some(self.results_of_seeds(&seeds).await),
            seeds,
            seed_id: m.seed_id,
            ..GardenPlotReadMessage::new()
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn garden_search_get(self: Arc<Self>, from: From<Self>, m: GardenSearchMessage) {
        let found = self.garden_search(&from.profile, &m).await;
        let error = found.as_ref().err().map(Error::to_string);
        let reply = GardenSearchResultMessage {
            event: "garden_search_result".into(),
            request_id: m.request_id,
            success: error.is_none(),
            error,
            ..found.unwrap_or_default()
        };
        self.send_to_client(&from.client, &reply);
    }

    async fn save_bed(
        self: &Arc<Self>,
        profile: &str,
        m: &GardenBedSaveMessage,
    ) -> Result<GardenBed> {
        if profile.is_empty() {
            return Err(NO_PROFILE.to_string().into());
        }
        let nobody = Asker::default();
        let note = m.note.as_deref().unwrap_or_default();
        let id = m.id.as_deref().unwrap_or_default().trim();
        let saved = if id.is_empty() {
            self.add_bed(&nobody, profile, &m.name, note, &m.repos)
                .await?
        } else {
            let patch = BedPatch {
                name: Some(m.name.clone()),
                note: Some(note.into()),
                repos: Some(m.repos.clone()),
            };
            self.set_bed(&nobody, profile, id, patch).await?
        };
        Ok(saved.bed)
    }

    pub async fn garden_bed_save(self: Arc<Self>, from: From<Self>, m: GardenBedSaveMessage) {
        let (bed, error) = outcome(self.save_bed(&from.profile, &m).await);
        let reply = GardenBedSaveResultMessage {
            event: "garden_bed_save_result".into(),
            request_id: m.request_id,
            success: error.is_none(),
            bed,
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn garden_bed_delete(self: Arc<Self>, from: From<Self>, m: GardenBedDeleteMessage) {
        let removed = match &from.profile[..] {
            "" => Err(NO_PROFILE.to_string().into()),
            profile => self.remove_bed(profile, &m.id).await,
        };
        let (removed, error) = outcome(removed);
        let reply = GardenBedDeleteResultMessage {
            event: "garden_bed_delete_result".into(),
            request_id: m.request_id,
            success: error.is_none(),
            unassigned_seeds: removed.map(|removed| removed.unassigned_seeds),
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_bed_set_from_app(self: Arc<Self>, from: From<Self>, m: SeedBedSetMessage) {
        let Some((m, profile)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let bed = m.bed_id.as_deref().map(str::trim);
        let bed = bed.filter(|bed| !bed.is_empty());
        let assigned = self
            .assign_bed(profile.as_str(), &m.seed_id, bed, Some(&Actor::USER), "")
            .await;
        let (assigned, error) = outcome(assigned);
        let reply = SeedBedSetResultMessage {
            event: SeedBedSetMessage::RESULT.into(),
            request_id: m.request_id,
            success: error.is_none(),
            seed: assigned.map(|assigned| assigned.seed),
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    /// A bed that no longer exists passes: the command itself says so.
    pub async fn require_bed_in_profile(
        &self,
        selected: &str,
        bed: &str,
    ) -> std::result::Result<(), Denied> {
        let id = bed.trim();
        if id.is_empty() {
            return Ok(());
        }
        let Ok(beds) = self.beds_in_profile("").await else {
            return Ok(());
        };
        match beds.by_id(id) {
            Some(bed) if !bed.profile_id.is_empty() && bed.profile_id != selected => Err(Denied {
                reason: format!("bed {id} not found"),
                refusal: None,
            }),
            _ => Ok(()),
        }
    }

    pub async fn seed_transition_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        mut m: SeedTransitionMessage,
    ) -> Answer<SeedTransitionResult> {
        let (by, _) = match self.scoped_for_socket(&caller, &mut m).await {
            Ok(scoped) => scoped,
            Err(err) => return answer(Err(err)),
        };
        answer(self.seed_transition(&m, by).await)
    }

    pub async fn seed_note_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        mut m: SeedNoteMessage,
    ) -> Answer<SeedNoteResult> {
        let (by, _) = match self.scoped_for_socket(&caller, &mut m).await {
            Ok(scoped) => scoped,
            Err(err) => return answer(Err(err)),
        };
        answer(self.seed_note(&m, by).await)
    }

    pub async fn seed_check_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        mut m: SeedCheckMessage,
        mut conn: Conn,
    ) {
        let (ctx, connected) = caller.ctx.with_cancel();
        let checking = async {
            let (by, profile) = self.scoped_for_socket(&caller, &mut m).await?;
            let moved = self.move_check(&ctx, &m, profile.as_str(), by).await;
            moved.map_err(failure("check"))
        };
        let checked: Answer<SeedCheckResult> =
            answer(until_hung_up(&mut conn, connected, checking).await);
        self.answer_socket(&mut conn, &checked).await;
    }

    pub async fn seed_file_transfer_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        mut m: SeedFileTransferMessage,
        mut conn: Conn,
    ) {
        let (ctx, connected) = caller.ctx.with_cancel();
        let transferring = async {
            let (by, _) = self.scoped_for_socket(&caller, &mut m).await?;
            let transferred = self.transfer_seed_file(&ctx, &m, by.as_ref()).await;
            transferred.map_err(failure("file"))
        };
        let transferred: Answer<SeedFileTransferResult> =
            answer(until_hung_up(&mut conn, connected, transferring).await);
        self.answer_socket(&mut conn, &transferred).await;
    }

    async fn answer_socket(&self, conn: &mut Conn, answer: &(impl Serialize + Sync)) {
        if let Err(err) = conn.send(answer).await {
            self.logf(&format!("garden: writing response: {err}"));
        }
    }

    pub async fn seed_send_to_chief_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        mut m: SeedSendToChiefMessage,
    ) -> Answer<SeedSendToChiefResult> {
        let (by, profile) = match self.scoped_for_socket(&caller, &mut m).await {
            Ok(scoped) => scoped,
            Err(err) => return answer(Err(err)),
        };
        let sent = self
            .send_seed_to_chief(&m, profile.as_str(), by.as_ref())
            .await;
        answer(sent.map_err(failure("send-to-chief")))
    }

    pub async fn seed_authorization_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        mut m: SeedAuthorizationMessage,
    ) -> Answer<SeedAuthorizationResult> {
        let (by, _) = match self.scoped_for_socket(&caller, &mut m).await {
            Ok(scoped) => scoped,
            Err(err) => return answer(Err(err)),
        };
        let result = self.seed_authorization(&m, by.as_ref()).await;
        answer(result.map_err(failure("authorization")))
    }
}
