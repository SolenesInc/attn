//! A person copies the logins of sites they pick out of Google Chrome into one attn profile's
//! Chromium. Chrome is a made-up data folder whose values OpenSSL encrypted as Chrome does.
#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use attn_app::browser::chrome::{
    Chrome, ChromeCookie, Copied, Priority, SameSite, Secret, SiteCookies, Work,
};
use attn_app::browser::engine::FRAMEWORK;
use attn_app::browser::{self, Chromium, Heard};
use attn_app::{Action, State};
use attn_protocol::{Desktop, Profile, ProfileArrangementChangedMessage, ProfileID};
use attn_testkit::{Target, World};
use serde_json::json;

use super::browser::{
    Engine, START, daemon_of, initial_state, page_says, scripted_host, with_browser,
};

const PASSWORD: &str = "made-up password";
const MISSHAPEN: &str = "misshapen";
const REFUSED: &str = "macOS did not let attn use Chrome's Keychain entry";
const LATER: i64 = 15_000_000_000_000_000;
const LONG_AGO: i64 = 13_000_000_000_000_000;

/// `openssl enc -aes-128-cbc` of SHA-256(host) and the value, under PBKDF2-SHA1 of [`PASSWORD`]
/// with Chrome's salt and rounds.
const SHARED: &str = "08dae1a42456d65567241cc49880060f67313ccea477f0cf880a589756d76e3772b5e01f7fd9433064fa0c38ba5ecc47";
const HOST_ONLY: &str = "7ac007b5ec445641b6d304fbc351f303e28d3a3a9496dc4287f6ac75d797d110dc0d1bce7deb2e86c8f43f8ec5564a04861c886781fc97ebdd4f678997ae41a6";
const LOGIN: &str = "21c3e60816ce50b87d10dd1ae6dd4660e9dbfe4be74aff31679fb657ea485a99027525d6a0c0c0da743e02075d9a4000";
const NEWS: &str = "dc5257431cdd05c0f983c6b39f515551145d504f8a2649025dfd960dcf596891d9e55ec73f452acf977d8377a49ace08";

struct Row {
    host: &'static str,
    partition: &'static str,
    name: &'static str,
    sealed: &'static str,
    expires: Option<i64>,
    flags: (bool, bool),
    same_site: i64,
    priority: i64,
}

const SESSION: Row = Row {
    host: ".shop.test",
    partition: "",
    name: "session",
    sealed: SHARED,
    expires: Some(LATER),
    flags: (true, true),
    same_site: 1,
    priority: 2,
};

const ROWS: [Row; 9] = [
    SESSION,
    Row {
        host: "shop.test",
        name: "host",
        sealed: HOST_ONLY,
        expires: None,
        flags: (false, false),
        same_site: -1,
        priority: 1,
        ..SESSION
    },
    Row {
        host: "login.shop.test",
        name: "login",
        sealed: LOGIN,
        same_site: 0,
        priority: 0,
        ..SESSION
    },
    Row {
        name: "moved-from-another-host",
        sealed: NEWS,
        ..SESSION
    },
    Row {
        name: MISSHAPEN,
        ..SESSION
    },
    Row {
        name: "embedded",
        partition: "https://other.test",
        ..SESSION
    },
    Row {
        name: "expired",
        expires: Some(LONG_AGO),
        ..SESSION
    },
    Row {
        host: "news.test",
        name: "news",
        sealed: NEWS,
        ..SESSION
    },
    Row {
        host: ".doubleclick.net",
        name: "ad",
        ..SESSION
    },
];

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex"))
        .collect()
}

