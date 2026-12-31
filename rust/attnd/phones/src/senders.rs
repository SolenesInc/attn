//! Programs outside attn that the user lets send as them: how one is paired, and what a paired one may read.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::EXTERNAL_MCP_ENABLED;
use attn_garden::profiles::Profile;
use attn_protocol::{
    ModelCallLogMessage, ModelCostsMessage, PairedSenderToken, Response, SenderListMessage,
    SenderModelCallMessage, SenderPairDecideMessage, SenderPairDecideResultMessage,
    SenderPairMessage, SenderPairingRequest, SenderSession, SenderSessionsMessage,
    SenderUnpairMessage, SenderUnpairResultMessage, SendersGetMessage, SendersUpdatedMessage,
};
use attn_rt::bus::Event;
use attn_rt::golang::{quote, rfc3339, rfc3339_nano};
use attn_rt::random;
use attn_rt::receive::{
    Beside, From, Recovery, Rules, SocketCaller, everyone, own_view, within_profile,
};
use attn_rt::socket::Conn;
use attn_store::{CLIENT_KIND_MCP, CLIENT_KIND_SENDER, Client};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::agents::agent_msg::reads_inbox_doorbells;
use attnd_base::agents::external_mcp::PATH as EXTERNAL_MCP_PATH;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::facts::SENDERS_CHANGED;
use attnd_base::daemon::features::RELAYED;
use attnd_base::phones::awaited::token_hash;
use attnd_base::phones::senders::SENDERS_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::senders::{Decision, SenderPairing};

const TOKEN_LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

// Two of Go's rand.Text, which holds at least 128 random bits.
const TOKEN_LENGTH: usize = 52;

macro_rules! of_own_profile {
    ($asked:ident) => {
        within_profile(|d: &Daemon, profile, m: &$asked| {
            let named = profile_asked(&m.profile_id);
            Box::pin(d.require_client_profile(profile, named))
        })
    };
}

pub fn register(f: &mut Features) {
    f.commands.socket_conn(
        Daemon::handle_sender_pair,
        everyone("external sender pairing refuses in-session callers"),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::handle_sender_list,
        of_own_profile!(SenderListMessage),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::handle_sender_unpair,
        of_own_profile!(SenderUnpairMessage),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::handle_sender_sessions,
        everyone("authenticated by paired sender token bound to one profile"),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::handle_model_call_log,
        of_own_profile!(ModelCallLogMessage),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::handle_model_costs,
        of_own_profile!(ModelCostsMessage),
        Recovery::Served,
    );
    f.commands.socket_conn(
        |d: Arc<Daemon>, _: SocketCaller, m: SenderModelCallMessage, conn| {
            d.sender_model_call(m, conn)
        },
        everyone("authenticated by paired sender token bound to one profile"),
        Recovery::Served,
    );
    f.commands.app(
        Daemon::handle_senders_get,
        Beside,
        own_view(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::handle_sender_pair_decide,
        Beside,
        own_view(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::handle_sender_unpair_in_app,
        Beside,
        of_own_profile!(SenderUnpairMessage),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.send_to_client(client, &unpaired(m, Err(refusal.reason().into())));
            }),
            ..Rules::default()
        },
    );
    f.setting_changed([&EXTERNAL_MCP_ENABLED], |d, _| async move {
        d.project_snapshot(SENDERS_UPDATED).await;
    });
    f.snapshot_also_relayed(SENDERS_UPDATED, |d, scope| async move {
        let (profile, relayed) = match scope.strip_prefix(RELAYED) {
            Some(profile) => (profile, true),
            None => (&scope[..], false),
        };
        let shown = json!(d.senders_snapshot(profile, relayed).await);
        let Value::Object(mut fields) = shown else {
            return Err("the senders are no object".into());
        };
        fields.remove("event");
        Ok(fields)
    });
    f.projections.on([SENDERS_CHANGED], |d, _| async move {
        d.project_snapshot(SENDERS_UPDATED).await;
    });
}

