//! The vectors of the wire contract, which the Cloud Relay and the phone apps hold to as well.

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::cloud_relay::{decode_frame, encode_frame};
use super::identity::NoiseKey;
use super::noise::{Chosen, HandshakeKind, read_claim, relay_token};
use super::{Identity, MAX_PUSH_PLAINTEXT_BYTES, PushKey};
use crate::json;

fn bytes(hex: &str) -> Vec<u8> {
    let pairs = hex.as_bytes().chunks(2);
    let pairs = pairs.map(|pair| std::str::from_utf8(pair).unwrap());
    pairs
        .map(|pair| u8::from_str_radix(pair, 16).unwrap())
        .collect()
}

fn key(hex: &str) -> [u8; 32] {
    bytes(hex).try_into().unwrap()
}

#[derive(Deserialize)]
struct Handshake {
    kind: u8,
    home_static_private: String,
    home_static_public: String,
    home_ephemeral_private: String,
    home_mlkem_random: String,
    device_sign_pub: String,
    #[serde(default)]
    qr_secret: String,
    first_payload: String,
    device_first_frame: String,
    home_reply: String,
    device_to_home_plaintext: String,
    device_to_home: String,
    home_to_device_plaintext: String,
    home_to_device: String,
}

#[test]
fn a_handshake_answers_as_the_vectors_say() {
    let vectors = include_str!("../../../../internal/cloudlink/testdata/noise_vectors.json");
    let vectors: Vec<Handshake> = serde_json::from_str(vectors).unwrap();
    assert_eq!(vectors.len(), 2);
    for vector in vectors {
        let home = NoiseKey::from_private(key(&vector.home_static_private));
        assert_eq!(home.public, key(&vector.home_static_public));
        let first = bytes(&vector.device_first_frame);
        assert_eq!(first[0], vector.kind);
        let kind = HandshakeKind::of(vector.kind).unwrap();
        let chosen = Chosen {
            ephemeral: Some(key(&vector.home_ephemeral_private)),
            encapsulation: Some(key(&vector.home_mlkem_random)),
        };
        let sign_pub = bytes(&vector.device_sign_pub);
        let asked = read_claim(kind, &home, &sign_pub, &first[1..], &chosen).unwrap();
        assert_eq!(json::write(&asked.claim).unwrap(), vector.first_payload);
        let mut answered = asked.answer(&bytes(&vector.qr_secret), &chosen).unwrap();
        assert_eq!(answered.reply, bytes(&vector.home_reply));
        let heard = answered.transport.open(&bytes(&vector.device_to_home));
        assert_eq!(heard.unwrap(), vector.device_to_home_plaintext.as_bytes());
        let said = vector.home_to_device_plaintext.as_bytes();
        let sealed = answered.transport.seal(said).unwrap();
        assert_eq!(sealed, bytes(&vector.home_to_device));
    }
}

#[derive(Deserialize)]
struct Contract {
    sign_seed: String,
    sign_pub: String,
    frames: Vec<Frame>,
    relay_token: Token,
    signatures: Signatures,
}

#[derive(Deserialize)]
struct Frame {
    name: String,
    r#type: u8,
    conn_id: u32,
    payload: String,
    bytes: String,
}

#[derive(Deserialize)]
struct Token {
    qr_secret: String,
    token: String,
    token_hash: String,
}

#[derive(Deserialize)]
struct Signatures {
    register: Signed,
    auth_home: Signed,
}

#[derive(Deserialize)]
struct Signed {
    message: String,
    signature: String,
}

#[test]
fn frames_tokens_and_signatures_are_as_the_vectors_say() {
    let vectors = include_str!("../../../../internal/cloudlink/testdata/cloud_relay_vectors.json");
    let vectors: Contract = serde_json::from_str(vectors).unwrap();
    for frame in &vectors.frames {
        let (wire, payload) = (bytes(&frame.bytes), bytes(&frame.payload));
        let encoded = encode_frame(frame.r#type, frame.conn_id, &payload);
        assert_eq!(encoded, wire, "{}", frame.name);
        let decoded = decode_frame(&encoded).unwrap();
        let read = (decoded.kind, decoded.conn_id, &decoded.payload[..]);
        assert_eq!(read, (frame.r#type, frame.conn_id, &payload[..]));
    }
    let token = relay_token(&bytes(&vectors.relay_token.qr_secret));
    assert_eq!(token, key(&vectors.relay_token.token));
    let hash = Sha256::digest(token);
    assert_eq!(hash[..], bytes(&vectors.relay_token.token_hash));
    let identity = Identity::of("", key(&vectors.sign_seed), [1; 32]);
    let public = BASE64_URL_SAFE_NO_PAD.encode(identity.sign_pub());
    assert_eq!(public, vectors.sign_pub);
    for signed in [vectors.signatures.register, vectors.signatures.auth_home] {
        let signature = identity.sign(&bytes(&signed.message));
        assert_eq!(signature[..], bytes(&signed.signature));
    }
}

/// The wrappers are what the Cloud Relay sends APNs around the text, and FCM counts the key and the text.
#[test]
fn a_push_of_the_largest_size_fits_apns_and_fcm_and_one_byte_more_does_not() {
    let alert = r#"{"aps":{"alert":{"title":"attn","body":"An agent is waiting"},"mutable-content":1,"sound":"default"},"attn":""}"#;
    let size = |plaintext: usize| {
        let sealed = PushKey::fresh().seal(&vec![0; plaintext]).unwrap();
        BASE64_URL_SAFE_NO_PAD.encode(sealed).len()
    };
    let largest = size(MAX_PUSH_PLAINTEXT_BYTES);
    assert!(alert.len() + largest <= 4096 && "attn".len() + largest <= 4096);
    assert!(alert.len() + size(MAX_PUSH_PLAINTEXT_BYTES + 1) > 4096);
}