fn put_chrome_profile(chrome: &Path, folder: &str) {
    let folder = chrome.join(folder);
    std::fs::create_dir_all(&folder).expect("make Chrome's profile");
    let store = rusqlite::Connection::open(folder.join("Cookies")).expect("make the store");
    store
        .execute_batch(
            "CREATE TABLE meta(key TEXT NOT NULL UNIQUE PRIMARY KEY, value TEXT);
             INSERT INTO meta VALUES('version', '24');
             CREATE TABLE cookies(creation_utc INTEGER NOT NULL, host_key TEXT NOT NULL,
               top_frame_site_key TEXT NOT NULL, name TEXT NOT NULL, value TEXT NOT NULL,
               encrypted_value BLOB NOT NULL, path TEXT NOT NULL, expires_utc INTEGER NOT NULL,
               is_secure INTEGER NOT NULL, is_httponly INTEGER NOT NULL,
               last_access_utc INTEGER NOT NULL, has_expires INTEGER NOT NULL,
               is_persistent INTEGER NOT NULL, priority INTEGER NOT NULL,
               samesite INTEGER NOT NULL, source_scheme INTEGER NOT NULL,
               source_port INTEGER NOT NULL, last_update_utc INTEGER NOT NULL,
               source_type INTEGER NOT NULL, has_cross_site_ancestor INTEGER NOT NULL);",
        )
        .expect("make the tables");
    for row in &ROWS {
        let sealed = [b"v10".to_vec(), bytes(row.sealed)].concat();
        let (secure, http_only) = row.flags;
        let persists = row.expires.is_some();
        store
            .execute(
                "INSERT INTO cookies VALUES(1, ?1, ?2, ?3, '', ?4, '/a', ?5, ?6, ?7, 1, ?8, ?8,
                   ?9, ?10, ?11, ?12, 1, 1, 0)",
                rusqlite::params![
                    row.host,
                    row.partition,
                    row.name,
                    sealed,
                    row.expires.unwrap_or_default(),
                    secure,
                    http_only,
                    persists,
                    row.priority,
                    row.same_site,
                    if secure { 2 } else { 1 },
                    if secure { 443 } else { 80 },
                ],
            )
            .expect("put a cookie");
    }
    store
        .execute(
            "UPDATE cookies SET path = x'ff' WHERE name = ?1",
            [MISSHAPEN],
        )
        .expect("give a cookie a path that is not text");
}

/// The app with tiles on a scripted Chromium and a made-up Chrome. The work the import runs
/// away from the main thread waits in `work` until [`Scene::work`] runs it.
struct Scene {
    world: World,
    chromium: Engine,
    work: Rc<RefCell<Vec<Work>>>,
    asked_for_password: Arc<std::sync::atomic::AtomicUsize>,
    chrome: tempfile::TempDir,
    _bundle: tempfile::TempDir,
    _profiles: tempfile::TempDir,
}

