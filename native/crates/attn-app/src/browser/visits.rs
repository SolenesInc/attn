//! The pages a person visited in a profile's browser tiles, for the suggestions under the address
//! field. They stay on this Mac, in the profile's Chromium folder.

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};

use super::{By, host, web_page};
use crate::State;

const PAGES: &str = "attn-history.json";
/// The most pages a profile keeps; the ones worth least go first.
pub const MOST_PAGES: usize = 5_000;
/// A longer address is a page's state rather than a place to come back to.
const LONGEST_URL: usize = 2_000;
const LONGEST_TITLE: usize = 200;
/// How long it takes a visit to count half.
const HALF_LIFE_SECS: f64 = 30.0 * 86_400.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Visited {
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) visits: u32,
    /// Seconds since 1970.
    last: f64,
    /// The address and the title as a search compares them.
    #[serde(skip)]
    pub(crate) words: String,
}

impl Visited {
    /// How often and how recently the person was there.
    pub(crate) fn worth(&self, now: f64) -> f64 {
        let age = (now - self.last).max(0.0);
        f64::from(self.visits) * 0.5_f64.powf(age / HALF_LIFE_SECS)
    }

    fn find_by(&mut self) {
        self.words = super::suggest::words(&self.url, &self.title);
    }
}

pub(crate) type Pages = Arc<Vec<Visited>>;

#[derive(Default)]
pub(crate) struct Visits {
    of: HashMap<String, Pages>,
}

/// What waits to be written, by file. The writer holds the lock until the file is there, so a
/// clear never loses to a write that began before it.
static UNWRITTEN: Mutex<Unwritten> = Mutex::new(Unwritten {
    pages: BTreeMap::new(),
    writing: false,
});

struct Unwritten {
    pages: BTreeMap<PathBuf, Pages>,
    /// A thread is about to write what waits.
    writing: bool,
}

pub(crate) fn now(state: &State) -> f64 {
    state.wall_ms() as f64 / 1000.0
}

fn read(folder: &Path) -> Vec<Visited> {
    let mut pages: Vec<Visited> = (std::fs::read(folder.join(PAGES)).ok())
        .and_then(|held| serde_json::from_slice(&held).ok())
        .unwrap_or_default();
    pages.iter_mut().for_each(Visited::find_by);
    pages
}

fn write(path: &Path, pages: &[Visited]) -> std::io::Result<()> {
    let next = path.with_extension("next");
    if let Err(why) = std::fs::remove_file(&next)
        && why.kind() != std::io::ErrorKind::NotFound
    {
        return Err(why);
    }
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .mode(0o600)
        .open(&next)?;
    file.write_all(&serde_json::to_vec(pages)?)?;
    std::fs::rename(&next, path)
}

fn write_soon(folder: &Path, pages: Pages) {
    let mut unwritten = UNWRITTEN.lock().unwrap();
    unwritten.pages.insert(folder.join(PAGES), pages);
    if !std::mem::replace(&mut unwritten.writing, true) {
        std::thread::spawn(|| {
            let mut unwritten = UNWRITTEN.lock().unwrap();
            unwritten.writing = false;
            unwritten.write();
        });
    }
}

impl Unwritten {
    fn write(&mut self) {
        for (path, pages) in std::mem::take(&mut self.pages) {
            if let Err(why) = write(&path, &pages) {
                eprintln!(
                    "attn-app: cannot keep the history in {}: {why}",
                    path.display()
                );
            }
        }
    }
}

/// Writes what waits as attn quits.
pub(super) fn flush() {
    UNWRITTEN.lock().unwrap().write();
}

/// The pages of `profile`, read the first time they matter in this run.
pub(crate) fn pages(state: &State, profile: &str) -> Pages {
    let mut shared = state.shared.browser.lock().unwrap();
    if let Some(pages) = shared.visits.of.get(profile) {
        return pages.clone();
    }
    let Some(folder) = host::chromium_profile(profile) else {
        return Pages::default();
    };
    let pages = Arc::new(read(&folder));
    (shared.visits.of).insert(profile.to_owned(), pages.clone());
    pages
}

fn keep(state: &State, profile: &str, pages: Pages) {
    if let Some(folder) = host::chromium_profile(profile) {
        write_soon(&folder, pages.clone());
    }
    let mut shared = state.shared.browser.lock().unwrap();
    shared.visits.of.insert(profile.to_owned(), pages);
}

/// Counts a visit of the person's.
pub(super) fn visited(state: &State, profile: &str, url: &str, title: &str) {
    if !worth_keeping(url) || host::chromium_profile(profile).is_none() {
        return;
    }
    let now = now(state);
    let mut pages = pages(state, profile);
    let all = Arc::make_mut(&mut pages);
    match all.iter_mut().find(|page| page.url == url) {
        Some(page) => {
            page.visits = page.visits.saturating_add(1);
            page.last = now;
        }
        None => {
            if all.len() >= MOST_PAGES {
                let least = (0..all.len())
                    .min_by(|a, b| all[*a].worth(now).total_cmp(&all[*b].worth(now)))
                    .expect("a full history has pages");
                all.swap_remove(least);
            }
            all.push(Visited {
                url: url.to_owned(),
                title: String::new(),
                visits: 1,
                last: now,
                words: String::new(),
            });
        }
    }
    name(all, url, title);
    keep(state, profile, pages);
}

