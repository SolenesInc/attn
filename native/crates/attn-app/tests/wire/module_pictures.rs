use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{ModuleRemovedEvent, ModuleScreen, ModuleSourceEvent, SettingsUpdatedMessage};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::queue::one_desktop;
use super::sidebar::{chord, session};

/// A screen that draws one page of pictures at a time, each `{ src, alt, w, h }`, or with `media`
/// a `ui.media` of its `{ src, alt, caption }`, and on a page
/// with `rows` a list of the agents whose rows each draw the agent's picture; "Next page" turns
/// to the next page, after the last back to the first.
const ALBUM: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local pages = PAGES
local page = 1
local agents = store.of("attn").list("sessions", {
	order = function(s) return { "all", s.id } end,
	row = function(s)
		return ui.row({ key = "row." .. s.id, h = 40 }, {
			ui.image({ key = "album.row." .. s.id, src = "photos/row-" .. s.id .. ".png", w = 40, h = 30, alt = "Photo of " .. s.id }),
		})
	end,
})
return {
	render = function()
		local children = { ui.button({ key = "album.next", label = "Next page", onPress = function() page = page % #pages + 1 end }) }
		for _, p in ipairs(pages[page]) do
			if p.media then
				table.insert(children, ui.media({ key = "album." .. p.key, src = p.src, alt = p.alt, caption = p.caption }))
			else
				table.insert(children, ui.image({ key = "album." .. p.key, src = p.src, w = p.w, h = p.h, alt = p.alt }))
			end
		end
		if pages[page].rows then
			table.insert(children, ui.list({ key = "album.agents", from = agents, rowHeight = 40 }))
		end
		return ui.col({ grow = 1, minH = 0, gap = 4 }, children)
	end,
}
"#;

fn album(pages: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "album".into(),
        profile_id: "work".into(),
        files: BTreeMap::from([("album.luau".to_owned(), ALBUM.replace("PAGES", pages))]),
        screens: vec![ModuleScreen {
            name: "album".into(),
            place: "sidebar".into(),
            script: Some("album.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn red_png() -> Vec<u8> {
    rune::ClipboardImage::from_rgba(4, 3, &[255, 0, 0, 255].repeat(12))
        .expect("a picture encodes")
        .png()
        .to_vec()
}

fn showing(pages: &str, files: BTreeMap<String, Vec<u8>>) -> World {
    let world = started();
    world.daemon.on_file_open(move |at| {
        (at["module_file"]["path"].as_str())
            .and_then(|path| files.get(path).cloned())
            .ok_or_else(|| "no such file".to_owned())
    });
    world.daemon.emit(album(pages));
    world
}

fn started() -> World {
    let mut state = one_desktop(vec![session("a1", "working")]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("surfaces_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "album/album".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    World::start(Daemon::scripted().state(state))
}

fn red(pixels: &rune::Pixels) -> bool {
    tinted(pixels, [255, 0, 0])
}

fn tinted(pixels: &rune::Pixels, rgb: [u8; 3]) -> bool {
    let near = |c: u8, want: u8| c.abs_diff(want) < 60;
    (pixels.rgba().as_chunks::<4>().0.iter())
        .any(|[r, g, b, a]| near(*r, rgb[0]) && near(*g, rgb[1]) && near(*b, rgb[2]) && *a > 200)
}

fn read(world: &World) -> Vec<(String, String)> {
    let mut read: Vec<_> = (world.daemon.sent_of("file_open").iter())
        .map(|r| {
            let at = &r["address"]["module_file"];
            let field = |name: &str| at[name].as_str().unwrap_or_default().to_owned();
            (field("module"), field("path"))
        })
        .collect();
    read.sort();
    read
}

fn held(world: &mut World) -> Value {
    world
        .automate("state", json!({"of": "pictures"}))
        .expect("the pictures slice")
}

fn held_paths(world: &mut World, drawn: bool) -> Vec<String> {
    let held = held(world);
    (held["module"].as_array().into_iter().flatten())
        .filter(|p| p["drawn"] == drawn)
        .map(|p| p["path"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_module_screen_draws_its_programs_pictures_from_the_home_and_their_alt_when_the_home_refuses() {
    let files = BTreeMap::from([
        ("photos/red.png".to_owned(), red_png()),
        ("photos/row-a1.png".to_owned(), red_png()),
    ]);
    let pages = r#"{
		{ rows = true,
			{ key = "red", src = "photos/red.png", w = 40, h = 30, alt = "Red photo" },
			{ key = "gone", src = "photos/gone.png", w = 40, h = 30, alt = "Gone photo" } },
		{},
	}"#;
    let mut world = showing(pages, files);

    world.pixels_when("album.red", red);
    world.pixels_when("album.row.a1", red);
    let album = |path: &str| ("album".to_owned(), path.to_owned());
    assert_eq!(
        read(&world),
        [
            album("photos/gone.png"),
            album("photos/red.png"),
            album("photos/row-a1.png")
        ],
        "each picture the screen and its rows draw is asked of the home once"
    );
    let gone = world.screen().descendants(Target::key("album.gone"));
    assert!(
        gone.iter()
            .any(|n| n.role != "image" && n.name.as_deref() == Some("Gone photo")),
        "the picture the home refused shows its alt: {:?}",
        gone.iter().map(|n| (&n.role, &n.name)).collect::<Vec<_>>()
    );
    assert_eq!(
        held_paths(&mut world, true),
        ["photos/gone.png", "photos/red.png", "photos/row-a1.png"]
    );

    world.gesture(|app| app.click(Target::key("album.next")));
    assert!(world.screen().find(Target::key("album.red")).is_none());
    assert_eq!(held_paths(&mut world, true), Vec::<String>::new());
    assert_eq!(
        held_paths(&mut world, false),
        ["photos/gone.png", "photos/red.png", "photos/row-a1.png"],
        "the screen that drew them still shows, so it keeps them"
    );

    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    world.settle_until("the sidebar hides", |world| {
        world.screen().find(Target::key("album.next")).is_none()
    });
    let hidden = held(&mut world);
    assert_eq!(
        (&hidden["module"], &hidden["in_screens"]),
        (&json!([]), &json!(0)),
        "a hidden screen lets go of its pictures"
    );
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    world.pixels_when("album.next", |_| true);

    world.daemon.emit(sidebar_screen(""));
    world.settle();
    assert_eq!(
        held(&mut world)["module"],
        json!([]),
        "pictures no shown screen drew are let go"
    );
}

#[test]
fn a_module_screens_media_draws_a_picture_and_says_what_it_does_not_draw() {
    let files = BTreeMap::from([
        ("photos/red.png".to_owned(), red_png()),
        ("photos/blue.gif".to_owned(), solid(8, [0, 0, 255])),
        ("photos/notes.txt".to_owned(), b"no picture".to_vec()),
    ]);
    let pages = r#"{
		{ { media = true, key = "shot", src = "photos/red.png", alt = "Red photo", caption = "Taken on Monday" },
			{ media = true, key = "gone", src = "photos/gone.png", alt = "Gone photo" },
			{ media = true, key = "notes", src = "photos/notes.txt", alt = "Notes" },
			{ media = true, key = "clip", src = "take1.wav", alt = "First take" } },
		{ { media = true, key = "shot", src = "photos/blue.gif", alt = "Blue photo" } },
	}"#;
    let mut world = showing(pages, files);

    world.pixels_when("album.shot", red);
    let shows = |world: &World, key: &str| -> Vec<String> {
        (world.screen().descendants(Target::key(key)).iter())
            .filter(|n| n.role != "image")
            .filter_map(|n| n.name.clone())
            .collect()
    };
    let screen = world.screen();
    assert!(
        (screen.find(Target::role("image").name("Red photo"))).is_some(),
        "{screen}"
    );
    assert_eq!(shows(&world, "album.shot"), ["Taken on Monday"]);
    assert_eq!(shows(&world, "album.gone"), ["Gone photo"]);
    assert_eq!(shows(&world, "album.notes"), ["Notes"]);
    let clip = shows(&world, "album.clip");
    assert!(
        ["Audio", "First take"]
            .map(String::from)
            .iter()
            .all(|said| clip.contains(said)),
        "{clip:?}"
    );
    let album = |path: &str| ("album".to_owned(), path.to_owned());
    let asked = [
        album("photos/gone.png"),
        album("photos/notes.txt"),
        album("photos/red.png"),
    ];
    assert_eq!(
        read(&world),
        asked,
        "each picture is asked of the home once"
    );
    world.settle();
    assert_eq!(read(&world), asked);
    assert!(
        world.runtime_is_at_rest(),
        "a drawn picture asks for no more"
    );

    world.gesture(|app| app.click(Target::key("album.next")));
    assert!(
        !red(&world.pixels_when("album.shot", |_| true)),
        "the picture that was there does not show for the one that takes its place"
    );
    world.pixels_when("album.shot", |p| tinted(p, [0, 0, 255]));
    assert_eq!(held_paths(&mut world, true), ["photos/blue.gif"]);
}

#[test]
fn a_module_screens_media_says_it_is_loading_until_the_home_answers() {
    let mut world = started();
    world.daemon.on("file_open", |_| Vec::<Value>::new());
    let pages =
        r#"{ { { media = true, key = "late", src = "photos/late.png", alt = "Late photo" } } }"#;
    world.daemon.emit(album(pages));
    world.settle_until("the home is asked for the picture", |world| {
        !read(world).is_empty()
    });
    let late = world.screen().descendants(Target::key("album.late"));
    assert!(
        late.iter().any(|n| n.name.as_deref() == Some("Loading…")),
        "{}",
        world.screen()
    );
}

/// [`red_png`] as an ICO file, whose one entry is a PNG.
fn red_ico() -> Vec<u8> {
    let png = red_png();
    let mut ico = vec![0, 0, 1, 0, 1, 0, 4, 3, 0, 0, 1, 0, 32, 0];
    ico.extend((png.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(png);
    ico
}

#[test]
fn a_module_screens_src_that_is_no_picture_shows_its_alt_and_is_never_downloaded() {
    let red_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 30"><rect width="40" height="30" fill="#ff0000"/></svg>"##;
    let files = BTreeMap::from([
        ("photos/demo.mp4".to_owned(), red_png()),
        ("photos/red.svg".to_owned(), red_svg.to_vec()),
        ("photos/red.ico".to_owned(), red_ico()),
    ]);
    let pages = r#"{
		{ { key = "demo", src = "photos/demo.mp4", w = 40, h = 30, alt = "Demo" },
			{ key = "svg", src = "photos/red.svg", w = 40, h = 30, alt = "Drawing" },
			{ key = "ico", src = "photos/red.ico", w = 40, h = 30, alt = "Icon" } },
	}"#;
    let mut world = showing(pages, files);
    world.pixels_when("album.svg", red);
    world.pixels_when("album.ico", red);
    assert!(
        world
            .screen()
            .find(Target::role("image").name("Demo"))
            .is_some(),
        "{}",
        world.screen()
    );
    assert_eq!(read(&world).len(), 3, "each file is asked of the home");
    assert_eq!(world.daemon.downloads(), 2, "only the pictures are read");
}

#[test]
fn a_drawing_taller_than_the_app_draws_one_is_asked_of_the_home_once() {
    let tall = br##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="5000"><rect width="800" height="5000" fill="#ff0000"/></svg>"##;
    let files = BTreeMap::from([("photos/tall.svg".to_owned(), tall.to_vec())]);
    let pages = r#"{
		{ { key = "tall", src = "photos/tall.svg", w = 800, h = 5000, alt = "Tall drawing" } },
	}"#;
    let mut world = showing(pages, files);
    world.pixels_when("album.tall", red);
    world.settle();
    assert_eq!(read(&world).len(), 1);
    assert!(world.runtime_is_at_rest());
}

fn sidebar_screen(screen: &str) -> SettingsUpdatedMessage {
    SettingsUpdatedMessage {
        settings: Some(
            [
                ("modules_enabled".into(), "true".into()),
                ("surfaces_enabled".into(), "true".into()),
                ("queue_mode_enabled".into(), "true".into()),
                ("sidebar.screen".into(), screen.into()),
            ]
            .into(),
        ),
        ..SettingsUpdatedMessage::new()
    }
}

/// A `side` × `side` GIF of one colour, which decodes to as many pixels.
fn solid(side: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut gif = Vec::new();
    let pixels: Vec<u8> = (0..side * side)
        .flat_map(|_| [rgb[0], rgb[1], rgb[2], 255])
        .collect();
    image::codecs::gif::GifEncoder::new(&mut gif)
        .encode(&pixels, side, side, image::ExtendedColorType::Rgba8)
        .expect("encode a GIF");
    gif
}

#[test]
fn a_chat_shown_again_draws_its_kept_photos_at_once_and_the_least_recently_drawn_goes_past_the_budget()
 {
    let pages = r#"{
		{ { key = "red", src = "photos/red.png", w = 40, h = 30, alt = "Red photo" } },
		{ { key = "other", src = "photos/other.png", w = 40, h = 30, alt = "Other photo" } },
	}"#;
    let files = BTreeMap::from([
        ("photos/red.png".to_owned(), red_png()),
        ("photos/other.png".to_owned(), solid(8, [0, 0, 255])),
    ]);
    let mut world = showing(pages, files);
    world.pixels_when("album.red", red);
    world.gesture(|app| app.click(Target::key("album.next")));
    world.pixels_when("album.other", |p| !red(p));
    let asked = read(&world).len();

    world.input_at_rest(|app| app.click(Target::key("album.next")));
    world.pixels_when("album.red", red);
    assert_eq!(
        read(&world).len(),
        asked,
        "the photo shown again is not asked of the home again"
    );

    let budget = held(&mut world)["kept_budget"]
        .as_u64()
        .expect("the kept budget");
    let side = ((budget as f64 * 0.4 / 4.0).sqrt()) as u32;
    let w = side / 2;
    let big = |key: &str| {
        format!(
            r#"{{ {{ key = "{key}", src = "photos/{key}.gif", w = {w}, h = {w}, alt = "{key}" }} }}"#
        )
    };
    let pages = format!("{{ {}, {}, {}, {{}} }}", big("a"), big("b"), big("c"));
    let files = BTreeMap::from([
        ("photos/a.gif".to_owned(), solid(side, [255, 0, 0])),
        ("photos/b.gif".to_owned(), solid(side, [0, 255, 0])),
        ("photos/c.gif".to_owned(), solid(side, [0, 0, 255])),
    ]);
    let mut world = showing(&pages, files);
    world.pixels_when("album.a", |p| tinted(p, [255, 0, 0]));
    world.gesture(|app| app.click(Target::key("album.next")));
    world.pixels_when("album.b", |p| tinted(p, [0, 255, 0]));
    world.gesture(|app| app.click(Target::key("album.next")));
    world.pixels_when("album.c", |p| tinted(p, [0, 0, 255]));
    let held_c = held(&mut world);
    let bytes: Vec<u64> = (held_c["module"].as_array().into_iter().flatten())
        .map(|p| p["bytes"].as_u64().unwrap_or(0))
        .collect();
    let one = bytes.iter().copied().max().unwrap_or(0);
    assert!(
        2 * one <= budget && 3 * one > budget,
        "two of these pictures fit the budget of {budget} bytes and three do not: each holds {one}"
    );
    assert_eq!(
        held_paths(&mut world, false),
        ["photos/a.gif", "photos/b.gif"],
        "both drawn before are kept"
    );

    world.gesture(|app| app.click(Target::key("album.next")));
    assert_eq!(
        held_paths(&mut world, false),
        ["photos/b.gif", "photos/c.gif"],
        "past the budget the least recently drawn picture goes"
    );
    assert!(held(&mut world)["bytes"].as_u64().unwrap_or(u64::MAX) <= budget);

    world.daemon.emit(ModuleRemovedEvent {
        profile_id: "work".into(),
        module: "album".into(),
        ..ModuleRemovedEvent::new()
    });
    world.settle();
    assert_eq!(
        held(&mut world)["module"],
        json!([]),
        "a removed module's pictures are let go"
    );
}
