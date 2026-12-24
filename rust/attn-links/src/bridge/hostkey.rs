use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::random;
use attnd_bridge_transport::{KeyKind, PrivatePkcs8KeyDer};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use parking_lot::Mutex;
use rustls::crypto::aws_lc_rs::sign::any_supported_type;
use sha2::{Digest, Sha256};

use crate::disk;

const ML_DSA_65: &str = "ssh-mldsa-65";
const ED25519: &str = "ssh-ed25519";

/// What comes before the key itself in the DER of a public key (RFC 9881, RFC 8410).
const ML_DSA_65_SPKI: &[u8] = &[
    0x30, 0x82, 0x07, 0xb2, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03,
    0x12, 0x03, 0x82, 0x07, 0xa1, 0x00,
];
const ED25519_SPKI: &[u8] = &[
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];
/// What comes before the seed in the PKCS#8 DER of a private key, as Go writes it.
const ML_DSA_65_PKCS8: &[u8] = &[
    0x30, 0x34, 0x02, 0x01, 0x00, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04,
    0x03, 0x12, 0x04, 0x22, 0x80, 0x20,
];
const ED25519_PKCS8: &[u8] = &[
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];
const SEED: usize = 32;

/// Keeps two that find no key from each writing one.
static HOST_KEY_FILE: Mutex<()> = Mutex::new(());

/// A daemon's public key as its peers write it down: the line of an authorized_keys file.
pub async fn public_host_key(path: &Path) -> Result<String, String> {
    host_keys(path).await.map(|keys| keys.ml_dsa)
}

pub(super) struct HostKeys {
    /// The public half of the ML-DSA-65 key.
    pub ml_dsa: String,
    pub pkcs8: Vec<PrivatePkcs8KeyDer<'static>>,
}

pub(super) async fn host_keys(path: &Path) -> Result<HostKeys, String> {
    let path = path.to_path_buf();
    files::run(move |fs| {
        let _alone = HOST_KEY_FILE.lock();
        read_or_make(fs, &path)
    })
    .await
}

pub(super) fn read_or_make(fs: &Fs, path: &PathBuf) -> Result<HostKeys, String> {
    let mut data = match fs.read(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
        read => read
            .map_err(|err| PathError::new("open", &path.display().to_string(), err).to_string())?,
    };
    let wrong = |why: &str| format!("bridge host key {}: {why}", path.display());
    let mut pkcs8 = Vec::new();
    let mut ml_dsa = None;
    for block in pem_blocks(&data) {
        let der = match block.label.as_str() {
            "PRIVATE KEY" => block.bytes,
            "OPENSSH PRIVATE KEY" => ed25519_of_openssh(&block.bytes)
                .ok_or_else(|| wrong("not an Ed25519 key without a passphrase"))?,
            other => return Err(wrong(&format!("ssh: unsupported key type \"{other}\""))),
        };
        let key = PrivatePkcs8KeyDer::from(der);
        let public = public_of(&key).map_err(|err| wrong(&err))?;
        if public.kind == KeyKind::MlDsa65 {
            ml_dsa = Some(public.line());
        }
        pkcs8.push(key);
    }
    if let Some(ml_dsa) = ml_dsa {
        return Ok(HostKeys { ml_dsa, pkcs8 });
    }
    let made = [ML_DSA_65_PKCS8, &random::bytes(SEED)].concat();
    let key = PrivatePkcs8KeyDer::from(made.clone());
    let ml_dsa = public_of(&key)?.line();
    data.extend_from_slice(pem(&made).as_bytes());
    replace_file(fs, path, &data)?;
    pkcs8.push(key);
    Ok(HostKeys { ml_dsa, pkcs8 })
}

fn replace_file(fs: &Fs, path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let (mut file, staged) = fs.create_temp(dir, ".bridge-host-key-").map_err(|err| {
        let at = dir.join(".bridge-host-key-*");
        let why = PathError::new("open", &at.display().to_string(), err);
        format!("create bridge host key: {why}")
    })?;
    let name = staged.to_string_lossy();
    let written = file.write_all(data);
    let written = written.map_err(|err| PathError::new("write", &name, err).to_string());
    let closed = disk::close(file, &name);
    let kept = written
        .and(closed)
        .and_then(|()| disk::rename(fs, &name, &path.to_string_lossy()));
    if kept.is_err() {
        let _ = fs.remove_file(&staged);
    }
    kept
}

struct Block {
    label: String,
    bytes: Vec<u8>,
}

/// The blocks of a PEM file. What is no block is passed over, as Go's pem.Decode does.
fn pem_blocks(data: &[u8]) -> Vec<Block> {
    let text = String::from_utf8_lossy(data);
    let mut blocks = Vec::new();
    let mut open: Option<(&str, String)> = None;
    for line in text.lines().map(str::trim_end) {
        let edge = line.strip_suffix("-----").unwrap_or_default();
        if let Some(label) = edge.strip_prefix("-----BEGIN ") {
            open = Some((label, String::new()));
        } else if let Some(ended) = edge.strip_prefix("-----END ") {
            if let Some((label, body)) = open.take()
                && label == ended
                && let Ok(bytes) = STANDARD.decode(body)
            {
                let label = label.to_string();
                blocks.push(Block { label, bytes });
            }
        } else if let Some((_, body)) = &mut open {
            body.push_str(line);
        }
    }
    blocks
}

