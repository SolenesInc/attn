//! Chrome extensions a person adds to one attn profile's Chromium browser tiles. Each lives
//! unpacked in that profile's Chromium folder, where Chromium loads it as an unpacked
//! extension from the profile's own preferences.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

#[cfg(target_os = "macos")]
use super::mac::rsa_signed;

pub const STORE: &str = "https://chromewebstore.google.com/";
const FOLDER: &str = "attn-extensions";
const REMOVED: &str = ".removed";
const UNPACKING: &str = ".unpacking-";
const UNPACKED_IN: &str = "unpacked";
const CRX_MAGIC: &[u8] = b"Cr24";
const CRX_VERSION: u32 = 3;
const CRX_SIGNED: &[u8] = b"CRX3 SignedData\0";
const UNPACKED: i64 = 4;
const REQUIRE_KEY: i64 = 1;
/// Chromium keeps an extension's own storage under these folders of its profile, named for the
/// extension's id.
const STORAGE: [&str; 3] = [
    "Local Extension Settings",
    "Sync Extension Settings",
    "Managed Extension Settings",
];
/// 1Password's package is 18.8 MB (8.12.50.20).
const FETCH_SECONDS: &str = "300";

/// A Chrome Web Store extension's id: 32 letters from a to p.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExtensionId(String);

impl ExtensionId {
    /// The id in a Chrome Web Store link, or the id itself.
    pub fn find(text: &str) -> Option<ExtensionId> {
        text.trim()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .rev()
            .find_map(ExtensionId::parse)
    }

    pub fn parse(text: &str) -> Option<ExtensionId> {
        (text.len() == 32 && text.bytes().all(|b| (b'a'..=b'p').contains(&b)))
            .then(|| ExtensionId(text.to_owned()))
    }

    fn of_key(key: &[u8]) -> ExtensionId {
        let hash = Sha256::digest(key);
        ExtensionId(
            hash[..16]
                .iter()
                .flat_map(|byte| [byte >> 4, byte & 0xf])
                .map(|nibble| char::from(b'a' + nibble))
                .collect(),
        )
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ExtensionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a person typed to find an extension by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    Nothing,
    Extension(ExtensionId),
    LinkWithoutId,
    Words(String),
}

impl Wanted {
    pub fn read(typed: &str) -> Wanted {
        let typed = typed.trim();
        if typed.is_empty() {
            return Wanted::Nothing;
        }
        if let Some(id) = ExtensionId::find(typed) {
            return Wanted::Extension(id);
        }
        let one_word = !typed.contains(char::is_whitespace);
        if typed.contains("://") || (one_word && typed.contains('/')) {
            return Wanted::LinkWithoutId;
        }
        Wanted::Words(typed.to_owned())
    }
}

/// The Chrome Web Store's search for `words`.
pub fn store_search(words: &str) -> String {
    format!("{STORE}search/{}", super::address::encoded(words))
}

/// The extension whose store page is at `url`.
pub fn on_store_page(url: &str) -> Option<ExtensionId> {
    let path = url.strip_prefix(STORE)?.strip_prefix("detail/")?;
    ExtensionId::find(path.split(['?', '#']).next()?)
}

/// An extension in a profile's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub id: ExtensionId,
    pub name: String,
    pub version: String,
    pub removed: bool,
}

/// The Chromium profile folder of the attn profile `profile` under `root`.
pub fn profile_folder(root: &Path, profile: &str) -> Option<PathBuf> {
    let named = !profile.is_empty()
        && !profile.starts_with('.')
        && profile
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    named.then(|| root.join(profile))
}

/// The folder that holds a profile's extensions, inside its Chromium profile folder.
pub fn folder(profile: &Path) -> PathBuf {
    profile.join(FOLDER)
}

/// The profile's extensions, by name.
pub fn listed(profile: &Path) -> Vec<Added> {
    let folder = folder(profile);
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut added: Vec<Added> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let id = ExtensionId::parse(entry.file_name().to_str()?)?;
            let manifest = read_manifest(&entry.path()).ok()?;
            Some(Added {
                name: name(&entry.path(), &manifest),
                version: text(&manifest, "version"),
                removed: removed_marker(&folder, &id).exists(),
                id,
            })
        })
        .collect();
    added.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
    added
}

