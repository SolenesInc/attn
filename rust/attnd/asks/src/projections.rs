//! What the clients hear of the asks and of the captures that were read.

use attn_foundation::setting;
use attn_foundation::who::Address;
use attn_garden::garden;
use attn_protocol::{ProfileID, QuickCaptureReadMessage};
use attn_rt::bus::Event;
use attn_rt::docstore;
use attn_rt::receive::Denied;
use serde::Deserialize;
use serde_json::{Map, json};

use crate::prelude::*;
use attnd_base::asks::projections::ASKS_UPDATED;
use attnd_base::asks::reading::ShownAsk;
use attnd_base::daemon::facts::{
    ASK_AMENDED, ASK_CLOSED, ASK_COMMAND_ENDED, ASK_OPENED, ASK_PASSED, QUICK_CAPTURE_READ,
    SEED_WAIT_VIEW_CHANGED, SESSION_CLOSED, SESSION_REGISTERED, SESSION_REREGISTERED,
    SESSION_UNREGISTERED,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SETTING_CHANGED: &str = "setting.changed";

pub(crate) const MAY_STRAND: [&str; 7] = [
    SESSION_REGISTERED,
    SESSION_REREGISTERED,
    SESSION_CLOSED,
    SESSION_UNREGISTERED,
    docstore::CHANGED,
    SEED_WAIT_VIEW_CHANGED,
    SETTING_CHANGED,
];

#[derive(Default, Deserialize)]
#[serde(default)]
struct CaptureRead {
    profile_id: String,
    read_at: String,
}

pub fn register(f: &mut Features) {
    f.snapshot(ASKS_UPDATED, |d, profile| async move {
        Ok(Map::from_iter([
            ("asks".into(), json!(d.asks_shown_in(&profile).await)),
            ("profile_id".into(), json!(profile)),
        ]))
    });
    f.first_screen(|d, profile| async move {
        let asks = json!(d.asks_shown_in(&profile).await);
        Ok(Map::from_iter([("asks".into(), asks)]))
    });
    f.projections.on(
        [
            ASK_OPENED,
            ASK_PASSED,
            ASK_AMENDED,
            ASK_CLOSED,
            ASK_COMMAND_ENDED,
        ],
        |d, _| async move { d.project_snapshot(ASKS_UPDATED).await },
    );
    f.projections.on(MAY_STRAND, |d, event| async move {
        if d.may_strand_shown_asks(&event).await {
            d.project_snapshot(ASKS_UPDATED).await;
        }
    });
    f.projections
        .on([QUICK_CAPTURE_READ], |d, event| async move {
            d.project_quick_capture_read(&event);
        });
}

#[methods]
impl Daemon {
    pub async fn may_strand_shown_asks(&self, event: &Event) -> bool {
        if !MAY_STRAND.contains(&&event.name[..]) {
            return false;
        }
        let about = match &event.name[..] {
            docstore::CHANGED => {
                let seeds = format!("{}/{}", garden::NAMESPACE, garden::COLLECTION_SEEDS);
                let seed = event.subject.strip_prefix(&seeds);
                match seed.and_then(|seed| seed.strip_prefix('/')) {
                    Some(seed) => Some(seed),
                    None => return false,
                }
            }
            SEED_WAIT_VIEW_CHANGED => Some(&event.subject[..]),
            SETTING_CHANGED if event.subject != setting::GARDEN_TENDER_RESUME.key => return false,
            _ => None,
        };
        let shown = match about {
            Some(seed) => self.store.has_asks_to(&Address::tender_of(seed)).await,
            None => self.store.has_asks().await,
        };
        shown.unwrap_or_else(|err| {
            self.logf(&format!(
                "asks: reading whether {} changes a shown ask: {err}",
                event.name
            ));
            false
        })
    }

    /// Every ask that is shown. One that does not read is left out, and the log says so.
    pub async fn shown_asks(&self) -> Vec<ShownAsk> {
        let stored = self.store.asks().await.unwrap_or_else(|err| {
            self.logf(&format!("asks: reading asks: {err}"));
            Vec::new()
        });
        let mut asks = Vec::new();
        for ask in stored {
            let id = ask.id.clone();
            match self.read_ask(ask).await {
                Ok(shown) => asks.push(shown),
                Err(err) => self.logf(&format!("asks: ask {id} cannot be shown: {err}")),
            }
        }
        asks
    }

    pub async fn asks_shown_in(&self, profile: &str) -> Vec<attn_protocol::Ask> {
        let asks = self.shown_asks().await.into_iter();
        let shown = asks.filter(|ask| ask.shown_in(profile) && !ask.stored.is_kept_from_user());
        shown.map(|ask| ask.wire).collect()
    }

    /// An ask that is unknown or does not read is refused by the command itself, in its own words.
    pub async fn require_ask_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied> {
        let id = id.trim();
        if id.is_empty() {
            return Ok(());
        }
        let Ok(stored) = self
            .store
            .across_profiles("shown_in enforces profile visibility and returns not found")
            .get_ask(id)
            .await
        else {
            return Ok(());
        };
        match self.read_ask(stored).await {
            Ok(shown) if !shown.shown_in(selected) => Err(Denied {
                reason: format!("ask {id} not found"),
                refusal: None,
            }),
            _ => Ok(()),
        }
    }

    fn project_quick_capture_read(&self, event: &Event) {
        let read: CaptureRead = match event.decode() {
            Ok(read) => read,
            Err(err) => return self.logf(&format!("quick capture projection: {err}")),
        };
        let message = QuickCaptureReadMessage {
            capture_id: event.subject.clone(),
            profile_id: ProfileID::new(read.profile_id),
            read_at: read.read_at,
            ..QuickCaptureReadMessage::new()
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "it is a projection: the fact came first"
        )]
        self.publish_to_app(message.profile_id.as_str(), &json!(message));
    }
}
