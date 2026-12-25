//! Programs outside attn that the user lets send as them: how one is paired, and what a paired one may read.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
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
use attn_store::{CLIENT_KIND_SENDER, Client, StoreError};
use serde_json::{Value, json};
use tokio::sync::{Mutex, oneshot};
use uuid::Uuid;

use super::awaited::sender_token_hash;
use crate::agents::reads_inbox_doorbells;
use crate::daemon::facts::SENDERS_CHANGED;
use crate::daemon::{Daemon, Features};

pub const SENDERS_UPDATED: &str = "senders_updated";
const TOKEN_LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
// Two of Go's rand.Text, which holds at least 128 random bits.
const TOKEN_LENGTH: usize = 52;

struct SenderPairing {
    request: SenderPairingRequest,
    decided: oneshot::Sender<Decision>,
}

/// The program that waits for the user to allow or deny it. One at a time.
#[derive(Default)]
pub struct SenderPairings(Mutex<Option<SenderPairing>>);

enum Decision {
    Denied,
    AllowedIn { profile_id: String },
}

macro_rules! of_own_profile {
    ($asked:ident) => {
        within_profile(|d: &Daemon, profile, m: &$asked| {
            let named = m.profile_id.as_deref().unwrap_or_default();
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
    f.snapshot(SENDERS_UPDATED, |d, profile| async move {
        let shown = json!(d.senders_snapshot(&profile).await);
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

impl Daemon {
    async fn paired_senders(
        &self,
        profile: &str,
    ) -> Result<Vec<attn_protocol::PairedSender>, StoreError> {
        let clients = self.store.clients(profile, CLIENT_KIND_SENDER).await?;
        Ok(clients.into_iter().map(Client::into_sender).collect())
    }

    async fn senders_snapshot(&self, profile: &str) -> SendersUpdatedMessage {
        let senders = self.paired_senders(profile).await;
        let senders = senders.unwrap_or_else(|err| {
            self.logf(&format!("senders snapshot: {err}"));
            Vec::new()
        });
        let pending = self.phones.senders.0.lock().await;
        SendersUpdatedMessage {
            request: pending.as_ref().map(|pairing| pairing.request.clone()),
            senders,
            ..SendersUpdatedMessage::new()
        }
    }

    async fn handle_senders_get(self: Arc<Self>, from: From<Self>, _: SendersGetMessage) {
        let shown = self.senders_snapshot(&from.profile).await;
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
        let (request, decided) = match self.begin_sender_pairing(&from, &m.name).await {
            Ok(begun) => begun,
            Err(why) => {
                let _ = conn.send(&refused(why)).await;
                return;
            }
        };
        self.publish_fact(SENDERS_CHANGED, "").await;
        let committed = self
            .finish_sender_pairing(&request, decided, &mut conn)
            .await;
        {
            let mut pending = self.phones.senders.0.lock().await;
            pending.take_if(|pairing| pairing.request.id == request.id);
        }
        match committed {
            true => self.announce_committed().await,
            false => self.publish_fact(SENDERS_CHANGED, "").await,
        }
    }

    async fn begin_sender_pairing(
        &self,
        from: &SocketCaller,
        name: &str,
    ) -> Result<(SenderPairingRequest, oneshot::Receiver<Decision>), String> {
        if !from.session.is_empty() {
            let caller = &from.session;
            return Err(format!(
                "this pair request comes from the environment of attn session {caller}, and attn refuses those; run attn send pair from the program, outside attn"
            ));
        }
        if !from.profile.is_empty() {
            return Err("this pair request comes from an attn session environment, and attn refuses those; run attn send pair from the program, outside attn".into());
        }
        let name = name.trim();
        if name.is_empty() {
            return Err("sender_pair needs a name".into());
        }
        let request = SenderPairingRequest {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            code: new_code(),
            requested_at: rfc3339_nano(self.clock.wall()),
            kind: None,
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
        let sender = attn_protocol::PairedSender {
            id: Uuid::new_v4().to_string(),
            name: request.name.clone(),
            created_at: rfc3339(self.clock.wall()),
            ..attn_protocol::PairedSender::default()
        };
        let hash = sender_token_hash(&token);
        let added = self.store.add_client(
            Client {
                id: sender.id.clone(),
                profile_id: profile_id.clone(),
                name: sender.name.clone(),
                kind: CLIENT_KIND_SENDER.into(),
                created_at: sender.created_at.clone(),
                ..Client::default()
            },
            &hash,
            senders_changed(),
        );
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
            let removed = self
                .store
                .delete_client(&profile_id, &id, senders_changed());
            if let Err(err) = removed.await {
                self.logf(&format!("senders: {name} left the pairing before its token arrived, and removing it failed: {err}"));
            }
            return true;
        }
        self.logf(&format!(
            "senders: paired {name} ({id}) in profile {profile_id}"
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
            if self.store.client_name_taken(&profile.id, name).await? {
                let (profile, name) = (quote(&profile.name), quote(name));
                return Err(format!("profile {profile} already has a sender named {name}; remove it from Paired senders, then allow again").into());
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
        let decision = match m.allow {
            true => Decision::AllowedIn {
                profile_id: from.profile.clone(),
            },
            false => Decision::Denied,
        };
        let outcome = match from.client.is_trusted() {
            true => self.decide_sender_pairing(&m.pairing_id, decision).await,
            false => Err("only the authenticated attn app can allow or deny a sender".into()),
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

    /// Unpairs a sender of the profile that the caller names, or else acts in.
    async fn unpair_sender(
        self: &Arc<Self>,
        caller: &str,
        m: &SenderUnpairMessage,
        selected: &str,
    ) -> Result<(), HandlerError> {
        let requested = m.profile_id.as_deref().unwrap_or_default();
        let profile = self
            .resolve_garden_profile(caller, requested, selected)
            .await?;
        let removed = self.store.revoke_client(
            &profile.id,
            m.sender.trim(),
            CLIENT_KIND_SENDER,
            senders_changed(),
        );
        let named = quote(&m.sender);
        if !removed.await? {
            let profile = quote(&profile.name);
            return Err(format!("profile {profile} has no paired sender named or with id {named}; attn send senders lists them").into());
        }
        self.logf(&format!(
            "senders: unpaired {named} from profile {}",
            profile.id
        ));
        self.check_model_call_spare().await;
        self.announce_committed().await;
        Ok(())
    }

    async fn handle_sender_unpair_in_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SenderUnpairMessage,
    ) {
        let selected = from.profile.clone();
        let outcome = self.unpair_sender("", &m, &selected).await;
        self.send_to_client(&from.client, &unpaired(&m, outcome));
    }

    async fn handle_sender_unpair(
        self: Arc<Self>,
        from: SocketCaller,
        m: SenderUnpairMessage,
    ) -> Response {
        let outcome = self.unpair_sender(&from.session, &m, &from.profile).await;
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
        let listed: Result<_, HandlerError> = async {
            let requested = m.profile_id.as_deref().unwrap_or_default();
            let profile = self.resolve_garden_profile(&from.session, requested, &from.profile);
            Ok(self.paired_senders(&profile.await?.id).await?)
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
        let mut focused = self.store.session_focus_times().await?;
        let sessions = self
            .store
            .for_profile(&sender.profile_id)
            .sessions("")
            .await;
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
            let requested = m.profile_id.as_deref().unwrap_or_default();
            let profile = self.resolve_garden_profile(&from.session, requested, &from.profile);
            Ok(self.model_call_log(&profile.await?.id, &m).await?)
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
            let requested = m.profile_id.as_deref().unwrap_or_default();
            let profile = self.resolve_garden_profile(&from.session, requested, &from.profile);
            Ok(self.model_costs(&profile.await?.id, &m).await?)
        }
        .await;
        read.map_or_else(refused, |costs| Response {
            ok: true,
            model_costs: Some(costs),
            ..Response::default()
        })
    }
}
