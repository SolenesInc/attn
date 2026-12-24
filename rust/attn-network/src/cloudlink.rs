//! The home's end of Attn Cloud: one connection to the Cloud Relay, over which phones speak Noise with the home. The Cloud
//! Relay carries what they say and cannot read it.

mod cloud_relay;
mod identity;
mod link;
mod noise;
mod push;
mod session;
#[cfg(test)]
mod vectors;

use attn_rt::BoxFuture;
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;

pub use identity::{Identity, key_id};
pub use link::{Config, Link, PAIRING_LIFETIME, PairingCode, Qr, State, Status};
pub use noise::MAX_MESSAGE_BYTES;
pub use push::{MAX_PUSH_PLAINTEXT_BYTES, PushError, PushKey};
pub use session::{PING_TIMER, SendError, Stream};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pairing {
    pub phone_id: String,
    pub profile_id: String,
    pub phone_sign_pub: Vec<u8>,
    pub phone_noise_pub: Vec<u8>,
    pub name: String,
    pub push_key: Option<PushKey>,
    pub api: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Phone {
    pub id: String,
    pub profile_id: String,
}

impl Pairing {
    fn phone(&self) -> Phone {
        Phone {
            id: self.phone_id.clone(),
            profile_id: self.profile_id.clone(),
        }
    }
}

/// What the link asks of the daemon. No lock of the link is held while `changed` or `logf` runs.
pub trait Home: Send + Sync + 'static {
    fn pairings(&self) -> BoxFuture<Result<Vec<Pairing>, String>>;
    fn add_pairing(&self, pairing: Pairing) -> BoxFuture<Result<(), String>>;
    /// The phone's push key, which is `fresh` when it had none.
    fn push_key(&self, phone: Phone, fresh: PushKey) -> BoxFuture<Result<PushKey, String>>;
    /// Runs in a task of its own until the phone's stream ends. The link's `run` waits for it.
    fn serve(&self, phone: Phone, stream: Stream, push_key: PushKey) -> BoxFuture<()>;
    fn changed(&self);
    fn logf(&self, line: &str);
}

fn b64(data: &[u8]) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(data)
}
