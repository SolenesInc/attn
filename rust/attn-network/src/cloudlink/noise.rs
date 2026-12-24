use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use ml_kem::{EncapsulationKey, MlKem768};
use sha2::Sha256;
use snow::{Builder, HandshakeState, TransportState};

use super::cloud_relay::{ENVELOPE_HEADER, MAX_CLOUD_RELAY_FRAME};
use super::identity::NoiseKey;
use crate::json::{self, record};

const CLASSICAL_PATTERN: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const PSK_PATTERN: &str = "Noise_IKpsk2_25519_ChaChaPoly_SHA256";
const PSK_PLACEMENT: usize = 2;
const TAG_SIZE: usize = 16;

/// The home's second message without a payload: its ephemeral key and a tag.
const SECOND_MESSAGE_SIZE: usize = 32 + TAG_SIZE;

/// The largest Home Gateway message that fits one Cloud Relay frame once sealed.
pub const MAX_MESSAGE_BYTES: usize = MAX_CLOUD_RELAY_FRAME - ENVELOPE_HEADER - TAG_SIZE;

const HYBRID_PSK_INFO: &[u8] = b"attn-cloud/v1 noise psk";
const RELAY_TOKEN_INFO: &[u8] = b"attn-cloud/v1 relay token";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HandshakeKind {
    ClassicalPaired = 1,
    ClassicalPair = 2,
    Paired = 3,
    Pair = 4,
}

impl HandshakeKind {
    pub fn of(byte: u8) -> Option<HandshakeKind> {
        use HandshakeKind::*;
        [ClassicalPaired, ClassicalPair, Paired, Pair]
            .into_iter()
            .find(|kind| *kind as u8 == byte)
    }

    pub fn is_pairing(self) -> bool {
        matches!(self, HandshakeKind::Pair | HandshakeKind::ClassicalPair)
    }
}

record! {
    FirstMessage {
        profile_id: String = "profile_id" skip_serializing_if,
        pairing_id: String = "pairing_id" skip_serializing_if,
        phone_name: String = "device_name" skip_serializing_if,
        mlkem_key: String = "mlkem_ek" skip_serializing_if,
    }
}

fn derived(secret: &[u8], info: &[u8]) -> [u8; 32] {
    let mut key = [0; 32];
    Hkdf::<Sha256>::new(None, secret)
        .expand(info, &mut key)
        .expect("32 bytes are within what HKDF gives");
    key
}

pub(super) fn relay_token(secret: &[u8]) -> [u8; 32] {
    derived(secret, RELAY_TOKEN_INFO)
}

/// What a phone said first, before the home has answered.
pub(super) struct Asked {
    state: HandshakeState,
    pub claim: FirstMessage,
    pub phone_noise_pub: Vec<u8>,
}

/// The random numbers of an answer, which are only ever chosen for the vectors.
#[derive(Default)]
pub(super) struct Chosen {
    pub ephemeral: Option<[u8; 32]>,
    pub encapsulation: Option<[u8; 32]>,
}

pub(super) struct Answered {
    pub reply: Vec<u8>,
    pub transport: Transport,
}

pub(super) fn read_claim(
    kind: HandshakeKind,
    home: &NoiseKey,
    phone_sign_pub: &[u8],
    first: &[u8],
    chosen: &Chosen,
) -> Result<Asked, String> {
    let prologue = [b"attn-cloud/v1 noise\n", phone_sign_pub].concat();
    let pattern = match kind {
        HandshakeKind::ClassicalPaired => CLASSICAL_PATTERN,
        _ => PSK_PATTERN,
    };
    let opened = || {
        let mut builder = Builder::new(pattern.parse()?)
            .local_private_key(&home.private)?
            .prologue(&prologue)?;
        if let Some(ephemeral) = &chosen.ephemeral {
            builder = builder.fixed_ephemeral_key_for_testing_only(ephemeral);
        }
        let mut state = builder.build_responder()?;
        let mut payload = vec![0; first.len()];
        let length = state.read_message(first, &mut payload)?;
        payload.truncate(length);
        Ok((state, payload))
    };
    let (state, payload) = opened().map_err(|err: snow::Error| {
        let kind = kind as u8;
        format!("reading a phone's handshake of kind {kind}: {err}")
    })?;
    let phone_noise_pub = state.get_remote_static().unwrap_or_default().to_vec();
    Ok(Asked {
        claim: parse_claim(kind.is_pairing(), &payload)?,
        phone_noise_pub,
        state,
    })
}

