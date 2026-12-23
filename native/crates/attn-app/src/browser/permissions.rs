use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, Tray};
use attn_ui::system::{Button, DotShape, DotSize, ListRow, Look, Size, dot};
use rune::{El, Tx};
use serde::{Deserialize, Serialize};

use super::host;
use crate::State;

/// What the person chose for each site, in a Chromium profile's folder.
const CHOICES: &str = "attn-permissions.json";
/// How long a question stands before Allow takes a press, so a page cannot slip it under a press
/// meant for something else.
const SETTLES_SECONDS: f64 = 0.5;

/// What a page asks to listen or look with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub camera: bool,
    pub microphone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Capture(Devices),
    /// To save several files from one press, which Chromium holds back.
    SeveralFiles,
}

/// A page's request that waits for the person's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: u64,
    pub profile: String,
    pub tile: TileKey,
    /// The origin that asks.
    pub site: String,
    /// The page's own origin, when a frame of another site asks inside it.
    pub inside: Option<String>,
    pub wish: Wish,
}

/// A tab whose page has the camera or the microphone on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub tab: i32,
    pub tile: TileKey,
    pub site: String,
    pub devices: Devices,
}

/// A page the person allowed and macOS did not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacRefusal {
    pub tile: TileKey,
    pub site: String,
    pub devices: Devices,
}

#[derive(Default)]
pub(crate) struct Permissions {
    choices: HashMap<String, Choices>,
    questions: Vec<Question>,
    captures: Vec<Capture>,
    refusals: Vec<MacRefusal>,
}

impl Devices {
    const EACH: [Devices; 2] = [
        Devices {
            camera: true,
            microphone: false,
        },
        Devices {
            camera: false,
            microphone: true,
        },
    ];

    pub fn any(self) -> bool {
        self.camera || self.microphone
    }

    fn said(self) -> &'static str {
        match (self.camera, self.microphone) {
            (true, true) => "camera and microphone",
            (true, false) => "camera",
            _ => "microphone",
        }
    }

    /// The System Settings page where macOS keeps its own choice for the first of them.
    fn privacy_page(self) -> &'static str {
        if self.camera {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera"
        } else {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        }
    }
}

/// What the person chose for a site: true lets it use the device, false blocks it, and none asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Choice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) camera: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) microphone: Option<bool>,
}

impl Choice {
    fn for_devices(self, wanted: Devices) -> Option<bool> {
        let chosen: Vec<Option<bool>> = [
            (wanted.camera, self.camera),
            (wanted.microphone, self.microphone),
        ]
        .into_iter()
        .filter_map(|(wanted, chosen)| wanted.then_some(chosen))
        .collect();
        if chosen.contains(&Some(false)) {
            return Some(false);
        }
        chosen
            .iter()
            .all(|chosen| *chosen == Some(true))
            .then_some(true)
    }

    fn set(&mut self, devices: Devices, allowed: Option<bool>) {
        if devices.camera {
            self.camera = allowed;
        }
        if devices.microphone {
            self.microphone = allowed;
        }
    }
}

type Choices = BTreeMap<String, Choice>;

fn read(folder: &Path) -> Choices {
    (std::fs::read(folder.join(CHOICES)).ok())
        .and_then(|held| serde_json::from_slice(&held).ok())
        .unwrap_or_default()
}

fn write(folder: &Path, choices: &Choices) -> Result<(), String> {
    let (path, next) = (folder.join(CHOICES), folder.join(format!("{CHOICES}.next")));
    serde_json::to_vec_pretty(choices)
        .map_err(std::io::Error::from)
        .and_then(|held| std::fs::write(&next, held))
        .and_then(|()| std::fs::rename(&next, &path))
        .map_err(|why| {
            format!(
                "attn could not keep the choice in {}: {why}",
                path.display()
            )
        })
}

/// Reads a profile's choices the first time they matter in this run.
pub(crate) fn follow(state: &State, profile: &str) {
    let mut shared = state.shared.browser.lock().unwrap();
    if !shared.permissions.choices.contains_key(profile)
        && let Some(folder) = host::chromium_profile(profile)
    {
        let read = read(&folder);
        shared.permissions.choices.insert(profile.to_owned(), read);
    }
}

pub(crate) fn choices(state: &State, profile: &str) -> Choices {
    let shared = state.shared.browser.lock().unwrap();
    (shared.permissions.choices.get(profile).cloned()).unwrap_or_default()
}

