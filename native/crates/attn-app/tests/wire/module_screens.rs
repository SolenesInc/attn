use std::collections::{BTreeMap, BTreeSet};

use attn_app::Action;
use attn_protocol::{
    AttachmentPutResult, AttachmentResult, AttachmentResultMessage, Desktop, InitialStateMessage,
    ModuleCommandRunResult, ModuleDataChange, ModuleDataChangedEvent, ModuleProgramsEvent,
    ModuleRemovedEvent, ModuleScreen, ModuleScreenProgram, ModuleSourceEvent, Profile,
    ProfileArrangementChangedMessage, ProfileID, RunModuleCommandResultEvent,
    SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Node, Target, World, message};
use base64::Engine;
use serde_json::json;

use super::browser::press;
use super::module_kept_data::every_module;
use super::queue::one_desktop;
use super::sidebar::session;

const NOTES: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local menu_for: string? = nil
local pasted = "nothing pasted"
local src: string? = nil
local ran = "nothing ran"
local function attach()
	local result = attn.run("attach", { src = src })
	ran = result.outcome .. (if result.reason then " (" .. result.reason .. ")" else "")
end
local function onPaste(e)
	if e.error then
		pasted = `no {e.kind}: {e.error}`
		return
	end
	pasted = `{e.kind} {e.width}x{e.height} {e.src}`
	src = e.src
	task.delay(1, attn.run, "tick", {})
	attach()
end
local agents = store.of("attn").list("sessions", {
	order = function(s, read)
		return { "all", s.id }
	end,
	row = function(s, read, at)
		return ui.row({ key = s.id, h = 28, gap = 6, align = "center", role = "listitem", label = "Agent " .. s.id }, {
			ui.text(s.id, { grow = 1 }),
			ui.row({ key = "notes.more." .. s.id, w = 20, h = 20, role = "button", label = "More for " .. s.id, onPress = function()
				menu_for = s.id
			end }, { ui.text("...") }),
		})
	end,
})
return {
	render = function()
		local children = {
			ui.text("Notes VERSION", { key = "notes.version" }),
			ui.field({ key = "notes.field", label = "Note", placeholder = "Add a note", onPaste = onPaste }),
			ui.text(pasted, { key = "notes.pasted" }),
			ui.text(ran, { key = "notes.ran" }),
		}
		if src then
			table.insert(children, ui.image({ key = "notes.picture", src = src, w = 40, h = 30, alt = "Pasted picture" }))
			table.insert(children, ui.button({ key = "notes.attach", label = "Attach again", onPress = function()
				ran = "attaching"
				attach()
			end }))
			table.insert(children, ui.button({ key = "notes.later", label = "Tick later", onPress = function()
				task.delay(1, attn.run, "tick", {})
			end }))
			table.insert(children, ui.button({ key = "notes.keep", label = "Keep", onPress = function()
				ran = `kept {store.put("pictures", src, true).outcome}`
			end }))
			table.insert(children, ui.button({ key = "notes.drop", label = "Take away", onPress = function()
				ran = `dropped {store.remove("pictures", src).outcome}`
			end }))
		end
		if menu_for then
			table.insert(children, ui.popover({ key = "notes.menu", anchor = "notes.more." .. menu_for, open = true, label = "Menu for " .. menu_for, onDismiss = function()
				menu_for = nil
			end }, {
				ui.text("Rename " .. menu_for, { key = "notes.menu.rename" }),
			}))
		end
		table.insert(children, ui.list({ key = "notes.agents", from = agents }))
		return ui.col({ grow = 1, minH = 0 }, children)
	end,
}
"#;

const SAVE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "Nothing saved"
return {
	render = function()
		return ui.row({ align = "center", gap = 4 }, {
			ui.button({ key = "notes.save", icon = "notebook", label = "Save a note", onPress = function()
				local result = attn.run("save", { text = "hello" })
				said = "Saved: " .. result.outcome .. (if result.reason then " (" .. result.reason .. ")" else "")
			end }),
			ui.text(said, { key = "notes.said", size = 11 }),
		})
	end,
}
"#;

fn the_notes_module(version: i64, said: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "notes".into(),
        title: "Notes".into(),
        profile_id: ProfileID::new("work"),
        version,
        files: BTreeMap::from([
            ("notes.luau".to_owned(), NOTES.replace("VERSION", said)),
            ("save.luau".to_owned(), SAVE.to_owned()),
        ]),
        screens: vec![
            ModuleScreen {
                name: "notes".into(),
                place: attn_protocol::ModulePlace::Sidebar,
                script: Some("notes.luau".into()),
                surface: None,
                ..ModuleScreen::default()
            },
            ModuleScreen {
                opens: None,
                title: None,
                name: "save".into(),
                place: attn_protocol::ModulePlace::TitleBar,
                script: Some("save.luau".into()),
                surface: None,
                at: Some(attn_protocol::ModuleAt::End),
                ..ModuleScreen::default()
            },
        ],
        ..ModuleSourceEvent::new()
    }
}

fn in_queue_flow(
    mut message: attn_protocol::InitialStateMessage,
) -> attn_protocol::InitialStateMessage {
    (message.settings.get_or_insert_with(BTreeMap::new))
        .insert("queue_mode_enabled".into(), "true".into());
    message
}

pub(super) fn with_notes_sidebar(
    mut message: attn_protocol::InitialStateMessage,
) -> attn_protocol::InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("sidebar.screen".into(), "notes/notes".into());
    message
}

fn field(world: &World) -> Node {
    (world
        .screen()
        .descendants(Target::key("notes.field"))
        .into_iter())
    .find(|node| node.role == "text-input")
    .expect("the field holds a text input")
}

pub(super) fn says(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.name.or(node.value)
}

const REPLY: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local chat = 1
local replying = false
local mode = "browsing"
return {
	render = function()
		local children = { ui.text(`chat {chat}, {mode}`, { key = "reply.said" }) }
		if replying then
			table.insert(children, ui.field({ key = `reply.field.{chat}`, label = "Reply", keys = { { "Down", "next chat" }, { "Backspace", "back to chats" } }, whenEmpty = { "Backspace" },
				onKey = function(e)
					if e.name == "Down" then
						chat += 1
						attn.focus(`reply.field.{chat}`)
					else
						replying = false
						attn.focus("reply.chats")
					end
				end,
				onFocus = function(e)
					mode = if e.focused then "replying" else "browsing"
				end }))
		end
		return ui.keys({ key = "reply.chats", keys = { { "Enter", "reply" }, { "Down", "next chat" } }, onKey = function(e)
			if e.name == "Enter" then
				replying = true
				attn.focus(`reply.field.{chat}`)
			else
				chat += 1
			end
		end }, { ui.col({ grow = 1, minH = 0 }, children) })
	end,
}
"#;

const PASTE_REPLY: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local replying = false
local mode = "browsing"
local picture: string? = nil
local pinned = 0
return {
	render = function()
		local children = { ui.text(`{mode}, pinned {pinned}`, { key = "paste.said" }) }
		if replying then
			local field = ui.field({ key = "paste.field", label = "Reply",
				onPaste = function(e) picture = e.src end,
				onFocus = function(e) mode = if e.focused then "replying" else "browsing" end })
			if picture then
				field = ui.col({}, { ui.image({ key = "paste.picture", src = picture, w = 40, h = 30, alt = "Pasted picture" }), field })
			end
			table.insert(children, field)
		end
		return ui.keys({ key = "paste.chats", keys = { { "Enter", "reply" }, { "p", "pin" } }, autofocus = true, onKey = function(e)
			if e.name == "Enter" then
				replying = true
				attn.focus("paste.field")
			else
				pinned += 1
			end
		end }, { ui.col({ grow = 1, minH = 0 }, children) })
	end,
}
"#;

const HEARS_TEXT: &str = r#"
local ui = require("@rune/ui")
local said, pastes, picture = "", 0, "none"
return {
	render = function()
		return ui.keys({ key = "draft.keys", autofocus = true,
			onText = function(e)
				said ..= e.text
				if e.paste then pastes += 1 end
			end,
			onPaste = function(e) picture = `{e.kind} {e.width}x{e.height}` end },
			{ ui.col({}, { ui.text(`[{said}] {pastes} pastes, picture {picture}`, { key = "draft.said" }) }) })
	end,
}
"#;

