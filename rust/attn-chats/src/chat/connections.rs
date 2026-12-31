use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use attn_harness::Error;
use attn_harness::chat_commands::ModelEfforts;
use attn_harness::chatlog::{Desired, Failure, FailureKind};
use attn_harness::harness::{CHOOSE_MODEL, Models, NOT_SENT, Voice};
use attn_protocol::{ChatConnection, ChatLimit, HarnessModel};
use attn_rt::CancelCtx;
use parking_lot::Mutex;

use super::{Chat, Harness, Protocol, millis_of};

/// The state of a provider whose models the key does not pay for.
pub(crate) const UNSUBSCRIBED: &str = "unsubscribed";

#[derive(Default, Clone)]
pub(crate) struct Connections(Arc<Mutex<Known>>);

#[derive(Default)]
struct Known {
    current: Option<Arc<Snapshot>>,
    compact_at: HashMap<String, i64>,
    credentials: u64,
    changed_at: HashMap<String, u64>,
}

pub(crate) struct Snapshot {
    pub connections: Vec<ChatConnection>,
    pub models: Vec<HarnessModel>,
}

impl Connections {
    pub fn set(&self, snapshot: Snapshot, compact_at: HashMap<String, i64>) {
        let mut known = self.0.lock();
        known.current = Some(Arc::new(snapshot));
        known.compact_at = compact_at;
    }

    pub fn compact_at(&self, model: &str) -> Option<i64> {
        self.0.lock().compact_at.get(model).copied()
    }

    pub fn model_efforts(&self, model: &str) -> Option<ModelEfforts> {
        let snapshot = self.read()?;
        let matched = match model.is_empty() {
            true => snapshot.models.iter().find(|m| m.default == Some(true)),
            false => snapshot.models.iter().find(|m| m.id == model),
        }?;
        Some(ModelEfforts::from_catalog(
            matched.effort_support.as_str(),
            &matched.effort_levels,
        ))
    }

    pub fn clear(&self) {
        self.0.lock().current = None;
    }

    pub fn read(&self) -> Option<Arc<Snapshot>> {
        self.0.lock().current.clone()
    }

    pub async fn snapshot(
        &self,
        load: impl Future<Output = Result<Models, Error>>,
    ) -> Result<Arc<Snapshot>, Error> {
        if let Some(snapshot) = self.read() {
            return Ok(snapshot);
        }
        load.await?;
        self.read()
            .ok_or_else(|| "The connections changed. Try again.".into())
    }

    pub fn credentials(&self) -> u64 {
        self.0.lock().credentials
    }

    pub fn current_for(&self, provider: &str, credentials: Option<u64>) -> bool {
        let known = self.0.lock();
        credentials.is_some_and(|at| {
            known
                .changed_at
                .get(provider)
                .is_none_or(|last| *last <= at)
        })
    }

    pub fn changed(&self, provider: &str) {
        let mut known = self.0.lock();
        known.current = None;
        known.credentials += 1;
        let at = known.credentials;
        known.changed_at.insert(provider.into(), at);
    }
}

fn no_model() -> Failure {
    Failure {
        no_model: true,
        ..Failure::new(FailureKind::ModelNotOffered, CHOOSE_MODEL)
    }
}

fn not_connected(connection: &ChatConnection) -> FailureKind {
    if connection.state == UNSUBSCRIBED {
        return FailureKind::ModelNotOffered;
    }
    match connection.state == "refused" {
        true => FailureKind::KeyRefused,
        false => FailureKind::SignedOut,
    }
}

/// A failure names a limit the same way whichever harness reached it, as "Weekly limit".
pub(crate) fn limit_in_words(name: &str) -> String {
    let mut letters = name.chars();
    match (name, letters.next()) {
        ("5-hour", _) => "Five-hour limit".into(),
        (_, Some(first)) => format!("{}{} limit", first.to_uppercase(), letters.as_str()),
        (_, None) => String::new(),
    }
}