/// The kind that a message names, or the one to take when it names none.
fn client_kind<'a>(
    named: &'a Option<attn_protocol::ClientKind>,
    unnamed: &'a str,
) -> Result<&'a str, String> {
    match named.as_ref() {
        None => Ok(unnamed),
        Some(attn_protocol::ClientKind::Unrecognized(other)) if other.is_empty() => Ok(unnamed),
        Some(kind @ (attn_protocol::ClientKind::Sender | attn_protocol::ClientKind::Mcp)) => {
            Ok(kind.as_str())
        }
        Some(other) => Err(format!(
            "unknown client kind {}; expected {} or {}",
            quote(other.as_str()),
            quote(CLIENT_KIND_SENDER),
            quote(CLIENT_KIND_MCP)
        )),
    }
}

fn pair_command(kind: &Option<attn_protocol::ClientKind>) -> &'static str {
    match kind {
        Some(attn_protocol::ClientKind::Mcp) => "attn client pair",
        _ => "attn send pair",
    }
}

fn senders_changed() -> Vec<Event> {
    vec![Event::new(SENDERS_CHANGED, "")]
}

fn refused(why: impl ToString) -> Response {
    Response {
        error: Some(why.to_string()),
        ..Response::default()
    }
}

fn unpaired(
    asked: &SenderUnpairMessage,
    outcome: Result<(), HandlerError>,
) -> SenderUnpairResultMessage {
    SenderUnpairResultMessage {
        request_id: asked.request_id.clone().unwrap_or_default(),
        success: outcome.is_ok(),
        error: outcome.err().map(|err| err.to_string()),
        ..SenderUnpairResultMessage::new()
    }
}

fn new_token() -> String {
    let drawn = random::bytes(TOKEN_LENGTH);
    let letters = drawn
        .iter()
        .map(|byte| TOKEN_LETTERS[usize::from(byte % 32)]);
    letters.map(char::from).collect()
}

fn new_code() -> String {
    let drawn = random::bytes(8)
        .iter()
        .fold(0, |drawn: u64, byte| drawn << 8 | u64::from(*byte));
    format!("{:04}", drawn % 10_000)
}

#[methods]
impl Daemon {
    fn external_mcp_url(&self) -> String {
        let bound = self.http_address.get().map(|address| address.port());
        let port = bound.map_or_else(|| self.ws_port.clone(), |port| port.to_string());
        format!("http://127.0.0.1:{port}{EXTERNAL_MCP_PATH}")
    }

    async fn senders_snapshot(&self, profile: &str, relayed: bool) -> SendersUpdatedMessage {
        let clients = match profile.is_empty() {
            true => Vec::new(),
            false => self
                .store
                .for_profile(profile)
                .clients("")
                .await
                .unwrap_or_else(|err| {
                    self.logf(&format!("senders snapshot: {err}"));
                    Vec::new()
                }),
        };
        let senders = clients.into_iter().map(Client::into_sender).collect();
        let serves_mcp =
            self.on(&EXTERNAL_MCP_ENABLED) && self.enrollment_status().is_home() && !relayed;
        let pending = self.phones.senders.0.lock().await;
        SendersUpdatedMessage {
            request: pending.as_ref().map(|pairing| pairing.request.clone()),
            senders,
            mcp_url: serves_mcp.then(|| self.external_mcp_url()),
            ..SendersUpdatedMessage::new()
        }
    }

    async fn handle_senders_get(self: Arc<Self>, from: From<Self>, _: SendersGetMessage) {
        let relayed = from.client.relay.is_some();
        let shown = self.senders_snapshot(&from.profile, relayed).await;
        self.send_to_client(&from.client, &shown);
    }

    /// Asks the user about the program, and answers it twice: with the code that the user compares, and then with
    /// what they decided.
    async fn handle_sender_pair(
        self: Arc<Self>,
        from: SocketCaller,
        m: SenderPairMessage,
        mut conn: Conn,
    ) {
        let (request, decided) = match self.begin_sender_pairing(&from, &m).await {
            Ok(begun) => begun,
            Err(why) => {
                let _ = conn.send(&refused(why)).await;
                return;
            }
        };
        self.publish_ephemeral(EphemeralFact::PendingSenderPairingChanged)
            .await;
        let committed = self
            .finish_sender_pairing(&request, decided, &mut conn)
            .await;
        {
            let mut pending = self.phones.senders.0.lock().await;
            pending.take_if(|pairing| pairing.request.id == request.id);
        }
        match committed {
            true => self.announce_committed().await,
            false => {
                self.publish_ephemeral(EphemeralFact::PendingSenderPairingChanged)
                    .await
            }
        }
    }