fn the_reply_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "reply".into(),
        title: "Reply".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("reply.luau".to_owned(), REPLY.to_owned())]),
        screens: vec![ModuleScreen {
            name: "reply".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("reply.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn reply_field(world: &World, chat: u32) -> Option<Node> {
    let screen = world.screen();
    let key = format!("reply.field.{chat}");
    screen.find(Target::key(key.clone()))?;
    (screen.descendants(Target::key(key)).into_iter()).find(|node| node.role == "text-input")
}

fn replying_in(world: &World, chat: u32) -> bool {
    reply_field(world, chat).is_some_and(|field| field.is("focused"))
}

#[test]
fn a_screen_hands_the_keyboard_to_a_field_its_handler_reveals_and_the_field_binds_keys_of_its_own()
{
    let mut message = in_queue_flow(with_notes_sidebar(one_desktop(vec![session(
        "a1", "working",
    )])));
    (message.settings.as_mut().expect("settings"))
        .insert("sidebar.screen".into(), "reply/reply".into());
    let mut world = World::start(Daemon::scripted().state(message));
    world.daemon.emit(the_reply_module());
    world.settle_until("the reply screen draws", |world| {
        says(world, "reply.said").as_deref() == Some("chat 1, browsing")
    });
    world.gesture(|app| app.click(Target::key("reply.said")));
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 2, browsing")
    );

    world.gesture(|app| app.press("enter"));
    world.settle_until(
        "Enter reveals the field and hands it the keyboard",
        |world| replying_in(world, 2),
    );
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 2, replying")
    );

    world.gesture(|app| app.type_text("hi"));
    world.gesture(|app| app.press("backspace"));
    assert_eq!(
        reply_field(&world, 2).and_then(|field| field.value),
        Some("h".to_owned()),
        "Backspace edits a field that holds text"
    );
    assert!(replying_in(&world, 2), "and the field keeps the keyboard");

    world.gesture(|app| app.press("down"));
    world.settle_until(
        "Down reveals the next chat's field and hands it the keyboard",
        |world| replying_in(world, 3),
    );
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 3, replying")
    );

    world.gesture(|app| app.press("backspace"));
    world.settle_until(
        "Backspace on the empty field hands the keyboard back",
        |world| reply_field(world, 3).is_none(),
    );
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 3, browsing")
    );
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 4, browsing"),
        "the screen's keys have the keyboard again"
    );
}

const INKED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local agents = store.of("attn").list("sessions", {
	order = function(s)
		return { "all", s.id }
	end,
	head = function(section)
		return ui.words("In accent", { key = "head", color = "accent" })
	end,
	row = function(s)
		return ui.words("In accent", { key = "row", color = "accent" })
	end,
})
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.words("In accent", { key = "inked", color = "accent" }),
			ui.list({ key = "agents", from = agents }),
		})
	end,
}
"#;

/// Whether the inked screen draws its own words, its list's head and its list's row in `ink`.
fn inked(world: &World, ink: rune::Color) -> bool {
    let drawn: Vec<_> = (world.runtime().elements().into_iter())
        .filter(|e| e.text.as_deref() == Some("In accent"))
        .map(|e| e.text_color)
        .collect();
    drawn == [Some(ink); 3]
}

#[test]
fn a_module_screen_draws_in_the_persons_colour_scheme_and_its_overrides_and_follows_a_change() {
    let mut message = in_queue_flow(with_notes_sidebar(one_desktop(vec![session(
        "a1", "working",
    )])));
    let settings = message.settings.as_mut().expect("settings");
    settings.insert("sidebar.screen".into(), "inked/inked".into());
    settings.insert("theme".into(), "dark".into());
    settings.insert("color_scheme".into(), "catppuccin".into());
    let settings = settings.clone();
    let mut world = World::start(Daemon::scripted().state(message));
    world.daemon.emit(ModuleSourceEvent {
        module: "inked".into(),
        title: "Inked".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("inked.luau".to_owned(), INKED.to_owned())]),
        screens: vec![ModuleScreen {
            name: "inked".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("inked.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    let accent = |id, own: &str, dark| {
        let scheme = attn_ui::colors::scheme_for(Some(id)).with_overrides(own);
        scheme.colors(dark).ui.accent
    };
    let first = accent("catppuccin", "", true);
    world.settle_until("the screen draws in the chosen scheme", |world| {
        inked(world, first)
    });

    let own = r##"{"dark":{"ui":{"accent":"#ff8800"}}}"##;
    let mut before = first;
    for (overrides, theme) in [("", "dark"), (own, "dark"), (own, "light")] {
        let want = accent("tokyo-night", overrides, theme == "dark");
        assert_ne!(before, want, "each change moves the accent");
        before = want;
        let mut settings = settings.clone();
        settings.insert("theme".into(), theme.into());
        settings.insert("color_scheme".into(), "tokyo-night".into());
        settings.insert("color_overrides".into(), overrides.into());
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(settings),
            ..SettingsUpdatedMessage::new()
        });
        world.settle_until("the screen follows the change", |world| inked(world, want));
    }
    assert!(world.runtime_is_at_rest());
}

/// The reply screen in the tile that holds the keyboard as its desktop first shows, its module
/// arriving before the desktop shows or after.
fn reply_holding_the_keyboard(arrives_after_the_desktop: bool) -> World {
    let mut message = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
    (message.settings.as_mut().expect("settings")).remove("sidebar.screen");
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let named = serde_json::json!({"module": "reply", "screen": "reply"});
    let tile = serde_json::json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": named.to_string()});
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "module-tile".into();
    let mut world = World::start_sized(Daemon::scripted().state(message), (1600.0, 1000.0));
    if !arrives_after_the_desktop {
        world.daemon.emit(the_reply_module());
        world.settle();
    }
    world.open_desktop();
    world.settle();
    if arrives_after_the_desktop {
        world.daemon.emit(the_reply_module());
    }
    world.settle_until("the reply screen draws", |world| {
        says(world, "reply.said").as_deref() == Some("chat 1, browsing")
    });
    world
}

#[test]
fn a_module_screens_tile_holding_the_keyboard_as_its_desktop_first_shows_hands_it_over() {
    for arrives_after_the_desktop in [false, true] {
        let mut world = reply_holding_the_keyboard(arrives_after_the_desktop);
        world.gesture(|app| app.press("down"));
        assert_eq!(
            says(&world, "reply.said").as_deref(),
            Some("chat 2, browsing"),
            "the module arrived after the desktop showed: {arrives_after_the_desktop}"
        );
    }
}

/// `module`'s first screen in a tile on the right of the desktop's agent, which holds the
/// keyboard, with attn's own sidebar.
pub(super) fn in_a_tile_beside_an_agent(module: ModuleSourceEvent) -> World {
    in_a_tile_beside_an_agent_with(module, &[])
}

/// A module's screen in a tile beside an agent, with `settings` on before the screen starts.
pub(super) fn in_a_tile_beside_an_agent_with(
    module: ModuleSourceEvent,
    settings: &[(&str, &str)],
) -> World {
    in_a_window_beside_an_agent(module, settings, (1600.0, 1000.0))
}

/// [`in_a_tile_beside_an_agent_with`], in a window of `size`.
pub(super) fn in_a_window_beside_an_agent(
    module: ModuleSourceEvent,
    settings: &[(&str, &str)],
    size: (f32, f32),
) -> World {
    in_a_window_of(Daemon::scripted(), module, settings, size)
}

/// [`in_a_window_beside_an_agent`], with what `daemon` answers from the start.
pub(super) fn in_a_window_of(
    daemon: Daemon,
    module: ModuleSourceEvent,
    settings: &[(&str, &str)],
    size: (f32, f32),
) -> World {
    let named = serde_json::json!({"module": module.module, "screen": module.screens[0].name});
    in_a_window_with_tile_params(daemon, module, &named, settings, size)
}

/// [`in_a_tile_beside_an_agent`], opened for `subject`.
pub(super) fn in_a_tile_for(module: ModuleSourceEvent, subject: &serde_json::Value) -> World {
    let named = serde_json::json!({"module": module.module, "screen": module.screens[0].name,
        "subject": subject});
    in_a_window_with_tile_params(Daemon::scripted(), module, &named, &[], (1600.0, 1000.0))
}

