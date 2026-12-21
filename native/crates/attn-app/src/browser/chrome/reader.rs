use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Row};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{ChromeCookie, ChromeProfile, Copied, Priority, SameSite, Secret, Site, SiteCookies};

/// Where a profile keeps its cookies: Chromium moved them into `Network` on some platforms.
const STORES: [&str; 2] = ["Network/Cookies", "Cookies"];
/// The version from which an encrypted value starts with the SHA-256 of its host.
const HOST_HASHED: i64 = 24;
const ENCRYPTED: &[u8] = b"v10";
const SALT: &[u8] = b"saltysalt";
const ROUNDS: u32 = 1003;
const KEY_BYTES: usize = 16;
const IV: [u8; 16] = [b' '; 16];
const FROM_1601_TO_1970_MS: i64 = 11_644_473_600_000;
const SECURE_SCHEME: i64 = 2;
const COPY_TRIES: usize = 5;
const BUSY: &str = "Chrome is saving its cookies. Try again in a moment.";

pub(super) fn profiles(chrome: &Path) -> Result<Vec<ChromeProfile>, String> {
    let entries = fs::read_dir(chrome)
        .map_err(|_| format!("Google Chrome has no data at {}.", chrome.display()))?;
    let known: Value = fs::read(chrome.join("Local State"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut profiles: Vec<ChromeProfile> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|folder| folder == "Default" || folder.starts_with("Profile "))
        .filter(|folder| store(&chrome.join(folder)).is_some())
        .map(|folder| ChromeProfile {
            name: known["profile"]["info_cache"][&folder]["name"]
                .as_str()
                .unwrap_or(&folder)
                .to_owned(),
            folder,
        })
        .collect();
    profiles.sort_by(|a, b| a.folder.cmp(&b.folder));
    if profiles.is_empty() {
        return Err("Google Chrome has no profile with cookies.".into());
    }
    Ok(profiles)
}

pub(super) fn sites(profile: &Path, now_ms: i64) -> Result<Vec<Site>, String> {
    let copy = Copy::of(profile)?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    copy.each("host_key", now_ms, |row| {
        *counts
            .entry(site_of(&row.get::<_, String>(0)?))
            .or_default() += 1;
        Ok(())
    })?;
    Ok(counts
        .into_iter()
        .map(|(domain, cookies)| Site { domain, cookies })
        .collect())
}

pub(super) fn cookies(
    profile: &Path,
    password: &Secret,
    sites: &[String],
    now_ms: i64,
) -> Result<Vec<SiteCookies>, String> {
    let copy = Copy::of(profile)?;
    let key = derived(password).ok_or("Chrome's key could not be made from its password.")?;
    let mut picked: Vec<SiteCookies> = sites
        .iter()
        .map(|site| SiteCookies {
            fared: Copied {
                site: site.clone(),
                ..Copied::default()
            },
            cookies: Vec::new(),
        })
        .collect();
    let columns = "host_key, top_frame_site_key, name, value, encrypted_value, path, \
                   expires_utc, is_secure, is_httponly, has_expires, priority, samesite, \
                   source_scheme, source_port";
    copy.each(columns, now_ms, |row| {
        let host_key: String = row.get("host_key")?;
        let site = site_of(&host_key);
        let Some(into) = picked.iter_mut().find(|into| into.fared.site == site) else {
            return Ok(());
        };
        if !row.get::<_, String>("top_frame_site_key")?.is_empty() {
            into.fared.partitioned += 1;
            return Ok(());
        }
        let read = value(row, &host_key, &key, copy.version)
            .and_then(|value| value.map(|value| cookie(row, &host_key, value)).transpose());
        match read {
            Ok(Some(cookie)) => into.cookies.push(cookie),
            Ok(None) | Err(_) => into.fared.unreadable += 1,
        }
        Ok(())
    })?;
    Ok(picked)
}

/// The registrable domain of a cookie's host, so a person picks `example.com` once for all its
/// subdomains, and never one customer of a shared suffix, such as `github.io`, for another.
fn site_of(host_key: &str) -> String {
    let host = host_key.trim_start_matches('.');
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<std::net::IpAddr>().is_ok() {
        return host.to_owned();
    }
    psl::domain_str(host).unwrap_or(host).to_owned()
}

fn value(
    row: &Row,
    host_key: &str,
    key: &[u8; KEY_BYTES],
    version: i64,
) -> rusqlite::Result<Option<Secret>> {
    let encrypted: Vec<u8> = row.get("encrypted_value")?;
    if encrypted.is_empty() {
        return Ok(Some(Secret::new(row.get::<_, String>("value")?.into())));
    }
    let plain = encrypted
        .strip_prefix(ENCRYPTED)
        .and_then(|sealed| opened(sealed, key))
        .and_then(|plain| {
            if version < HOST_HASHED {
                return Some(Secret::new(plain.to_vec()));
            }
            let hash = Sha256::digest(host_key);
            Some(Secret::new(plain.strip_prefix(hash.as_slice())?.to_vec()))
        })
        .filter(|plain| std::str::from_utf8(plain.reveal()).is_ok());
    Ok(plain)
}

fn cookie(row: &Row, host_key: &str, value: Secret) -> rusqlite::Result<ChromeCookie> {
    let secure: bool = row.get("is_secure")?;
    let secure_source = row.get::<_, i64>("source_scheme")? == SECURE_SCHEME;
    let scheme = if secure || secure_source {
        "https"
    } else {
        "http"
    };
    let host = host_key.trim_start_matches('.');
    let port: i64 = row.get("source_port")?;
    let port = if port > 0 {
        format!(":{port}")
    } else {
        String::new()
    };
    Ok(ChromeCookie {
        url: format!("{scheme}://{host}{port}/"),
        domain: host_key.starts_with('.').then(|| host_key.to_owned()),
        name: row.get("name")?,
        value,
        path: row.get("path")?,
        secure,
        http_only: row.get("is_httponly")?,
        expires: row
            .get::<_, bool>("has_expires")?
            .then(|| row.get("expires_utc"))
            .transpose()?,
        same_site: match row.get::<_, i64>("samesite")? {
            0 => SameSite::None,
            1 => SameSite::Lax,
            2 => SameSite::Strict,
            _ => SameSite::Unspecified,
        },
        priority: match row.get::<_, i64>("priority")? {
            0 => Priority::Low,
            2 => Priority::High,
            _ => Priority::Medium,
        },
    })
}

fn store(profile: &Path) -> Option<PathBuf> {
    STORES
        .map(|store| profile.join(store))
        .into_iter()
        .find(|store| store.is_file())
}

/// A copy of a profile's cookies, still encrypted, in a folder only this person can open. It
/// goes when this is dropped.
struct Copy {
    _folder: tempfile::TempDir,
    connection: Connection,
    version: i64,
}

impl Copy {
    fn of(profile: &Path) -> Result<Copy, String> {
        let store = store(profile).ok_or("That Chrome profile has no cookies.")?;
        let folder = tempfile::tempdir()
            .map_err(|why| format!("attn could not make a temporary folder: {why}"))?;
        let copied = folder.path().join("Cookies");
        copy_still(&store, &copied)?;
        let unread = |_| "attn could not read Chrome's cookies.".to_owned();
        let connection = Connection::open(&copied).map_err(unread)?;
        let version = connection
            .query_row("SELECT value FROM meta WHERE key = 'version'", [], |row| {
                row.get::<_, String>(0)
            })
            .map_err(unread)?
            .parse()
            .map_err(|_| "attn does not know this version of Chrome's cookies.")?;
        Ok(Copy {
            _folder: folder,
            connection,
            version,
        })
    }

    /// Reads `columns` of every cookie that has not expired by `now_ms`.
    fn each(
        &self,
        columns: &str,
        now_ms: i64,
        mut take: impl FnMut(&Row) -> rusqlite::Result<()>,
    ) -> Result<(), String> {
        let now = (now_ms + FROM_1601_TO_1970_MS) * 1000;
        let mut read = || -> rusqlite::Result<()> {
            let mut statement = self.connection.prepare(&format!(
                "SELECT {columns} FROM cookies WHERE has_expires = 0 OR expires_utc > ?1"
            ))?;
            let mut rows = statement.query([now])?;
            while let Some(row) = rows.next()? {
                take(row)?;
            }
            Ok(())
        };
        read().map_err(|_| "attn does not know this version of Chrome's cookies.".to_owned())
    }
}

fn beside(store: &Path, suffix: &str) -> PathBuf {
    let mut path = store.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

/// Copies the store with its journals, again when Chrome wrote to it meanwhile, which could
/// leave the copy half old and half new.
fn copy_still(store: &Path, to: &Path) -> Result<(), String> {
    const PARTS: [&str; 3] = ["", "-journal", "-wal"];
    let stamps = || {
        PARTS.map(|part| {
            let meta = fs::metadata(beside(store, part)).ok()?;
            Some((meta.len(), meta.modified().ok()?))
        })
    };
    for _ in 0..COPY_TRIES {
        let before = stamps();
        for (part, stamp) in PARTS.iter().zip(&before) {
            let copy = beside(to, part);
            let _ = fs::remove_file(&copy);
            if stamp.is_some()
                && let Err(why) = fs::copy(beside(store, part), &copy)
                && why.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("attn could not copy Chrome's cookies: {why}"));
            }
        }
        if stamps() == before {
            return Ok(());
        }
    }
    Err(BUSY.into())
}

