use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use attn_harness::Error;
use attn_harness::chatlog::Desired;
use attn_harness::harness::{Models, Voice};
use attn_protocol::{ChatConnection, HarnessModel};
use attn_rt::CancelCtx;
use parking_lot::Mutex;

use super::{Chat, Harness, Protocol, millis_of};

pub const CHOOSE_MODEL: &str = "Choose a model for this chat";
pub const NOT_SENT: &str = "Your message is not sent.";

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

impl Snapshot {
    pub fn refusal(&self, id: &str, now: i64, send_anyway: bool, voice: Voice) -> Option<String> {
        if id.is_empty() {
            return Some(CHOOSE_MODEL.into());
        }
        let model = self.models.iter().find(|m| m.id == id);
        let provider =
            model.map_or_else(|| id.split('/').next().unwrap_or_default(), |m| &m.provider);
        let connection = self
            .connections
            .iter()
            .find(|c| c.serves.iter().any(|prefix| prefix == provider));
        let Some(connection) = connection else {
            return Some(format!("{id} is no longer offered. Choose another model."));
        };
        if connection.state != "connected" {
            if voice == Voice::Attn
                && let Some(model) = model.filter(|m| !m.detail.is_empty())
            {
                return Some(model.detail.clone());
            }
            return Some(
                connection
                    .message
                    .clone()
                    .unwrap_or_else(|| format!("{} is not connected", connection.name)),
            );
        }
        let Some(model) = model else {
            return Some(format!("{id} is no longer offered. Choose another model."));
        };
        if model.access == "unsupported" {
            return Some(model.detail.clone());
        }
        let limited = connection.limits.iter().flatten().any(|limit| {
            limit.percent >= 100 && limit.resets_at > now && limit.serves.contains(&model.provider)
        });
        if limited && !send_anyway {
            let fact = connection
                .message
                .clone()
                .unwrap_or_else(|| format!("{} is at its limit.", connection.name));
            return Some(match voice {
                Voice::User => format!("{fact} {NOT_SENT}"),
                Voice::Attn => fact,
            });
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Gate {
    protocols: HashMap<String, Weak<dyn Protocol>>,
    send_anyway: HashMap<String, HashSet<String>>,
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
        let model = &desired.model;
        if model.is_empty() {
            return Err(CHOOSE_MODEL.into());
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