fn in_a_window_with_tile_params(
    daemon: Daemon,
    module: ModuleSourceEvent,
    named: &serde_json::Value,
    settings: &[(&str, &str)],
    size: (f32, f32),
) -> World {
    let mut message = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
    let all = message.settings.as_mut().expect("settings");
    all.remove("sidebar.screen");
    all.extend(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let tile = serde_json::json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": named.to_string()});
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "p0".into();
    let mut world = World::start_sized(super::queue::with_home_switching(daemon, message), size);
    world.daemon.emit(module);
    world.settle();
    world.open_desktop();
    world
}

/// A list whose rows draw nothing for the cursor, in a box with room for a ring around the list.
const PLAIN_ROWS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local agents = store.of("attn").list("sessions", {
	order = function(s)
		return { "all", s.id }
	end,
	row = function(s)
		return ui.row({ key = s.id, h = 28 }, { ui.text(s.id) })
	end,
})
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.button({ key = "plain.before", label = "Before the list" }),
			ui.col({ key = "plain.around", grow = 1, minH = 0, pad = 8 }, {
				ui.list({ key = "plain.agents", from = agents }),
			}),
		})
	end,
}
"#;

#[test]
fn a_list_whose_rows_ignore_the_cursor_shows_that_it_has_the_keyboard() {
    let mut world = in_a_tile_beside_an_agent(ModuleSourceEvent {
        module: "plain".into(),
        title: "Plain".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("plain.luau".to_owned(), PLAIN_ROWS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "plain".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("plain.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.settle_until("the screen draws its list", |world| {
        world
            .screen()
            .find(Target::key("plain.agents/a1"))
            .is_some()
    });
    world.gesture(|app| app.click(Target::key("plain.before")));
    world.settle();
    let without = world.pixels_when("plain.around", |_| true);

    world.gesture(|app| app.press("tab"));
    world.gesture(|app| app.press("down"));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|node| node.key),
        Some(attn_tile::part_key("module-tile", "plain.agents")),
        "Tab hands the list the keyboard"
    );
    let with = world.pixels_when("plain.around", |_| true);
    assert!(
        with.rgba() != without.rgba(),
        "the list looks the same with the keyboard as without it"
    );
}

fn reply_beside_an_agent() -> World {
    let mut world = in_a_tile_beside_an_agent_with(the_reply_module(), &[]);
    world.settle_until("the reply screen draws in its tile", |world| {
        says(world, "reply.said").as_deref() == Some("chat 1, browsing")
    });
    world
}

#[test]
fn a_screen_the_home_opens_draws_in_its_tile_and_leaves_the_keyboard_and_the_palette_goes_to_it() {
    let mut message = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
    (message.settings.as_mut().expect("settings")).remove("sidebar.screen");
    let mut desktop = (message.desktops.as_mut().and_then(|d| d.first_mut()))
        .expect("one desktop")
        .clone();
    let mut world = World::start_sized(super::palette::daemon(message, vec![]), (1600.0, 1000.0));
    world.daemon.emit(the_reply_module());
    world.open_desktop();
    world.settle();

    let tile = json!({"type": "tile", "tile_id": "tile-module-reply-reply", "tile_kind": "module",
        "tile_params": r#"{"module":"reply","screen":"reply"}"#});
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "p0".into();
    desktop.revision += 1;
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: attn_protocol::Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: desktop.id.clone(),
            ..attn_protocol::Profile::default()
        },
        desktops: vec![desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle_until("the opened screen draws", |world| {
        says(world, "reply.said").as_deref() == Some("chat 1, browsing")
    });
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 1, browsing"),
        "the agent keeps the keyboard"
    );

    press(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("Open Reply"));
    world.gesture(|app| app.press("enter"));
    world.settle();
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 2, browsing"),
        "the palette went to the tile the home opened"
    );
    assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());
}

#[test]
fn attns_keys_move_into_a_module_screens_tile_and_its_keys_work_until_escape_and_again_after_enter()
{
    let mut world = reply_beside_an_agent();
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 2, browsing"),
        "the screen's key works as soon as its tile holds the keyboard"
    );

    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 2, browsing"),
        "Escape left the screen"
    );

    world.gesture(|app| app.press("enter"));
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 3, browsing"),
        "Enter went back in"
    );

    world.gesture(|app| app.press("enter"));
    world.settle_until("Enter hands the revealed field the keyboard", |world| {
        replying_in(world, 3)
    });
    world.advance(std::time::Duration::from_secs(1));
    world.settle();
    assert!(
        replying_in(&world, 3),
        "the field the screen gave the keyboard keeps it"
    );
}

fn run_action(world: &mut World, action: Action) {
    world.gesture(|app| {
        app.update(move |state, tx| {
            attn_app::dispatch(state, action, tx);
        })
    });
    world.settle();
}

#[test]
fn a_module_screens_tile_hears_its_keys_again_once_what_took_the_keyboard_closes() {
    let mut world = reply_beside_an_agent();
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    let mut chat = 1;
    for open in [
        Action::DesktopOverview,
        Action::ShowAsks { ask: None },
        Action::OpenCrew,
        Action::ToggleAutomations,
        Action::BoardOpen,
        Action::ArrangeToggle,
        Action::UiCommandPalette,
    ] {
        run_action(&mut world, open.clone());
        world.gesture(|app| app.press("escape"));
        world.settle();
        world.gesture(|app| app.press("down"));
        chat += 1;
        assert_eq!(
            says(&world, "reply.said"),
            Some(format!("chat {chat}, browsing")),
            "after {} closed",
            open.id()
        );
    }

    run_action(&mut world, Action::OpenWhatsNew);
    world.gesture(|app| app.click(Target::key("close")));
    world.settle();
    world.gesture(|app| app.press("down"));
    chat += 1;
    assert_eq!(
        says(&world, "reply.said"),
        Some(format!("chat {chat}, browsing")),
        "after What's new closed by its button"
    );

    let [x, y, width, _] = world.rect("tile.module-tile").map(|side| side as f32);
    world.gesture(|app| app.click_at((x + width / 2.0, y + 10.0)));
    world.settle();
    world.gesture(|app| app.press("down"));
    chat += 1;
    assert_eq!(
        says(&world, "reply.said"),
        Some(format!("chat {chat}, browsing")),
        "after a press on the tile's header"
    );
    assert!(world.runtime_is_at_rest());

    world.gesture(|app| app.press("enter"));
    world.settle_until("Enter hands the revealed field the keyboard", |world| {
        replying_in(world, chat)
    });
    run_action(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(
        replying_in(&world, chat),
        "the field that had the keyboard before the palette has it after"
    );
}

#[test]
fn a_module_screens_tile_left_with_escape_stays_left_after_an_overview() {
    let mut world = reply_beside_an_agent();
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world.gesture(|app| app.press("escape"));
    run_action(&mut world, Action::DesktopOverview);
    world.gesture(|app| app.press("escape"));
    world.settle();
    world.gesture(|app| app.press("down"));
    assert_eq!(
        says(&world, "reply.said").as_deref(),
        Some("chat 1, browsing")
    );
}

#[test]
fn an_open_menu_in_a_module_screens_tile_takes_escape_before_the_tile_does() {
    let mut world = in_a_tile_beside_an_agent(the_notes_module(0, "one"));
    world.settle_until("the notes screen draws in its tile", |world| {
        world.screen().find(Target::key("notes.field")).is_some()
    });
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    assert!(
        field(&world).is("focused"),
        "the screen's first part that takes the keyboard has it"
    );

    world.gesture(|app| app.click(Target::key("notes.more.a1")));
    world.settle_until("the menu opens", |world| {
        world
            .screen()
            .find(Target::key("notes.menu.rename"))
            .is_some()
    });
    world.gesture(|app| app.press("escape"));
    world.settle_until("Escape closes the menu", |world| {
        world
            .screen()
            .find(Target::key("notes.menu.rename"))
            .is_none()
    });
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|node| node.key),
        Some(attn_tile::part_key("module-tile", "notes.agents")),
        "the screen keeps the keyboard once its menu closes, on the list whose row opened it"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(
        world.screen().focused().is_none(),
        "the next Escape leaves the screen"
    );
}

