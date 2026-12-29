//! The pages a browser tile's address field suggests: the person's visits, their favorites and
//! their pinned tabs, from this Mac alone.
use std::os::unix::fs::PermissionsExt as _;

use attn_app::browser::{Heard, Tab};
use attn_client::TileKey;
use attn_testkit::tree::{row as row_of, tile as tile_of};
use attn_testkit::{Target, World};
use rune::{Ime, Key, Mods};
use serde_json::{Value, json};

use super::browser::{
    Asked, Engine, START, address, address_key, ask, browser_at, click_favorite, enter_address,
    idles, key, lay_out, page_id, page_says, shown_tab, switch_to,
};
use super::browser_engine::{
    Engines, ON, both_tiles, frameworks_folder, open_browser_settings, said, show_tile, start_in,
    start_on_tile,
};

const DESKTOP: &str = "work/desktop_1";
const TILE: &str = "tile-browser";
const TAB: &str = "tab";
const DOCS: &str = "https://docs.bliss.example/guide";
const CLEAR: &str = "settings.chromium.history.clear";

fn tile() -> TileKey {
    TileKey {
        desktop: DESKTOP.into(),
        tile: TILE.into(),
    }
}

/// The tile holds one tab, at `url`.
fn holds(world: &mut World, url: &str) {
    page_says(
        world,
        Heard::Tabs {
            page: page_id(),
            tabs: vec![Tab {
                id: TAB.into(),
                title: String::new(),
                url: url.into(),
                name: String::new(),
                pinned: false,
            }],
            shown: 0,
            agents: 0,
        },
    );
}

/// The engine loads what the tab was last sent to.
fn loads(world: &mut World, url: &str, title: &str) {
    let (tile, tab) = (tile(), shown_tab());
    page_says(
        world,
        Heard::Leaves {
            tile: tile.clone(),
            tab: tab.clone(),
        },
    );
    arrived(world, url, title, true);
}

/// The page where the tab is changes its address or title without a load.
fn arrives(world: &mut World, url: &str, title: &str) {
    arrived(world, url, title, false);
}

fn arrived(world: &mut World, url: &str, title: &str, just_loaded: bool) {
    page_says(
        world,
        Heard::Arrived {
            tile: tile(),
            tab: shown_tab(),
            url: url.into(),
            title: title.into(),
            just_loaded,
        },
    );
}

fn visits(world: &mut World, url: &str, title: &str) {
    enter_address(world, url);
    loads(world, url, title);
}

fn presses(world: &mut World) {
    page_says(
        world,
        Heard::Pressed {
            tile: tile(),
            tab: TAB.into(),
        },
    );
}

fn starts() -> (World, Engine, Engines) {
    let (mut world, engines) = start_on_tile();
    holds(&mut world, START);
    let engine = engines.chromium.clone();
    (world, engine, engines)
}

fn types(world: &mut World, text: &str) {
    world.gesture(|app| app.click(Target::key(address_key())));
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text(text));
}

fn row(at: usize) -> String {
    format!("tile.{TILE}.suggestions.{DESKTOP}.{at}")
}

fn rows(world: &mut World) -> Vec<String> {
    (0..).map_while(|at| said(world, &row(at))).collect()
}

fn opened(engine: &Engine) -> Vec<Asked> {
    (engine.take().into_iter())
        .filter(|asked| !matches!(asked, Asked::Place(_) | Asked::Focus(_)))
        .collect()
}

fn to(url: &str) -> Vec<Asked> {
    vec![Asked::Navigate(url.into())]
}