/// The extensions Chromium loads in the profile, each with its folder.
pub fn kept(profile: &Path) -> Vec<(ExtensionId, PathBuf)> {
    let folder = folder(profile);
    listed(profile)
        .into_iter()
        .filter(|added| !added.removed)
        .map(|added| {
            let path = folder.join(added.id.as_str());
            (added.id, path)
        })
        .collect()
}

/// Fetches `id` from the Chrome Web Store into the profile's folder. Blocks while it downloads.
pub fn add(profile: &Path, id: &ExtensionId, chromium_version: &str) -> Result<Added, String> {
    prepare(profile, id, chromium_version)?;
    keep(profile, id)
}

/// Fetches `id` from the Chrome Web Store and unpacks it beside the profile's extensions, where
/// Chromium does not load it, and says what its package holds. Blocks while it downloads.
pub fn prepare(profile: &Path, id: &ExtensionId, chromium_version: &str) -> Result<Added, String> {
    let folder = folder(profile);
    let target = folder.join(id.as_str());
    if target.is_dir() {
        if !removed_marker(&folder, id).exists() {
            return Err(format!("{} is already added", shown(&target, id)));
        }
        return added(&target, id);
    }
    std::fs::create_dir_all(&folder)
        .map_err(|why| format!("cannot make {}: {why}", folder.display()))?;
    discard(profile, id);
    let staging = staging(&folder, id);
    let prepared =
        fetch(&staging, id, chromium_version).and_then(|()| added(&staging.join(UNPACKED_IN), id));
    if prepared.is_err() {
        discard(profile, id);
    }
    prepared
}

/// Adds the prepared `id` to the profile. An id removed since Chromium last started is kept
/// again instead.
pub fn keep(profile: &Path, id: &ExtensionId) -> Result<Added, String> {
    let folder = folder(profile);
    let target = folder.join(id.as_str());
    if target.is_dir() {
        std::fs::remove_file(removed_marker(&folder, id))
            .map_err(|why| format!("cannot keep {}: {why}", shown(&target, id)))?;
    } else {
        let moved = std::fs::rename(staging(&folder, id).join(UNPACKED_IN), &target);
        discard(profile, id);
        moved
            .map_err(|why| format!("cannot move the extension into {}: {why}", folder.display()))?;
    }
    added(&target, id)
}

/// Deletes what [`prepare`] fetched of `id`.
pub fn discard(profile: &Path, id: &ExtensionId) {
    let _ = std::fs::remove_dir_all(staging(&folder(profile), id));
}

fn staging(folder: &Path, id: &ExtensionId) -> PathBuf {
    folder.join(format!("{UNPACKING}{id}{}", this_run()))
}

/// Marks `id` for removal by the next [`sweep`], which deletes its files and storage.
pub fn remove(profile: &Path, id: &ExtensionId) -> Result<(), String> {
    let folder = folder(profile);
    if !folder.join(id.as_str()).is_dir() {
        return Err(format!("{id} is not added"));
    }
    std::fs::write(removed_marker(&folder, id), b"")
        .map_err(|why| format!("cannot remove {id}: {why}"))
}

fn this_run() -> String {
    format!("-{}", std::process::id())
}

/// Deletes the extensions marked for removal in every profile under `root`, with their
/// storage, and what earlier runs left half downloaded. Runs as the app chooses Chromium at
/// launch and again as Chromium starts, both while no profile is open.
pub fn sweep(root: &Path) {
    let this_run = this_run();
    let Ok(profiles) = std::fs::read_dir(root) else {
        return;
    };
    for profile in profiles.flatten().map(|entry| entry.path()) {
        let folder = folder(&profile);
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(UNPACKING) && !name.ends_with(&this_run) {
                let _ = std::fs::remove_dir_all(entry.path());
            } else if let Some(id) = name.strip_suffix(REMOVED).and_then(ExtensionId::parse) {
                forget(&profile, &id);
            }
        }
    }
}