fn pem(der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    let mut text = String::from("-----BEGIN PRIVATE KEY-----\n");
    for line in body.as_bytes().chunks(64) {
        text.push_str(&String::from_utf8_lossy(line));
        text.push('\n');
    }
    text + "-----END PRIVATE KEY-----\n"
}

/// attn wrote its Ed25519 key in OpenSSH's own format until v0.18.0, and a machine paired then still has it.
fn ed25519_of_openssh(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut rest = Wire(bytes.strip_prefix(b"openssh-key-v1\0")?);
    let (cipher, kdf, _options) = (rest.string()?, rest.string()?, rest.string()?);
    if cipher != b"none" || kdf != b"none" || rest.number()? != 1 {
        return None;
    }
    let _public = rest.string()?;
    let mut private = Wire(rest.string()?);
    if private.number()? != private.number()? || private.string()? != ED25519.as_bytes() {
        return None;
    }
    let (_public, pair) = (private.string()?, private.string()?);
    (pair.len() == 2 * SEED).then(|| [ED25519_PKCS8, &pair[..SEED]].concat())
}

/// SSH's encoding: numbers in four bytes, and strings after their length.
struct Wire<'a>(&'a [u8]);

impl<'a> Wire<'a> {
    fn number(&mut self) -> Option<u32> {
        let (number, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(u32::from_be_bytes(*number))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.number()?).ok()?;
        let (string, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(string)
    }
}

fn public_of(key: &PrivatePkcs8KeyDer<'_>) -> Result<PublicKey, String> {
    let signing = any_supported_type(&key.clone_key().into()).map_err(|err| err.to_string())?;
    let spki = signing.public_key().ok_or("it gives no public key")?;
    PublicKey::of_spki(&spki).ok_or_else(|| "it is neither ML-DSA-65 nor Ed25519".into())
}

struct PublicKey {
    kind: KeyKind,
    key: Vec<u8>,
}

impl PublicKey {
    fn of_spki(spki: &[u8]) -> Option<PublicKey> {
        let ml_dsa = spki
            .strip_prefix(ML_DSA_65_SPKI)
            .map(|key| (KeyKind::MlDsa65, key));
        let ed25519 = || {
            spki.strip_prefix(ED25519_SPKI)
                .map(|key| (KeyKind::Ed25519, key))
        };
        let (kind, key) = ml_dsa.or_else(ed25519)?;
        PublicKey::sized(kind, key)
    }

    fn sized(kind: KeyKind, key: &[u8]) -> Option<PublicKey> {
        let size = match kind {
            KeyKind::MlDsa65 => 1952,
            KeyKind::Ed25519 => 32,
        };
        let key = key.to_vec();
        (key.len() == size).then_some(PublicKey { kind, key })
    }

    /// Reads the line that `line` writes, whatever comment follows it.
    fn read(line: &str) -> Option<PublicKey> {
        let mut lines = line.lines().map(str::trim);
        let line = lines.find(|line| !line.is_empty() && !line.starts_with('#'))?;
        let mut words = line.split([' ', '\t']).filter(|word| !word.is_empty());
        let named = words.next()?;
        let blob = STANDARD.decode(words.next()?).ok()?;
        let mut rest = Wire(&blob);
        let (name, key) = (rest.string()?, rest.string()?);
        if name != named.as_bytes() || !rest.0.is_empty() {
            return None;
        }
        match named {
            ML_DSA_65 => PublicKey::sized(KeyKind::MlDsa65, key),
            ED25519 => PublicKey::sized(KeyKind::Ed25519, key),
            _ => None,
        }
    }

    fn name(&self) -> &'static str {
        match self.kind {
            KeyKind::MlDsa65 => ML_DSA_65,
            KeyKind::Ed25519 => ED25519,
        }
    }

    fn blob(&self) -> Vec<u8> {
        let mut blob = Vec::new();
        for part in [self.name().as_bytes(), &self.key] {
            let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
            blob.extend_from_slice(&length.to_be_bytes());
            blob.extend_from_slice(part);
        }
        blob
    }

    fn line(&self) -> String {
        format!("{} {}", self.name(), STANDARD.encode(self.blob()))
    }
}

/// Empty for a key that no bridge has.
pub(super) fn fingerprint(line: &str) -> String {
    let Some(key) = PublicKey::read(line) else {
        return String::new();
    };
    let sum = Sha256::digest(key.blob());
    format!("SHA256:{}", STANDARD_NO_PAD.encode(sum))
}

pub(super) fn line_of_spki(spki: &[u8]) -> Option<String> {
    PublicKey::of_spki(spki).map(|key| key.line())
}

/// Which key a dialing side asks for first: the one it has written down.
pub(super) fn host_key_order(pinned: &str) -> [KeyKind; 2] {
    match PublicKey::read(pinned) {
        Some(key) if key.kind == KeyKind::Ed25519 => [KeyKind::Ed25519, KeyKind::MlDsa65],
        _ => [KeyKind::MlDsa65, KeyKind::Ed25519],
    }
}

/// The key to write down in place of an Ed25519 one that the peer has just proved.
pub(super) fn handed_over_key(authenticated: &str, handed_over: &str) -> Option<String> {
    PublicKey::read(authenticated).filter(|key| key.kind == KeyKind::Ed25519)?;
    let key = PublicKey::read(handed_over).filter(|key| key.kind == KeyKind::MlDsa65)?;
    Some(key.line())
}