#[test]
fn the_field_fills_in_a_site_the_person_visits_and_typing_sends_nothing_anywhere() {
    let (mut world, engine, _engines) = starts();
    visits(&mut world, "https://bliss.example/", "Bliss");
    visits(&mut world, DOCS, "The guide");
    visits(&mut world, "https://bliss.example/", "Bliss");
    types(&mut world, "x");
    engine.take();
    world.settle();
    let sent = world.daemon.sent().len();

    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text("bli"));
    assert_eq!(address(&world), "bliss.example");
    assert_eq!(
        rows(&mut world),
        ["Bliss", "The guide", "Search Google for “bli”"]
    );
    world.gesture(|app| app.type_text("n"));
    assert_eq!(
        address(&world),
        "blin",
        "typing on replaces the filled part"
    );
    assert_eq!(opened(&engine), [], "nothing loads while typing");
    assert_eq!(
        world.daemon.sent()[sent..],
        [json!(null); 0],
        "nor goes to the daemon"
    );

    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(opened(&engine), to("https://www.google.com/search?q=blin"));

    types(&mut world, "bli");
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(opened(&engine), to("https://bliss.example/"));
    assert_eq!(rows(&mut world), [""; 0], "the list goes with Enter");
}

#[test]
fn the_field_fills_in_nothing_on_a_stray_visit_a_paste_a_deletion_or_an_edit_in_the_middle() {
    let (mut world, engine, _engines) = starts();
    visits(&mut world, "https://weather.example/", "Weather");
    types(&mut world, "weather");
    assert_eq!(address(&world), "weather", "one visit takes no word");
    key(&mut world, Key::Enter, Mods::default());
    loads(
        &mut world,
        "https://www.google.com/search?q=weather",
        "weather",
    );
    visits(&mut world, "https://weather.example/", "Weather");
    engine.take();

    types(&mut world, "weat");
    assert_eq!(address(&world), "weather.example");
    key(&mut world, Key::Backspace, Mods::default());
    assert_eq!(address(&world), "weat");
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(opened(&engine), to("https://www.google.com/search?q=weat"));

    types(&mut world, "x");
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| {
        app.runtime
            .paste_content(rune::ClipboardContent::new("weath"))
    });
    assert_eq!(address(&world), "weath");

    types(&mut world, "wether");
    for _ in 0..3 {
        key(&mut world, Key::Left, Mods::default());
    }
    key(&mut world, Key::Left, Mods::default());
    world.gesture(|app| app.type_text("a"));
    assert_eq!(address(&world), "weather");
}

#[test]
fn an_accent_typed_with_an_input_method_is_kept_and_words_with_an_apostrophe_search() {
    let (mut world, engine, _engines) = starts();
    visits(&mut world, "https://meteo.example/", "Météo à Lyon");
    engine.take();
    types(&mut world, "m");
    world.gesture(|app| {
        app.runtime.ime(Ime::Preedit("´".into(), None, Vec::new()));
    });
    assert_eq!(address(&world), "m");
    world.gesture(|app| app.runtime.ime(Ime::Commit("é".into())));
    assert_eq!(address(&world), "mé");
    assert_eq!(rows(&mut world), ["Météo à Lyon", "Search Google for “mé”"]);
    types(&mut world, "l'été");
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(
        opened(&engine),
        to("https://www.google.com/search?q=l%27%C3%A9t%C3%A9")
    );
}

#[test]
fn a_page_an_agent_opens_or_drives_stays_out_until_the_person_acts_in_the_tab_again() {
    let (mut world, _engine, _engines) = starts();
    let found = |world: &mut World| {
        types(world, "agent");
        let rows = rows(world);
        key(world, Key::Escape, Mods::default());
        rows
    };
    ask(
        &mut world,
        "1",
        "navigate",
        json!({"url": "https://agent.example/a"}),
    );
    loads(&mut world, "https://agent.example/a", "agent opened");
    arrives(&mut world, "https://agent.example/b", "agent moved");
    assert_eq!(found(&mut world), ["Search Google for “agent”"]);

    presses(&mut world);
    loads(
        &mut world,
        "https://agent.example/c",
        "agent page, person's link",
    );
    ask(&mut world, "2", "click", json!({"selector": "a"}));
    loads(&mut world, "https://agent.example/d", "agent clicked");
    ask(
        &mut world,
        "3",
        "navigate",
        json!({"url": "https://agent.example/e"}),
    );
    page_says(
        &mut world,
        Heard::Leaves {
            tile: tile(),
            tab: TAB.into(),
        },
    );
    presses(&mut world);
    arrived(
        &mut world,
        "https://agent.example/e",
        "agent still loading",
        true,
    );
    assert_eq!(
        found(&mut world),
        ["agent page, person's link", "Search Google for “agent”"]
    );
    presses(&mut world);
    ask(&mut world, "4", "snapshot", json!({}));
    loads(&mut world, "https://agent.example/f", "agent only read");
    let after = found(&mut world);
    assert!(
        after.contains(&"agent only read".to_owned()),
        "reading a page drives nothing: {after:?}"
    );
}