/// Keeps what the person chose for a site, or forgets it with no `allowed`, so that the site's
/// next request asks again.
pub(crate) fn choose(
    state: &State,
    profile: &str,
    site: &str,
    devices: Devices,
    allowed: Option<bool>,
) -> Result<(), String> {
    follow(state, profile);
    let folder = host::chromium_profile(profile).ok_or("this profile has no Chromium folder")?;
    let mut kept = choices(state, profile);
    (kept.entry(site.to_owned()).or_default()).set(devices, allowed);
    kept.retain(|_, choice| *choice != Choice::default());
    write(&folder, &kept)?;
    changed(state, |permissions| {
        permissions.choices.insert(profile.to_owned(), kept);
    });
    Ok(())
}

/// A web address's origin, or none for an address that has none, such as `about:blank`.
pub(super) fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

pub(crate) fn site_name(site: &str) -> &str {
    site.strip_prefix("https://").unwrap_or(site)
}

fn changed(state: &State, change: impl FnOnce(&mut Permissions)) {
    {
        let mut shared = state.shared.browser.lock().unwrap();
        change(&mut shared.permissions);
        shared.revision += 1;
    }
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|tile| tile.key()));
}

/// A page asks: what the person chose for its site answers, and otherwise the question waits in
/// its tile. A site inside another one's page is asked about each time.
pub(super) fn asked(state: &State, question: Question) {
    follow(state, &question.profile);
    if let (Wish::Capture(devices), None) = (question.wish, &question.inside)
        && let Some(allowed) = (choices(state, &question.profile).get(&question.site))
            .and_then(|choice| choice.for_devices(devices))
    {
        return host::with_host(|host| host.answer_permission(question.id, allowed));
    }
    changed(state, |permissions| {
        permissions
            .refusals
            .retain(|refusal| refusal.tile != question.tile);
        permissions.questions.push(question);
    });
}

/// Notes on this window's clock since when each tile's front question stands. Every window has a
/// clock of its own.
pub(super) fn follow_fronts(state: &mut State, now: f64) {
    let shared = state.shared.browser.lock().unwrap();
    let questions = &shared.permissions.questions;
    let fronts = (questions.iter())
        .filter(|question| {
            (shared.permissions.front(&question.tile)).is_some_and(|front| front.id == question.id)
        })
        .map(|question| {
            (state.browser.fronts.iter().copied())
                .find(|(id, _)| *id == question.id)
                .unwrap_or((question.id, now))
        })
        .collect();
    drop(shared);
    state.browser.fronts = fronts;
}

/// The page that asked is gone, or asks no more.
pub(super) fn withdrawn(state: &State, id: u64) {
    changed(state, |permissions| {
        permissions.questions.retain(|question| question.id != id);
    });
}

pub(super) fn captures(state: &State, capture: Capture) {
    changed(state, |permissions| {
        permissions.captures.retain(|held| held.tab != capture.tab);
        if capture.devices.any() {
            permissions.captures.push(capture);
        }
    });
}

pub(super) fn mac_refused(state: &State, refusal: MacRefusal) {
    changed(state, |permissions| {
        permissions
            .refusals
            .retain(|held| held.tile != refusal.tile);
        permissions.refusals.push(refusal);
    });
}

fn dismiss(state: &State, tile: &TileKey) {
    changed(state, |permissions| permissions.forget_refusal(tile));
}

impl Permissions {
    fn front(&self, tile: &TileKey) -> Option<&Question> {
        self.questions
            .iter()
            .find(|question| question.tile == *tile)
    }

    pub(super) fn forget_refusal(&mut self, tile: &TileKey) {
        self.refusals.retain(|refusal| refusal.tile != *tile);
    }

    pub(super) fn capturing(&self, tile: &TileKey) -> bool {
        self.captures.iter().any(|capture| capture.tile == *tile)
    }
}

fn answer(state: &mut State, question: &Question, allowed: bool, tx: &mut Tx) {
    let stands = (state
        .shared
        .browser
        .lock()
        .unwrap()
        .permissions
        .questions
        .iter())
    .any(|standing| standing.id == question.id);
    let settled = (state.browser.fronts.iter())
        .any(|(id, since)| *id == question.id && tx.clock() >= since + SETTLES_SECONDS);
    if !stands || (allowed && !settled) {
        return;
    }
    withdrawn(state, question.id);
    if let (Wish::Capture(devices), None) = (question.wish, &question.inside)
        && let Err(why) = choose(
            state,
            &question.profile,
            &question.site,
            devices,
            Some(allowed),
        )
    {
        state.window.notify(why, tx);
    }
    host::with_host(|host| host.answer_permission(question.id, allowed));
}

fn button(label: &'static str, look: Look) -> Button {
    Button::new(label).look(look).size(Size::Compact)
}

/// What stands over a tile's page: the question its page asks, and what macOS refused.
pub(super) fn notices(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    let shared = state.shared.browser.lock().unwrap();
    let permissions = &shared.permissions;
    let mut blocks = Vec::new();
    if let Some(question) = permissions.front(page) {
        blocks.push(ask(page, question, t));
    }
    if let Some(refusal) = (permissions.refusals.iter()).find(|refusal| refusal.tile == *page) {
        blocks.push(refused(page, refusal, t));
    }
    drop(shared);
    (!blocks.is_empty()).then(|| attn_ui::finder::notices(blocks))
}