fn forget(profile: &Path, id: &ExtensionId) {
    let folder = folder(profile);
    let target = folder.join(id.as_str());
    let mut gone = vec![target.clone()];
    gone.extend(STORAGE.map(|kind| profile.join(kind).join(id.as_str())));
    for path in gone {
        if let Err(why) = std::fs::remove_dir_all(&path)
            && why.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("attn-app: cannot remove {}: {why}", path.display());
            return;
        }
    }
    let _ = std::fs::remove_file(removed_marker(&folder, id));
}

/// What a profile's `extensions.settings` must become for its unpacked extensions in a folder
/// to be those kept.
#[derive(Debug, PartialEq)]
pub struct Settled {
    /// The new `extensions.settings`, when it must change.
    pub settings: Option<Value>,
    /// The kept extensions that `extensions.settings` did not load, which Chromium loads from its
    /// next start.
    pub waiting: Vec<ExtensionId>,
    /// Whether the new `extensions.settings` lists an extension the current one does not, counted
    /// as Chromium counts them as a profile loads: by an entry's location and path. A removed
    /// extension leaves an entry with neither.
    pub lists_another: bool,
}

/// The profile's `extensions.settings` with its unpacked extensions in `folder` made those of
/// `kept`.
pub fn settled(current: &Value, kept: &[(ExtensionId, PathBuf)], folder: &Path) -> Settled {
    let mut settings = current.as_object().cloned().unwrap_or_default();
    let ours = |entry: &Value| {
        entry["location"].as_i64() == Some(UNPACKED)
            && entry["path"]
                .as_str()
                .is_some_and(|path| Path::new(path).starts_with(folder))
    };
    let before = settings.clone();
    settings.retain(|id, entry| {
        !ours(entry) || kept.iter().any(|(kept, _)| kept.as_str() == id.as_str())
    });
    let mut waiting = Vec::new();
    let mut lists_another = false;
    for (id, path) in kept {
        let path = path.to_string_lossy();
        let entry = settings.get(id.as_str());
        let current = entry.is_some_and(|entry| {
            ours(entry) && entry["path"].as_str() == Some(&*path) && disabled(entry).is_none()
        });
        if !current {
            lists_another |=
                !entry.is_some_and(|entry| entry["location"].is_i64() && entry["path"].is_string());
            settings.insert(id.to_string(), unpacked(&path));
            waiting.push(id.clone());
        }
    }
    Settled {
        settings: (settings != before).then_some(Value::Object(settings)),
        waiting,
        lists_another,
    }
}

fn disabled(entry: &Value) -> Option<&Value> {
    entry
        .get("disable_reasons")
        .filter(|reasons| reasons.as_array().is_some_and(|all| !all.is_empty()))
}

fn unpacked(path: &str) -> Value {
    json!({
        "location": UNPACKED,
        "path": path,
        "creation_flags": REQUIRE_KEY,
        "from_webstore": false,
        "was_installed_by_default": false,
        "was_installed_by_oem": false,
        "disable_reasons": [],
    })
}

fn fetch(staging: &Path, id: &ExtensionId, chromium_version: &str) -> Result<(), String> {
    std::fs::create_dir_all(staging)
        .map_err(|why| format!("cannot make {}: {why}", staging.display()))?;
    let crx = staging.join("package.crx");
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={chromium_version}&acceptformat=crx3&x=id%3D{id}%26installsource%3Dondemand%26uc"
    );
    let fetched = Command::new("/usr/bin/curl")
        .args(["-q", "--fail", "--silent", "--show-error", "--location"])
        .args(["--proto", "=https", "--proto-redir", "=https"])
        .args(["--max-time", FETCH_SECONDS, "--output"])
        .arg(&crx)
        .arg(&url)
        .output()
        .map_err(|why| format!("cannot run curl: {why}"))?;
    if !fetched.status.success() {
        return Err(format!(
            "the Chrome Web Store did not send {id}: {}",
            String::from_utf8_lossy(&fetched.stderr).trim()
        ));
    }
    let bytes = std::fs::read(&crx).map_err(|why| format!("cannot read the package: {why}"))?;
    if bytes.is_empty() {
        return Err(format!("the Chrome Web Store has no extension {id}"));
    }
    let package = Package::read(&bytes)?;
    if package.id != *id {
        return Err(format!(
            "the package the Chrome Web Store sent for {id} is {}",
            package.id
        ));
    }
    let zip = staging.join("package.zip");
    std::fs::write(&zip, package.zip).map_err(|why| format!("cannot write the package: {why}"))?;
    let unpacked = staging.join("unpacked");
    let unzipped = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(&zip)
        .arg(&unpacked)
        .output()
        .map_err(|why| format!("cannot run ditto: {why}"))?;
    if !unzipped.status.success() {
        return Err(format!(
            "cannot unpack {id}: {}",
            String::from_utf8_lossy(&unzipped.stderr).trim()
        ));
    }
    keep_key(&unpacked, &package.key)
}