impl Scene {
    fn start(chrome_profiles: &[&str], password: Result<&'static str, &'static str>) -> Scene {
        let temporary = || tempfile::tempdir().expect("a temporary folder");
        let (chrome, bundle, profiles) = (temporary(), temporary(), temporary());
        for profile in chrome_profiles {
            put_chrome_profile(chrome.path(), profile);
        }
        std::fs::create_dir(bundle.path().join(FRAMEWORK)).expect("make the engine's folder");
        let (webkit, chromium) = (Engine::default(), Engine::default());
        let work: Rc<RefCell<Vec<Work>>> = Rc::default();
        let asked_for_password: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
        let asked = asked_for_password.clone();
        #[expect(
            clippy::arc_with_non_send_sync,
            reason = "Chromium expects an Arc callback even though the test work queue is Rc/RefCell"
        )]
        let away: Arc<dyn Fn(Work)> = Arc::new({
            let work = work.clone();
            move |piece| work.borrow_mut().push(piece)
        });
        browser::use_hosts(
            scripted_host(&webkit),
            Some(Chromium {
                framework: bundle.path().join(FRAMEWORK),
                profiles: profiles.path().to_path_buf(),
                guard: profiles.path().join("starting"),
                chrome: Some(Chrome {
                    folder: chrome.path().to_path_buf(),
                    key: Arc::new(move || {
                        asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        password
                            .map(|password| Secret::new(password.into()))
                            .map_err(str::to_owned)
                    }),
                    away,
                }),
                ready: Box::new(|| Ok(())),
                start: Box::new({
                    let chromium = chromium.clone();
                    move || Ok(scripted_host(&chromium))
                }),
            }),
        );
        let state = initial_state(with_browser(START), &[("browser_chromium_enabled", "true")]);
        let mut world = World::start_sized(daemon_of(state), (1600.0, 1400.0));
        world.open_desktop();
        let mut scene = Scene {
            world,
            chromium,
            work,
            asked_for_password,
            chrome,
            _bundle: bundle,
            _profiles: profiles,
        };
        scene.toggle_settings();
        scene.press("settings.nav.browser");
        scene
    }

    fn press(&mut self, key: &str) {
        self.world
            .automate("press", json!({"target": {"key": key}}))
            .unwrap_or_else(|why| panic!("press {key}: {why}"));
        self.world.settle();
    }

    fn work(&mut self) {
        for piece in self.work.take() {
            piece()();
        }
        self.world.gesture(|app| app.update(|_, _| {}));
        self.world.settle();
    }

    fn shows(&self, part: &str) -> bool {
        self.said(part).is_some()
    }

    fn said(&self, part: &str) -> Option<String> {
        let key = format!("settings.chromium.import.{part}");
        let found = self.world.screen().find(Target::key(&key))?;
        found.name.or(found.value).or(found.description)
    }

    fn pick(&mut self, sites: &[&str]) {
        self.press("settings.chromium.import.open");
        self.work();
        for site in sites {
            self.press(&format!("settings.chromium.import.site.{site}"));
        }
    }

    /// Chromium says how the sites of the import into the profile `work` fared.
    fn chromium_says(&mut self, fared: Vec<Copied>) {
        page_says(
            &mut self.world,
            Heard::ChromeImported {
                profile: "work".into(),
                result: Ok(fared),
            },
        );
    }

    fn toggle_settings(&mut self) {
        self.world.gesture(|app| {
            app.update(|state: &mut State, tx| {
                attn_app::dispatch(state, Action::UiOpenSettings, tx);
            })
        });
        self.world.settle();
    }

    /// How far down the window the details show `site`.
    fn top(&self, site: &str) -> f32 {
        let key = format!("settings.chromium.import.imported.{site}");
        let bounds = self.world.screen().bounds(Target::key(&key));
        bounds.unwrap_or_else(|| panic!("{key} shows"))[1]
    }

    fn find_site(&mut self, wanted: &str) {
        self.press("settings.chromium.import.filter");
        self.world
            .automate("type", json!({"text": wanted}))
            .unwrap_or_else(|why| panic!("type {wanted}: {why}"));
        self.world.settle();
    }

    fn imported_sites(&mut self) -> Vec<String> {
        self.press("settings.chromium.import.start");
        self.work();
        let given = self.chromium.take_cookies();
        let sites = given.iter().flat_map(|(_, sites)| sites_of(sites));
        sites.map(str::to_owned).collect()
    }

    fn passwords_asked_for(&self) -> usize {
        self.asked_for_password
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

fn switch_profile(world: &mut World, profile: &str) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new(profile),
            name: profile.into(),
            current_desktop_id: format!("{profile}-d1"),
            revision: 1,
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: format!("{profile}-d1"),
            profile_id: ProfileID::new(profile),
            order_key: "k1".into(),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

type Shown = (
    String,
    Option<String>,
    String,
    String,
    String,
    (bool, bool),
    Option<i64>,
    SameSite,
    Priority,
);

fn shown(cookie: &ChromeCookie) -> Shown {
    (
        cookie.url.clone(),
        cookie.domain.clone(),
        cookie.name.clone(),
        String::from_utf8(cookie.value.reveal().to_vec()).expect("a text value"),
        cookie.path.clone(),
        (cookie.secure, cookie.http_only),
        cookie.expires,
        cookie.same_site,
        cookie.priority,
    )
}

fn sites_of(cookies: &[SiteCookies]) -> Vec<&str> {
    (cookies.iter())
        .map(|site| site.fared.site.as_str())
        .collect()
}

#[test]
fn an_import_copies_only_the_picked_sites_cookies_as_chrome_keeps_them() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&[]);
    assert!(scene.shows("site.shop.test") && scene.shows("site.news.test"));
    assert!(
        !scene.shows("site.login.shop.test"),
        "a site stands for its subdomains"
    );
    assert_eq!(
        scene.said("start").as_deref(),
        Some("Import"),
        "no site is picked"
    );
    assert_eq!(scene.passwords_asked_for(), 0, "listing sites asks nothing");

    scene.press("settings.chromium.import.site.shop.test");
    scene.press("settings.chromium.import.start");
    scene.work();
    let given = scene.chromium.take_cookies();
    assert_eq!(given.len(), 1);
    let (profile, sites) = &given[0];
    assert_eq!(profile, "work");
    assert_eq!(sites_of(sites), ["shop.test"]);
    assert_eq!(
        sites[0].fared,
        Copied {
            site: "shop.test".into(),
            partitioned: 1,
            unreadable: 2,
            ..Copied::default()
        },
        "a partitioned cookie, one sealed for another host and a misshapen one stay behind"
    );
    let text = str::to_owned;
    let mut cookies: Vec<Shown> = sites[0].cookies.iter().map(shown).collect();
    cookies.sort_by(|a, b| a.2.cmp(&b.2));
    assert_eq!(
        cookies,
        [
            (
                text("http://shop.test:80/"),
                None,
                text("host"),
                text("made-up-host-only"),
                text("/a"),
                (false, false),
                None,
                SameSite::Unspecified,
                Priority::Medium,
            ),
            (
                text("https://login.shop.test:443/"),
                None,
                text("login"),
                text("made-up-login"),
                text("/a"),
                (true, true),
                Some(LATER),
                SameSite::None,
                Priority::Low,
            ),
            (
                text("https://shop.test:443/"),
                Some(text(".shop.test")),
                text("session"),
                text("made-up-session"),
                text("/a"),
                (true, true),
                Some(LATER),
                SameSite::Lax,
                Priority::High,
            ),
        ]
    );

    scene.chromium_says(vec![Copied {
        copied: 3,
        ..sites[0].fared.clone()
    }]);
    assert_eq!(
        scene.said("result").as_deref(),
        Some("Imported 1 site into Work. 1 may ask you to sign in again.")
    );
    assert!(!scene.shows("importing"));
}