#[test]
fn a_second_module_s_title_bar_button_runs_its_command_and_its_field_outlasts_a_new_source() {
    let world = World::start(Daemon::scripted().state(in_queue_flow(with_notes_sidebar(
        one_desktop(vec![session("a1", "working")]),
    ))));
    world.daemon.emit(the_notes_module(0, "one"));
    world.daemon.on("run_module_command", |request| {
        let run = &request["run_id"];
        message(RunModuleCommandResultEvent {
            success: true,
            result: Some(ModuleCommandRunResult {
                command: request["command"].as_str().unwrap_or_default().into(),
                module: request["module"].as_str().unwrap_or_default().into(),
                outcome: attn_protocol::ModuleCommandOutcome::Ok,
                run_id: run.as_str().unwrap_or_default().into(),
                ..ModuleCommandRunResult::default()
            }),
            ..RunModuleCommandResultEvent::default()
        })
    });
    let mut world = world;
    world.settle_until("the title bar shows the module's button", |world| {
        world.screen().find(Target::key("notes.save")).is_some()
    });

    world.gesture(|app| app.click(Target::key("notes.save")));
    world.settle_until("the command's outcome reaches the screen", |world| {
        says(world, "notes.said").as_deref() == Some("Saved: ok")
    });
    let sent = world.daemon.sent_of("run_module_command");
    assert_eq!(
        (
            sent.len(),
            &sent[0]["module"],
            &sent[0]["command"],
            &sent[0]["args"]["text"]
        ),
        (1, &"notes".into(), &"save".into(), &"hello".into()),
        "the button ran the module's own command on the home"
    );

    world.daemon.on("run_module_command", |request| {
        message(RunModuleCommandResultEvent {
            success: true,
            result: Some(ModuleCommandRunResult {
                command: request["command"].as_str().unwrap_or_default().into(),
                module: request["module"].as_str().unwrap_or_default().into(),
                outcome: attn_protocol::ModuleCommandOutcome::Unknown,
                reason: Some("the program ended before it answered".into()),
                run_id: request["run_id"].as_str().unwrap_or_default().into(),
                ..ModuleCommandRunResult::default()
            }),
            ..RunModuleCommandResultEvent::default()
        })
    });
    world.gesture(|app| app.click(Target::key("notes.save")));
    world.settle_until(
        "an unknown run reaches the screen with the home's reason",
        |world| {
            says(world, "notes.said").as_deref()
                == Some("Saved: unknown (the program ended before it answered)")
        },
    );

    world.settle_until("the notes screen shows its field", |world| {
        world.screen().find(Target::key("notes.field")).is_some()
    });
    world.gesture(|app| app.click(Target::key("notes.field")));
    world.gesture(|app| app.type_text("hello world"));
    for _ in 0.."world".len() {
        world.gesture(|app| app.press("shift+left"));
    }
    let typed = field(&world);
    assert_eq!(typed.value.as_deref(), Some("hello world"));
    assert_eq!(
        typed.selection,
        Some([(0, 11), (0, 6)]),
        "world is selected"
    );

    world.daemon.emit(the_notes_module(1, "two"));
    world.settle_until("the new source draws", |world| {
        says(world, "notes.version").as_deref() == Some("Notes two")
    });
    let kept = field(&world);
    assert_eq!(
        kept.value.as_deref(),
        Some("hello world"),
        "the text outlasts the new source"
    );
    assert_eq!(
        kept.selection,
        Some([(0, 11), (0, 6)]),
        "so does the selection"
    );

    assert!(kept.is("focused"), "the field keeps its focus");

    world.gesture(|app| app.press("mod+z"));
    assert_eq!(
        field(&world).value.as_deref(),
        Some(""),
        "undo takes back the typing from before the new source"
    );
    world.gesture(|app| app.press("mod+shift+z"));
    assert_eq!(
        field(&world).value.as_deref(),
        Some("hello world"),
        "and redo brings it back"
    );

    let part = (world.screen())
        .bounds(Target::key("notes.more.a1"))
        .expect("the row part is laid out");
    world.gesture(|app| app.click(Target::role("button").name("More for a1")));
    world.settle_until("the row's menu opens", |world| {
        world
            .screen()
            .find(Target::key("notes.menu.rename"))
            .is_some()
    });
    let screen = world.screen();
    let menu = screen
        .bounds(Target::key("notes.menu"))
        .expect("the menu is laid out");
    assert!(
        (menu[1] - (part[1] + part[3])).abs() < 1.0 && (menu[0] - part[0]).abs() < 1.0,
        "the menu opens under the part of the row it anchors to: part {part:?}, menu {menu:?}"
    );

    world.gesture(|app| app.press("escape"));
    world.settle_until("Escape closes the menu", |world| {
        world
            .screen()
            .find(Target::key("notes.menu.rename"))
            .is_none()
    });
    let outside = (world.screen())
        .bounds(Target::key("notes.version"))
        .expect("the screen's title is laid out");
    world.gesture(|app| app.click(Target::role("button").name("More for a1")));
    world.settle_until("the row's menu opens again", |world| {
        world
            .screen()
            .find(Target::key("notes.menu.rename"))
            .is_some()
    });
    world.gesture(|app| app.click_at((outside[0] + 4.0, outside[1] + outside[3] / 2.0)));
    world.settle_until("a press outside closes the menu", |world| {
        world
            .screen()
            .find(Target::key("notes.menu.rename"))
            .is_none()
    });
}

/// A 4×3 opaque red picture, as a screenshot puts one on the clipboard.
fn red_screenshot() -> rune::ClipboardImage {
    let rgba: Vec<u8> = (0..12).flat_map(|_| [255, 0, 0, 255]).collect();
    rune::ClipboardImage::from_rgba(4, 3, &rgba).unwrap()
}

fn paste_red(world: &mut World) {
    world
        .clipboard
        .set_content(rune::ClipboardContent::new("").with_image(red_screenshot()));
    world.gesture(|app| app.press("mod+v"));
    world.settle();
}

