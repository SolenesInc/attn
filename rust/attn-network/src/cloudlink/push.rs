use std::fmt::{Display, Formatter};

use attn_rt::random;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use serde::Serialize;

use super::cloud_relay::FRAME_PUSH;
use super::{Link, Pairing, b64};
use crate::json;

/// The largest JSON plaintext that fits both APNs and FCM after sealing: APNs 4,096 B cap - 111 B alert JSON wrapper =
/// 3,985 base64url chars = 2,988 B sealed (stricter than FCM's 3,069 B, so fitting APNs fits both) - 36 B push key overhead
/// (8 B key id + 12 B nonce + 16 B tag) = 2,952 B.
pub const MAX_PUSH_PLAINTEXT_BYTES: usize = 2952;

const PUSH_KEY_ID_BYTES: usize = 8;
const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 12;

#[derive(Clone, PartialEq, Eq)]
pub struct PushKey {
    pub id: Vec<u8>,
    pub key: Vec<u8>,
}

impl std::fmt::Debug for PushKey {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        write!(to, "PushKey({})", b64(&self.id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushError {
    /// With what failed, when the connection was lost while the push was sent.
    LinkDown(Option<String>),
    SilentUnsupported,
    Failed(String),
}

impl Display for PushError {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        const LINK_DOWN: &str = "the home is not connected to Attn Cloud";
        match self {
            PushError::LinkDown(None) => to.write_str(LINK_DOWN),
            PushError::LinkDown(Some(why)) => write!(to, "{LINK_DOWN}: {why}"),
            PushError::SilentUnsupported => {
                to.write_str("the Cloud Relay does not advertise push_silent")
            }
            PushError::Failed(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for PushError {}

#[derive(Serialize)]
struct PushFrame<'a> {
    device: String,
    ciphertext: String,
    collapse_id: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    silent: bool,
}

impl PushKey {
    pub fn fresh() -> PushKey {
        PushKey {
            id: random::bytes(PUSH_KEY_ID_BYTES),
            key: random::bytes(KEY_BYTES),
        }
    }

    pub fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let cipher = ChaCha20Poly1305::new_from_slice(&self.key)
            .map_err(|_| "chacha20poly1305: bad key length")?;
        let nonce = random::bytes(NONCE_BYTES);
        let sealed = Nonce::try_from(&nonce[..])
            .map_err(|err| err.to_string())
            .and_then(|nonce| {
                cipher
                    .encrypt(&nonce, plaintext)
                    .map_err(|err| err.to_string())
            })?;
        Ok([&self.id[..], &nonce, &sealed].concat())
    }
}

impl Link {
    /// Whether the home is connected, and whether the Cloud Relay then carries silent pushes.
    pub fn push_capabilities(&self) -> (bool, bool) {
        match self.session() {
            None => (false, false),
            Some(session) => (true, session.push_silent),
        }
    }

    pub async fn push(
        &self,
        pairing: &Pairing,
        plaintext: &[u8],
        collapse_id: &str,
    ) -> Result<(), PushError> {
        self.send_push(pairing, plaintext, collapse_id, false).await
    }

    pub async fn push_silent(
        &self,
        pairing: &Pairing,
        plaintext: &[u8],
        collapse_id: &str,
    ) -> Result<(), PushError> {
        self.send_push(pairing, plaintext, collapse_id, true).await
    }

    async fn send_push(
        &self,
        pairing: &Pairing,
        plaintext: &[u8],
        collapse_id: &str,
        silent: bool,
    ) -> Result<(), PushError> {
        let Some(key) = &pairing.push_key else {
            return Err(PushError::Failed(format!(
                "phone {} has no push key yet; it gets one when it next connects",
                pairing.phone_id
            )));
        };
        let session = self.session().ok_or(PushError::LinkDown(None))?;
        if silent && !session.push_silent {
            return Err(PushError::SilentUnsupported);
        }
        let sealed = key.seal(plaintext).map_err(PushError::Failed)?;
        let payload = json::write(&PushFrame {
            device: b64(&pairing.phone_sign_pub),
            ciphertext: b64(&sealed),
            collapse_id,
            silent,
        })
        .map_err(PushError::Failed)?;
        session
            .write(FRAME_PUSH, 0, payload.as_bytes())
            .await
            .map_err(|err| PushError::LinkDown(Some(err)))
    }
}