fn copied(site: &str) -> Copied {
    Copied {
        site: site.into(),
        copied: 2,
        ..Copied::default()
    }
}

#[test]
fn an_import_ends_in_one_line_whose_details_put_the_problems_first() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&["news.test", "shop.test"]);
    scene.press("settings.chromium.import.start");
    assert_eq!(
        scene.said("importing").map(|said| said.contains("2 sites")),
        Some(true)
    );
    assert!(!scene.shows("site.shop.test") && !scene.shows("start"));
    scene.work();
    scene.chromium_says(vec![
        copied("a.test"),
        Copied {
            partitioned: 1,
            ..copied("b.test")
        },
        copied("c.test"),
        Copied {
            copied: 0,
            refused: 2,
            ..copied("d.test")
        },
    ]);
    assert_eq!(
        scene.said("result").as_deref(),
        Some(
            "Imported 3 sites into Work. 1 could not be imported. 1 may ask you to sign in again."
        )
    );
    assert!(scene.shows("open") && !scene.shows("site.shop.test"));
    assert!(
        !scene.shows("imported.a.test"),
        "the sites stay folded away"
    );

    scene.press("settings.chromium.import.details");
    let tops = ["d.test", "b.test", "a.test", "c.test"].map(|site| scene.top(site));
    assert!(tops.is_sorted(), "problems come first: {tops:?}");
    assert!(scene.shows("imported.b.test.missed") && !scene.shows("imported.a.test.missed"));

    scene.press("settings.chromium.import.result.dismiss");
    assert!(!scene.shows("result") && !scene.shows("details") && scene.shows("open"));
}

#[test]
fn an_import_that_copied_nothing_does_not_say_it_imported_sites() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&["shop.test"]);
    scene.press("settings.chromium.import.start");
    scene.work();
    scene.chromium_says(vec![Copied {
        copied: 0,
        unreadable: 1,
        ..copied("shop.test")
    }]);
    assert_eq!(
        scene.said("result").as_deref(),
        Some("Nothing was imported into Work. No cookie of 1 site could be copied.")
    );
}

#[test]
fn a_result_is_gone_the_next_time_settings_opens_once_the_person_could_see_it() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&["shop.test"]);
    scene.press("settings.chromium.import.start");
    scene.work();
    scene.toggle_settings();
    scene.chromium_says(vec![copied("shop.test")]);
    scene.toggle_settings();
    assert!(
        scene.shows("result"),
        "an import that ended while Settings was closed still says how it went"
    );
    scene.toggle_settings();
    scene.toggle_settings();
    assert!(!scene.shows("result") && scene.shows("open"));
}

#[test]
fn an_import_whose_keychain_prompt_the_person_refuses_copies_nothing_and_says_so() {
    let mut scene = Scene::start(&["Default"], Err(REFUSED));
    scene.pick(&["shop.test"]);
    scene.press("settings.chromium.import.start");
    assert!(scene.shows("importing"));
    scene.work();
    assert_eq!(scene.said("start").as_deref(), Some("Import 1 site"));
    assert_eq!(scene.said("error").as_deref(), Some(REFUSED));
    assert!(scene.chromium.take_cookies().is_empty());
    assert!(!scene.shows("importing"));

    scene.press("settings.chromium.import.start");
    scene.work();
    assert_eq!(scene.passwords_asked_for(), 2, "trying again asks again");
}