    async fn begin_sender_pairing(
        &self,
        from: &SocketCaller,
        m: &SenderPairMessage,
    ) -> Result<(SenderPairingRequest, oneshot::Receiver<Decision>), String> {
        let command = pair_command(&m.kind);
        if !from.session.is_empty() {
            let caller = &from.session;
            return Err(format!(
                "this pair request comes from the environment of attn session {caller}, and attn refuses those; run {command} from the program, outside attn"
            ));
        }
        let kind = client_kind(&m.kind, CLIENT_KIND_SENDER)?;
        if !from.profile.is_empty() {
            return Err(format!(
                "this pair request comes from an attn session environment, and attn refuses those; run {command} from the program, outside attn"
            ));
        }
        let name = m.name.trim();
        if name.is_empty() {
            return Err("sender_pair needs a name".into());
        }
        let request = SenderPairingRequest {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            code: new_code(),
            requested_at: rfc3339_nano(self.clock.wall()),
            kind: Some(attn_protocol::ClientKind::from_wire(kind)),
        };
        let mut pending = self.phones.senders.0.lock().await;
        if let Some(waiting) = &*pending {
            let name = quote(&waiting.request.name);
            return Err(format!(
                "{name} is already waiting for the user to allow or deny it, and attn asks about one program at a time; ask again after the user answers"
            ));
        }
        let (told, decided) = oneshot::channel();
        *pending = Some(SenderPairing {
            request: request.clone(),
            decided: told,
        });
        Ok((request, decided))
    }

    /// Whether the sender was written.
    async fn finish_sender_pairing(
        self: &Arc<Self>,
        request: &SenderPairingRequest,
        decided: oneshot::Receiver<Decision>,
        conn: &mut Conn,
    ) -> bool {
        let shown = Response {
            ok: true,
            sender_pairing: Some(request.clone()),
            ..Response::default()
        };
        if conn.send(&shown).await.is_err() {
            return false;
        }
        let decision = tokio::select! {
            biased;
            Ok(decision) = decided => decision,
            () = conn.hung_up() => return false,
            () = self.life.done().cancelled() => return false,
        };
        let name = quote(&request.name);
        let Decision::AllowedIn { profile_id } = decision else {
            let denied = refused(format!("the user denied pairing {name}"));
            let _ = conn.send(&denied).await;
            return false;
        };
        let token = new_token();
        let kind = request.kind.clone().unwrap_or_default();
        let client = Client {
            id: Uuid::new_v4().to_string(),
            profile_id: profile_id.clone(),
            name: request.name.clone(),
            kind: kind.as_str().to_owned(),
            created_at: rfc3339(self.clock.wall()),
            ..Client::default()
        };
        let sender = client.clone().into_sender();
        let hash = token_hash(&token);
        let store = self.store.for_profile(&profile_id);
        let added = store.add_client(client, &hash, senders_changed());
        if let Err(err) = added.await {
            let _ = conn.send(&refused(err)).await;
            return false;
        }
        let id = sender.id.clone();
        let paired = Response {
            ok: true,
            paired_sender_token: Some(PairedSenderToken { sender, token }),
            ..Response::default()
        };
        if conn.send(&paired).await.is_err() {
            let removed = store.delete_client(&id, senders_changed());
            if let Err(err) = removed.await {
                self.logf(&format!("senders: {name} left the pairing before its token arrived, and deleting it failed: {err}"));
            }
            return true;
        }
        self.logf(&format!(
            "senders: paired {kind} {name} ({id}) in profile {profile_id}"
        ));
        self.check_model_call_spare().await;
        true
    }