/// A CRX3 package: the zip of an extension and the public key that names it and signed it.
struct Package<'a> {
    id: ExtensionId,
    key: Vec<u8>,
    zip: &'a [u8],
}

impl<'a> Package<'a> {
    fn read(bytes: &'a [u8]) -> Result<Package<'a>, String> {
        let not = || "not a Chrome extension package".to_owned();
        let rest = bytes.strip_prefix(CRX_MAGIC).ok_or_else(not)?;
        let (version, rest) = word(rest).ok_or_else(not)?;
        if version != CRX_VERSION {
            return Err(format!("a version {version} package; attn reads version 3"));
        }
        let (length, rest) = word(rest).ok_or_else(not)?;
        let length = usize::try_from(length).map_err(|_| not())?;
        if rest.len() < length {
            return Err(not());
        }
        let (header, zip) = rest.split_at(length);
        let mut proofs = Vec::new();
        let mut signed = None;
        for (field, value) in Fields(header) {
            match (field, value) {
                (2, Field::Bytes(proof)) => proofs.extend(rsa_proof(proof)),
                (10000, Field::Bytes(data)) => signed = Some(data),
                _ => {}
            }
        }
        let no_id = || "the package names no extension id".to_owned();
        let signed = signed.ok_or_else(no_id)?;
        let named = Fields(signed)
            .find_map(|inner| match inner {
                (1, Field::Bytes(id)) if id.len() == 16 => Some(id),
                _ => None,
            })
            .ok_or_else(no_id)?;
        let id = ExtensionId(
            named
                .iter()
                .flat_map(|byte| [byte >> 4, byte & 0xf])
                .map(|nibble| char::from(b'a' + nibble))
                .collect(),
        );
        let (key, signature) = proofs
            .into_iter()
            .find(|(key, _)| ExtensionId::of_key(key) == id)
            .ok_or_else(|| format!("the package holds no key for {id}"))?;
        let signed_length = u32::try_from(signed.len()).map_err(|_| not())?;
        let digest = Sha256::new()
            .chain_update(CRX_SIGNED)
            .chain_update(signed_length.to_le_bytes())
            .chain_update(signed)
            .chain_update(zip)
            .finalize();
        if !rsa_signed(key, signature, &digest.into()) {
            return Err(format!(
                "the package for {id} is not signed with {id}'s key"
            ));
        }
        Ok(Package {
            id,
            key: key.to_vec(),
            zip,
        })
    }
}

fn rsa_proof(proof: &[u8]) -> Option<(&[u8], &[u8])> {
    let (mut key, mut signature) = (None, None);
    for (field, value) in Fields(proof) {
        match (field, value) {
            (1, Field::Bytes(bytes)) => key = Some(bytes),
            (2, Field::Bytes(bytes)) => signature = Some(bytes),
            _ => {}
        }
    }
    Some((key?, signature?))
}

#[cfg(not(target_os = "macos"))]
fn rsa_signed(_spki: &[u8], _signature: &[u8], _digest: &[u8; 32]) -> bool {
    false
}

fn word(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (word, rest) = bytes.split_first_chunk::<4>()?;
    Some((u32::from_le_bytes(*word), rest))
}

enum Field<'a> {
    Number,
    Bytes(&'a [u8]),
}

/// The fields of a protocol buffer message, as numbers and byte strings, until the first it
/// cannot read.
struct Fields<'a>(&'a [u8]);

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, Field<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let key = self.varint()?;
        let value = match key & 7 {
            0 => {
                self.varint()?;
                Field::Number
            }
            2 => {
                let length = usize::try_from(self.varint()?).ok()?;
                if self.0.len() < length {
                    self.0 = &[];
                    return None;
                }
                let (value, rest) = self.0.split_at(length);
                self.0 = rest;
                Field::Bytes(value)
            }
            _ => {
                self.0 = &[];
                return None;
            }
        };
        Some((key >> 3, value))
    }
}