#[test]
fn an_import_reaches_only_the_attn_profile_it_was_started_in() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&["shop.test"]);
    scene.press("settings.chromium.import.start");
    switch_profile(&mut scene.world, "home");
    assert!(!scene.shows("importing") && scene.shows("open"));
    scene.work();
    let given = scene.chromium.take_cookies();
    let profiles: Vec<&str> = given.iter().map(|(profile, _)| profile.as_str()).collect();
    assert_eq!(profiles, ["work"]);
    scene.chromium_says(vec![copied("shop.test")]);
    assert!(!scene.shows("result"));
    switch_profile(&mut scene.world, "work");
    assert!(scene.shows("result"));
}

#[test]
fn with_several_chrome_profiles_the_person_picks_one_and_chrome_is_never_written() {
    let mut scene = Scene::start(&["Default", "Profile 2"], Ok(PASSWORD));
    let store = scene.chrome.path().join("Profile 2/Cookies");
    let before = std::fs::read(&store).expect("Chrome's store");
    scene.press("settings.chromium.import.open");
    assert!(!scene.shows("site.shop.test"), "no profile is chosen yet");
    scene.press("settings.chromium.import.profile.Profile 2");
    scene.work();
    scene.press("settings.chromium.import.site.news.test");
    scene.press("settings.chromium.import.start");
    scene.work();
    let given = scene.chromium.take_cookies();
    assert_eq!(sites_of(&given[0].1), ["news.test"]);
    assert_eq!(std::fs::read(&store).expect("Chrome's store"), before);
    let beside = std::fs::read_dir(store.parent().expect("a folder")).expect("a folder");
    assert_eq!(beside.count(), 1, "nothing is left beside Chrome's store");
}

#[test]
fn select_all_picks_every_site_but_the_trackers_and_clear_unpicks_them() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&[]);
    assert_eq!(scene.said("start").as_deref(), Some("Import"));
    assert_eq!(scene.said("select.shown").as_deref(), Some("Select all"));
    assert!(scene.shows("warning"));

    scene.press("settings.chromium.import.select.shown");
    assert_eq!(scene.said("start").as_deref(), Some("Import 2 sites"));
    scene.press("settings.chromium.import.select.clear");
    assert_eq!(scene.said("start").as_deref(), Some("Import"));

    scene.press("settings.chromium.import.select.shown");
    assert_eq!(scene.imported_sites(), ["news.test", "shop.test"]);
}

#[test]
fn while_a_filter_is_typed_select_picks_only_the_sites_it_shows() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&[]);
    scene.find_site("news");
    assert!(!scene.shows("site.shop.test"));
    assert_eq!(
        scene.said("select.shown").as_deref(),
        Some("Select 1 shown")
    );
    scene.press("settings.chromium.import.select.shown");
    assert_eq!(scene.imported_sites(), ["news.test"]);
}

#[test]
fn trackers_stay_out_of_the_list_and_of_select_all_until_the_person_shows_them() {
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    scene.pick(&[]);
    assert!(!scene.shows("site.doubleclick.net"));
    assert_eq!(scene.said("trackers").as_deref(), Some("Show 1 tracker"));
    scene.find_site("doubleclick");
    assert_eq!(
        scene.said("trackers").as_deref(),
        Some("Show 1 tracker"),
        "a tracker the person looks for can still be found"
    );
    scene.press("settings.chromium.import.trackers");
    assert!(scene.shows("site.doubleclick.net") && !scene.shows("trackers"));
    scene.press("settings.chromium.import.select.shown");
    assert_eq!(scene.imported_sites(), ["doubleclick.net"]);
}

#[test]
fn a_chrome_folder_macos_blocks_is_told_apart_from_a_missing_one() {
    use std::os::unix::fs::PermissionsExt;
    let allow = |folder: &Path, mode| {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode))
            .expect("change who may read Chrome's folder");
    };
    let mut scene = Scene::start(&["Default"], Ok(PASSWORD));
    let chrome = scene.chrome.path().to_path_buf();
    allow(&chrome, 0o000);
    scene.press("settings.chromium.import.open");
    allow(&chrome, 0o700);
    let blocked = scene.said("error").expect("an error");
    assert!(blocked.contains("macOS blocked attn"), "{blocked}");
    assert!(
        blocked.contains("System Settings → Privacy & Security → Files & Folders"),
        "{blocked}"
    );

    std::fs::remove_dir_all(&chrome).expect("remove the made-up Chrome");
    scene.press("settings.chromium.import.open");
    let missing = scene.said("error").expect("an error");
    assert!(missing.contains("has no data at"), "{missing}");
}
