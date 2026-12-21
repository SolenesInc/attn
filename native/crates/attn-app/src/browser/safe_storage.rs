//! The key attn's Chromium encrypts its cookies with, which only the macOS Keychain keeps.

use std::fmt::Display;
use std::fs::{self, File};
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rusqlite::Connection;
use zeroize::Zeroizing;

use super::chrome::Secret;
use super::cookie_key::{CookieKey, GIVEN_FOLDER, value_for};
use super::keychain::{self, Refusal};

pub(super) const ACCOUNT: &str = "attn";
/// The password every Chromium uses under `--use-mock-keychain`, as attn's did until 2026-12.
const MOCK_PASSWORD: &[u8] = b"mock_password";
const PASSWORD_BYTES: usize = 16;
/// Where Chromium keeps the settings it guards, such as the profile's extensions and whether
/// session cookies stay, each with an encrypted SHA-256. It resets one whose hash does not open.
const GUARDED: &str = "Secure Preferences";
const HASH_BYTES: usize = 32;
/// The tag, the hash, and the block of padding AES adds to it, in base64.
const SEALED_HASH_CHARS: usize = 68;

/// Makes `service`'s Keychain entry ready for Chromium to read without a prompt, and moves what
/// Chromium encrypted under `profiles` to its password. Chromium deletes the cookies it cannot decrypt, so
/// it must not start unless this answers Ok.
pub(super) fn ready(service: &str, profiles: &Path) -> Result<(), String> {
    rekey(profiles, &password(service)?)
}

fn password(service: &str) -> Result<Secret, String> {
    let told = |refusal| match refusal {
        Refusal::Denied | Refusal::NoPrompt => format!(
            "it keeps its logins under “{service}” in your Keychain, which attn may only use \
             once you choose Always Allow. Restart attn to be asked again"
        ),
        refusal => format!("the Keychain did not give attn “{service}” ({refusal:?})"),
    };
    match keychain::password_unasked(service, ACCOUNT) {
        Ok(password) => return Ok(password),
        Err(Refusal::NoEntry) => {
            let made = random_password().map_err(|why| format!("cannot make a key: {why}"))?;
            keychain::add(service, ACCOUNT, &made).map_err(told)?;
        }
        Err(_) => {
            keychain::password(service, ACCOUNT).map_err(told)?;
        }
    }
    keychain::password_unasked(service, ACCOUNT).map_err(told)
}

fn random_password() -> std::io::Result<Secret> {
    let mut random = Zeroizing::new([0_u8; PASSWORD_BYTES]);
    File::open("/dev/urandom")?.read_exact(random.as_mut_slice())?;
    let mut password = Vec::with_capacity(PASSWORD_BYTES * 2);
    for byte in random.iter() {
        for digit in [byte >> 4, byte & 15] {
            password.push(b"0123456789abcdef"[usize::from(digit)]);
        }
    }
    Ok(Secret::new(password))
}

/// Encrypts with `password` each cookie and each guarded setting's hash under `profiles` that is
/// still encrypted with the mock Keychain's password, and leaves everything else as it is.
pub fn rekey(profiles: &Path, password: &Secret) -> Result<(), String> {
    let derived = |password: &Secret| {
        CookieKey::derived(password, GIVEN_FOLDER).ok_or("the cookies' key could not be made")
    };
    let old = derived(&Secret::new(MOCK_PASSWORD.to_vec()))?;
    let new = derived(password)?;
    let unread =
        |at: &Path, why: &dyn Display| format!("cannot encrypt {} again: {why}", at.display());
    for folder in folders(profiles).map_err(|why| unread(profiles, &why))? {
        let guarded = folder.join(GUARDED);
        rekey_hashes(&guarded, &old, &new).map_err(|why| unread(&guarded, &why))?;
        if let Some(store) = super::chrome::cookie_store(&folder) {
            rekey_store(&store, &old, &new).map_err(|why| unread(&store, &why))?;
        }
    }
    Ok(())
}

fn folders(profiles: &Path) -> std::io::Result<Vec<PathBuf>> {
    match fs::read_dir(profiles) {
        Ok(entries) => entries.map(|entry| Ok(entry?.path())).collect(),
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(why) => Err(why),
    }
}

/// Changes the hashes in place, each for one of the same length, because Chromium's own order and
/// form of the rest of the file is what the hashes are of.
fn rekey_hashes(guarded: &Path, old: &CookieKey, new: &CookieKey) -> std::io::Result<()> {
    let mut text = match fs::read_to_string(guarded) {
        Ok(text) => text,
        Err(why) if matches!(why.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(());
        }
        Err(why) => return Err(why),
    };
    let moved: Vec<(usize, String)> = text
        .split('"')
        .scan(0, |at, part| {
            let start = *at;
            *at += part.len() + 1;
            Some((start, part))
        })
        .filter(|(_, part)| part.len() == SEALED_HASH_CHARS)
        .filter_map(|(start, part)| {
            let hash = old.open(&BASE64.decode(part).ok()?)?;
            let sealed = new.seal(&hash).filter(|_| hash.len() == HASH_BYTES)?;
            Some((start, BASE64.encode(sealed)))
        })
        .collect();
    if moved.is_empty() {
        return Ok(());
    }
    for (start, sealed) in moved {
        text.replace_range(start..start + SEALED_HASH_CHARS, &sealed);
    }
    let mut whole = tempfile::NamedTempFile::new_in(guarded.parent().unwrap_or(guarded))?;
    whole.write_all(text.as_bytes())?;
    whole.as_file().sync_all()?;
    whole.persist(guarded)?;
    Ok(())
}

fn rekey_store(store: &Path, old: &CookieKey, new: &CookieKey) -> rusqlite::Result<()> {
    let mut connection = Connection::open(store)?;
    connection.pragma_update(None, "secure_delete", true)?;
    if !connection.table_exists(None, "cookies")? {
        return Ok(());
    }
    let moving = connection.transaction()?;
    {
        let mut cookies = moving.prepare("SELECT rowid, host_key, encrypted_value FROM cookies")?;
        let mut update =
            moving.prepare("UPDATE cookies SET encrypted_value = ?1 WHERE rowid = ?2")?;
        let mut moved = Vec::new();
        let mut rows = cookies.query([])?;
        while let Some(row) = rows.next()? {
            let (Ok(host_key), Ok(sealed)) = (row.get::<_, String>(1), row.get::<_, Vec<u8>>(2))
            else {
                continue;
            };
            let Some(plain) = old.open(&sealed) else {
                continue;
            };
            if value_for(&plain, &host_key).is_none() {
                continue;
            }
            if let Some(sealed) = new.seal(&plain) {
                moved.push((row.get::<_, i64>(0)?, sealed));
            }
        }
        for (rowid, sealed) in moved {
            update.execute((sealed, rowid))?;
        }
    }
    moving.commit()
}
