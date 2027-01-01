//! Adding Chrome extensions to a profile, from Settings and from an extension's page in the
//! Chrome Web Store. Only a press by the person adds one.

use std::collections::{HashMap, HashSet};

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};

use super::extensions::{self, Added, ExtensionId};
use super::{SharedBrowser, Tabs, TileEngine, host};
use crate::State;
use crate::app_store::AppStore;

/// The lists of extensions, and which list each profile runs.
#[derive(Default)]
pub(super) struct Lists {
    shared: List,
    own: HashMap<String, List>,
    profiles: HashMap<String, Runs>,
}

#[derive(Default)]
struct List {
    listed: Option<Vec<Added>>,
    adding: Option<ExtensionId>,
    /// Fetched from its store page, and not added until the person has read its own name.
    prepared: Option<Added>,
    failed: Option<(ExtensionId, String)>,
}

/// Which list a profile runs, and how Chromium took it in this run of the app.
#[derive(Default)]
struct Runs {
    /// Whether the profile has a list of its own, once that was read.
    own: Option<bool>,
    refused: Option<String>,
    waiting: HashSet<ExtensionId>,
}

impl Lists {
    fn runs_own(&self, profile: &str) -> bool {
        self.profiles
            .get(profile)
            .is_some_and(|runs| runs.own == Some(true))
    }

    fn of(&self, profile: &str) -> Option<&List> {
        if self.runs_own(profile) {
            self.own.get(profile)
        } else {
            Some(&self.shared)
        }
    }

    fn of_mut(&mut self, profile: &str) -> &mut List {
        if self.runs_own(profile) {
            self.own.entry(profile.to_owned()).or_default()
        } else {
            &mut self.shared
        }
    }

    fn runs_mut(&mut self, profile: &str) -> &mut Runs {
        self.profiles.entry(profile.to_owned()).or_default()
    }
}

/// What the bar on a tile asks the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Asks {
    page: TileKey,
    id: ExtensionId,
    prepared: bool,
}

fn of<T>(shared: &AppStore, profile: &str, read: impl FnOnce(&List) -> T) -> Option<T> {
    shared.browser.lock().extensions.of(profile).map(read)
}

fn runs<T>(shared: &AppStore, profile: &str, read: impl FnOnce(&Runs) -> T) -> Option<T> {
    let shared = shared.browser.lock();
    shared.extensions.profiles.get(profile).map(read)
}

fn change(state: &State, profile: &str, change: impl FnOnce(&mut List)) {
    super::share(state, |shared: &mut SharedBrowser| {
        change(shared.extensions.of_mut(profile));
    });
}

fn change_runs(state: &State, profile: &str, change: impl FnOnce(&mut Runs)) {
    super::share(state, |shared: &mut SharedBrowser| {
        change(shared.extensions.runs_mut(profile));
    });
}

/// Whether `profile` has a list of its own in place of the one that profiles share.
pub(crate) fn runs_own(shared: &AppStore, profile: &str) -> bool {
    shared.browser.lock().extensions.runs_own(profile)
}

/// The profiles that run the list `profile` runs, `profile` among them.
fn fellows(state: &State, profile: &str) -> Vec<String> {
    if runs_own(&state.shared, profile) {
        return vec![profile.to_owned()];
    }
    (state.facts.profiles.all.iter())
        .map(|known| known.id.as_str().to_owned())
        .filter(|id| !runs_own(&state.shared, id))
        .collect()
}