#[test]
fn a_click_in_a_page_an_agent_opened_does_not_make_that_page_the_persons_visit() {
    let (mut world, _engine, _engines) = starts();
    let url = "https://agent.example/inbox";
    ask(&mut world, "1", "navigate", json!({"url": url}));
    loads(&mut world, url, "Inbox");
    presses(&mut world);
    arrives(&mut world, url, "Inbox (1)");
    types(&mut world, "inbox");
    assert_eq!(rows(&mut world), ["Search Google for “inbox”"]);
    key(&mut world, Key::Escape, Mods::default());
    arrives(&mut world, "https://agent.example/inbox/1", "A mail");
    types(&mut world, "inbox");
    assert_eq!(rows(&mut world)[0], "A mail", "the person went there");
}

#[test]
fn the_first_address_in_an_empty_tile_and_a_favorite_after_an_agent_are_the_persons_visits() {
    let first = "https://first.example/page";
    let favorites = json!([{"url": "https://star.example/", "name": "Star"}]).to_string();
    let (mut world, _engines) = start_in(
        &[ON, ("browser.favorites", &favorites)],
        frameworks_folder(true),
        tempfile::tempdir().unwrap(),
        row_of(vec![tile_of(TILE, "browser")]),
    );
    show_tile(&mut world);
    enter_address(&mut world, first);
    lay_out(&mut world, row_of(vec![browser_at(first)]), 2);
    loads(&mut world, first, "First page");

    ask(
        &mut world,
        "1",
        "navigate",
        json!({"url": "https://agent.example/"}),
    );
    loads(&mut world, "https://agent.example/", "Agent page");
    click_favorite(&mut world, 0, Mods::default());
    loads(&mut world, "https://star.example/", "A page with a star");
    types(&mut world, "page");
    let mut titles = rows(&mut world);
    titles.sort();
    assert_eq!(
        titles,
        [
            "A page with a star",
            "First page",
            "Search Google for “page”"
        ]
    );
}

#[test]
fn shift_and_forward_delete_remove_the_chosen_page_from_the_history() {
    let (mut world, _engine, _engines) = starts();
    visits(&mut world, DOCS, "The guide");
    types(&mut world, "guide");
    key(&mut world, Key::Down, Mods::default());
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    key(&mut world, Key::Delete, shift);
    assert_eq!(rows(&mut world), ["Search Google for “guide”"]);
    assert_eq!(address(&world), "guide");
}

#[test]
fn a_whole_address_opens_as_typed_and_a_file_path_offers_no_search() {
    let (mut world, engine, _engines) = starts();
    visits(&mut world, "https://h.example/foo/bar", "Bar");
    engine.take();
    let enter = |world: &mut World, typed: &str| {
        types(world, typed);
        key(world, Key::Enter, Mods::default());
        opened(&engine)
    };
    assert_eq!(
        enter(&mut world, "h.example/foo"),
        to("https://h.example/foo"),
        "one stray visit fills in no path"
    );
    visits(&mut world, "https://h.example/foo", "Foo");
    for _ in 0..3 {
        visits(&mut world, "https://other.example/", "Other");
        visits(&mut world, "https://h.example/foo/bar", "Bar");
    }
    engine.take();
    for typed in [
        "https://h.example/foo",
        "https://www.h.example/foo",
        "https://h.example/FOO/bar",
    ] {
        assert_eq!(enter(&mut world, typed), to(typed));
    }
    types(&mut world, "/Users/someone/secret.txt");
    assert_eq!(rows(&mut world), [""; 0]);
    types(
        &mut world,
        "https://ghp_1234567890abcdef@github.com/org/repo",
    );
    assert_eq!(rows(&mut world), [""; 0]);
}

