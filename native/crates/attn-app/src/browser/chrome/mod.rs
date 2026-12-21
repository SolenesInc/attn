//! Copies the cookies of sites a person picks out of Google Chrome, once, into one attn
//! profile's Chromium browser. Only a person starts it, from Settings.

#[cfg(target_os = "macos")]
mod copy;
#[cfg(target_os = "macos")]
mod reader;
#[cfg(target_os = "macos")]
mod trackers;

#[cfg(target_os = "macos")]
pub use copy::{import, profiles, read_sites};
#[cfg(target_os = "macos")]
pub(super) use reader::store as cookie_store;

use std::path::PathBuf;
use std::sync::Arc;

use zeroize::Zeroizing;

use super::host;

/// A value that opens an account. It has no `Debug`, so nothing that prints can hold one, and
/// its memory is wiped when it goes.
pub struct Secret(Zeroizing<Vec<u8>>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Secret {
        Secret(Zeroizing::new(bytes))
    }

    pub fn reveal(&self) -> &[u8] {
        &self.0
    }
}

type ReadKey = Arc<dyn Fn() -> Result<Secret, String> + Send + Sync>;
/// What finishes a piece of work on the main thread.
pub type Then = Box<dyn FnOnce() + Send>;
pub type Work = Box<dyn FnOnce() -> Then + Send>;

/// The Google Chrome a person can import from: its data folder and how to ask for the password
/// its cookies are encrypted with. `away` runs work off the main thread and its end on it.
#[derive(Clone)]
pub struct Chrome {
    pub folder: PathBuf,
    pub key: ReadKey,
    pub away: Arc<dyn Fn(Work)>,
}

/// Where a Chrome keeps its data, and the Keychain entry that holds its password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub folder: PathBuf,
    pub keychain_service: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeProfile {
    pub folder: String,
    pub name: String,
}

/// A registrable domain, such as `example.com`, and how many unexpired cookies it and its
/// subdomains hold. A `tracker` only serves or measures ads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub domain: String,
    pub cookies: usize,
    pub tracker: bool,
}

/// How the cookies of one picked site fared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub site: String,
    pub copied: usize,
    pub partitioned: usize,
    pub unreadable: usize,
    pub refused: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    Unspecified,
    None,
    Lax,
    Strict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Low,
    Medium,
    High,
}

/// A cookie as Chrome keeps it. `domain` is set only on a cookie its site shares with its
/// subdomains; any other goes back to the host of `url` alone.
pub struct ChromeCookie {
    pub url: String,
    pub domain: Option<String>,
    pub name: String,
    pub value: Secret,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Microseconds since 1601, or none for a session cookie.
    pub expires: Option<i64>,
    pub same_site: SameSite,
    pub priority: Priority,
}

/// A picked site's readable cookies, and the count of those that were not.
pub struct SiteCookies {
    pub fared: Copied,
    pub cookies: Vec<ChromeCookie>,
}

const NO_CHROME: &str = "attn cannot read Google Chrome here.";

/// Whether this app offers the import.
pub fn offered() -> bool {
    host::chrome().is_some()
}

#[cfg(not(target_os = "macos"))]
pub fn profiles() -> Result<Vec<ChromeProfile>, String> {
    Err(NO_CHROME.into())
}

#[cfg(not(target_os = "macos"))]
pub fn read_sites(_profile: &str, _from: &ChromeProfile, _now_ms: i64) -> Result<(), String> {
    Err(NO_CHROME.into())
}

#[cfg(not(target_os = "macos"))]
pub fn import(
    _profile: &str,
    _from: &str,
    _sites: Vec<String>,
    _now_ms: i64,
) -> Result<(), String> {
    Err(NO_CHROME.into())
}