fn name(pages: &mut [Visited], url: &str, title: &str) {
    if let Some(page) = pages.iter_mut().find(|page| page.url == url) {
        page.title = shown_title(title);
        page.find_by();
    }
}

/// Keeps the title a visited page took after it loaded. The next visit or attn's quit writes it, so
/// a page that keeps changing its title does not keep the disk busy.
pub(super) fn titled(state: &State, profile: &str, url: &str, title: &str) {
    let Some(folder) = host::chromium_profile(profile) else {
        return;
    };
    let mut shared = state.shared.browser.lock().unwrap();
    let Some(pages) = shared.visits.of.get_mut(profile) else {
        return;
    };
    let known = pages.iter().find(|page| page.url == url);
    if known.is_none_or(|page| page.title == shown_title(title)) {
        return;
    }
    let all: &mut Vec<Visited> = Arc::make_mut(pages);
    name(all, url, title);
    let mut unwritten = UNWRITTEN.lock().unwrap();
    (unwritten.pages).insert(folder.join(PAGES), pages.clone());
}

fn shown_title(title: &str) -> String {
    title.trim().chars().take(LONGEST_TITLE).collect()
}

pub(crate) fn remove(state: &State, profile: &str, url: &str) {
    let mut pages = pages(state, profile);
    Arc::make_mut(&mut pages).retain(|page| page.url != url);
    keep(state, profile, pages);
}

pub(crate) fn clear(state: &State, profile: &str) -> Result<(), String> {
    let Some(folder) = host::chromium_profile(profile) else {
        return Ok(());
    };
    let path = folder.join(PAGES);
    let mut unwritten = UNWRITTEN.lock().unwrap();
    unwritten.pages.remove(&path);
    if let Err(why) = std::fs::remove_file(&path)
        && why.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!(
            "attn could not clear the history in {}: {why}",
            path.display()
        ));
    }
    drop(unwritten);
    let mut shared = state.shared.browser.lock().unwrap();
    shared
        .visits
        .of
        .insert(profile.to_owned(), Pages::default());
    Ok(())
}

/// Names of address values that sign someone in, without their `-` and `_`. A longer name that
/// ends in one of [`SECRET_ENDINGS`] counts too.
const SECRETS: [&str; 22] = [
    "accesscode",
    "assertion",
    "authcode",
    "authkey",
    "authorizationcode",
    "code",
    "invite",
    "invitecode",
    "jwt",
    "logincode",
    "magiccode",
    "nonce",
    "otp",
    "pass",
    "pwd",
    "samlrequest",
    "samlresponse",
    "sid",
    "sig",
    "ticket",
    "usercode",
    "verificationcode",
];
const SECRET_ENDINGS: [&str; 9] = [
    "apikey",
    "credential",
    "password",
    "secret",
    "session",
    "sessionid",
    "signature",
    "token",
    "verifier",
];
/// Names that hold a sign-in only when their value is long, as in `?state=opened`.
const SECRETS_WHEN_LONG: [&str; 3] = ["auth", "key", "state"];
/// Path parts that a code to sign in with follows, as in `/reset/<user>/<code>`.
const BEFORE_CODES: [&str; 16] = [
    "activate",
    "auth",
    "confirm",
    "invitation",
    "invitations",
    "invite",
    "login",
    "magic",
    "magiclink",
    "password",
    "passwordreset",
    "recover",
    "reset",
    "resetpassword",
    "signin",
    "verify",
];
const SHORTEST_CODE: usize = 12;

/// Whether `url` is a web page whose address holds no sign-in, as far as its shape tells.
fn worth_keeping(url: &str) -> bool {
    if !web_page(url) || url.len() > LONGEST_URL {
        return false;
    }
    let after = url.split_once("://").map_or(url, |(_, after)| after);
    let host_ends = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (host, rest) = after.split_at(host_ends);
    !host.contains('@') && !signs_in(rest)
}

fn signs_in(rest: &str) -> bool {
    let once = percent_decode_str(rest).decode_utf8_lossy().into_owned();
    let plain = percent_decode_str(&once).decode_utf8_lossy();
    let parts: Vec<&str> = (plain.split(['/', '?', '&', '#', ';', '!']))
        .filter(|part| !part.is_empty())
        .collect();
    let named = parts.iter().any(|part| {
        part.split_once('=').is_some_and(|(name, value)| {
            let name = plain_name(name);
            !value.is_empty()
                && (SECRETS.contains(&name.as_str())
                    || SECRET_ENDINGS.iter().any(|ending| name.ends_with(ending))
                    || (SECRETS_WHEN_LONG.contains(&name.as_str()) && value.len() >= SHORTEST_CODE))
        })
    });
    let follows = parts.iter().enumerate().any(|(at, part)| {
        BEFORE_CODES.contains(&plain_name(part).as_str())
            && (parts[at + 1..].iter().take(2)).any(|next| {
                next.len() >= SHORTEST_CODE && next.contains(|c: char| c.is_ascii_digit())
            })
    });
    let web_token = (parts.iter().flat_map(|part| part.split('=')))
        .any(|value| value.starts_with("eyJ") && value.matches('.').count() == 2);
    named || follows || web_token
}

