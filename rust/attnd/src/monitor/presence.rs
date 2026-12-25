//! Whether the user is at the computer, as the apps that are connected tell it.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::setting;
use attn_protocol::SetClientPresenceMessage;
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone};

use super::activity_settings::presence_idle_limit;
use crate::daemon::{Daemon, Features};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresenceTier {
    Away,
    Present,
    Watching,
}

impl PresenceTier {
    pub fn as_str(self) -> &'static str {
        match self {
            PresenceTier::Away => "away",
            PresenceTier::Present => "present",
            PresenceTier::Watching => "watching",
        }
    }
}

/// What one app last told of its user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClientPresence {
    visible: bool,
    dashboard_visible: bool,
    last_input_at: Option<SystemTime>,
    locked_at: Option<SystemTime>,
}

impl ClientPresence {
    pub fn present_until(&self, idle_limit: Duration) -> Option<SystemTime> {
        let until = self.last_input_at? + idle_limit;
        Some(self.locked_at.map_or(until, |locked| until.min(locked)))
    }

    pub fn sees_chats(&self) -> bool {
        self.visible
    }

    pub fn shows_home(&self) -> bool {
        self.visible && self.dashboard_visible && self.locked_at.is_none()
    }

    #[must_use]
    pub fn reported(&self, msg: &SetClientPresenceMessage, now: SystemTime) -> ClientPresence {
        let locked = msg.screen_locked.unwrap_or_default();
        let input = input_at(msg.idle_seconds, now).max(input_at(msg.system_idle_seconds, now));
        ClientPresence {
            visible: msg.visible,
            dashboard_visible: msg.dashboard_visible,
            last_input_at: self.last_input_at.max(input),
            locked_at: locked.then(|| self.locked_at.unwrap_or(now)),
        }
    }
}

pub(super) fn register(f: &mut Features) {
    f.commands.app(
        Daemon::set_client_presence,
        Holds,
        everyone("the presence of the client itself"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.setting_changed(
        [&setting::ACTIVITY_PRESENCE_IDLE_SECONDS],
        |d, _| async move { d.phone_hold_changed() },
    );
    f.client_gone(|d, client| async move { d.presence_departed(client.presence()) });
}

fn input_at(idle_seconds: Option<f64>, now: SystemTime) -> Option<SystemTime> {
    let idle = Duration::try_from_secs_f64(idle_seconds?.max(0.0)).unwrap_or(Duration::MAX);
    now.checked_sub(idle)
}

pub(crate) fn tier(
    now: SystemTime,
    present_until: Option<SystemTime>,
    shows_home: impl FnOnce() -> bool,
) -> PresenceTier {
    if present_until.is_none_or(|until| now >= until) {
        return PresenceTier::Away;
    }
    match shows_home() {
        true => PresenceTier::Watching,
        false => PresenceTier::Present,
    }
}

impl Daemon {
    pub(crate) async fn set_client_presence(
        self: Arc<Self>,
        From { client, .. }: From<Daemon>,
        m: SetClientPresenceMessage,
    ) {
        let now = self.clock.wall();
        {
            let mut presence = client.presence.lock();
            *presence = presence.reported(&m, now);
        }
        if self.present_until().is_some_and(|until| now < until) {
            self.model_call_spare_used().await;
        }
        self.phone_hold_changed();
        self.settle_seen_bot_chats().await;
    }

    /// An app left: the user it saw stays present as long as they would have with it.
    pub(crate) fn presence_departed(&self, client: ClientPresence) {
        let until = client.present_until(self.presence_idle_limit());
        let mut departed = self.monitors.departed_present_until.lock();
        *departed = until.max(*departed);
    }

    pub(crate) fn present_until(&self) -> Option<SystemTime> {
        let limit = self.presence_idle_limit();
        let clients = self.client_presences().into_iter();
        let until = clients
            .filter_map(|client| client.present_until(limit))
            .max();
        until.max(*self.monitors.departed_present_until.lock())
    }

    /// How long after the last input the user still counts as present.
    pub(crate) fn presence_idle_limit(&self) -> Duration {
        presence_idle_limit(&self.setting(&setting::ACTIVITY_PRESENCE_IDLE_SECONDS))
    }

    pub(crate) fn presence_tier(&self) -> PresenceTier {
        self.presence_tier_at(self.clock.wall())
    }

    pub(crate) fn presence_tier_at(&self, now: SystemTime) -> PresenceTier {
        let shows_home = || {
            self.client_presences()
                .iter()
                .any(ClientPresence::shows_home)
        };
        tier(now, self.present_until(), shows_home)
    }
}