#[test]
fn a_page_that_a_restart_brings_back_or_that_signs_in_is_not_a_visit() {
    let (mut world, _engine, _engines) = starts();
    loads(&mut world, "https://back.example/page", "Came back");
    presses(&mut world);
    loads(
        &mut world,
        "https://back.example/cb?code=s3cret",
        "Signing in, back",
    );
    types(&mut world, "back");
    assert_eq!(rows(&mut world), ["Search Google for “back”"]);
}

#[test]
fn the_arrows_choose_a_row_escape_restores_the_address_and_a_press_opens_one() {
    let (mut world, engine, _engines) = starts();
    visits(&mut world, DOCS, "The guide");
    visits(&mut world, "https://guide.example/a", "Another guide");
    engine.take();
    let shown = address(&world);

    types(&mut world, "guide");
    let titles = rows(&mut world);
    assert_eq!(titles.len(), 3);
    key(&mut world, Key::Down, Mods::default());
    let first = address(&world);
    assert!(
        first == DOCS || first == "https://guide.example/a",
        "{first}"
    );
    key(&mut world, Key::Up, Mods::default());
    assert_eq!(address(&world), "guide", "the search row keeps the words");
    key(&mut world, Key::Down, Mods::default());
    key(&mut world, Key::Escape, Mods::default());
    assert_eq!(address(&world), shown);
    assert_eq!(rows(&mut world), [""; 0]);
    assert_eq!(opened(&engine), []);

    types(&mut world, "guide");
    key(&mut world, Key::Down, Mods::default());
    key(&mut world, Key::Down, Mods::default());
    let second = address(&world);
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(opened(&engine), to(&second));

    types(&mut world, "guide");
    world.gesture(|app| app.click(Target::key(row(2))));
    assert_eq!(opened(&engine), to("https://www.google.com/search?q=guide"));
}

#[test]
fn the_list_covers_the_top_of_the_page_which_neither_moves_nor_resizes() {
    let (mut world, engine, _engines) = starts();
    let placed = |engine: &Engine| engine.shown_of(&page_id()).expect("the page shows");
    let before = placed(&engine);
    types(&mut world, "guide");
    world.settle();
    let list = format!("tile.{TILE}.suggestions.{DESKTOP}");
    let [_, y, _, h] = (world.runtime().elements().into_iter())
        .find(|e| e.key.as_deref() == Some(&list))
        .expect("the list shows")
        .rect;
    idles(&mut world);
    let under = placed(&engine);
    assert_eq!(under.frame, before.frame);
    assert!((under.visible[1] - (y + h)).abs() < 1.0, "{under:?}");
    let ends = |visible: [f32; 4]| visible[1] + visible[3];
    assert!((ends(under.visible) - ends(before.visible)).abs() < 1.0);
    key(&mut world, Key::Escape, Mods::default());
    world.settle();
    assert_eq!(placed(&engine), before);
    idles(&mut world);
}

#[test]
fn the_list_is_gone_after_a_look_at_another_desktop() {
    let (mut world, _engine, _engines) = starts();
    types(&mut world, "guide");
    assert!(!rows(&mut world).is_empty());
    switch_to(&mut world, "work/desktop_2");
    switch_to(&mut world, DESKTOP);
    assert_eq!(rows(&mut world), [""; 0]);
}

fn kept(engines: &Engines) -> Option<Vec<Value>> {
    let file = (engines._profiles.path()).join("work/attn-history.json");
    let held = std::fs::read(file).ok()?;
    Some(serde_json::from_slice(&held).expect("the history is whole"))
}