fn plain_name(name: &str) -> String {
    (name.chars().filter(char::is_ascii_alphanumeric))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Who drives each tab of a tile's page. A page counts as the person's visit when the last to act
/// on its tab, as the page began to load, was the person. A tab nobody acted on yet, such as one
/// that came back with a restart, is nobody's.
#[derive(Default)]
pub(super) struct Drivers {
    last: Option<By>,
    tabs: HashMap<String, Driven>,
}

#[derive(Default)]
struct Driven {
    by: Option<By>,
    /// Who drove as the page that loads now began to.
    loading: Option<Option<By>>,
    /// Where the tab is, and whether that is a visit of the person's.
    at: Option<(String, bool)>,
}

pub(super) enum Arrival {
    New,
    Same,
    NotThePersons,
}

impl Drivers {
    pub(super) fn drove(&mut self, tab: &str, by: By) {
        self.last = Some(by);
        self.tabs.entry(tab.to_owned()).or_default().by = Some(by);
    }

    /// The next tab the page opens is `by`'s.
    pub(super) fn opens(&mut self, by: By) {
        self.last = Some(by);
    }

    /// A tab that was not there before belongs to who acted last.
    pub(super) fn follow<'a>(&mut self, tabs: impl Iterator<Item = &'a str> + Clone) {
        self.tabs.retain(|id, _| tabs.clone().any(|tab| tab == id));
        for tab in tabs {
            let by = self.last;
            (self.tabs.entry(tab.to_owned())).or_insert_with(|| Driven {
                by,
                ..Driven::default()
            });
        }
    }

    pub(super) fn leaves(&mut self, tab: &str) {
        let last = self.last;
        let driven = (self.tabs.entry(tab.to_owned())).or_insert_with(|| Driven {
            by: last,
            ..Driven::default()
        });
        driven.loading = Some(driven.by);
    }

    pub(super) fn arrived(&mut self, tab: &str, url: &str, just_loaded: bool) -> Arrival {
        let Some(driven) = self.tabs.get_mut(tab) else {
            return Arrival::NotThePersons;
        };
        let by = if just_loaded {
            driven.loading.take().unwrap_or(driven.by)
        } else {
            driven.by
        };
        let known = (driven.at.as_ref())
            .filter(|(at, _)| at == url)
            .map(|(_, persons)| *persons);
        let arrival = match known {
            Some(true) => return Arrival::Same,
            Some(false) if !just_loaded => return Arrival::NotThePersons,
            _ if by == Some(By::Person) => Arrival::New,
            _ => Arrival::NotThePersons,
        };
        let persons = matches!(arrival, Arrival::New);
        driven.at = Some((url.to_owned(), persons));
        arrival
    }
}

#[cfg(test)]
mod tests {
    use super::worth_keeping;

    #[test]
    fn an_address_that_signs_someone_in_or_is_no_web_page_is_not_kept() {
        for url in [
            "https://bliss.co/",
            "https://bliss.co/search?q=code+review&page=2",
            "https://docs.google.com/document/d/1aBcD3fGhIjKlMnOpQrStUvWxYz0123456789abcdefg/edit#heading=h.1",
            "https://github.com/login",
            "https://gitlab.com/bliss/juno/-/issues?state=opened&countryCode=PE&zipcode=15001",
            "https://mail.google.com/mail/u/0/#inbox/FMfcgzQXJWDsKmvPLNbbKQ",
        ] {
            assert!(worth_keeping(url), "{url}");
        }
        for url in [
            "data:text/html,hi",
            "blob:https://bliss.co/1",
            "file:///etc/hosts",
            "about:blank",
            "https://user:pass@bliss.co/",
            "https://bliss.co/callback?code=4%2F0Ab&scope=email",
            "https://bliss.co/#access_token=abc&expires_in=3600",
            "https://bliss.co/a?X-Amz-Signature=abc",
            "https://bliss.co/a?next=https%3A%2F%2Fb.example%2F%3Fid_token%3Dabc",
            "https://bliss.co/reset-password/8f14e45fceea167a5a36",
            "https://bliss.co/password/reset/8f14e45fceea167a5a36dedd4bea2543",
            "https://bliss.co/reset/MQ/c2x1f0-8f14e45fceea167a5a36/",
            "https://bliss.co/app?ticket=ST-1856339",
            "https://bliss.co/app?oauth_verifier=wOJIO9A2W5m",
            "https://bliss.co/app?state=8f14e45fceea167a5a36",
            "https://bliss.co/go/eyJhbGciOi.eyJzdWIiOi.SflKxwRJSM",
        ] {
            assert!(!worth_keeping(url), "{url}");
        }
    }
}