    async fn decide_sender_pairing(
        &self,
        pairing: &str,
        decision: Decision,
    ) -> Result<(), HandlerError> {
        let mut pending = self.phones.senders.0.lock().await;
        let waiting = pending
            .as_ref()
            .filter(|waiting| waiting.request.id == pairing);
        let waiting = waiting.ok_or_else(|| {
            format!("pairing {pairing} is no longer waiting; the program may have stopped asking")
        })?;
        if let Decision::AllowedIn { profile_id } = &decision {
            let profile = self.store.live_profile(profile_id).await?;
            let name = &waiting.request.name;
            if self
                .store
                .for_profile(profile.id.as_str())
                .client_name_taken(name)
                .await?
            {
                let noun = match waiting.request.kind {
                    Some(attn_protocol::ClientKind::Mcp) => "an MCP client",
                    _ => "a sender",
                };
                let (profile, name) = (quote(&profile.name), quote(name));
                return Err(format!("profile {profile} already has {noun} named {name}; revoke it from Clients, then allow again").into());
            }
        }
        if let Some(waiting) = pending.take() {
            let _ = waiting.decided.send(decision);
        }
        Ok(())
    }

    async fn handle_sender_pair_decide(
        self: Arc<Self>,
        from: From<Self>,
        m: SenderPairDecideMessage,
    ) {
        let active = from.profile.clone();
        let expected = m.expected_profile_id.unwrap_or_default();
        let outcome = if !from.client.is_trusted() {
            Err("only the authenticated attn app can allow or deny a sender".into())
        } else if m.allow && !expected.is_empty() && expected.as_str() != active {
            Err(format!("active profile changed from {expected} to {active}; review the pairing request for the active profile and decide again").into())
        } else {
            let decision = match m.allow {
                true => Decision::AllowedIn { profile_id: active },
                false => Decision::Denied,
            };
            self.decide_sender_pairing(&m.pairing_id, decision).await
        };
        self.send_to_client(
            &from.client,
            &SenderPairDecideResultMessage {
                request_id: m.request_id,
                success: outcome.is_ok(),
                error: outcome.err().map(|err| err.to_string()),
                ..SenderPairDecideResultMessage::new()
            },
        );
    }

    /// Revokes the client that the message names, or all of them, of one kind or of any.
    async fn unpair_client(
        self: &Arc<Self>,
        profile: &Profile,
        m: &SenderUnpairMessage,
        kind: &str,
    ) -> Result<(), HandlerError> {
        let id = &profile.id;
        let store = self.store.for_profile(id.as_str());
        if m.all.unwrap_or_default() {
            let revoked = store.revoke_all_clients(kind, senders_changed());
            let count = revoked.await?;
            let kind = if kind.is_empty() { "live" } else { kind };
            self.logf(&format!(
                "senders: revoked {count} {kind} client(s) from profile {id}"
            ));
        } else {
            let sender = m.sender.trim();
            let revoked = store.revoke_client(sender, kind, senders_changed());
            let named = quote(&m.sender);
            if !revoked.await? {
                let profile = quote(&profile.name);
                return Err(match kind {
                    CLIENT_KIND_SENDER => format!("profile {profile} has no paired sender named or with id {named}; attn send senders lists them"),
                    CLIENT_KIND_MCP => format!("profile {profile} has no MCP client named or with id {named}"),
                    _ => format!("profile {profile} has no client named or with id {named}"),
                }
                .into());
            }
            self.logf(&format!("senders: unpaired {named} from profile {id}"));
        }
        self.check_model_call_spare().await;
        self.announce_committed().await;
        Ok(())
    }