impl Asked {
    /// Answers a phone that the home admits, with the secret of the QR code when it is pairing.
    pub fn answer(mut self, qr_secret: &[u8], chosen: &Chosen) -> Result<Answered, String> {
        let key = mlkem_key(&self.claim)?;
        let mut coins = [0; 32];
        coins.copy_from_slice(&attn_rt::random::bytes(32));
        let coins = chosen.encapsulation.unwrap_or(coins);
        let (ciphertext, shared) = key.encapsulate_deterministic(&coins.into());
        let psk = derived(&[&shared[..], qr_secret].concat(), HYBRID_PSK_INFO);
        let mut second = [0; SECOND_MESSAGE_SIZE];
        let mut finished = || {
            self.state.set_psk(PSK_PLACEMENT, &psk)?;
            self.state.write_message(&[], &mut second)
        };
        let length = finished().map_err(|err| err.to_string())?;
        let transport = self.state.into_transport_mode();
        Ok(Answered {
            reply: [&ciphertext[..], &second[..length]].concat(),
            transport: Transport(transport.map_err(|err| err.to_string())?),
        })
    }
}

fn parse_claim(pairing: bool, payload: &[u8]) -> Result<FirstMessage, String> {
    let claim: FirstMessage = json::read_object(payload)
        .map_err(|err| format!("a phone's handshake payload is not a JSON object: {err}"))?;
    if pairing && claim.pairing_id.is_empty() {
        return Err("a pairing handshake named no pairing_id; scan the QR code again".into());
    }
    if !pairing && claim.profile_id.is_empty() {
        return Err("a paired phone's handshake named no profile_id".into());
    }
    Ok(claim)
}

fn mlkem_key(claim: &FirstMessage) -> Result<EncapsulationKey<MlKem768>, String> {
    let raw = BASE64_URL_SAFE_NO_PAD
        .decode(&claim.mlkem_key)
        .map_err(|err| format!("a handshake's mlkem_ek is not base64url: {err}"))?;
    let refused = |why: String| {
        let held = raw.len();
        format!(
            "a handshake's mlkem_ek of {held} bytes is not an ML-KEM-768 encapsulation key: {why}"
        )
    };
    let key = raw[..]
        .try_into()
        .map_err(|_| refused("it has another length".into()))?;
    EncapsulationKey::new(key).map_err(|err| refused(err.to_string()))
}

/// The two ciphers of a connection. Each counts its messages, so they must be sealed in the order they are sent.
pub(super) struct Transport(TransportState);

impl Transport {
    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let length = plaintext.len();
        if length > MAX_MESSAGE_BYTES {
            return Err(format!(
                "a Home Gateway message of {length} bytes does not fit the Cloud Relay's {MAX_CLOUD_RELAY_FRAME}-byte frame; at most {MAX_MESSAGE_BYTES} bytes fit after the envelope and the Noise tag"
            ));
        }
        let mut sealed = vec![0; length + TAG_SIZE];
        self.0
            .write_message(plaintext, &mut sealed)
            .map_err(|err| err.to_string())?;
        Ok(sealed)
    }

    pub fn open(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        let mut plaintext = vec![0; ciphertext.len()];
        let length = self
            .0
            .read_message(ciphertext, &mut plaintext)
            .map_err(|err| err.to_string())?;
        plaintext.truncate(length);
        Ok(plaintext)
    }
}