fn ask(page: &TileKey, question: &Question, t: &Tokens) -> Block {
    let key = format!("tile.{}.permission.{}", page.tile, page.desktop);
    let site = site_name(&question.site);
    let who = match &question.inside {
        Some(inside) => format!("{site}, inside {},", site_name(inside)),
        None => site.to_owned(),
    };
    let said = match question.wish {
        Wish::Capture(devices) => format!("{who} wants to use your {}.", devices.said()),
        Wish::SeveralFiles => format!("{who} wants to save several files to Downloads."),
    };
    let press = |allowed: bool, name: &str, label, look| {
        let question = question.clone();
        let button = button(label, look)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                answer(state, &question, allowed, tx);
            })
            .build(t);
        El::from(button).key(format!("{key}.{name}"))
    };
    Notice::warn(key.clone(), said)
        .action(press(false, "block", "Block", Look::Quiet))
        .action(press(true, "allow", "Allow", Look::Primary))
        .build(t)
}

fn refused(page: &TileKey, refusal: &MacRefusal, t: &Tokens) -> Block {
    let key = format!("tile.{}.mac-refusal.{}", page.tile, page.desktop);
    let said = format!(
        "macOS does not let attn use your {}, so {} cannot. Turn attn on in System Settings, then \
         try again on the page.",
        refusal.devices.said(),
        site_name(&refusal.site)
    );
    let url = refusal.devices.privacy_page();
    let tile = page.clone();
    let later = button("Dismiss", Look::Quiet)
        .on_press_tx(move |state: &mut State, _: &mut Tx| dismiss(state, &tile))
        .build(t);
    let settings = button("Open System Settings", Look::Primary)
        .on_press_tx(move |_: &mut State, _: &mut Tx| {
            host::with_host(|host| host.open_settings_page(url));
        })
        .build(t);
    Notice::error(key.clone(), said)
        .action(El::from(later).key(format!("{key}.dismiss")))
        .action(El::from(settings).key(format!("{key}.settings")))
        .build(t)
}

/// The strip under a tile's page that says which sites have the camera or the microphone on.
pub(super) fn in_use(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    let shared = state.shared.browser.lock().unwrap();
    let key = format!("tile.{}.capturing.{}", page.tile, page.desktop);
    let rows: Vec<El> = (shared.permissions.captures.iter())
        .filter(|capture| capture.tile == *page)
        .map(|capture| {
            let said = format!(
                "{} is using your {}",
                site_name(&capture.site),
                capture.devices.said()
            );
            ListRow::new(format!("{key}.{}", capture.tab), said.clone())
                .still()
                .lead(dot(t.error, DotShape::Filled, DotSize::Regular))
                .title(said)
                .build(t)
        })
        .collect();
    (!rows.is_empty()).then(|| Tray::new(key, "In use").push_all(rows).build(t))
}

/// Each device the person chose for, with the choice, for the settings.
pub(crate) fn each(choice: Choice) -> impl Iterator<Item = (Devices, &'static str, bool)> {
    Devices::EACH.into_iter().filter_map(move |device| {
        choice
            .for_devices(device)
            .map(|allowed| (device, device.said(), allowed))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Devices = Devices {
        camera: true,
        microphone: true,
    };
    const MICROPHONE: Devices = Devices {
        camera: false,
        microphone: true,
    };

    #[test]
    fn a_choice_answers_only_for_the_devices_it_was_made_for() {
        let mut choice = Choice::default();
        assert_eq!(choice.for_devices(MICROPHONE), None);
        choice.set(MICROPHONE, Some(true));
        assert_eq!(choice.for_devices(MICROPHONE), Some(true));
        assert_eq!(choice.for_devices(BOTH), None);
        choice.set(BOTH, Some(false));
        assert_eq!(choice.for_devices(MICROPHONE), Some(false));
        choice.set(MICROPHONE, Some(true));
        assert_eq!(choice.for_devices(BOTH), Some(false));
    }

    #[test]
    fn an_origin_names_the_host_a_page_came_from_and_nothing_else_in_its_address() {
        for (url, want) in [
            (
                "https://app.slack.com/client/T1?x=1#y",
                Some("https://app.slack.com"),
            ),
            (
                "https://bank.example@evil.example/",
                Some("https://evil.example"),
            ),
            ("http://localhost:8765", Some("http://localhost:8765")),
            ("about:blank", None),
        ] {
            assert_eq!(origin(url).as_deref(), want, "{url}");
        }
    }
}