    async fn handle_sender_unpair_in_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SenderUnpairMessage,
    ) {
        let outcome = match from.client.is_trusted() {
            true => self.unpair_in_app(&m, &from.profile).await,
            false => Err("only the authenticated attn app can revoke a client".into()),
        };
        self.send_to_client(&from.client, &unpaired(&m, outcome));
    }

    async fn unpair_in_app(
        self: &Arc<Self>,
        m: &SenderUnpairMessage,
        active: &str,
    ) -> Result<(), HandlerError> {
        let kind = client_kind(&m.kind, "")?;
        let requested = profile_asked(&m.profile_id).as_str().trim();
        if requested.is_empty() && m.all.unwrap_or_default() {
            return Err("revoking all clients requires profile_id".into());
        }
        if !requested.is_empty() && requested != active {
            return Err(format!("active profile changed from {requested} to {active}; review the clients list for the active profile and try again").into());
        }
        let profile = self.store.live_profile(active).await?;
        self.unpair_client(&profile, m, kind).await
    }

    async fn handle_sender_unpair(
        self: Arc<Self>,
        from: SocketCaller,
        m: SenderUnpairMessage,
    ) -> Response {
        let outcome: Result<(), HandlerError> = async {
            let kind = client_kind(&m.kind, "")?;
            let requested = profile_asked(&m.profile_id);
            let profile = self.resolve_garden_profile(&from.session, requested, &from.profile);
            self.unpair_client(&profile.await?, &m, kind).await
        }
        .await;
        outcome.map_or_else(refused, |()| Response {
            ok: true,
            ..Response::default()
        })
    }

    async fn handle_sender_list(
        self: Arc<Self>,
        from: SocketCaller,
        m: SenderListMessage,
    ) -> Response {
        let listed: Result<Vec<_>, HandlerError> = async {
            let kind = client_kind(&m.kind, "")?;
            let requested = profile_asked(&m.profile_id);
            let profile = self.resolve_garden_profile(&from.session, requested, &from.profile);
            let store = self.store.for_profile(profile.await?.id.as_str());
            let clients = store.clients(kind).await?;
            Ok(clients.into_iter().map(Client::into_sender).collect())
        }
        .await;
        listed.map_or_else(refused, |senders| Response {
            ok: true,
            paired_senders: Some(senders).filter(|senders| !senders.is_empty()),
            ..Response::default()
        })
    }

    async fn sessions_for_sender(&self, token: &str) -> Result<Vec<SenderSession>, HandlerError> {
        let sender = self.require_paired_sender(token).await?;
        let store = self.store.for_profile(&sender.profile_id);
        let mut focused = store.session_focus_times().await?;
        let sessions = store.sessions("").await;
        let mut listed = Vec::new();
        for session in sessions.into_iter().filter(reads_inbox_doorbells) {
            let host_label = match &session.host {
                Some(host) => Some(self.outpost_name(host).await),
                None => None,
            };
            listed.push(SenderSession {
                last_focused_at: focused.remove(&session.id),
                id: session.id,
                label: session.label,
                agent: session.agent,
                state: session.state,
                host: session.host,
                host_label,
            });
        }
        Ok(listed)
    }

    async fn handle_sender_sessions(
        self: Arc<Self>,
        _: SocketCaller,
        m: SenderSessionsMessage,
    ) -> Response {
        let listed = self.sessions_for_sender(&m.sender_token).await;
        listed.map_or_else(refused, |sessions| Response {
            ok: true,
            sender_sessions: Some(sessions).filter(|sessions| !sessions.is_empty()),
            ..Response::default()
        })
    }

    async fn handle_model_call_log(
        self: Arc<Self>,
        from: SocketCaller,
        m: ModelCallLogMessage,
    ) -> Response {
        let logged: Result<_, HandlerError> = async {
            let requested = profile_asked(&m.profile_id);
            let profile = self.resolve_garden_profile(&from.session, requested, &from.profile);
            Ok(self.model_call_log(profile.await?.id.as_str(), &m).await?)
        }
        .await;
        logged.map_or_else(refused, |calls| Response {
            ok: true,
            model_calls: Some(calls).filter(|calls| !calls.is_empty()),
            ..Response::default()
        })
    }

    async fn handle_model_costs(
        self: Arc<Self>,
        from: SocketCaller,
        m: ModelCostsMessage,
    ) -> Response {
        let read: Result<_, HandlerError> = async {
            let requested = profile_asked(&m.profile_id);
            let profile = self.resolve_garden_profile(&from.session, requested, &from.profile);
            Ok(self.model_costs(profile.await?.id.as_str(), &m).await?)
        }
        .await;
        read.map_or_else(refused, |costs| Response {
            ok: true,
            model_costs: Some(costs),
            ..Response::default()
        })
    }
}