fn commands_run(world: &World) -> Vec<String> {
    (world.daemon.sent_of("run_module_command").iter())
        .map(|run| run["command"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn answer_put(world: &World, put: &serde_json::Value, error: Option<&str>) {
    let request_id = put["request_id"].as_str().unwrap_or_default().to_owned();
    let size = base64::engine::general_purpose::STANDARD
        .decode(put["data_base64"].as_str().unwrap_or_default())
        .map_or(0, |bytes| bytes.len() as i64);
    world.daemon.emit(AttachmentResultMessage {
        profile_id: ProfileID::new("work"),
        request_id,
        success: error.is_none(),
        error: error.map(str::to_owned),
        result: error.is_none().then(|| AttachmentResult {
            upload: Some(AttachmentPutResult {
                next_offset: size,
                attachment: None,
            }),
            ..AttachmentResult::default()
        }),
        ..AttachmentResultMessage::new()
    });
}

#[test]
fn a_module_screens_keys_hear_typed_composed_and_pasted_text_and_a_pasted_picture_until_escape() {
    let mut world = in_a_tile_beside_an_agent(ModuleSourceEvent {
        module: "draft".into(),
        title: "Draft".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("draft.luau".to_owned(), HEARS_TEXT.to_owned())]),
        screens: vec![ModuleScreen {
            name: "draft".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("draft.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.on("attachment_put", |_| Vec::new());
    press(&mut world, Action::TerminalFocusRight);
    world.settle_until("the input method is on in the screen", |world| {
        world.runtime().ime_area.is_some()
            && says(world, "draft.said").as_deref() == Some("[] 0 pastes, picture none")
    });

    world.gesture(|app| app.type_text("Hi "));
    world.gesture(|app| app.runtime.ime(rune::Ime::Commit("é".into())));
    world.clipboard.set_text("ok 👍");
    world.gesture(|app| app.press("mod+v"));
    paste_red(&mut world);
    let heard = "[Hi éok 👍] 1 pastes, picture image 4x3";
    assert_eq!(says(&world, "draft.said").as_deref(), Some(heard));

    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.runtime.ime(rune::Ime::Commit("ã".into())));
    world.clipboard.set_text("late");
    world.gesture(|app| app.press("mod+v"));
    world.settle();
    assert_eq!(
        says(&world, "draft.said").as_deref(),
        Some(heard),
        "text reached the screen after Escape left it"
    );
}

#[test]
fn typing_after_a_picture_is_pasted_into_a_module_screens_field_goes_on_into_the_field() {
    let module = ModuleSourceEvent {
        module: "paste".into(),
        title: "Paste".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("paste.luau".to_owned(), PASTE_REPLY.to_owned())]),
        screens: vec![ModuleScreen {
            name: "paste".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("paste.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    };
    let mut world = in_a_tile_beside_an_agent(module);
    world.daemon.on("attachment_put", |_| Vec::new());
    world.settle_until("the screen draws in its tile", |world| {
        says(world, "paste.said").as_deref() == Some("browsing, pinned 0")
    });
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world.gesture(|app| app.press("enter"));
    world.settle_until("Enter hands the field the keyboard", |world| {
        says(world, "paste.said").as_deref() == Some("replying, pinned 0")
    });

    paste_red(&mut world);
    world.pixels_when("paste.picture", |pixels| {
        (pixels.rgba().as_chunks::<4>().0.iter())
            .any(|[r, g, b, a]| *r > 200 && *g < 60 && *b < 60 && *a > 200)
    });
    world.gesture(|app| app.type_text("p"));
    world.settle();
    assert_eq!(
        says(&world, "paste.said").as_deref(),
        Some("replying, pinned 0"),
        "the p went to the screen's keys, not the field"
    );
}

/// The notes screen with the keyboard in its field, at a home that runs its commands and takes its
/// writes, and leaves each picture sent to it unanswered.
fn at_the_notes_field() -> World {
    let world = World::start(
        Daemon::scripted()
            .state(in_queue_flow(with_notes_sidebar(one_desktop(vec![
                session("a1", "working"),
            ]))))
            .relaying_to("mac-1", "oma"),
    );
    world.daemon.emit(the_notes_module(0, "one"));
    world.daemon.on("attachment_put", |_| Vec::new());
    world.daemon.on("run_module_command", |request| {
        message(RunModuleCommandResultEvent {
            success: true,
            result: Some(ModuleCommandRunResult {
                command: request["command"].as_str().unwrap_or_default().into(),
                module: request["module"].as_str().unwrap_or_default().into(),
                outcome: attn_protocol::ModuleCommandOutcome::Ok,
                run_id: request["run_id"].as_str().unwrap_or_default().into(),
                ..ModuleCommandRunResult::default()
            }),
            ..RunModuleCommandResultEvent::default()
        })
    });
    world.daemon.on("change_module_data", |request| {
        vec![json!({
            "event": "change_module_data_result",
            "request_id": request["request_id"],
            "success": true,
            "result": {"module": "notes", "path": request["path"], "changed": true}
        })]
    });
    let mut world = world;
    world.settle_until("the notes screen shows its field", |world| {
        world.screen().find(Target::key("notes.field")).is_some()
    });
    world.gesture(|app| app.click(Target::key("notes.field")));
    world
}

#[test]
fn a_draft_taken_away_while_its_picture_is_on_its_way_does_not_come_back() {
    let mut world = at_the_notes_field();
    paste_red(&mut world);
    let put = world.daemon.sent_of("attachment_put")[0].clone();
    world.gesture(|app| app.click(Target::key("notes.keep")));
    world.gesture(|app| app.click(Target::key("notes.drop")));
    world.settle();
    assert!(world.daemon.sent_of("change_module_data").is_empty());

    answer_put(&world, &put, None);
    world.settle_until("both writes reach the home", |world| {
        world.daemon.sent_of("change_module_data").len() == 2
    });
    let values: Vec<bool> = (world.daemon.sent_of("change_module_data").iter())
        .map(|write| write["value"] == json!(true))
        .collect();
    assert_eq!(values, [true, false], "the draft is saved, then taken away");
}

#[test]
fn a_picture_pasted_into_a_module_field_shows_at_once_goes_to_the_home_and_holds_only_the_commands_that_name_it()
 {
    let mut world = at_the_notes_field();

    paste_red(&mut world);
    let said = says(&world, "notes.pasted").unwrap_or_default();
    let src = said
        .strip_prefix("image 4x3 ")
        .unwrap_or_else(|| panic!("onPaste heard {said:?}, want the picture's size and src"))
        .to_owned();
    assert!(
        src.starts_with("pasted/") && src.ends_with(".png"),
        "src is {src:?}, a name in the module's pasted folder"
    );
    world.pixels_when("notes.picture", |pixels| {
        (pixels.rgba().as_chunks::<4>().0.iter())
            .any(|[r, g, b, a]| *r > 200 && *g < 60 && *b < 60 && *a > 200)
    });
    assert!(
        world.daemon.sent_of("file_open").is_empty(),
        "the pasted picture draws from the bytes the app holds, with no read from the home"
    );
    let puts = world.daemon.sent_of("attachment_put");
    assert_eq!(puts.len(), 1, "{puts:?}");
    assert_eq!(
        (
            &puts[0]["owner"]["kind"],
            &puts[0]["owner"]["id"],
            &puts[0]["name"],
            puts[0]["final"].as_bool()
        ),
        (&json!("module"), &json!("notes"), &json!(src), Some(true)),
        "the picture goes to the home owned by its module, under its src"
    );
    world.advance(std::time::Duration::from_secs(2));
    world.settle_until("the timer's command reaches the home", |world| {
        !commands_run(world).is_empty()
    });
    assert_eq!(
        commands_run(&world),
        ["tick"],
        "the command that names the picture waits for it to reach the home, and no other does"
    );
    assert_eq!(says(&world, "notes.ran").as_deref(), Some("nothing ran"));

    answer_put(&world, &puts[0], None);
    world.settle_until("the waiting command reaches the home", |world| {
        commands_run(world).len() == 2
    });
    let run = &world.daemon.sent_of("run_module_command")[1];
    assert_eq!(
        (&run["command"], &run["args"]["src"]),
        (&json!("attach"), &json!(src))
    );
    world.settle_until("the command's outcome reaches the screen", |world| {
        says(world, "notes.ran").as_deref() == Some("ok")
    });
    assert_eq!(
        field(&world).value.as_deref(),
        Some(""),
        "the picture is not typed"
    );

    paste_red(&mut world);
    let put = world.daemon.sent_of("attachment_put")[1].clone();
    answer_put(&world, &put, Some("the home's disk is full"));
    world.settle_until(
        "the command is refused for the picture that did not arrive",
        |world| says(world, "notes.ran").is_some_and(|ran| ran.starts_with("refused")),
    );
    assert!(
        says(&world, "notes.ran").is_some_and(|ran| ran.contains("the home's disk is full")),
        "{:?}",
        says(&world, "notes.ran")
    );
    world.gesture(|app| app.click(Target::key("notes.attach")));
    world.settle_until("the same picture is refused again", |world| {
        says(world, "notes.ran").is_some_and(|ran| ran.contains("the home's disk is full"))
    });
    world.gesture(|app| app.click(Target::key("notes.later")));
    world.advance(std::time::Duration::from_secs(2));
    world.settle_until("a timer's command passes a lost picture", |world| {
        commands_run(world).len() == 4
    });
    assert_eq!(
        commands_run(&world),
        ["tick", "attach", "tick", "tick"],
        "no command goes to the program with a picture that did not arrive"
    );
    world.gesture(|app| app.click(Target::key("notes.keep")));
    world.settle_until(
        "a write under the lost picture's name is refused",
        |world| says(world, "notes.ran").as_deref() == Some("kept refused"),
    );
    world.gesture(|app| app.click(Target::key("notes.drop")));
    world.settle_until("the lost picture can be taken away", |world| {
        says(world, "notes.ran").as_deref() == Some("dropped ok")
    });
    assert_eq!(world.daemon.sent_of("change_module_data").len(), 1);
    world.gesture(|app| app.click(Target::key("notes.field")));

    world
        .clipboard
        .set_content(rune::ClipboardContent::new("pasted words"));
    world.gesture(|app| app.press("mod+v"));
    world.settle();
    assert_eq!(
        field(&world).value.as_deref(),
        Some("pasted words"),
        "pasted text still goes into the field"
    );
    assert_eq!(world.daemon.sent_of("attachment_put").len(), 2);
}

const PROBE: &str = r#"
local ui = require("@rune/ui")
local broken = false
return {
	render = function()
		if broken then
			error("draw went wrong")
		end
		return ui.row({ gap = 4 }, {
			ui.button({ key = "KEY.handler", label = "Handler KEY", onPress = function()
				error("handler went wrong")
			end }),
			ui.button({ key = "KEY.draw", label = "Draw KEY", onPress = function()
				broken = true
			end }),
			ui.text("SAID", { key = "KEY.said" }),
		})
	end,
}
"#;

fn the_probe_module(version: i64, script: &str) -> ModuleSourceEvent {
    let screen = |name: &str, place: &str, at: Option<&str>| ModuleScreen {
        opens: None,
        title: None,
        name: name.into(),
        place: attn_protocol::ModulePlace::from_wire(place),
        script: Some(format!("{name}.luau")),
        surface: None,
        at: at.map(attn_protocol::ModuleAt::from_wire),
        ..ModuleScreen::default()
    };
    ModuleSourceEvent {
        module: "probe".into(),
        title: "Probe".into(),
        profile_id: ProfileID::new("work"),
        version,
        files: ["side", "top", "panel"]
            .into_iter()
            .map(|name| (format!("{name}.luau"), script.replace("KEY", name)))
            .collect(),
        screens: vec![
            screen("side", "sidebar", None),
            screen("top", "title-bar", Some("end")),
            screen("panel", "tile", None),
        ],
        ..ModuleSourceEvent::new()
    }
}

/// What the app told the home about the probe's sidebar screen, newest last: the module version
/// it runs, whether it runs it, and its problem and line.
fn side_reports(world: &World) -> Vec<(i64, bool, Option<String>, Option<i64>)> {
    (world.daemon.sent_of("module_screen_report").iter())
        .filter(|r| r["desktop_id"] == "module.sidebar" && r["tile_id"] == "probe/side")
        .map(|r| {
            assert_eq!(
                (&r["module"], &r["screen"]),
                (&serde_json::json!("probe"), &serde_json::json!("side"))
            );
            (
                r["version"].as_i64().unwrap_or_default(),
                r["runs"] == true,
                r["problem"].as_str().map(str::to_owned),
                r["line"].as_i64(),
            )
        })
        .collect()
}

#[test]
fn the_home_hears_a_module_screen_s_handler_error_with_its_line_and_each_version_the_screen_runs() {
    let mut message = in_queue_flow(with_notes_sidebar(one_desktop(vec![session(
        "a1", "working",
    )])));
    (message.settings.as_mut().expect("settings"))
        .insert("sidebar.screen".into(), "probe/side".into());
    let mut world = World::start(Daemon::scripted().state(message));
    world
        .daemon
        .emit(the_probe_module(1, &PROBE.replace("SAID", "one")));
    world.settle_until(
        "the home hears the sidebar screen runs version 1",
        |world| side_reports(world).last() == Some(&(1, true, None, None)),
    );

    world.gesture(|app| app.click(Target::key("side.handler")));
    world.settle_until("the home hears the handler's error", |world| {
        matches!(side_reports(world).last(), Some((1, true, Some(_), _)))
    });
    let failed = side_reports(&world);
    assert!(
        matches!(failed.last(), Some((1, true, Some(why), Some(11))) if why.contains("side.luau:11: handler went wrong")),
        "{failed:?}"
    );

    world.daemon.emit(the_probe_module(
        2,
        &PROBE
            .replace("error(\"handler went wrong\")", "")
            .replace("SAID", "one"),
    ));
    world.settle_until("the home hears the corrected version runs well", |world| {
        side_reports(world).last() == Some(&(2, true, None, None))
    });

    world.daemon.emit(the_probe_module(
        3,
        &PROBE
            .replace("error(\"handler went wrong\")", "")
            .replace("SAID", "two"),
    ));
    world.settle_until(
        "the home hears the next version runs, though nothing else changed",
        |world| side_reports(world).last() == Some(&(3, true, None, None)),
    );
}

/// The module tiles the home holds as shown, as it keeps them from the requests after `since`.
pub(super) fn tiles_the_home_holds(world: &World, since: usize) -> BTreeSet<String> {
    let mut held = BTreeSet::new();
    for report in world.daemon.sent().into_iter().skip(since) {
        let tile = report["tile_id"].as_str().unwrap_or_default().to_owned();
        match (report["cmd"].as_str(), report["runs"] == true) {
            (Some("module_screen_report"), true) => held.insert(tile),
            (Some("module_screen_report"), false) => held.remove(&tile),
            _ => continue,
        };
    }
    held
}

#[test]
fn a_home_that_restarted_hears_again_which_module_tile_shows_and_that_it_closed() {
    let mut world = in_a_tile_beside_an_agent(the_chats_module());
    let shown = BTreeSet::from(["module-tile".to_owned()]);
    world.settle_until("the home hears the tile shows its screen", |world| {
        tiles_the_home_holds(world, 0) == shown
    });

    let restarted = world.daemon.sent().len();
    world.reconnect();
    world.settle();
    world.daemon.emit(every_module(vec![the_chats_module()]));
    world.settle_until(
        "the restarted home hears the tile shows its screen",
        |world| tiles_the_home_holds(world, restarted) == shown,
    );

    let mut arrangement = one_desktop(vec![session("a1", "working")]);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: arrangement.profiles.as_mut().expect("profiles").remove(0),
        desktops: arrangement.desktops.expect("desktops"),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle_until("the home holds no report once the tile closed", |world| {
        tiles_the_home_holds(world, restarted).is_empty()
    });
}

#[test]
fn a_module_whose_next_version_renames_a_screen_is_not_shown_by_the_tile_that_held_it() {
    let mut world = in_a_tile_beside_an_agent(the_chats_module());
    world.settle_until("the home hears the tile shows its screen", |world| {
        tiles_the_home_holds(world, 0) == BTreeSet::from(["module-tile".to_owned()])
    });
    let mut renamed = the_chats_module();
    renamed.version += 1;
    renamed.screens[0].name = "talks".into();
    world.daemon.emit(renamed);
    world.settle_until("the home holds no report for the tile", |world| {
        tiles_the_home_holds(world, 0).is_empty()
    });
}

/// Puts the module's tile in a window of its own, or back on its desktop.
fn move_the_tile(world: &mut World, out: bool) -> attn_protocol::InitialStateMessage {
    let mut arrangement = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
    (arrangement.settings.as_mut().expect("settings")).remove("sidebar.screen");
    let desktop = (arrangement.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let mut tile = json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": json!({"module": "chats", "screen": "chats"}).to_string()});
    if out {
        tile["window"] = json!({"x": 10.0, "y": 20.0, "width": 500.0, "height": 400.0});
    }
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "p0".into();
    arrangement
        .desktops
        .as_mut()
        .expect("desktops")
        .insert(0, super::queue::home_desktop());
    let on_home = world.automate("state", json!({"of": "window"})).unwrap()["view"] == "Home";
    if on_home {
        arrangement.profiles.as_mut().expect("profiles")[0].current_desktop_id = "work/home".into();
    }
    let profile_saved = arrangement.profiles.clone().expect("profiles").remove(0);
    let desktops_saved = arrangement.desktops.clone().expect("desktops");
    super::queue::answer_desktop_switches(
        &world.daemon,
        profile_saved.clone(),
        desktops_saved.clone(),
    );
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile_saved,
        desktops: desktops_saved,
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    arrangement
}

#[test]
fn the_home_holds_a_module_tile_as_shown_while_any_window_of_the_app_shows_it() {
    let mut world = in_a_tile_beside_an_agent(the_chats_module());
    let shown = BTreeSet::from(["module-tile".to_owned()]);
    world.settle_until("the home hears the tile shows its screen", |world| {
        tiles_the_home_holds(world, 0) == shown
    });

    let popped = move_the_tile(&mut world, true);
    assert_eq!(tiles_the_home_holds(&world, 0), shown, "popped out");
    let window = world.tile_windows().remove(0).key;
    world.cover_tile_window(&window, true);
    assert!(
        tiles_the_home_holds(&world, 0).is_empty(),
        "its window covered"
    );
    world.cover_tile_window(&window, false);
    assert_eq!(
        tiles_the_home_holds(&world, 0),
        shown,
        "its window uncovered"
    );

    let restarted = world.daemon.sent().len();
    world.daemon.answer_hello_with(popped);
    world.reconnect();
    world.daemon.emit(every_module(vec![the_chats_module()]));
    world.settle();
    assert_eq!(
        tiles_the_home_holds(&world, restarted),
        shown,
        "popped out as the home restarted"
    );

    move_the_tile(&mut world, false);
    assert_eq!(
        tiles_the_home_holds(&world, restarted),
        shown,
        "brought back"
    );
    move_the_tile(&mut world, true);
    press(&mut world, Action::SessionGoToDashboard);
    world.settle();
    assert_eq!(
        tiles_the_home_holds(&world, restarted),
        shown,
        "popped out while the main window shows Home"
    );
    move_the_tile(&mut world, false);
    assert!(
        tiles_the_home_holds(&world, restarted).is_empty(),
        "brought back to a desktop the main window does not show"
    );
}

/// Chats, each with its own reply field: Enter in the chats hands the keyboard to the chat's
/// field, and Up or Down in a field moves to another chat and hands the keyboard back to the chats.
const CHATS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local chat = 1
local mode = "browsing"
return {
	render = function()
		return ui.keys({ key = "chats", keys = { { "Enter", "reply" }, { "Up", "previous chat" }, { "Down", "next chat" } }, onKey = function(e)
			if e.name == "Enter" then
				attn.focus(`reply.{chat}`)
			elseif e.name == "Up" then
				chat = math.max(1, chat - 1)
			else
				chat += 1
			end
		end }, {
			ui.col({ grow = 1, minH = 0 }, {
				ui.text(`chat {chat}, {mode}`, { key = "chats.said" }),
				ui.field({ key = `reply.{chat}`, label = "Reply", keys = { { "Up", "previous chat" }, { "Down", "next chat" } },
					onKey = function(e)
						chat = if e.name == "Up" then math.max(1, chat - 1) else chat + 1
						attn.focus("chats")
					end,
					onFocus = function(e)
						mode = if e.focused then "replying" else "browsing"
					end }),
			}),
		})
	end,
}
"#;

fn the_chats_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "chats".into(),
        title: "Chats".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("chats.luau".to_owned(), CHATS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "chats".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("chats.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

#[test]
fn a_field_that_lost_the_keyboard_as_it_left_the_screen_does_not_take_it_back_when_drawn_again() {
    let mut world = in_a_tile_beside_an_agent(the_chats_module());
    world.settle_until("the chats screen draws in its tile", |world| {
        says(world, "chats.said").is_some()
    });
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world.gesture(|app| app.press("enter"));
    world.settle_until("Enter hands chat 1's reply the keyboard", |world| {
        says(world, "chats.said").as_deref() == Some("chat 1, replying")
    });

    world.gesture(|app| app.press("down"));
    world.settle();
    assert_eq!(
        says(&world, "chats.said").as_deref(),
        Some("chat 2, browsing")
    );
    world.gesture(|app| app.press("up"));
    world.settle();
    assert_eq!(
        says(&world, "chats.said").as_deref(),
        Some("chat 1, browsing"),
        "chat 1's reply, drawn again, leaves the keyboard with the chats"
    );
}

/// A screen that draws a value its render reads before a list whose rows read another value, and
/// one its render reads after that list, and counts its draws.
const WATCH: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local draws = 0
local items = store.list("items", {
	order = function(item, read)
		return { "all", item.name }
	end,
	row = function(item, read, at)
		return ui.text(`{item.name} {read.value("status", "other") or ""}`, { key = "KEY.item." .. at.key, h = 20 })
	end,
})
return {
	render = function()
		draws += 1
		local said = store.read.value("status", "said") or "nothing"
		local list = ui.list({ key = "KEY.items", from = items, scrollY = false })
		local mac = store.read.value("mac")
		local cpu = if mac then mac.cpu else "?"
		return ui.col({ gap = 4 }, {
			ui.text(`KEY {said} cpu {cpu}`, { key = "KEY.said" }),
			ui.text(`{draws}`, { key = "KEY.draws" }),
			list,
		})
	end,
}
"#;

fn the_watch_module() -> ModuleSourceEvent {
    let screen = |name: &str, place: &str, at: Option<&str>| ModuleScreen {
        opens: None,
        title: None,
        name: name.into(),
        place: attn_protocol::ModulePlace::from_wire(place),
        script: Some(format!("{name}.luau")),
        surface: None,
        at: at.map(attn_protocol::ModuleAt::from_wire),
        ..ModuleScreen::default()
    };
    ModuleSourceEvent {
        module: "watch".into(),
        title: "Watch".into(),
        profile_id: ProfileID::new("work"),
        files: ["panel", "top"]
            .into_iter()
            .map(|name| (format!("{name}.luau"), WATCH.replace("KEY", name)))
            .collect(),
        screens: vec![
            screen("panel", "tile", None),
            screen("top", "title-bar", Some("end")),
        ],
        ..ModuleSourceEvent::new()
    }
}

fn watch_data(path: &[&str], value: serde_json::Value) -> ModuleDataChangedEvent {
    ModuleDataChangedEvent {
        module: "watch".into(),
        profile_id: ProfileID::new("work"),
        changes: vec![ModuleDataChange {
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            value: Some(value),
        }],
        ..ModuleDataChangedEvent::new()
    }
}

fn draws(world: &World, screen: &str) -> u64 {
    says(world, &format!("{screen}.draws"))
        .and_then(|n| n.parse().ok())
        .unwrap_or_default()
}

#[test]
fn a_module_screen_draws_again_for_a_change_to_a_value_its_render_read_and_not_for_one_it_did_not()
{
    let mut world = in_a_tile_beside_an_agent(the_watch_module());
    world.daemon.emit(watch_data(
        &["status"],
        serde_json::json!({"said": "one", "other": "a"}),
    ));
    world
        .daemon
        .emit(watch_data(&["mac"], serde_json::json!({"cpu": 10})));
    world.settle_until("both screens draw the first values", |world| {
        ["panel", "top"].iter().all(|screen| {
            says(world, &format!("{screen}.said")) == Some(format!("{screen} one cpu 10"))
        })
    });
    world.advance(std::time::Duration::from_secs(1));
    world.settle();
    let before = (draws(&world, "panel"), draws(&world, "top"));

    world
        .daemon
        .emit(watch_data(&["status", "other"], serde_json::json!("b")));
    world.advance(std::time::Duration::from_secs(1));
    world.settle();
    assert_eq!(
        (draws(&world, "panel"), draws(&world, "top")),
        before,
        "a change to a value neither render read draws neither screen again"
    );

    world
        .daemon
        .emit(watch_data(&["status", "said"], serde_json::json!("two")));
    world.settle_until(
        "a change to the value render read before its list shows with no input",
        |world| {
            ["panel", "top"].iter().all(|screen| {
                says(world, &format!("{screen}.said")) == Some(format!("{screen} two cpu 10"))
            })
        },
    );

    world
        .daemon
        .emit(watch_data(&["mac", "cpu"], serde_json::json!(55)));
    world.settle_until(
        "a change under the value render read after its list shows with no input",
        |world| {
            ["panel", "top"].iter().all(|screen| {
                says(world, &format!("{screen}.said")) == Some(format!("{screen} two cpu 55"))
            })
        },
    );

    world.daemon.emit(watch_data(
        &["status"],
        serde_json::json!({"said": "three"}),
    ));
    world.settle_until(
        "a change above a value render read shows with no input",
        |world| {
            ["panel", "top"].iter().all(|screen| {
                says(world, &format!("{screen}.said")) == Some(format!("{screen} three cpu 55"))
            })
        },
    );
}

const RUNS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "not run"
return {
	render = function()
		return ui.row({ gap = 4 }, {
			ui.button({ key = "runs.send", label = "Send", onPress = function()
				local result = attn.run("send", { text = "hello" })
				said = `{result.outcome} {result.run or "no run"}`
			end }),
			ui.text(said, { key = "runs.said" }),
		})
	end,
}
"#;

fn the_runs_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "runs".into(),
        title: "Runs".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("runs.luau".to_owned(), RUNS.to_owned())]),
        screens: vec![ModuleScreen {
            opens: None,
            title: None,
            name: "runs".into(),
            place: attn_protocol::ModulePlace::TitleBar,
            script: Some("runs.luau".into()),
            surface: None,
            at: Some(attn_protocol::ModuleAt::End),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

#[test]
fn a_module_command_s_outcome_names_its_run_whether_the_home_answered_or_the_connection_dropped() {
    let mut world = World::start(
        Daemon::scripted().state(with_notes_sidebar(one_desktop(vec![session(
            "a1", "working",
        )]))),
    );
    world.daemon.emit(the_runs_module());
    world.daemon.on("run_module_command", |request| {
        message(RunModuleCommandResultEvent {
            success: true,
            result: Some(ModuleCommandRunResult {
                command: request["command"].as_str().unwrap_or_default().into(),
                module: request["module"].as_str().unwrap_or_default().into(),
                outcome: attn_protocol::ModuleCommandOutcome::Ok,
                run_id: request["run_id"].as_str().unwrap_or_default().into(),
                ..ModuleCommandRunResult::default()
            }),
            ..RunModuleCommandResultEvent::default()
        })
    });
    world.settle_until("the title bar shows the Send button", |world| {
        world.screen().find(Target::key("runs.send")).is_some()
    });

    world.gesture(|app| app.click(Target::key("runs.send")));
    world.settle_until("the answered run reaches the screen", |world| {
        says(world, "runs.said").is_some_and(|said| said.starts_with("ok "))
    });
    let first = world.daemon.sent_of("run_module_command")[0]["run_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        says(&world, "runs.said"),
        Some(format!("ok {first}")),
        "the outcome names the run the home ran"
    );

    world.daemon.on("run_module_command", |_| Vec::new());
    world.gesture(|app| app.click(Target::key("runs.send")));
    world.settle_until("the home hears the second run", |world| {
        world.daemon.sent_of("run_module_command").len() == 2
    });
    world.daemon.disconnect();
    world.settle_until(
        "the run the dropped connection never answered reaches the screen",
        |world| says(world, "runs.said").is_some_and(|said| said.starts_with("unknown ")),
    );
    let second = world.daemon.sent_of("run_module_command")[1]["run_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_ne!(first, second, "each run has its own id");
    assert_eq!(
        says(&world, "runs.said"),
        Some(format!("unknown {second}")),
        "an unanswered run still names its run"
    );
}

const PROGRAMS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local programs = store.of("attn").list("programs", {
	order = function(p, read)
		return { "all", p.module, p.program }
	end,
	row = function(p, read, at)
		return ui.text(`{p.module}/{p.program} {p.state}`, { key = "programs." .. at.key, h = 20 })
	end,
})
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, { ui.list({ key = "programs.list", from = programs }) })
	end,
}
"#;

fn the_programs_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "watch".into(),
        title: "Watch".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("panel.luau".to_owned(), PROGRAMS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "panel".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("panel.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn programs_of(profile: &str, module: &str, states: &[(&str, &str)]) -> ModuleProgramsEvent {
    ModuleProgramsEvent {
        module: module.into(),
        profile_id: ProfileID::new(profile),
        programs: (states.iter())
            .map(|(program, state)| ModuleScreenProgram {
                program: (*program).into(),
                state: attn_protocol::ModuleProgramStatus::from_wire(*state),
            })
            .collect(),
        ..ModuleProgramsEvent::new()
    }
}

fn programs_shown(world: &World) -> Vec<String> {
    ["other/sync", "watch/actions", "watch/feed"]
        .map(|row| format!("programs.list/{row}"))
        .iter()
        .filter_map(|key| says(world, key))
        .collect()
}

#[test]
fn a_module_screen_reads_each_program_s_state_as_the_home_sends_it_until_its_module_goes() {
    let mut world = in_a_tile_beside_an_agent(the_programs_module());
    world.daemon.emit(titled_module("other", "Other", &[]));
    world.daemon.emit(programs_of(
        "work",
        "watch",
        &[("feed", "stopped"), ("actions", "started")],
    ));
    world
        .daemon
        .emit(programs_of("work", "other", &[("sync", "started")]));
    world.settle_until("the screen lists every program's state", |world| {
        programs_shown(world)
            == [
                "other/sync started",
                "watch/actions started",
                "watch/feed stopped",
            ]
    });

    world.daemon.emit(programs_of(
        "work",
        "watch",
        &[("feed", "crashed"), ("actions", "started")],
    ));
    world.daemon.emit(programs_of(
        "home",
        "watch",
        &[("feed", "started"), ("actions", "started")],
    ));
    world.settle_until(
        "a crash shows, and another profile's states do not",
        |world| {
            programs_shown(world)
                == [
                    "other/sync started",
                    "watch/actions started",
                    "watch/feed crashed",
                ]
        },
    );

    world.daemon.emit(ModuleRemovedEvent {
        module: "other".into(),
        profile_id: ProfileID::new("work"),
        ..ModuleRemovedEvent::new()
    });
    world.settle_until("a removed module's programs leave the list", |world| {
        programs_shown(world) == ["watch/actions started", "watch/feed crashed"]
    });

    world.reconnect();
    let mut sent = every_module(vec![the_programs_module()]);
    sent.modules[0].programs = programs_of("work", "watch", &[("feed", "started")]).programs;
    world.daemon.emit(sent);
    world.settle_until(
        "after a reconnect the states are those sent with the modules",
        |world| programs_shown(world) == ["watch/feed started"],
    );
}

const STILL: &str = r#"
local ui = require("@rune/ui")
return { render = function() return ui.text("still", {}) end }
"#;

fn titled_module(module: &str, title: &str, screens: &[(&str, Option<&str>)]) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: module.into(),
        title: title.into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("still.luau".to_owned(), STILL.to_owned())]),
        screens: (screens.iter())
            .map(|(name, title)| ModuleScreen {
                name: (*name).into(),
                title: title.map(str::to_owned),
                place: attn_protocol::ModulePlace::Tile,
                script: Some("still.luau".into()),
                surface: None,
                ..ModuleScreen::default()
            })
            .collect(),
        ..ModuleSourceEvent::new()
    }
}

fn offered(world: &mut World) -> Vec<String> {
    world
        .daemon
        .on("get_command_usage", |r| super::palette::history(r, vec![]));
    world.gesture(|app| app.key(super::sidebar::chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("module tile"));
    let titles = super::palette::titles(world);
    world.gesture(|app| app.press("escape"));
    titles
}

#[test]
fn a_module_screens_tile_and_palette_command_carry_the_modules_title() {
    let glance = titled_module(
        "glance",
        "Glance",
        &[("inbox", Some("Inbox")), ("unread-list", None)],
    );
    let mut world = in_a_tile_beside_an_agent(glance);
    world
        .daemon
        .emit(titled_module("pad", "Scratch pad", &[("pad", None)]));
    world.settle_until(
        "the tile carries the module's and the screen's titles",
        |world| world.screen().to_string().contains("Glance: Inbox"),
    );
    let mut reader = titled_module("reader", "Reader", &[("page", None)]);
    reader.screens[0].opens = Some(vec!["epub".into()]);
    world.daemon.emit(reader);
    world.settle();
    let titles = offered(&mut world);
    assert!(
        !titles.iter().any(|title| title.contains("Reader")),
        "the palette offers a screen that shows nothing without a file: {titles:?}"
    );
    for want in [
        "Open Glance: Inbox",
        "Open Glance: Unread list",
        "Open Scratch pad",
    ] {
        assert!(
            titles.iter().any(|t| t == want),
            "the palette offers {want:?}: {titles:?}"
        );
    }
}

/// A module's screen `stage/screen` in the tile `m` of the profile `work`, beside an agent's.
pub(super) fn stage_tile() -> serde_json::Value {
    json!({"type": "tile", "tile_id": "m", "tile_kind": "module",
        "tile_params": json!({"module": "stage", "screen": "screen"}).to_string()})
}

/// The window on a desktop of the profile `work` that holds [`stage_tile`], drawn by `source`.
pub(super) fn in_a_profile(source: ModuleSourceEvent) -> World {
    let settings = BTreeMap::new();
    let mut world = super::markdown::start_with_state(
        row([pane("a"), stage_tile()]),
        InitialStateMessage {
            settings: Some(settings),
            ..InitialStateMessage::new()
        },
    );
    world.daemon.emit(source);
    world.settle();
    world
}

/// The daemon shows `desktop` of `profile` in the window.
pub(super) fn arrange(world: &mut World, profile: &str, desktop: Desktop) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new(profile),
            name: profile.into(),
            current_desktop_id: desktop.id.clone(),
            ..Profile::default()
        },
        desktops: vec![desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// The window shows another profile and then `work` again, whose home sends `source` again.
pub(super) fn to_another_profile_and_back(world: &mut World, source: ModuleSourceEvent) {
    let other = Desktop {
        id: "other/desktop_1".into(),
        profile_id: ProfileID::new("other"),
        ..super::markdown::desktop(serde_json::Value::Null, 1)
    };
    arrange(world, "other", other);
    let back = super::markdown::desktop(row([pane("a"), stage_tile()]), 2);
    arrange(world, "work", back);
    world.daemon.emit(source);
    world.settle();
}

const PRESSED: &str = r#"
local ui = require("@rune/ui")
local pressed = 0
return {
	render = function()
		return ui.col({}, {
			ui.text(`{pressed} presses`, { key = "stage.pressed" }),
			ui.button({ key = "stage.add", label = "Add", onPress = function() pressed += 1 end }),
		})
	end,
}
"#;

#[test]
fn a_module_tile_shown_again_after_a_profile_switch_hears_the_persons_press() {
    let source = || super::module_escape::module("stage", PRESSED);
    let mut world = in_a_profile(source());
    to_another_profile_and_back(&mut world, source());
    world.gesture(|app| app.click(Target::key("stage.add")));
    assert_eq!(says(&world, "stage.pressed").as_deref(), Some("1 presses"));
}