/// Who an extension added to the list `profile` runs reaches, by name.
pub(crate) fn reaches(state: &State, profile: &str) -> String {
    let fellows = fellows(state, profile);
    let names: Vec<&str> = (state.facts.profiles.all.iter())
        .filter(|known| fellows.iter().any(|id| id == known.id.as_str()))
        .map(|known| known.name.as_str())
        .collect();
    match names.as_slice() {
        [] => "this profile".to_owned(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// Writes the list `profile` runs into each profile that runs it, so that one restart of attn is
/// enough for all of them.
fn settle_fellows(state: &State, profile: &str) {
    for fellow in fellows(state, profile) {
        host::extensions_changed(&fellow);
    }
}

pub(crate) fn listed(shared: &AppStore, profile: &str) -> Vec<Added> {
    of(shared, profile, |held| held.listed.clone())
        .flatten()
        .unwrap_or_default()
}

pub(crate) fn adding(shared: &AppStore, profile: &str) -> Option<ExtensionId> {
    of(shared, profile, |held| held.adding.clone()).flatten()
}

/// Why the last extension the person added to `profile` did not arrive.
pub(crate) fn failed(shared: &AppStore, profile: &str) -> Option<String> {
    of(shared, profile, |held| {
        held.failed.as_ref().map(|(_, why)| why.clone())
    })
    .flatten()
}

pub(crate) fn refused(shared: &AppStore, profile: &str, name: &str) -> Option<String> {
    let why = runs(shared, profile, |held| held.refused.clone()).flatten()?;
    Some(format!("Chromium did not take {name}'s extensions: {why}"))
}

pub(crate) fn waits(shared: &AppStore, profile: &str, id: &ExtensionId) -> bool {
    runs(shared, profile, |held| held.waiting.contains(id)).unwrap_or_default()
}

/// Whether an extension runs in the tile's profile now, not only from Chromium's next start.
pub(super) fn any_runs(shared: &AppStore, page: &TileKey) -> bool {
    let shared = shared.browser.lock();
    let Some(profile) = shared.pages.get(page).map(|known| &known.profile) else {
        return false;
    };
    let listed = (shared.extensions.of(profile)).and_then(|held| held.listed.as_ref());
    let waiting = (shared.extensions.profiles.get(profile)).map(|runs| &runs.waiting);
    listed.is_some_and(|listed| {
        (listed.iter()).any(|added| waiting.is_none_or(|waiting| !waiting.contains(&added.id)))
    })
}

pub(crate) fn list_again(state: &State, profile: &str) {
    let listed = host::extension_list(profile)
        .map(|list| extensions::listed(&list))
        .unwrap_or_default();
    let known = state
        .facts
        .profiles
        .all
        .iter()
        .map(|known| known.id.as_str());
    let own: Vec<(&str, bool)> = (known.chain([profile]))
        .map(|id| {
            let at = host::chromium_profile(id);
            (id, at.is_some_and(|at| extensions::has_own(&at)))
        })
        .collect();
    super::share(state, |shared: &mut SharedBrowser| {
        for (id, own) in own {
            shared.extensions.runs_mut(id).own = Some(own);
        }
        shared.extensions.of_mut(profile).listed = Some(listed);
    });
}

/// Lists the profile's extensions the first time they matter in this run.
pub(crate) fn follow_profile(state: &State, profile: &str) {
    let read = runs(&state.shared, profile, |runs| runs.own.is_some()) == Some(true);
    if !read || of(&state.shared, profile, |held| held.listed.is_some()) != Some(true) {
        list_again(state, profile);
    }
}

pub(crate) fn add(state: &State, profile: &str, id: ExtensionId) {
    begin(state, profile, id, host::add_extension);
}

fn begin(
    state: &State,
    profile: &str,
    id: ExtensionId,
    fetch: fn(&str, ExtensionId) -> Result<(), String>,
) {
    if adding(&state.shared, profile).is_some() {
        return;
    }
    discard(state, profile);
    let begun = fetch(profile, id.clone());
    change(state, profile, |held| match begun {
        Ok(()) => {
            held.failed = None;
            held.adding = Some(id);
        }
        Err(why) => held.failed = Some((id, why)),
    });
}

fn discard(state: &State, profile: &str) {
    if let Some(prepared) = of(&state.shared, profile, |held| held.prepared.clone()).flatten() {
        host::discard_extension(profile, &prepared.id);
        change(state, profile, |held| held.prepared = None);
    }
}

pub(crate) fn remove(state: &State, profile: &str, id: &ExtensionId) {
    let failed = host::remove_extension(profile, id).err();
    change(state, profile, |held| {
        held.failed = failed.map(|why| (id.clone(), why));
    });
    settle_fellows(state, profile);
    list_again(state, profile);
}

/// Switches `profile` between a list of extensions of its own and the shared one.
pub(crate) fn choose_list(state: &State, profile: &str, own: bool) -> Result<(), String> {
    if adding(&state.shared, profile).is_some() {
        return Ok(());
    }
    discard(state, profile);
    host::choose_extension_list(profile, own)?;
    list_again(state, profile);
    host::extensions_changed(profile);
    Ok(())
}

pub(super) fn ended(state: &mut State, profile: &str, result: Result<Added, String>) {
    change(state, profile, |held| {
        let id = held.adding.take();
        held.failed = id.zip(result.as_ref().err().cloned());
    });
    list_again(state, profile);
    if let Ok(added) = result {
        settle_fellows(state, profile);
        crate::settings::extension_added(state, &added);
    }
}

pub(super) fn prepared(state: &State, profile: &str, result: Result<Added, String>) {
    change(state, profile, |held| {
        let id = held.adding.take();
        match result {
            Ok(prepared) => held.prepared = Some(prepared),
            Err(why) => held.failed = id.map(|id| (id, why)),
        }
    });
}

pub(super) fn settled(state: &State, profile: &str, result: Result<Vec<ExtensionId>, String>) {
    change_runs(state, profile, |held| match result {
        Ok(waiting) => {
            held.refused = None;
            held.waiting.extend(waiting);
        }
        Err(why) => held.refused = Some(why),
    });
}

/// Notes which extension's store page the tile shows. Agents can write a page's title and what it
/// shows, so the page names no extension: only its package does.
pub(super) fn follow(state: &State, page: &TileKey, tabs: &Tabs) -> bool {
    let on_chromium = super::tile_engine(&state.shared) == Some(TileEngine::Chromium);
    let offer = (on_chromium.then(|| extensions::on_store_page(tabs.shown_url()))).flatten();
    let profile = {
        let shared = state.shared.browser.lock();
        if shared.offers.get(page) == offer.as_ref() {
            return false;
        }
        shared.pages.get(page).map(|known| known.profile.clone())
    };
    if let (Some(_), Some(profile)) = (&offer, profile) {
        follow_profile(state, &profile);
    }
    super::share(state, |shared| match offer {
        Some(id) => {
            shared.offers.insert(page.clone(), id);
        }
        None => {
            shared.offers.remove(page);
        }
    });
    true
}

fn asks(shared: &SharedBrowser, page: &TileKey) -> Option<(String, Asks)> {
    let id = shared.offers.get(page)?.clone();
    let profile = shared.pages.get(page)?.profile.clone();
    let prepared = (shared.extensions.of(&profile))
        .and_then(|held| held.prepared.as_ref())
        .is_some_and(|prepared| prepared.id == id);
    let page = page.clone();
    Some((profile, Asks { page, id, prepared }))
}

pub(super) fn follow_asks(state: &mut State, now: f64) {
    let shared = state.shared.browser.lock();
    let standing = (shared.offers.keys()).filter_map(|page| Some(asks(&shared, page)?.1));
    state.browser.offers.follow(standing, now);
}

fn agree(state: &mut State, asked: &Asks, now: f64) {
    let stands = asks(&state.shared.browser.lock(), &asked.page);
    let Some((profile, _)) = stands.filter(|(_, stands)| stands == asked) else {
        return;
    };
    if !state.browser.offers.settled(asked, now) {
        return;
    }
    if !asked.prepared {
        return begin(state, &profile, asked.id.clone(), host::prepare_extension);
    }
    let kept = host::keep_extension(&profile, &asked.id);
    change(state, &profile, |held| {
        held.prepared = None;
        held.adding = Some(asked.id.clone());
    });
    ended(state, &profile, kept);
}

/// The bar over an extension's store page that adds the extension, or says how adding it went.
pub(super) fn bar(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    let (profile, asked) = asks(&state.shared.browser.lock(), page)?;
    said(state, &asked, &profile, t).map(|block| attn_ui::finder::notices(vec![block]))
}

fn said(state: &State, asked: &Asks, profile: &str, t: &Tokens) -> Option<Block> {
    let shared = &state.shared;
    let (page, id) = (&asked.page, &asked.id);
    let key = format!("tile.{}.extension.{}", page.tile, page.desktop);
    let into = reaches(state, profile);
    let adding = adding(shared, profile);
    let agrees = |label: &'static str| {
        let asked = asked.clone();
        let button = Button::new(label)
            .look(Look::Primary)
            .size(Size::Compact)
            .disabled(adding.is_some())
            .on_press(move |state: &mut State, tx: &mut Tx| agree(state, &asked, tx.clock()))
            .build(t);
        El::from(button).key(format!("{key}.add"))
    };
    let held =
        (listed(shared, profile).into_iter()).find(|added| added.id == *id && !added.removed);
    if let Some(held) = held {
        if let Some(why) = refused(shared, profile, crate::settings::profile_name(state)) {
            return Some(Notice::error(key, why).build(t));
        }
        return waits(shared, profile, id).then(|| {
            let said = format!(
                "{} is added and runs when attn next starts. Keep attn open for 10 seconds before \
                 you restart it.",
                held.name
            );
            Notice::info(key, said).build(t)
        });
    }
    if adding.as_ref() == Some(id) {
        let said = "Downloading this extension from the Chrome Web Store…";
        return Some(Notice::info(key, said).build(t));
    }
    let (prepared, failed) = of(shared, profile, |held| {
        (held.prepared.clone(), held.failed.clone())
    })
    .unwrap_or_default();
    if let Some(prepared) = prepared.filter(|prepared| prepared.id == *id) {
        let said = format!(
            "Add {} {} to {into}? An extension can read the pages you open in {into}'s browser \
             tiles.",
            prepared.name, prepared.version
        );
        let profile = profile.to_owned();
        let cancel = Button::new("Cancel")
            .look(Look::Quiet)
            .size(Size::Compact)
            .on_press(move |state: &mut State, _: &mut Tx| discard(state, &profile))
            .build(t);
        return Some(
            Notice::warn(key.clone(), said)
                .action(El::from(cancel).key(format!("{key}.cancel")))
                .action(agrees("Add"))
                .build(t),
        );
    }
    if let Some((_, why)) = failed.filter(|(failed, _)| failed == id) {
        return Some(
            Notice::error(key.clone(), why)
                .action(agrees("Try Again"))
                .build(t),
        );
    }
    let said = format!("Add the extension on this page to {into}? attn downloads it, then asks.");
    let add = agrees("Add Extension");
    Some(Notice::info(key.clone(), said).action(add).build(t))
}
