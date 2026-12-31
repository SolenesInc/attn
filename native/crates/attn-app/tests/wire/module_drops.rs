use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{
    HarnessCatalogMessage, ModuleScreen, ModuleSourceEvent, ProfileID, Session,
    SessionStateChangedMessage,
};
use attn_testkit::{Daemon, Target, World};

use attn_app::Action;

use super::desktops::{TWO_FIT, initial, sent, two_desktops};
use super::sidebar::chord;

const DROPS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn_store = store.of("attn")
local desktops = attn_store.list("desktops", {
	order = function(d)
		return { "all", d.order_key }
	end,
	row = function(d)
		return ui.drop({ key = "drops." .. d.id, desktop = d.id }, {
			ui.row({ h = 28 }, { ui.text(d.name) }),
		})
	end,
})
local marks = attn_store.list("desktops", {
	order = function(d)
		return { "all", d.order_key }
	end,
	row = function(d, read)
		local from = read.value("drag", "from")
		local to = read.value("drag", "to")
		local mark = if from == nil then "rest" elseif from == d.id then "source" elseif to == d.id then "target" else "accepts"
		return ui.text(d.name .. " " .. mark)
	end,
})
local agents = attn_store.list("sessions", {
	order = function(s)
		return { "all", s.id }
	end,
	row = function(s)
		return ui.row({}, { ui.logo({ harness = s.agent, state = s.state, label = s.agent .. " " .. s.state }) })
	end,
})
return {
	render = function()
		return ui.col({ scrollY = true }, {
			ui.list({ key = "desks", from = desktops, scrollY = false }),
			ui.list({ key = "marks", from = marks, scrollY = false }),
			ui.list({ key = "agents", from = agents, scrollY = false }),
		})
	end,
}
"#;

fn module(version: i64) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "drops".into(),
        title: "Drops".into(),
        profile_id: ProfileID::new("work"),
        version,
        files: BTreeMap::from([("drops.luau".to_owned(), DROPS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "drops".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("drops.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn working(id: &str) -> SessionStateChangedMessage {
    SessionStateChangedMessage {
        session: Session {
            id: attn_protocol::SessionID::new(format!("s-{id}")),
            label: format!("Agent {id}"),
            directory: format!("/work/{id}").into(),
            profile_id: ProfileID::new("work"),
            agent: "claude".into(),
            state: attn_protocol::SessionState::Working,
            ..Session::default()
        },
        ..SessionStateChangedMessage::new()
    }
}

fn started() -> World {
    let mut state = initial(two_desktops());
    for session in state.sessions.iter_mut().flatten() {
        session.agent = "claude".into();
    }
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "drops/drops".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    let mut world = World::start_sized(Daemon::scripted().state(state), TWO_FIT);
    world.daemon.emit(module(1));
    world.daemon.emit(HarnessCatalogMessage {
        harnesses: attn_testkit::built_in_harnesses(),
        ..HarnessCatalogMessage::new()
    });
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.settle_until("the screen draws both desktops", |world| {
        shows(world, "Desktop 2 rest")
    });
    world
}

fn sidebar(world: &World) -> Vec<attn_testkit::Node> {
    world.screen().descendants(Target::key("module.sidebar"))
}

fn shows(world: &World, name: &str) -> bool {
    (sidebar(world).into_iter()).any(|node| node.name.as_deref() == Some(name))
}

fn middle_of(world: &World, key: &str) -> (f32, f32) {
    let [x, y, w, h] = world
        .runtime()
        .presented(&attn_tile::part_key("sidebar", key))
        .unwrap_or_else(|| panic!("the screen draws {key}"))
        .0;
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn a_tile_dragged_onto_a_screens_drop_moves_to_its_desktop_and_the_screen_marks_where_it_lands() {
    let mut world = started();
    world.daemon.emit(working("x"));
    world.settle_until("another part of the screen draws again", |world| {
        shows(world, "claude working")
    });

    let other = middle_of(&world, "drops.work/desktop_2");
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), other));
    world.settle_until(
        "the screen marks the desktop the tile comes from and the one it lands on",
        |world| shows(world, "Desktop 1 source") && shows(world, "Desktop 2 target"),
    );
    world.gesture(|app| app.release(other));
    let moved = sent(&world, "desktop_move_leaf");
    assert_eq!(moved.len(), 1, "one move for one drop: {moved:?}");
    assert_eq!(moved[0]["source_desktop_id"], "work/desktop_1");
    assert_eq!(moved[0]["target_desktop_id"], "work/desktop_2");
    assert_eq!(moved[0]["leaf_id"], "a");
    world.settle_until("the marks go once the drag ends", |world| {
        shows(world, "Desktop 1 rest") && shows(world, "Desktop 2 rest")
    });

    let own = middle_of(&world, "drops.work/desktop_1");
    world.gesture(|app| app.drag(Target::key("tile.b.header"), own));
    assert_eq!(
        sent(&world, "desktop_move_leaf").len(),
        1,
        "the desktop a tile comes from takes no drop"
    );

    world.daemon.emit(module(2));
    world.settle();
    let other = middle_of(&world, "drops.work/desktop_2");
    world.gesture(|app| app.drag(Target::key("tile.b.header"), other));
    assert_eq!(
        sent(&world, "desktop_move_leaf").len(),
        2,
        "the drop takes tiles after a new version of the module"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_screen_draws_each_agents_harness_logo_with_its_state() {
    let world = started();
    assert!(
        (sidebar(&world).into_iter())
            .any(|node| node.role == "image" && node.name.as_deref() == Some("claude idle")),
        "the screen draws the agent's logo, named by its label"
    );
}