impl Fields<'_> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0_u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(value);
            }
        }
        None
    }
}

fn keep_key(unpacked: &Path, key: &[u8]) -> Result<(), String> {
    let mut manifest = read_manifest(unpacked)?;
    manifest.insert(
        "key".into(),
        Value::String(base64::engine::general_purpose::STANDARD.encode(key)),
    );
    let text = serde_json::to_vec_pretty(&manifest).map_err(|why| why.to_string())?;
    std::fs::write(unpacked.join("manifest.json"), text)
        .map_err(|why| format!("cannot write the extension's manifest: {why}"))
}

fn read_manifest(unpacked: &Path) -> Result<Map<String, Value>, String> {
    let bytes = std::fs::read(unpacked.join("manifest.json"))
        .map_err(|why| format!("the extension has no manifest: {why}"))?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(manifest)) => Ok(manifest),
        Ok(_) => Err("the extension's manifest is not an object".into()),
        Err(why) => Err(format!("the extension's manifest is not JSON: {why}")),
    }
}

fn added(target: &Path, id: &ExtensionId) -> Result<Added, String> {
    let manifest = read_manifest(target)?;
    Ok(Added {
        id: id.clone(),
        name: name(target, &manifest),
        version: text(&manifest, "version"),
        removed: false,
    })
}

fn shown(target: &Path, id: &ExtensionId) -> String {
    read_manifest(target).map_or_else(|_| id.to_string(), |manifest| name(target, &manifest))
}

/// The extension's name, read from its default locale's messages when the manifest names a
/// message.
fn name(unpacked: &Path, manifest: &Map<String, Value>) -> String {
    let named = text(manifest, "name");
    let Some(message) = named
        .strip_prefix("__MSG_")
        .and_then(|rest| rest.strip_suffix("__"))
    else {
        return named;
    };
    let locale = text(manifest, "default_locale");
    std::fs::read(
        unpacked
            .join("_locales")
            .join(&locale)
            .join("messages.json"),
    )
    .ok()
    .and_then(|bytes| {
        let bytes = bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(&bytes)
            .to_vec();
        serde_json::from_slice::<Map<String, Value>>(&bytes).ok()
    })
    .and_then(|messages| {
        messages
            .into_iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(message))
            .and_then(|(_, value)| value["message"].as_str().map(str::to_owned))
    })
    .unwrap_or(named)
}

