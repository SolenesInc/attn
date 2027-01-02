//! Dialogs: the module that draws them, the copy the app carries for when it cannot, and the
//! modules and attn's own code that ask in one.

use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    InitialStateMessage, ModulePlace, ModuleScreen, ModuleSourceEvent, Profile, ProfileID,
    SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Answer, Daemon, Target, World};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::desktop_close::{desktop, session};
use super::keys::press;

const SHIPPED: &str = include_str!("../../../../../internal/modules/builtin/dialogs/dialog.luau");

/// A screen with a button for each call to `attn.confirm` and `attn.dialog`, and what each gave.
const ASKER: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = {}
local function button(label, ask)
	return ui.button({ key = label, label = label, onPress = function()
		local ok, answer = pcall(ask)
		table.insert(said, `{label}={if ok then tostring(answer) else "error " .. tostring(answer)}`)
	end })
end
return {
	render = function()
		return ui.col({ key = "root" }, {
			button("Delete", function()
				return attn.confirm({ title = "Delete board?", text = "Its pages go too.", yes = "Delete", danger = true })
			end),
			button("Both", function()
				task.spawn(function()
					table.insert(said, `first={attn.confirm({ title = "First?" })}`)
				end)
				return attn.confirm({ title = "Second?" })
			end),
			button("Extra", function()
				local answer = attn.dialog({ title = "Save changes?", yes = "Save", buttons = { { key = "drop", label = "Discard", look = "danger" } } })
				return if answer then answer.button else "nil"
			end),
			button("Typo", function() return attn.confirm({ title = "Go?", yess = "Go" }) end),
			button("Untitled", function() return attn.confirm({ yes = "Go" }) end),
			button("Forge", function()
				task.spawn(function() attn.confirm({ title = "Forged?" }) end)
				local answered = attn.run("dialog.answer", { button = "yes" })
				local cancelled = attn.run("dialog.cancel")
				return `{answered.outcome} {answered.reason} / {cancelled.outcome}`
			end),
			ui.text(table.concat(said, "; "), { key = "said" }),
		})
	end,
}
"#;

const LOUD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local dialog = attn.subject()
		return ui.col({ key = "loud", w = 300, fill = "panel" }, {
			ui.text("LOUD " .. dialog.title),
			ui.button({ key = "go", label = dialog.yes, onPress = function() attn.run("dialog.answer", { button = "yes" }) end }),
		})
	end,
}
"#;

fn module(
    name: &str,
    place: ModulePlace,
    screen: &str,
    version: i64,
    text: &str,
) -> ModuleSourceEvent {
    let file = format!("{screen}.luau");
    ModuleSourceEvent {
        module: name.into(),
        title: name.into(),
        profile_id: ProfileID::new("work"),
        version,
        files: BTreeMap::from([(file.clone(), text.to_owned())]),
        screens: vec![ModuleScreen {
            name: screen.into(),
            place,
            script: Some(file),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn dialogs(version: i64, text: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        built_in: Some(true),
        ..module("dialogs", ModulePlace::Dialog, "dialog", version, text)
    }
}

fn profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn asker_tile() -> Value {
    let params = json!({ "module": "asker", "screen": "main" }).to_string();
    json!({ "type": "tile", "tile_id": "asker", "tile_kind": "module", "tile_params": params })
}

/// A window on an agent and the screen [`ASKER`], with the module `dialogs` as `text`.
fn started(text: &str) -> World {
    let tree = row([pane("p-agent"), asker_tile()]);
    let mut work = desktop("work", 1, "Work", Some(tree), &["agent"]);
    work.active_pane_id = "asker".into();
    let state = InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile("work")]),
        desktops: Some(vec![work, desktop("other", 2, "", None, &[])]),
        sessions: Some(vec![session("agent", "claude")]),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(Daemon::scripted().state(state), (1400.0, 900.0));
    world.open_desktop();
    world.daemon.emit(dialogs(0, text));
    (world.daemon).emit(module("asker", ModulePlace::Tile, "main", 1, ASKER));
    world.settle();
    world
}

fn click(world: &mut World, button: &str) {
    world.gesture(|app| app.click(Target::role("button").name(button)));
    world.settle();
}

fn tap(world: &mut World, key: Key) {
    let mods = Mods::default();
    world.gesture(|app| app.key(KeyEvent { key, mods }));
    world.settle();
}

fn space() -> Key {
    Key::Text(" ".into())
}

fn asked(world: &World) -> Option<String> {
    (world.screen().find(Target::role("dialog")))?.name
}

fn words(world: &World) -> String {
    super::drawn_words(world, "dialog").unwrap_or_default()
}

fn said(world: &World) -> String {
    super::drawn_words(world, "tile.asker:said").unwrap_or_default()
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|node| node.name)
}