impl Snapshot {
    pub fn refusal(&self, id: &str, now: i64, send_anyway: bool, voice: Voice) -> Option<Failure> {
        if id.is_empty() {
            return Some(no_model());
        }
        let not_offered = |why: String| Some(Failure::new(FailureKind::ModelNotOffered, why));
        let gone = || not_offered(format!("{id} is no longer offered. Choose another model."));
        let model = self.models.iter().find(|m| m.id == id);
        let provider =
            model.map_or_else(|| id.split('/').next().unwrap_or_default(), |m| &m.provider);
        let connection = self
            .connections
            .iter()
            .find(|c| c.serves.iter().any(|prefix| prefix == provider));
        let Some(connection) = connection else {
            return gone();
        };
        if connection.state != "connected" {
            let kind = not_connected(connection);
            if voice == Voice::Attn
                && let Some(model) = model.filter(|m| !m.detail.is_empty())
            {
                return Some(Failure::new(kind, &*model.detail));
            }
            let why = connection.message.clone();
            let why = why.unwrap_or_else(|| format!("{} is not connected", connection.name));
            return Some(Failure::new(kind, why));
        }
        let Some(model) = model else {
            return gone();
        };
        if model.access == attn_protocol::ModelCapabilitySupport::Unsupported {
            return not_offered(model.detail.clone());
        }
        let reached = |limit: &&ChatLimit| {
            limit.percent >= 100 && limit.resets_at > now && limit.serves.contains(&model.provider)
        };
        let reached = connection.limits.iter().flatten().filter(reached);
        let last = reached.max_by_key(|limit| limit.resets_at);
        if let Some(limit) = last.filter(|_| !send_anyway) {
            let fact = connection
                .message
                .clone()
                .unwrap_or_else(|| format!("{} is at its limit.", connection.name));
            let (why, not_sent) = match voice {
                Voice::User => (format!("{fact} {NOT_SENT}"), true),
                Voice::Attn => (fact, false),
            };
            return Some(Failure {
                limit: limit_in_words(&limit.name),
                resets_at: limit.resets_at,
                not_sent,
                ..Failure::new(FailureKind::RateLimited, why)
            });
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Gate {
    protocols: HashMap<String, Weak<dyn Protocol>>,
    send_anyway: HashMap<attn_protocol::SessionID, HashSet<String>>,
}

impl Gate {
    pub fn register(&mut self, protocol: &Arc<dyn Protocol>) {
        let chats = protocol.chats();
        if chats.connections().is_some() {
            self.protocols
                .insert(chats.id().clone(), Arc::downgrade(protocol));
        }
    }
}

impl Chat {
    pub(crate) fn sends_anyway(&self, id: &str) -> bool {
        self.h
            .deps()
            .gate
            .lock()
            .send_anyway
            .get(&self.id)
            .is_some_and(|ids| ids.contains(id))
    }

    pub(super) fn allow(&self, ids: &[String]) {
        if !ids.is_empty() {
            self.h
                .deps()
                .gate
                .lock()
                .send_anyway
                .entry(self.id.clone())
                .or_default()
                .extend(ids.iter().cloned());
        }
    }

    pub(super) fn forget_allowed(&self, ids: &[String]) {
        let mut gate = self.h.deps().gate.lock();
        if let Some(allowed) = gate.send_anyway.get_mut(&self.id) {
            for id in ids {
                allowed.remove(id);
            }
            if allowed.is_empty() {
                gate.send_anyway.remove(&self.id);
            }
        }
    }

    pub(super) fn forget_all_allowed(&self) {
        self.h.deps().gate.lock().send_anyway.remove(&self.id);
    }
}

impl Harness {
    pub(super) async fn check_model(
        &self,
        ctx: &CancelCtx,
        desired: &Desired,
        send_anyway: bool,
        voice: Voice,
    ) -> Result<(), Error> {
        let id = if desired.harness.is_empty() {
            self.id()
        } else {
            &desired.harness
        };
        let protocol = self
            .deps()
            .gate
            .lock()
            .protocols
            .get(id)
            .and_then(Weak::upgrade);
        let Some(protocol) = protocol else {
            return Ok(());
        };
        let Some(connections) = protocol.chats().connections() else {
            return Ok(());
        };
        let model = desired.model.id();
        if model.is_empty() {
            return Err(no_model().into());
        }
        let snapshot = connections
            .snapshot(protocol.models(ctx, "", false))
            .await?;
        let now = millis_of(self.host().clock().wall()) / 1000;
        if let Some(why) = snapshot.refusal(model, now, send_anyway, voice) {
            return Err(why.into());
        }
        Ok(())
    }
}