fn text(manifest: &Map<String, Value>, key: &str) -> String {
    manifest
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn removed_marker(folder: &Path, id: &ExtensionId) -> PathBuf {
    folder.join(format!("{id}{REMOVED}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OP: &str = "aeblfdkhhhdcdjpifhhbdiojplfjncoa";

    #[test]
    fn searches_the_store_for_a_name_but_never_for_a_pasted_link() {
        let words = |name: &str| Wanted::Words(name.to_owned());
        let cases = [
            ("  ", Wanted::Nothing),
            (OP, Wanted::Extension(ExtensionId(OP.to_owned()))),
            (" 1password ", words("1password")),
            ("Vue.js devtools", words("Vue.js devtools")),
            ("https://chromewebstore.google.com/", Wanted::LinkWithoutId),
            ("https://intranet.test/a b?token=1", Wanted::LinkWithoutId),
            ("intranet.test/page?token=1", Wanted::LinkWithoutId),
        ];
        for (typed, wanted) in cases {
            assert_eq!(Wanted::read(typed), wanted, "{typed:?}");
        }
        assert_eq!(
            store_search("tabs / notes?"),
            "https://chromewebstore.google.com/search/tabs%20%2F%20notes%3F"
        );
    }

    #[test]
    fn offers_the_extension_of_a_store_page_and_never_one_named_elsewhere_in_an_address() {
        const OTHER: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";
        let cases = [
            (format!("{STORE}detail/1password/{OP}"), Some(OP)),
            (format!("{STORE}detail/1password/{OP}/reviews"), Some(OP)),
            (
                format!("{STORE}detail/1password/{OP}?q={OTHER}#{OTHER}"),
                Some(OP),
            ),
            (format!("{STORE}search/{OP}"), None),
            (format!("{STORE}?next=detail/{OP}"), None),
            (
                format!("https://chromewebstore.google.com.evil.test/detail/{OP}"),
                None,
            ),
            (format!("https://evil.test/detail/{OP}"), None),
        ];
        for (url, id) in cases {
            let offered = on_store_page(&url);
            assert_eq!(offered.as_ref().map(ExtensionId::as_str), id, "{url}");
        }
    }

    #[test]
    fn finds_the_extension_id_in_what_a_person_pastes() {
        let cases = [
            (OP, Some(OP)),
            (" aeblfdkhhhdcdjpifhhbdiojplfjncoa\n", Some(OP)),
            (
                "https://chromewebstore.google.com/detail/1password-%E2%80%93-password-mana/aeblfdkhhhdcdjpifhhbdiojplfjncoa",
                Some(OP),
            ),
            (
                "https://chromewebstore.google.com/detail/aeblfdkhhhdcdjpifhhbdiojplfjncoa?hl=en&authuser=0",
                Some(OP),
            ),
            (
                "https://chrome.google.com/webstore/detail/1password/aeblfdkhhhdcdjpifhhbdiojplfjncoa",
                Some(OP),
            ),
            (
                "chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa/popup/index.html",
                Some(OP),
            ),
            ("AEBLFDKHHHDCDJPIFHHBDIOJPLFJNCOA", None),
            ("aeblfdkhhhdcdjpifhhbdiojplfjncoz", None),
            ("aeblfdkhhhdcdjpifhhbdiojplfjnco", None),
            ("https://chromewebstore.google.com/detail/1password", None),
            ("", None),
        ];
        for (pasted, id) in cases {
            assert_eq!(
                ExtensionId::find(pasted).as_ref().map(ExtensionId::as_str),
                id,
                "{pasted:?}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    mod package {
        use super::*;

        fn varint(mut n: u64, out: &mut Vec<u8>) {
            while n >= 0x80 {
                out.push((n as u8 & 0x7f) | 0x80);
                n >>= 7;
            }
            out.push(n as u8);
        }

        fn bytes_field(field: u64, value: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            varint(field << 3 | 2, &mut out);
            varint(value.len() as u64, &mut out);
            out.extend_from_slice(value);
            out
        }

        fn crx(version: u32, header: &[u8], zip: &[u8]) -> Vec<u8> {
            let mut out = CRX_MAGIC.to_vec();
            out.extend(version.to_le_bytes());
            out.extend((header.len() as u32).to_le_bytes());
            out.extend(header);
            out.extend(zip);
            out
        }

        /// A key made with openssl for these tests, and its signature of the package `crx` makes
        /// from `signed(KEY)` and the zip `PK zip`.
        const KEY: &[u8] = include_bytes!("../../tests/fixtures/crx/key.der");
        const SIGNATURE: &[u8] = include_bytes!("../../tests/fixtures/crx/signature.bin");

        fn proof(key: &[u8], signature: &[u8]) -> Vec<u8> {
            [bytes_field(1, key), bytes_field(2, signature)].concat()
        }

        fn signed(key: &[u8]) -> Vec<u8> {
            let id = Sha256::digest(key);
            bytes_field(10000, &bytes_field(1, &id[..16]))
        }

        #[test]
        fn reads_a_package_only_when_the_key_that_names_its_id_signed_it() {
            let id = ExtensionId::of_key(KEY);
            let other = b"another key".as_slice();
            let header =
                |proofs: &[Vec<u8>]| [proofs.concat(), vec![0x18, 0x01], signed(KEY)].concat();
            let good = header(&[
                bytes_field(2, &proof(other, b"signature")),
                bytes_field(2, &proof(KEY, SIGNATURE)),
            ]);
            let not_signed = || {
                Err(format!(
                    "the package for {id} is not signed with {id}'s key"
                ))
            };
            let no_key = || Err(format!("the package holds no key for {id}"));
            let cases: [(&str, Vec<u8>, Result<(), String>); 9] = [
                ("signed", crx(3, &good, b"PK zip"), Ok(())),
                ("another zip", crx(3, &good, b"PK zap"), not_signed()),
                (
                    "another signature",
                    crx(
                        3,
                        &header(&[bytes_field(2, &proof(KEY, b"signature"))]),
                        b"PK zip",
                    ),
                    not_signed(),
                ),
                (
                    "only an ecdsa proof",
                    crx(
                        3,
                        &header(&[bytes_field(3, &proof(KEY, SIGNATURE))]),
                        b"PK zip",
                    ),
                    no_key(),
                ),
                (
                    "no key for its id",
                    crx(
                        3,
                        &header(&[bytes_field(2, &proof(other, SIGNATURE))]),
                        b"PK zip",
                    ),
                    no_key(),
                ),
                (
                    "no id",
                    crx(3, &bytes_field(2, &proof(KEY, SIGNATURE)), b"PK zip"),
                    Err("the package names no extension id".into()),
                ),
                (
                    "version 2",
                    crx(2, &good, b"PK zip"),
                    Err("a version 2 package; attn reads version 3".into()),
                ),
                (
                    "a zip",
                    b"PK\x03\x04 zip".to_vec(),
                    Err("not a Chrome extension package".into()),
                ),
                (
                    "cut short",
                    crx(3, &good, b"")[..20].to_vec(),
                    Err("not a Chrome extension package".into()),
                ),
            ];
            for (case, bytes, want) in cases {
                let read = Package::read(&bytes);
                match want {
                    Ok(()) => {
                        let package = read.unwrap_or_else(|why| panic!("{case}: {why}"));
                        assert_eq!(package.id, id, "{case}");
                        assert_eq!(package.key, KEY, "{case}");
                        assert_eq!(package.zip, b"PK zip", "{case}");
                    }
                    Err(why) => assert_eq!(read.err(), Some(why), "{case}"),
                }
            }
        }
    }

    #[test]
    fn settles_the_profiles_unpacked_extensions_to_those_kept_and_leaves_the_others() {
        let folder = Path::new("/profiles/p/attn-extensions");
        let (a, b) = (ExtensionId(OP.into()), ExtensionId("a".repeat(32)));
        let path = |id: &ExtensionId| folder.join(id.as_str());
        let ours = |id: &ExtensionId| unpacked(&path(id).to_string_lossy());
        let pdf = json!({"location": 5, "path": "/app/pdf"});
        let elsewhere = json!({"location": 4, "path": "/Users/me/dev/ext"});
        let line = json!({"location": 8, "path": "/tmp/probe"});
        let others = json!({"pdf": pdf, "dev": elsewhere, "line": line});
        let with = |extra: &[(&ExtensionId, Value)]| {
            let mut all = others.as_object().unwrap().clone();
            for (id, entry) in extra {
                all.insert(id.to_string(), entry.clone());
            }
            Value::Object(all)
        };
        let mut chrome_kept = ours(&a);
        chrome_kept["manifest"] = json!({"name": "1Password"});
        let mut disabled = chrome_kept.clone();
        disabled["disable_reasons"] = json!([16_777_216]);
        let removed = json!({"disable_reasons": [16_777_216]});
        let settle = |settings: Option<Value>, waiting: &[&ExtensionId], lists_another| Settled {
            settings,
            waiting: waiting.iter().copied().cloned().collect(),
            lists_another,
        };
        let cases = [
            (
                "adds",
                with(&[]),
                vec![a.clone()],
                settle(Some(with(&[(&a, ours(&a))])), &[&a], true),
            ),
            (
                "adds again over what a removal left",
                with(&[(&a, removed)]),
                vec![a.clone()],
                settle(Some(with(&[(&a, ours(&a))])), &[&a], true),
            ),
            (
                "keeps what Chrome added to it",
                with(&[(&a, chrome_kept.clone())]),
                vec![a.clone()],
                settle(None, &[], false),
            ),
            (
                "enables",
                with(&[(&a, disabled)]),
                vec![a.clone()],
                settle(Some(with(&[(&a, ours(&a))])), &[&a], false),
            ),
            (
                "drops",
                with(&[(&a, chrome_kept.clone()), (&b, ours(&b))]),
                vec![b.clone()],
                settle(Some(with(&[(&b, ours(&b))])), &[], false),
            ),
            (
                "drops all",
                with(&[(&a, chrome_kept)]),
                vec![],
                settle(Some(with(&[])), &[], false),
            ),
            ("nothing kept", with(&[]), vec![], settle(None, &[], false)),
            (
                "no settings yet",
                Value::Null,
                vec![b.clone()],
                settle(Some(json!({b.as_str(): ours(&b)})), &[&b], true),
            ),
        ];
        for (case, current, kept, want) in cases {
            let kept: Vec<_> = kept.into_iter().map(|id| (id.clone(), path(&id))).collect();
            assert_eq!(settled(&current, &kept, folder), want, "{case}");
        }
    }

    #[test]
    fn lists_a_profiles_extensions_by_their_shown_name_and_forgets_removed_ones_at_the_sweep() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile-a");
        let folder = folder(&profile);
        let write = |id: &str, manifest: Value| {
            std::fs::create_dir_all(folder.join(id)).unwrap();
            std::fs::write(folder.join(id).join("manifest.json"), manifest.to_string()).unwrap();
        };
        let (named, messaged) = ("b".repeat(32), OP.to_owned());
        write(&named, json!({"name": "Zed", "version": "1.0"}));
        write(
            &messaged,
            json!({"name": "__MSG_extName__", "default_locale": "en", "version": "8.12"}),
        );
        let locale = folder.join(&messaged).join("_locales/en");
        std::fs::create_dir_all(&locale).unwrap();
        std::fs::write(
            locale.join("messages.json"),
            br#"{"extname": {"message": "1Password"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(folder.join("not-an-id")).unwrap();
        let storage = profile.join("Local Extension Settings").join(&messaged);
        std::fs::create_dir_all(&storage).unwrap();
        let id = |text: &str| ExtensionId(text.to_owned());
        let row = |text: &str, name: &str, version: &str, removed| Added {
            id: id(text),
            name: name.into(),
            version: version.into(),
            removed,
        };

        assert_eq!(
            listed(&profile),
            [
                row(&messaged, "1Password", "8.12", false),
                row(&named, "Zed", "1.0", false)
            ]
        );
        remove(&profile, &id(&messaged)).unwrap();
        assert_eq!(
            remove(&profile, &id(&"c".repeat(32))),
            Err(format!("{} is not added", "c".repeat(32)))
        );
        assert_eq!(
            listed(&profile)[0],
            row(&messaged, "1Password", "8.12", true)
        );
        assert_eq!(kept(&profile), [(id(&named), folder.join(&named))]);

        let (earlier, downloading) = (
            folder.join(format!("{UNPACKING}{named}-1")),
            folder.join(format!("{UNPACKING}{named}{}", this_run())),
        );
        std::fs::create_dir_all(&earlier).unwrap();
        std::fs::create_dir_all(&downloading).unwrap();

        sweep(root.path());
        assert_eq!(listed(&profile), [row(&named, "Zed", "1.0", false)]);
        assert!(!storage.exists());
        assert!(!folder.join(format!("{messaged}{REMOVED}")).exists());
        assert!(!earlier.exists(), "an earlier run's download is gone");
        assert!(downloading.exists(), "this run's download stays");
    }
}