fn pick(world: &mut World, screen: &str) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([("dialog.screen".into(), screen.into())])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

fn problems(world: &World) -> Vec<(String, String)> {
    (world.daemon.sent_of("module_screen_report").iter())
        .filter_map(|report| {
            Some((
                report["module"].as_str()?.to_owned(),
                report["problem"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

#[test]
fn a_module_hears_yes_no_escape_and_a_press_outside_and_gets_the_keyboard_back() {
    let mut world = started(SHIPPED);
    click(&mut world, "Delete");
    let dialog = world.screen().get(Target::role("dialog"));
    assert_eq!(dialog.name.as_deref(), Some("Delete board?"));
    assert_eq!(dialog.description.as_deref(), Some("Its pages go too."));
    assert_eq!(focused(&world).as_deref(), Some("Cancel"));

    press(&mut world, &Action::UiActionMenu);
    tap(&mut world, Key::Enter);
    assert_eq!(asked(&world).as_deref(), Some("Delete board?"));

    tap(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("Delete"));
    tap(&mut world, Key::Tab);
    assert_eq!(
        focused(&world).as_deref(),
        Some("Cancel"),
        "the focus stays inside"
    );
    tap(&mut world, space());
    assert_eq!(asked(&world), None);
    assert_eq!(said(&world), "Delete=false");
    assert_eq!(
        world
            .screen()
            .focused()
            .and_then(|node| node.key)
            .as_deref(),
        Some("tile.asker:Delete"),
    );

    click(&mut world, "Delete");
    tap(&mut world, Key::Escape);
    assert_eq!(asked(&world), None);
    click(&mut world, "Delete");
    world.gesture(|app| app.click_at((40.0, 860.0)));
    world.settle();
    assert_eq!(asked(&world), None);
    click(&mut world, "Delete");
    tap(&mut world, Key::Tab);
    tap(&mut world, space());
    assert_eq!(asked(&world), None);
    assert_eq!(
        said(&world),
        "Delete=false; Delete=false; Delete=false; Delete=true"
    );

    click(&mut world, "Extra");
    click(&mut world, "Discard");
    click(&mut world, "Extra");
    click(&mut world, "Cancel");
    let said = said(&world);
    assert!(said.ends_with("Extra=drop; Extra=nil"), "{said}");
}

#[test]
fn a_dialog_stays_inside_a_narrow_or_low_window_with_its_buttons_in_view() {
    let long = ASKER.replace("Its pages go too.", &"Its pages go too. ".repeat(200));
    let wide = LOUD.replace("w = 300", "w = 900");
    for (screen, yes, asker, size) in [
        (SHIPPED, "yes", ASKER, (420.0, 600.0)),
        (SHIPPED, "yes", long.as_str(), (1400.0, 500.0)),
        (wide.as_str(), "go", ASKER, (420.0, 600.0)),
    ] {
        let mut world = started(screen);
        (world.daemon).emit(module("asker", ModulePlace::Tile, "main", 2, asker));
        world.settle();
        click(&mut world, "Delete");
        world.resize(size);
        world.settle();
        for part in [
            Target::role("dialog"),
            Target::key(format!("tile.dialog:{yes}")),
        ] {
            let [x, y, w, h] = world.screen().bounds(part).unwrap();
            assert!(
                x >= 0.0 && y >= 0.0 && x + w <= size.0 && y + h <= size.1,
                "{size:?}: {:?}",
                [x, y, w, h]
            );
        }
    }
}

#[test]
fn a_second_dialog_waits_and_a_reload_or_a_closed_tile_cancels_what_the_screen_asked() {
    let mut world = started(SHIPPED);
    click(&mut world, "Both");
    assert_eq!(asked(&world).as_deref(), Some("First?"));
    tap(&mut world, Key::Tab);
    tap(&mut world, space());
    assert_eq!(asked(&world).as_deref(), Some("Second?"));
    assert_eq!(
        focused(&world).as_deref(),
        Some("Cancel"),
        "a second Space cannot say yes to the next question"
    );
    tap(&mut world, space());
    assert_eq!(asked(&world), None);
    assert_eq!(said(&world), "first=true; Both=false");

    click(&mut world, "Both");
    let edited = ASKER.replace("Delete board?", "Delete it?");
    (world.daemon).emit(module("asker", ModulePlace::Tile, "main", 2, &edited));
    world.settle();
    assert_eq!(
        asked(&world),
        None,
        "both dialogs go with the script that asked"
    );

    click(&mut world, "Delete");
    assert_eq!(asked(&world).as_deref(), Some("Delete it?"));
    world.daemon.emit(attn_protocol::ModuleRemovedEvent {
        module: "asker".into(),
        profile_id: ProfileID::new("work"),
        ..attn_protocol::ModuleRemovedEvent::new()
    });
    world.settle();
    assert_eq!(asked(&world), None, "the dialog goes with its module");
}

#[test]
fn a_wrong_option_raises_an_error_that_names_it_and_only_the_drawing_screen_answers() {
    let mut world = started(SHIPPED);
    for (button, names) in [("Typo", "yess"), ("Untitled", "title")] {
        click(&mut world, button);
        assert_eq!(asked(&world), None, "{button}");
        let said = said(&world);
        let error = said.rsplit("; ").next().unwrap_or_default();
        assert!(
            error.contains("error") && error.contains("attn.confirm") && error.contains(names),
            "{button}: {error}"
        );
    }
    click(&mut world, "Forge");
    assert_eq!(
        asked(&world).as_deref(),
        Some("Forged?"),
        "it cannot answer itself"
    );
    let said = said(&world);
    assert!(
        said.contains("Forge=refused only the screen that draws"),
        "{said}"
    );
    assert!(said.contains("/ refused"), "{said}");
}

#[test]
fn a_dialog_screen_that_cannot_draw_leaves_each_dialog_to_the_shipped_copy_and_reports_why() {
    let broken = [
        ("does not parse", "return {", ""),
        ("fails to start", "error(\"no start\")", "no start"),
        (
            "raises",
            "return { render = function() error(\"no render\") end }",
            "no render",
        ),
        (
            "loops",
            "return { render = function() while true do end end }",
            "limit",
        ),
        (
            "returns nil",
            "return { render = function() return nil end }",
            "drew nothing",
        ),
        (
            "draws an empty part",
            "local ui = require(\"@rune/ui\") return { render = function() return ui.col({}, {}) end }",
            "drew nothing",
        ),
    ];
    for (case, (how, text, why)) in broken.into_iter().enumerate() {
        let mut world = started(text);
        let deletes = case % 2 == 0;
        for (open, title, yes, answers) in [
            ("Delete", "Delete board?", "Delete", deletes),
            ("Close Work", "Close Work?", "Close desktop", !deletes),
        ] {
            click(&mut world, open);
            assert_eq!(asked(&world).as_deref(), Some(title), "{how}");
            assert!(words(&world).contains(yes), "{how}: {}", words(&world));
            assert_eq!(focused(&world).as_deref(), Some("Cancel"), "{how}");
            if answers {
                tap(&mut world, Key::Tab);
            }
            tap(&mut world, space());
            assert_eq!(asked(&world), None, "{how}");
        }
        assert_eq!(said(&world), format!("Delete={deletes}"), "{how}");
        let closed = world.daemon.sent_of("desktop_close").len();
        assert_eq!(closed, usize::from(!deletes), "{how}");
        let problems = problems(&world);
        assert!(
            problems
                .iter()
                .any(|(module, said)| module == "dialogs" && said.contains(why)),
            "{how}: {problems:?}"
        );
        let reports = world.daemon.sent_of("module_screen_report");
        let runs = (reports.iter())
            .filter(|report| report["module"] == "dialogs")
            .fold(BTreeMap::new(), |mut runs, report| {
                runs.insert(report["tile_id"].to_string(), report["runs"] == true);
                runs
            });
        let still = runs.values().filter(|runs| **runs).count();
        assert_eq!(still, 1, "{how}: the home goes on saying why, once");
        assert!(reports.iter().all(|report| report["module"] != ""), "{how}");
    }
}

#[test]
fn a_screen_whose_button_raises_hands_the_open_dialog_to_the_shipped_copy() {
    let faulty = SHIPPED.replace(
        "attn.run(\"dialog.answer\"",
        "error(\"no answer\") attn.run(\"dialog.answer\"",
    );
    let mut world = started(&faulty);
    click(&mut world, "Delete");
    tap(&mut world, Key::Tab);
    tap(&mut world, space());
    assert_eq!(asked(&world).as_deref(), Some("Delete board?"));
    assert!(said(&world).is_empty());
    world.gesture(|app| app.click(Target::key("tile.dialog:yes")));
    world.settle();
    assert_eq!(said(&world), "Delete=true");
}

#[test]
fn an_edit_or_another_modules_screen_draws_every_dialog_until_the_pick_is_taken_back() {
    let mut world = started(SHIPPED);
    let each = |world: &mut World, wanted: &str| {
        for open in ["Delete", "Close Work"] {
            click(world, open);
            assert!(words(world).contains(wanted), "{open}: {}", words(world));
            tap(world, Key::Escape);
            assert_eq!(asked(world), None);
        }
    };
    each(&mut world, "Cancel");
    let edited = SHIPPED.replace("ui.button(dialog.no,", "ui.button(\"Never mind\",");
    world.daemon.emit(dialogs(1, &edited));
    world.settle();
    each(&mut world, "Never mind");

    world
        .daemon
        .emit(module("loud", ModulePlace::Dialog, "big", 1, LOUD));
    pick(&mut world, "loud/big");
    each(&mut world, "LOUD");
    pick(&mut world, "gone/screen");
    each(&mut world, "Never mind");
    pick(&mut world, "");
    each(&mut world, "Never mind");
}

#[test]
fn a_dialog_follows_what_it_asks_about_and_closes_when_that_is_gone() {
    let mut world = started(SHIPPED);
    click(&mut world, "Close Work");
    let tree = row([pane("p-agent"), asker_tile()]);
    let mut named = desktop("work", 1, "Shop", Some(tree), &["agent"]);
    named.revision = 2;
    world
        .daemon
        .emit(attn_protocol::ProfileArrangementChangedMessage {
            profile: profile("work"),
            desktops: vec![named, desktop("other", 2, "", None, &[])],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    world.settle();
    assert_eq!(asked(&world).as_deref(), Some("Close Shop?"));
    assert!(words(&world).contains("Close Shop?"), "{}", words(&world));
    world
        .daemon
        .emit(attn_protocol::ProfileArrangementChangedMessage {
            profile: profile("other"),
            desktops: vec![desktop("other", 2, "", None, &[])],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    world.settle();
    assert_eq!(asked(&world), None);
    assert!(world.daemon.sent_of("desktop_close").is_empty());
}

#[test]
fn nothing_repaints_while_a_dialog_stands_open() {
    let mut world = started(SHIPPED);
    click(&mut world, "Delete");
    assert!(world.comes_to_rest());
    assert!(world.runtime_is_at_rest());
    assert_eq!(asked(&world).as_deref(), Some("Delete board?"));
}

/// The palette's commands about dialogs.
fn offered(world: &mut World) -> Vec<String> {
    (world.daemon).on("get_command_usage", |r| super::palette::history(r, vec![]));
    press(world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("dialogs"));
    let mut titles = super::palette::titles(world);
    titles.retain(|title| title.starts_with("Show ") && title.contains("dialogs"));
    world.gesture(|app| app.press("escape"));
    titles
}

#[test]
fn the_palette_picks_the_screen_that_draws_dialogs_and_takes_it_back() {
    let mut world = started(SHIPPED);
    let loud = module("loud", ModulePlace::Dialog, "big", 1, LOUD);
    world.daemon.emit(loud);
    world.settle();
    assert_eq!(offered(&mut world), ["Show dialogs with loud: Big"]);
    press(&mut world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("Show dialogs with loud"));
    world.gesture(|app| app.press("enter"));
    let sent = world.daemon.sent_of("set_setting").pop().unwrap();
    assert_eq!(
        (&sent["key"], &sent["value"]),
        (&"dialog.screen".into(), &"loud/big".into())
    );
    pick(&mut world, "loud/big");
    assert!(offered(&mut world).contains(&"Show attn's own dialogs".to_owned()));
}

/// A screen with a button for each of `asks`, pairs of a label and a call, and what each gave.
fn asking(asks: &[(&str, &str)]) -> String {
    let buttons: String = (asks.iter())
        .map(|(label, call)| {
            let shown = format!("local given = {call}; return if type(given) == \"table\" and given.reason then given.reason else given");
            format!("button({label:?}, function() {shown} end),\n")
        })
        .collect();
    let (before, rest) = ASKER.split_once("button(\"Delete\"").unwrap();
    let (_, after) = rest.split_once("ui.text(table.concat").unwrap();
    format!("{before}{buttons}ui.text(table.concat{after}")
}

fn asked_by(asks: &[(&str, &str)]) -> World {
    let mut world = started(SHIPPED);
    let asker = module("asker", ModulePlace::Tile, "main", 2, &asking(asks));
    world.daemon.emit(asker);
    world.settle();
    world
}

fn retype(world: &mut World, text: &str) {
    world.gesture(|app| {
        app.press("mod+a");
        app.press("backspace");
        app.type_text(text);
    });
    world.settle();
}

fn field(world: &World) -> Option<String> {
    (world.screen().find(Target::role("text-input")))?.value
}

fn refused(world: &World) -> Option<String> {
    (world.screen().find(Target::role("alert")))?.name
}

fn last_said(world: &World) -> String {
    let said = said(world);
    said.rsplit("; ").next().unwrap_or_default().to_owned()
}

#[test]
fn a_prompt_gives_the_value_of_its_type_and_says_under_the_field_why_it_refused_another() {
    const WHOLE: &str = "Enter a whole number";
    const SIZE: &str = "Enter a size, such as 60GB";
    for (options, refusals, given, answer) in [
        ("", vec![], "soon", "soon"),
        ("", vec![], "", ""),
        (
            "required = true",
            vec![("", "Enter a value")],
            "soon",
            "soon",
        ),
        (
            "type = \"integer\", required = true, min = 1, max = 10",
            vec![
                ("", WHOLE),
                ("soon", WHOLE),
                ("1.5", WHOLE),
                ("11", "Must be between 1 and 10"),
            ],
            "7",
            "7",
        ),
        (
            "type = \"number\", min = 0.5",
            vec![("soon", "Enter a number"), ("0.25", "Must be at least 0.5")],
            "1.5",
            "1.5",
        ),
        ("type = \"number\"", vec![], "", ""),
        (
            "type = \"size\", min = \"300MB\", max = \"57GB\"",
            vec![
                ("48 parrots", SIZE),
                ("60GB", "Must be between 300 MB and 57 GB"),
            ],
            "48GB",
            "48000000000",
        ),
        ("type = \"size\", max = \"57GB\"", vec![], "", ""),
    ] {
        let call = format!("attn.prompt({{ title = \"How much?\", {options} }})");
        let mut world = asked_by(&[("Ask", &call)]);
        click(&mut world, "Ask");
        assert_eq!(focused(&world).as_deref(), Some("How much?"), "{options}");
        for (typed, reason) in refusals {
            retype(&mut world, typed);
            tap(&mut world, Key::Enter);
            assert_eq!(
                refused(&world).as_deref(),
                Some(reason),
                "{options}: {typed}"
            );
            assert_eq!(
                field(&world).as_deref(),
                Some(typed),
                "the typed text stays"
            );
            assert_eq!(focused(&world).as_deref(), Some("How much?"));
            world.gesture(|app| app.type_text("1"));
            assert_eq!(refused(&world), None, "typing clears the reason");
        }
        retype(&mut world, given);
        click(&mut world, "OK");
        assert_eq!(asked(&world), None, "{options}: {given}");
        assert_eq!(said(&world), format!("Ask={answer}"), "{options}");
    }
}

#[test]
fn a_prompt_starts_with_its_value_chosen_and_a_cancel_gives_nothing() {
    let call = r#"attn.prompt({ title = "Name", label = "New name", hint = "Shown in the list.", value = "Old", yes = "Rename" })"#;
    let mut world = asked_by(&[("Ask", call)]);
    click(&mut world, "Ask");
    assert_eq!(focused(&world).as_deref(), Some("New name"));
    assert!(
        words(&world).contains("Shown in the list."),
        "{}",
        words(&world)
    );
    world.gesture(|app| app.type_text("New"));
    assert_eq!(field(&world).as_deref(), Some("New"));
    tap(&mut world, Key::Escape);
    assert_eq!(said(&world), "Ask=nil");
    click(&mut world, "Ask");
    assert_eq!(
        field(&world).as_deref(),
        Some("Old"),
        "a dialog starts over"
    );
    click(&mut world, "Rename");
    assert_eq!(last_said(&world), "Ask=Old");
}

#[test]
fn the_askers_check_keeps_the_dialog_open_with_its_reason_until_an_answer_passes() {
    let check = |body: &str| {
        format!(
            "attn.prompt({{ title = \"How many?\", type = \"integer\", yes = \"Save\", busy = \"Saving…\", check = function(n) {body} end }})"
        )
    };
    let odd = check("if n % 2 == 1 then return \"Only even numbers\" end");
    let waits = check("task.wait(1000)");
    let raises = check("error(\"the check broke\")");
    let gives = check("return 7");
    let both = r#"(function()
        local a = attn.dialog({ title = "Range", yes = "Use", buttons = { { key = "any", label = "Any" } },
            body = { { id = "from", k = "field", p = { label = "From", type = "integer", required = true } },
                { id = "to", k = "field", p = { label = "To", type = "integer" } } },
            check = function(v) if v.to ~= "" and v.from > v.to then return "From is after To" end end })
        return if a then `{a.button} {a.values.from} {a.values.to}` else "nil"
    end)()"#;
    let mut world = asked_by(&[
        ("Odd", &odd),
        ("Waits", &waits),
        ("Raises", &raises),
        ("Gives", &gives),
        ("Both", both),
    ]);
    click(&mut world, "Odd");
    world.gesture(|app| app.type_text("three"));
    tap(&mut world, Key::Enter);
    assert_eq!(refused(&world).as_deref(), Some("Enter a whole number"));
    retype(&mut world, "3");
    tap(&mut world, Key::Enter);
    assert_eq!(refused(&world).as_deref(), Some("Only even numbers"));
    assert_eq!(field(&world).as_deref(), Some("3"));
    assert_eq!(focused(&world).as_deref(), Some("How many?"));
    retype(&mut world, "4");
    tap(&mut world, Key::Enter);
    assert_eq!((asked(&world), last_said(&world)), (None, "Odd=4".into()));

    click(&mut world, "Waits");
    world.gesture(|app| app.type_text("5"));
    tap(&mut world, Key::Enter);
    let saving = world.screen().get(Target::role("button").name("Saving…"));
    assert!(saving.is("disabled"));
    assert!(
        world
            .screen()
            .get(Target::role("text-input"))
            .is("disabled")
    );
    tap(&mut world, Key::Escape);
    assert_eq!(
        asked(&world),
        None,
        "the person can leave while a module checks"
    );

    for (button, why) in [
        ("Raises", "the check broke"),
        ("Gives", "attn.prompt: check returns"),
    ] {
        click(&mut world, button);
        click(&mut world, "Save");
        assert_eq!(asked(&world), None, "{button}");
        assert!(last_said(&world).contains(why), "{}", last_said(&world));
    }

    click(&mut world, "Both");
    assert_eq!(focused(&world).as_deref(), Some("From"));
    click(&mut world, "Use");
    assert_eq!(refused(&world).as_deref(), Some("Enter a whole number"));
    world.gesture(|app| app.type_text("9"));
    tap(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("To"));
    world.gesture(|app| app.type_text("3"));
    tap(&mut world, Key::Enter);
    assert_eq!(refused(&world).as_deref(), Some("From is after To"));
    retype(&mut world, "12");
    tap(&mut world, Key::Enter);
    assert_eq!(last_said(&world), "Both=yes 9 12");
    click(&mut world, "Both");
    click(&mut world, "Any");
    assert_eq!(
        last_said(&world),
        "Both=any  ",
        "a field that does not fit is empty for another button"
    );
}

#[test]
fn a_dialog_gives_what_every_input_holds_whichever_button_answers_and_the_next_starts_over() {
    let call = r#"(function()
        local asked = 0
        local a = attn.dialog({ title = "Post it?", yes = "Post", buttons = { { key = "later", label = "Later" } },
            body = {
                { id = "about", k = "md", p = { text = "**Two** letters" } },
                { id = "facts", k = "facts", p = { rows = { { "To", "Ada" } } } },
                { id = "parts", k = "items", p = { label = "Letters", rows = { { "First", "Two pages" }, { "Second" } } } },
                { id = "card", k = "card", c = {
                    { id = "ink", k = "choice", p = { label = "Ink", options = { "Red", "Blue" } } },
                    { id = "stamps", k = "choice", p = { label = "Stamps", options = { "A", "B", "C" }, multiple = true } },
                    { id = "seal", k = "check", p = { label = "Seal it" } },
                } },
                { id = "note", k = "field", p = { label = "Note", lines = 3 } },
                { id = "copies", k = "field", p = { label = "Copies", type = "integer" } },
            },
            check = function(v, button)
                asked += 1
                return if asked == 1 then `Not {button} yet` else nil
            end })
        local v = a.values
        return `{a.button} {v.ink} {table.concat(v.stamps, "+")} {v.seal} [{v.note}] [{v.copies}]`
    end)()"#;
    let mut world = asked_by(&[("Ask", call)]);
    for (button, copies, given) in [("Post", "2", "yes"), ("Later", "many", "later")] {
        click(&mut world, "Ask");
        assert!(words(&world).contains("Two letters"), "{}", words(&world));
        let letters = world
            .screen()
            .children(Target::role("list").name("Letters"));
        let letters: Vec<_> = letters.into_iter().filter_map(|item| item.name).collect();
        assert_eq!(letters, ["First · Two pages", "Second"]);
        for (role, name) in [
            ("radio-button", "Blue"),
            ("check-box", "A"),
            ("check-box", "C"),
            ("check-box", "Seal it"),
            ("multiline-text-input", "Note"),
        ] {
            world.gesture(|app| app.click(Target::role(role).name(name)));
        }
        world.gesture(|app| app.type_text("one"));
        tap(&mut world, Key::Enter);
        world.gesture(|app| {
            app.type_text("two");
            app.click(Target::role("text-input").name("Copies"));
            app.type_text("many");
        });
        click(&mut world, "Post");
        assert_eq!(refused(&world).as_deref(), Some("Enter a whole number"));
        retype(&mut world, copies);
        click(&mut world, button);
        assert_eq!(
            refused(&world),
            Some(format!("Not {given} yet")),
            "the asker's check runs for {button}"
        );
        click(&mut world, button);
        let copies = if given == "yes" { copies } else { "" };
        assert_eq!(
            last_said(&world),
            format!("Ask={given} Blue A+C true [one\ntwo] [{copies}]")
        );
    }
}

#[test]
fn a_wrong_option_of_a_field_is_refused_at_once_by_its_name() {
    let body = |props: &str| {
        format!(
            "attn.dialog({{ title = \"T\", body = {{ {{ id = \"n\", k = \"field\", p = {{ {props} }} }} }} }})"
        )
    };
    let prompt = |options: &str| format!("attn.prompt({{ title = \"T\", {options} }})");
    for (call, names) in [
        (prompt("type = \"date\""), "attn.prompt: type:"),
        (
            prompt("type = \"integer\", min = 9, max = 3"),
            "attn.prompt: min:",
        ),
        (prompt("min = 1"), "attn.prompt: min:"),
        (prompt("type = \"text\", max = 9"), "attn.prompt: max:"),
        (
            prompt("type = \"integer\", value = \"soon\""),
            "attn.prompt: value:",
        ),
        (
            prompt("type = \"size\", min = \"lots\""),
            "attn.prompt: min:",
        ),
        (prompt("required = \"yes\""), "attn.prompt: required:"),
        (prompt("buttons = {}"), "attn.prompt: buttons"),
        (prompt("check = true"), "attn.prompt: check"),
        (body("type = \"date\""), "attn.dialog: body: n: type:"),
        (
            body("actions = { submit = \"x\" }"),
            "attn.dialog: body: n: actions:",
        ),
        (body("lines = 0"), "attn.dialog: body: n: lines:"),
        (
            "attn.dialog({ title = \"T\", body = { { id = \"all\", k = \"col\", c = { { id = \"n\", k = \"card\", p = { actions = { press = \"x\" } } } } } } })".into(),
            "attn.dialog: body: n: actions:",
        ),
        (
            "attn.dialog({ title = \"T\", body = { { id = \"n\", k = \"button\", p = { label = \"Go\" } } } })".into(),
            "attn.dialog: body: n: a button",
        ),
        (
            "attn.dialog({ title = \"T\", body = { { id = \"n\", k = \"choice\" } } })".into(),
            "attn.dialog: body: n: a choice needs options",
        ),
        (
            "attn.dialog({ title = \"T\", body = { { id = \"n\", k = \"field\", c = { { id = \"m\", k = \"field\" } } } } })".into(),
            "attn.dialog: body: n: a field holds no children",
        ),
        (
            "attn.dialog({ title = \"T\", body = { { id = \"n\", k = \"markdown\" } } })".into(),
            "attn.dialog: body: n: k",
        ),
        (
            "attn.confirm({ title = \"T\", body = {} })".into(),
            "attn.confirm: body",
        ),
    ] {
        let mut world = asked_by(&[("Ask", &call)]);
        click(&mut world, "Ask");
        assert_eq!(asked(&world), None, "{call}");
        let said = said(&world);
        assert!(
            said.starts_with("Ask=error") && said.contains(names),
            "{call}: {said}"
        );
    }
}

fn capping(world: &mut World) {
    world.gesture(|app| {
        app.update(|state, tx| {
            let session = attn_protocol::SessionID::new("agent");
            attn_app::dispatch(state, Action::CapContextWindow { session }, tx);
        })
    });
    world.settle();
}

#[test]
fn attns_own_dialogs_close_when_what_they_ask_about_is_gone() {
    let mut world = asked_by(&[
        ("Remove", r#"attn.run("bot.remove", { bot = "b-1" })"#),
        ("Merge", r#"attn.run("pr.merge", { id = "pr-1" })"#),
        (
            "Cancel wait",
            r#"attn.run("seed.cancelWait", { id = "s-1" })"#,
        ),
    ]);
    let bots = |bots| attn_protocol::BotsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        bots,
        ..attn_protocol::BotsUpdatedMessage::new()
    };
    let prs = |prs| attn_protocol::PRsUpdatedMessage {
        prs: Some(prs),
        ..attn_protocol::PRsUpdatedMessage::new()
    };
    let seeds = |seeds: Vec<attn_protocol::Seed>| attn_protocol::GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        total: seeds.len() as i64,
        seeds,
        ..attn_protocol::GardenSeedsUpdatedMessage::new()
    };
    let mut waiting = super::garden::seed("s-1", "Ship it");
    waiting.status = "growing".into();
    waiting.wait = Some(attn_protocol::SeedWaitView {
        deadline: "2030-11-12T09:30:00Z".into(),
        ..attn_protocol::SeedWaitView::default()
    });
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from(
            ["bots_enabled", "chat_agents_enabled"].map(|name| (name.into(), "true".into())),
        )),
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.emit(bots(vec![attn_protocol::Bot {
        id: "b-1".into(),
        name: "Ledger".into(),
        folder: "bots/ledger".into(),
        ..attn_protocol::Bot::default()
    }]));
    world.daemon.emit(prs(vec![attn_protocol::PR {
        id: "pr-1".into(),
        number: 7,
        ..attn_protocol::PR::default()
    }]));
    world.daemon.emit(seeds(vec![waiting]));
    world.settle();

    click(&mut world, "Remove");
    assert_eq!(
        asked(&world).as_deref(),
        Some("Remove Ledger?"),
        "{}",
        said(&world)
    );
    world.daemon.emit(bots(Vec::new()));
    world.settle();
    assert_eq!(asked(&world), None, "{}", said(&world));

    click(&mut world, "Merge");
    assert_eq!(asked(&world).as_deref(), Some("Merge PR #7?"));
    world.daemon.emit(prs(Vec::new()));
    world.settle();
    assert_eq!(asked(&world), None);

    click(&mut world, "Cancel wait");
    assert!(
        asked(&world)
            .unwrap()
            .starts_with("Cancel the wait on s-1?")
    );
    assert_eq!(focused(&world).as_deref(), Some("Cancel wait"));
    world.daemon.emit(seeds(Vec::new()));
    world.settle();
    assert_eq!(asked(&world), None);

    capping(&mut world);
    assert_eq!(asked(&world).as_deref(), Some("Context window cap"));
    world
        .daemon
        .emit(attn_protocol::SessionUnregisteredMessage {
            session: session("agent", "claude"),
            ..attn_protocol::SessionUnregisteredMessage::new()
        });
    world.settle();
    assert_eq!(asked(&world), None);
    for sent in ["bot_remove", "merge_pr", "seed_wait_end"] {
        assert!(world.daemon.sent_of(sent).is_empty(), "{sent}");
    }
}

#[test]
fn a_cap_says_it_saves_and_stays_until_the_home_answers() {
    const SET: &str = "set_session_context_window_cap";
    let mut world = started(SHIPPED);
    world.daemon.answer_in_turn(SET, [Answer::Hold]);
    capping(&mut world);
    world.gesture(|app| app.type_text("800000"));
    tap(&mut world, Key::Enter);
    for button in ["Cancel", "Saving…"] {
        let button = world.screen().get(Target::role("button").name(button));
        assert!(button.is("disabled"), "{button:?}");
    }
    tap(&mut world, Key::Escape);
    tap(&mut world, Key::Enter);
    assert_eq!(asked(&world).as_deref(), Some("Context window cap"));
    let sent = world.daemon.sent_of(SET);
    assert_eq!(sent.len(), 1);
    let made = attn_protocol::SessionContextWindowCapResultMessage {
        session_id: attn_protocol::SessionID::new("agent"),
        cap: 800_000,
        success: true,
        ..attn_protocol::SessionContextWindowCapResultMessage::new()
    };
    world.daemon.reply_to(&sent[0], made);
    world.settle();
    assert_eq!(asked(&world), None);
}