#[test]
fn the_history_outlives_a_restart_for_her_user_alone_until_a_page_or_all_of_it_is_removed() {
    let (mut world, _engine, engines) = starts();
    visits(&mut world, DOCS, "docs.bliss.example/guide");
    visits(&mut world, "https://guide.example/a", "Another guide");
    loads(&mut world, DOCS, "docs.bliss.example/guide");
    arrives(&mut world, DOCS, "The guide");
    attn_app::browser::quit();
    let file = engines._profiles.path().join("work/attn-history.json");
    let mode = std::fs::metadata(&file)
        .expect("the history is kept")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(
        !engines
            ._profiles
            .path()
            .join("home/attn-history.json")
            .exists()
    );

    drop(world);
    std::fs::remove_file(&engines.guard).expect("Chromium settled");
    let (mut world, engines) = start_in(&[ON], engines._folder, engines._profiles, both_tiles());
    show_tile(&mut world);
    types(&mut world, "guide");
    let mut held = rows(&mut world);
    let removed = held.iter().position(|title| title == "The guide").unwrap();
    world
        .automate("hover", json!({"target": {"key": row(removed)}}))
        .expect("the row is there");
    world.settle();
    world.gesture(|app| app.click(Target::key(format!("{}.remove", row(removed)))));
    held.remove(removed);
    assert_eq!(
        rows(&mut world),
        held,
        "the list stays open without the page"
    );
    attn_app::browser::quit();
    assert_eq!(kept(&engines).expect("one page is left").len(), 1);

    key(&mut world, Key::Escape, Mods::default());
    open_browser_settings(&mut world);
    world
        .automate("press", json!({"target": {"key": CLEAR}}))
        .expect("Settings clears the history");
    world.settle();
    attn_app::browser::quit();
    assert!(kept(&engines).is_none(), "nothing writes it back");
    assert!(world.screen().find(Target::key(CLEAR)).is_none());
}

#[test]
fn settings_clears_the_history_chromium_left_after_it_was_turned_off() {
    let (mut world, _engine, engines) = starts();
    visits(&mut world, DOCS, "docs.bliss.example/guide");
    attn_app::browser::quit();
    assert_eq!(kept(&engines).expect("the page is kept").len(), 1);

    drop(world);
    let (mut world, engines) = start_in(&[], engines._folder, engines._profiles, both_tiles());
    open_browser_settings(&mut world);
    world
        .automate("press", json!({"target": {"key": CLEAR}}))
        .expect("Settings clears the history");
    world.settle();
    attn_app::browser::quit();
    assert!(kept(&engines).is_none());
}

#[test]
fn a_favorite_and_a_pinned_tab_are_suggested_and_say_what_they_are() {
    let favorites = json!([{"url": "https://plans.example/", "name": "Plans"},
        {"url": "https://wiki.example/", "name": "📚", "title": "Handbook"}])
    .to_string();
    let mut pinned = browser_at("https://plans.example/board");
    pinned["tabs"] = json!([{
        "id": TAB, "url": "https://plans.example/board", "title": "Board of plans",
        "name": "Kanban", "pinned": true,
    }]);
    let (mut world, _engines) = start_in(
        &[ON, ("browser.favorites", &favorites)],
        frameworks_folder(true),
        tempfile::tempdir().unwrap(),
        row_of(vec![pinned]),
    );
    show_tile(&mut world);
    types(&mut world, "plans");
    assert_eq!(
        address(&world),
        "plans.example",
        "a favorite needs no visits"
    );
    let says = |world: &World, at| {
        world
            .screen()
            .find(Target::key(row(at)))
            .unwrap()
            .description
    };
    let said: Vec<_> = (0..2).map(|at| says(&world, at).unwrap()).collect();
    assert!(
        said.contains(&"Favorite, plans.example".to_owned()),
        "{said:?}"
    );
    assert!(
        said.contains(&"Pinned tab, plans.example/board".to_owned()),
        "{said:?}"
    );
    for (typed, name) in [("kanb", "Kanban"), ("board", "Kanban"), ("handb", "📚")] {
        types(&mut world, typed);
        let rows = rows(&mut world);
        assert!(rows.iter().any(|row| row == name), "{typed}: {rows:?}");
    }
}
