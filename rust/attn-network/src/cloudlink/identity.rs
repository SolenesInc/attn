use std::io::ErrorKind;

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use attn_rt::random;
use curve25519_dalek::MontgomeryPoint;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

use super::b64;
use crate::disk;
use crate::json::{self, record};

const SIGN_KEY_FILE: &str = "cloud_sign_key";
const NOISE_KEY_FILE: &str = "cloud_noise_key";
const HOME_ID_FILE: &str = "cloud_home_id";

#[derive(Clone)]
pub(super) struct NoiseKey {
    pub private: [u8; 32],
    pub public: [u8; 32],
}

impl NoiseKey {
    pub fn from_private(private: [u8; 32]) -> NoiseKey {
        NoiseKey {
            private,
            public: MontgomeryPoint::mul_base_clamped(private).to_bytes(),
        }
    }
}

/// The keys by which the Cloud Relay and the phones know this home.
#[derive(Clone)]
pub struct Identity {
    dir: String,
    sign_key: SigningKey,
    pub(super) noise_key: NoiseKey,
}

record! {
    Registration {
        home_id: String = "home_id",
        home_sign_pub: String = "home_sign_pub",
    }
}

impl Identity {
    /// The keys in that folder, made now when there are none.
    pub fn load(fs: &Fs, dir: &str) -> Result<Identity, String> {
        let sign = load_or_create_key(fs, &filepath::join(&[dir, SIGN_KEY_FILE]))?;
        let noise = load_or_create_key(fs, &filepath::join(&[dir, NOISE_KEY_FILE]))?;
        Ok(Identity::of(dir, sign, noise))
    }

    pub(super) fn of(dir: &str, sign: [u8; 32], noise: [u8; 32]) -> Identity {
        Identity {
            dir: dir.into(),
            sign_key: SigningKey::from_bytes(&sign),
            noise_key: NoiseKey::from_private(noise),
        }
    }

    pub fn sign_pub(&self) -> [u8; 32] {
        self.sign_key.verifying_key().to_bytes()
    }

    pub fn noise_pub(&self) -> [u8; 32] {
        self.noise_key.public
    }

    pub(super) fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.sign_key.sign(message).to_bytes()
    }

    /// Empty until this home has registered with these keys.
    pub async fn home_id(&self) -> String {
        let path = filepath::join(&[&self.dir, HOME_ID_FILE]);
        let saved = files::run(move |fs| fs.read(path).unwrap_or_default()).await;
        let saved: Registration = json::read_object(&saved).unwrap_or_default();
        if saved.home_sign_pub == b64(&self.sign_pub()) {
            saved.home_id
        } else {
            String::new()
        }
    }

    pub(super) async fn save_home_id(&self, home_id: &str) -> Result<(), String> {
        let path = filepath::join(&[&self.dir, HOME_ID_FILE]);
        let text = json::write(&Registration {
            home_id: home_id.into(),
            home_sign_pub: b64(&self.sign_pub()),
        })?;
        files::run(move |fs| write_file_atomic(fs, &path, (text + "\n").as_bytes())).await
    }
}

fn load_or_create_key(fs: &Fs, path: &str) -> Result<[u8; 32], String> {
    match disk::read(fs, path) {
        Ok(data) => <[u8; 32]>::try_from(&data[..]).map_err(|_| {
            let held = data.len();
            format!("{path} holds {held} bytes, want a 32-byte key; it was not written by attn")
        }),
        Err(err) if err.err.kind() == ErrorKind::NotFound => {
            let mut key = [0; 32];
            key.copy_from_slice(&random::bytes(32));
            write_file_atomic(fs, path, &key)?;
            Ok(key)
        }
        Err(err) => Err(err.to_string()),
    }
}

fn write_file_atomic(fs: &Fs, path: &str, data: &[u8]) -> Result<(), String> {
    filepath::mkdir_all(fs, &filepath::dir(path), 0o700).map_err(|err| err.to_string())?;
    let staged = format!("{path}.tmp");
    disk::write(fs, &staged, data, 0o600).map_err(|err| err.to_string())?;
    fs.rename(&staged, path)
        .map_err(|err| format!("rename {staged} {path}: {}", os_error(&err)))
}

/// A phone's id: the start of its key's digest, in base32.
pub fn key_id(public: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let digest = Sha256::digest(public);
    let (mut id, mut held, mut bits) = (String::new(), 0u32, 0);
    for byte in &digest[..16] {
        held = held << 8 | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            id.push(char::from(ALPHABET[(held >> bits & 31) as usize]));
        }
    }
    id.push(char::from(ALPHABET[(held << (5 - bits) & 31) as usize]));
    id
}