fn derived(password: &Secret) -> Option<Zeroizing<[u8; KEY_BYTES]>> {
    const PBKDF2: u32 = 2;
    const HMAC_SHA1: u32 = 1;
    let mut key = Zeroizing::new([0; KEY_BYTES]);
    let password = password.reveal();
    // SAFETY: each pointer goes with the length of its own buffer.
    let status = unsafe {
        CCKeyDerivationPBKDF(
            PBKDF2,
            password.as_ptr(),
            password.len(),
            SALT.as_ptr(),
            SALT.len(),
            HMAC_SHA1,
            ROUNDS,
            key.as_mut_ptr(),
            key.len(),
        )
    };
    (status == 0).then_some(key)
}

fn opened(sealed: &[u8], key: &[u8; KEY_BYTES]) -> Option<Zeroizing<Vec<u8>>> {
    crypt(DECRYPT, sealed, key)
}

const DECRYPT: u32 = 1;

fn crypt(operation: u32, from: &[u8], key: &[u8; KEY_BYTES]) -> Option<Zeroizing<Vec<u8>>> {
    const AES: u32 = 0;
    const PKCS7: u32 = 1;
    let mut to = Zeroizing::new(vec![0; from.len() + IV.len()]);
    let mut moved = 0;
    // SAFETY: each pointer goes with the length of its own buffer, and the IV is one AES block.
    let status = unsafe {
        CCCrypt(
            operation,
            AES,
            PKCS7,
            key.as_ptr().cast(),
            key.len(),
            IV.as_ptr().cast(),
            from.as_ptr().cast(),
            from.len(),
            to.as_mut_ptr().cast(),
            to.len(),
            &mut moved,
        )
    };
    to.truncate(moved);
    (status == 0).then_some(to)
}

unsafe extern "C" {
    fn CCKeyDerivationPBKDF(
        algorithm: u32,
        password: *const u8,
        password_length: usize,
        salt: *const u8,
        salt_length: usize,
        prf: u32,
        rounds: u32,
        key: *mut u8,
        key_length: usize,
    ) -> i32;
    fn CCCrypt(
        operation: u32,
        algorithm: u32,
        options: u32,
        key: *const c_void,
        key_length: usize,
        iv: *const c_void,
        from: *const c_void,
        from_length: usize,
        to: *mut c_void,
        to_length: usize,
        moved: *mut usize,
    ) -> i32;
}
