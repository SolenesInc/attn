use std::collections::BTreeMap;

use attn_app::{Action, Keymap};
use attn_protocol::{
    AutomationProvenance, Bot, BotMemoryMessage, BotSkillChange, BotSkillChangeMessage,
    BotSkillsMessage, BotVersionsMessage, CrewMember, GardenBed, GardenPlotReadMessage,
    GardenSeedsUpdatedMessage, HarnessCatalogMessage, InitialStateMessage, ModuleScreen,
    ModuleSourceEvent, NotificationsUpdatedMessage, PR, PhonePairing, PhonesUpdatedMessage,
    ProfileID, Seed, SeedAnswer, SeedEdge, SeedResult, Session, SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World};
use serde_json::json;

use super::module_kept_data::keep_data;
use super::queue::{changes, daemon_shows, one_desktop, queue, sent_ids, slotted, snoozed, turn};
use super::sidebar::{chord, desktop, pane, session, state};

const SESSIONS: &str =
    include_str!("../../../../../internal/modules/builtin/sessions/sessions.luau");
const RULES: &str = include_str!("../../../../../internal/modules/builtin/sessions/rules.luau");
const DESKTOPS: &str =
    include_str!("../../../../../internal/modules/builtin/sessions/desktops.luau");
const GROUPS: &str = include_str!("../../../../../internal/modules/builtin/sessions/groups.luau");
const ROW: &str = include_str!("../../../../../internal/modules/builtin/sessions/row.luau");
const BAR: &str = include_str!("../../../../../internal/modules/builtin/sessions/bar.luau");

fn with_the_sessions_sidebar(mut message: InitialStateMessage) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "sessions/sessions".into());
    message
}

pub(super) fn the_sessions_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "sessions".into(),
        title: "Sessions".into(),
        profile_id: ProfileID::new("work"),
        version: 0,
        files: BTreeMap::from([
            ("sessions.luau".to_owned(), SESSIONS.to_owned()),
            ("rules.luau".to_owned(), RULES.to_owned()),
            ("desktops.luau".to_owned(), DESKTOPS.to_owned()),
            ("groups.luau".to_owned(), GROUPS.to_owned()),
            ("row.luau".to_owned(), ROW.to_owned()),
            ("bar.luau".to_owned(), BAR.to_owned()),
        ]),
        screens: vec![
            ModuleScreen {
                name: "sessions".into(),
                place: attn_protocol::ModulePlace::Sidebar,
                script: Some("sessions.luau".into()),
                surface: None,
                ..ModuleScreen::default()
            },
            ModuleScreen {
                opens: None,
                title: None,
                name: "bar".into(),
                place: attn_protocol::ModulePlace::TitleBar,
                script: Some("bar.luau".into()),
                surface: None,
                at: Some(attn_protocol::ModuleAt::Middle),
                ..ModuleScreen::default()
            },
        ],
        ..ModuleSourceEvent::new()
    }
}

fn started(sessions: Vec<Session>) -> World {
    started_with(queue(one_desktop(sessions)))
}

fn started_with(state: InitialStateMessage) -> World {
    let world = World::start(Daemon::scripted().state(with_the_sessions_sidebar(state)));
    keep_data(&world, "sessions");
    world.daemon.emit(the_sessions_module());
    let mut world = world;
    world.settle_until("the sessions screen lists its agents", |world| {
        !rows(world).is_empty()
    });
    world
}

fn sidebar(world: &World) -> Vec<attn_testkit::Node> {
    world
        .screen()
        .find(Target::key("module.sidebar"))
        .map(|_| world.screen().descendants(Target::key("module.sidebar")))
        .unwrap_or_default()
}

fn rows(world: &World) -> Vec<String> {
    (sidebar(world).into_iter())
        .filter(|node| node.role == "list-item")
        .filter_map(|node| node.name?.strip_prefix("Open ").map(str::to_owned))
        .collect()
}

fn says(world: &World, words: &str) -> bool {
    sidebar(world)
        .into_iter()
        .any(|node| node.name.as_deref() == Some(words))
}

fn shown(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("desktop_show_session")
        .iter()
        .map(|m| m["session_id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn the_sessions_sidebar_orders_agents_steps_through_them_and_says_what_its_commands_did() {
    let (a, b, w1, s1) = (
        turn("a", 30),
        turn("b", 10),
        session("w1", "working"),
        snoozed("s1", 60),
    );
    let mut world = started(vec![a.clone(), b.clone(), w1.clone(), s1.clone()]);
    assert_eq!(rows(&world), ["a", "b"], "owed turns, oldest first");
    assert!(says(&world, "2 waiting"));

    let b = Session {
        priority: Some(true),
        ..b
    };
    changes(&mut world, b.clone());
    assert_eq!(rows(&world), ["b", "a"], "a priority turn moves ahead");

    world.gesture(|app| app.key(chord(Action::SessionNext)));
    let all = [&a, &b, &w1, &s1];
    for (on_screen, step) in [
        ("b", Action::SessionNext),
        ("a", Action::SessionNext),
        ("w1", Action::SessionPrev),
    ] {
        daemon_shows(&mut world, &all, on_screen);
        world.gesture(|app| app.key(chord(step)));
    }
    assert_eq!(
        shown(&world),
        ["b", "a", "w1", "a"],
        "next and previous agent follow the screen's order, from its head"
    );

    world.daemon.on("settle_turn", |request| {
        vec![
            json!({"event": "command_outcome", "request_id": request["request_id"],
            "outcome": "refused", "reason": "a's turn closed at the home"}),
        ]
    });
    world.gesture(|app| app.click(Target::role("button").name("Settle a")));
    assert_eq!(sent_ids(&world, "settle_turn"), ["a"]);
    world.settle_until("the screen shows the home's refusal", |world| {
        says(world, "a's turn closed at the home")
    });
    world.daemon.on("settle_turn", |request| {
        vec![json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"})]
    });
    world.gesture(|app| app.click(Target::role("button").name("Settle a")));
    world.settle_until(
        "the screen shows the settle's outcome once the home answers",
        |world| says(world, "Settled a"),
    );

    world.gesture(|app| app.click(Target::role("button").name("2 more agents")));
    assert_eq!(rows(&world), ["b", "a", "w1", "s1"]);
    world.daemon.on("wake_turn", |request| {
        vec![json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"})]
    });
    world.gesture(|app| app.click(Target::role("button").name("Unsnooze s1")));
    assert_eq!(sent_ids(&world, "wake_turn"), ["s1"]);
    world.settle_until("the screen shows the unsnooze's outcome", |world| {
        says(world, "Unsnoozed s1")
    });

    world.gesture(|app| app.click(Target::role("button").name("Snooze w1")));
    assert!(
        world
            .screen()
            .find(Target::role("menu").name("Snooze w1"))
            .is_some()
    );
    world.gesture(|app| app.click(Target::role("menu-item").name("For an hour")));
    assert_eq!(sent_ids(&world, "snooze_turn"), ["w1"]);
}

#[test]
fn attn_s_own_sidebar_shows_while_modules_are_off() {
    let mut message = with_the_sessions_sidebar(queue(one_desktop(vec![turn("a", 5)])));
    message
        .settings
        .as_mut()
        .unwrap()
        .insert("modules_enabled".into(), "false".into());
    let world = World::start(Daemon::scripted().state(message));
    world.daemon.emit(the_sessions_module());
    let mut world = world;
    world.settle();
    assert!(world.screen().find(Target::key("module.sidebar")).is_none());
    assert!(world.screen().find(Target::key("sidebar.queue")).is_some());
}

const W1_FIRST: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local sessions = store.of("attn").list("sessions", {
	order = function(s, read)
		return { "all", if s.id == "w1" then 0 else 1, s.id }
	end,
	row = function(s, read, at)
		return ui.text(s.id, { role = "listitem", label = "Open " .. s.id })
	end,
})
return {
	render = function()
		return ui.list({ key = "all", from = sessions })
	end,
}
"#;

#[test]
fn next_agent_follows_a_module_s_own_order_where_it_differs_from_attn_s() {
    let mut world = started(vec![turn("a", 30), turn("b", 10), session("w1", "working")]);
    world.daemon.emit(ModuleSourceEvent {
        version: 1,
        files: BTreeMap::from([("sessions.luau".to_owned(), W1_FIRST.to_owned())]),
        ..the_sessions_module()
    });
    world.settle_until("the module's order puts w1 first", |world| {
        rows(world).first().map(String::as_str) == Some("w1")
    });
    world.gesture(|app| app.key(chord(Action::SessionNext)));
    assert_eq!(shown(&world), ["w1"]);
}

#[test]
fn next_agent_follows_the_module_s_order_while_the_sidebar_is_hidden() {
    let mut world = started(vec![turn("a", 30), turn("b", 10), session("w1", "working")]);
    world.daemon.emit(ModuleSourceEvent {
        version: 1,
        files: BTreeMap::from([("sessions.luau".to_owned(), W1_FIRST.to_owned())]),
        ..the_sessions_module()
    });
    world.settle_until("the module's order puts w1 first", |world| {
        rows(world).first().map(String::as_str) == Some("w1")
    });
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    assert!(sidebar(&world).is_empty(), "the sidebar is hidden");
    world.gesture(|app| app.key(chord(Action::SessionNext)));
    assert_eq!(shown(&world), ["w1"]);
}

#[test]
fn next_agent_steps_desktops_while_the_attention_queue_flow_is_off() {
    let state = with_the_sessions_sidebar(one_desktop(vec![turn("a", 30), turn("b", 10)]));
    let mut world = World::start(Daemon::scripted().state(state));
    world.daemon.emit(the_sessions_module());
    world.settle();
    world.gesture(|app| app.key(chord(Action::SessionNext)));
    assert!(
        shown(&world).is_empty(),
        "the sidebar screen leaves next and previous to the desktops"
    );
}

#[test]
fn a_sidebar_screen_draws_in_the_app_s_dark_appearance() {
    let mut world = started(vec![turn("a", 30)]);
    world.daemon.emit(ModuleSourceEvent {
        version: 2,
        files: BTreeMap::from([(
            "sessions.luau".to_owned(),
            r#"
local ui = require("@rune/ui")
return {
	render = function(view)
		return ui.text(if view.dark then "Drawn dark" else "Drawn light")
	end,
}
"#
            .to_owned(),
        )]),
        ..the_sessions_module()
    });
    world.settle_until("the screen draws again", |world| {
        says(world, "Drawn dark") || says(world, "Drawn light")
    });
    assert!(says(&world, "Drawn dark"));
}

#[test]
fn the_sessions_module_draws_the_attention_queue_bar_in_the_title_bar_while_the_sidebar_is_hidden()
{
    let mut world = started(vec![turn("a", 30), turn("b", 10), session("w1", "working")]);
    assert!(
        world
            .screen()
            .find(Target::key("sessions-bar.pill"))
            .is_none(),
        "beside the sidebar, the sidebar holds the queue"
    );

    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    world.settle_until("the module's bar draws in the title bar", |world| {
        world
            .screen()
            .find(Target::key("sessions-bar.pill"))
            .is_some()
    });
    assert!(
        world.screen().find(Target::key("queue-bar.pill")).is_none(),
        "attn's own bar gives way to the module's"
    );
    let said = world
        .screen()
        .get(Target::key("sessions-bar.pill"))
        .name
        .unwrap_or_default();
    assert!(said.starts_with("2 waiting · "), "{said}");

    let pill = world
        .screen()
        .bounds(Target::key("sessions-bar.pill"))
        .unwrap();
    world.gesture(|app| app.move_to(middle_of_rect(pill)));
    world.settle_until("hovering the bar opens the agents", |world| {
        world.screen().find(Target::key("queue-bar.peek")).is_some()
    });
    let peek = world
        .screen()
        .bounds(Target::key("queue-bar.peek.panel"))
        .unwrap();
    assert!(
        peek[1] >= pill[1] + pill[3],
        "the agents open past the bar's bounds: bar {pill:?}, agents {peek:?}"
    );
    let agent = |id: &str| format!("queue-bar.peek.agent:{id}");
    let [first, second] = ["a", "b"].map(|id| world.rect(&agent(id))[1]);
    assert!(first < second, "the agents waiting, oldest first");

    let x = pill[0] + pill[2] / 2.0;
    let gap = (pill[1] + pill[3] + peek[1]) / 2.0;
    for y in [gap, peek[1] + 10.0] {
        world.gesture(|app| app.move_to((x, y)));
        world.settle();
        assert!(
            world.screen().find(Target::key("queue-bar.peek")).is_some(),
            "the agents stay open while the pointer crosses to them, at y {y}"
        );
    }

    world.gesture(|app| app.move_to((x, 700.0)));
    world.settle_until("leaving both closes the agents", |world| {
        world.screen().find(Target::key("queue-bar.peek")).is_none()
    });

    world.gesture(|app| app.move_to(middle_of_rect(pill)));
    world.settle_until("the agents open again", |world| {
        world.screen().find(Target::key("queue-bar.peek")).is_some()
    });
    world.gesture(|app| app.click(Target::key(agent("b"))));
    assert_eq!(shown(&world), ["b"], "a row opens its agent");
}

#[test]
fn the_sessions_bar_s_desktop_chips_count_waiting_turns_and_go_to_their_desktop() {
    let two = queue(state(
        vec![turn("a", 30), turn("b", 10), session("w1", "working")],
        vec![
            slotted(
                desktop(
                    "d1",
                    "a",
                    "One",
                    vec![pane("d1", "p0", "a"), pane("d1", "p1", "w1")],
                ),
                1,
            ),
            slotted(desktop("d2", "b", "Two", vec![pane("d2", "p2", "b")]), 2),
        ],
    ));
    let mut world = started_with(two);
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    world.settle_until("the bar draws its desktop chips", |world| {
        world
            .screen()
            .find(Target::key("sessions-bar.desktop.2"))
            .is_some()
    });
    let chip = world.screen().get(Target::key("sessions-bar.desktop.2"));
    let named = chip.name.unwrap_or_default();
    assert!(
        named.starts_with("Two (") && named.ends_with("), 1 turn waiting"),
        "{named}"
    );

    world.gesture(|app| app.click(Target::key("sessions-bar.desktop.2")));
    let switched = world.daemon.sent_of("desktop_set_current");
    assert_eq!(
        switched.last().map(|r| r["desktop_id"].clone()),
        Some("d2".into()),
        "the chip goes to its desktop"
    );
}

fn middle_of_rect([x, y, w, h]: [f32; 4]) -> (f32, f32) {
    (x + w / 2.0, y + h / 2.0)
}

const BY_BED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local function bed_of(s, read): string
	local seed = s.seed_id and read.value("seeds", s.seed_id)
	local bed = seed and seed.bed_id and read.value("beds", seed.bed_id)
	return if bed then bed.name else "No bed"
end
local sessions = store.of("attn").list("sessions", {
	order = function(s, read)
		return { "all", bed_of(s, read), s.id }
	end,
	row = function(s, read, at)
		return ui.text(s.id, { role = "listitem", label = "Open " .. bed_of(s, read) .. "/" .. s.id })
	end,
})
return {
	render = function()
		return ui.list({ key = "all", from = sessions })
	end,
}
"#;

fn staked(id: &str, seed: &str) -> Session {
    Session {
        seed_id: Some(seed.into()),
        ..turn(id, 5)
    }
}

fn in_bed(id: &str, bed: &str) -> Seed {
    Seed {
        bed_id: Some(bed.into()),
        ..super::garden::seed(id, id)
    }
}

fn bed(id: &str, name: &str) -> GardenBed {
    GardenBed {
        id: id.into(),
        profile_id: ProfileID::new("work"),
        name: name.into(),
        slug: name.to_lowercase(),
        ..GardenBed::default()
    }
}

fn garden(seeds: Vec<Seed>) -> GardenSeedsUpdatedMessage {
    GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        total: seeds.len() as i64,
        seeds,
        beds: vec![bed("b-attn", "attn"), bed("b-land", "land")],
        ..GardenSeedsUpdatedMessage::new()
    }
}

#[test]
fn a_screen_groups_agents_by_the_bed_of_the_seed_each_tends() {
    let mut world = started(vec![staked("a", "s-1"), staked("b", "s-2"), turn("c", 5)]);
    world.daemon.emit(garden(vec![
        in_bed("s-1", "b-land"),
        in_bed("s-2", "b-attn"),
        in_bed("s-unstaked", "b-attn"),
    ]));
    world.daemon.emit(ModuleSourceEvent {
        version: 1,
        files: BTreeMap::from([("sessions.luau".to_owned(), BY_BED.to_owned())]),
        ..the_sessions_module()
    });
    world.settle_until("the screen groups by bed", |world| {
        rows(world) == ["No bed/c", "attn/b", "land/a"]
    });

    world.daemon.emit(garden(vec![
        in_bed("s-1", "b-attn"),
        in_bed("s-2", "b-attn"),
    ]));
    world.settle_until("a seed moved to another bed moves its agent", |world| {
        rows(world) == ["No bed/c", "attn/a", "attn/b"]
    });
}

const TYPES: &str = include_str!("../../../../../internal/modules/attn.d.luau");

const FIELDS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn_store = store.of("attn")
local LISTS = { "placements", "desktops", "machines", "open_asks", "seeds", "beds", "shown", "crew", "bots", "chats", "harnesses", "runs", "phones", "pull_requests", "asks", "waits" }
local fed: { [string]: string } = {}
local seen: { [string]: { [string]: boolean } } = {}
local function fields(list: string, item): string
	seen[list] = seen[list] or {}
	for name in item do
		seen[list][name] = true
	end
	local names = {}
	for name in seen[list] do
		table.insert(names, name)
	end
	table.sort(names)
	return table.concat(names, ",")
end
for _, name in LISTS do
	attn_store.list(name, {
		order = function(item, read)
			fed[name] = fields(name, item)
			return { "all" }
		end,
		row = function()
			return ui.text("")
		end,
	})
end
return {
	render = function()
		local lines = {}
		for _, name in LISTS do
			table.insert(lines, ui.text(name .. "=" .. (fed[name] or "")))
		end
		return ui.col({}, lines)
	end,
}
"#;

const HINTS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local agents = store.of("attn").list("sessions", {
	order = function(s)
		return { "all", s.id }
	end,
	row = function(s, read)
		local keys = read.value("keys", "session.jumpToWaiting") or "none"
		local critical = read.value("notifications", "critical") or 0
		local title = read.value("notifications", "critical_title") or "none"
		return ui.text(`keys={keys} critical={critical} title={title}`, { key = "hint." .. s.id })
	end,
})
return {
	render = function()
		return ui.list({ key = "hints", from = agents })
	end,
}
"#;

#[test]
fn a_screen_reads_the_keys_of_attns_actions_and_the_unread_critical_notifications() {
    let mut world = started(vec![turn("a", 5)]);
    world.daemon.emit(ModuleSourceEvent {
        version: 1,
        files: BTreeMap::from([("sessions.luau".to_owned(), HINTS.to_owned())]),
        ..the_sessions_module()
    });
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let keys = (keymap.binding(&Action::SessionJumpToWaiting))
        .map(|binding| keymap.label(binding))
        .expect("jump to waiting has keys by default");
    let says = |world: &World, critical: i64, title: &str| {
        let want = format!("keys={keys} critical={critical} title={title}");
        (sidebar(world).into_iter()).any(|node| node.name.as_deref() == Some(want.as_str()))
    };
    world.settle_until("the row shows the keys", |world| says(world, 0, "none"));
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_count: 3,
        unread_critical_count: 1,
        critical_title: Some("Plugin stopped".into()),
        ..NotificationsUpdatedMessage::new()
    });
    world.settle_until("the row shows the critical notification", |world| {
        says(world, 1, "Plugin stopped")
    });
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_count: 2,
        ..NotificationsUpdatedMessage::new()
    });
    world.settle_until("the row shows it read", |world| says(world, 0, "none"));
}

fn declared(luau_type: &str) -> Vec<String> {
    let head = format!("export type {luau_type} = {{\n");
    let body = TYPES
        .split_once(head.as_str())
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(body, _)| body)
        .unwrap_or_else(|| panic!("attn.d.luau declares no {luau_type}"));
    let mut fields: Vec<String> = (body.lines())
        .filter_map(|line| line.trim().split_once(':').map(|(name, _)| name.to_owned()))
        .filter(|name| !name.starts_with("--"))
        .collect();
    fields.sort();
    fields
}

fn fed(world: &World, list: &str) -> Vec<String> {
    let prefix = format!("{list}=");
    (sidebar(world).into_iter())
        .filter_map(|node| node.name?.strip_prefix(&prefix).map(str::to_owned))
        .next()
        .map(|fields| {
            fields
                .split(',')
                .filter(|f| !f.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_module_guide_s_types_name_every_field_attn_feeds_a_screen() {
    let run = Session {
        automation: Some(AutomationProvenance {
            definition_id: 7,
            definition_name: "Nightly".into(),
            ..AutomationProvenance::default()
        }),
        ..session("r", "idle")
    };
    let mut bot_chat = session("c", "idle");
    bot_chat.kind = attn_protocol::SessionKind::Chat;
    bot_chat.bot = Some("ledger".into());
    let mut state = queue(one_desktop(vec![
        bot_chat,
        staked("a", "s-1"),
        run.clone(),
        snoozed("z", 60),
    ]));
    if let Some(first) = state.desktops.as_mut().and_then(|d| d.first_mut()) {
        for p in &mut first.panes {
            if p.session_id.as_str() == "c" {
                p.kind = attn_protocol::LayoutPaneKind::Chat;
            }
        }
    }
    {
        let settings = state.settings.get_or_insert_with(BTreeMap::new);
        settings.insert("chat_agents_enabled".into(), "true".into());
        settings.insert("bots_enabled".into(), "true".into());
    }
    state.bots = Some(vec![Bot {
        id: "ledger".into(),
        profile_id: ProfileID::new("work"),
        name: "Ledger".into(),
        description: Some("Tracks expenses".into()),
        instructions: "Keep it brief.".into(),
        instructions_version: 1,
        description_version: 1,
        skills_version: 0,
        memory_version: 0,
        versions: None,
        start_error: None,
        folder: "/notebook/bots/ledger".into(),
        session_id: attn_protocol::SessionID::new("c"),
        last_line: Some("Ready.".into()),
        last_line_at: Some("2026-12-28T19:09:00Z".into()),
        unread: Some(2),
    }]);
    state.crew = Some(vec![
        CrewMember {
            id: "scout".into(),
            name: "Scout".into(),
            profile_id: ProfileID::new("work"),
            binding_session: Some(attn_protocol::SessionID::new("a")),
            ..CrewMember::default()
        },
        CrewMember {
            id: "chief".into(),
            name: "Chief".into(),
            profile_id: ProfileID::new("work"),
            chief: Some(true),
            agent: Some("claude".into()),
            launch_desktop: Some(attn_protocol::LaunchDesktopSetting {
                label: Some("Home".into()),
                ..Default::default()
            }),
            ..CrewMember::default()
        },
    ]);
    state.asks = Some(vec![
        super::asks::ask("ask-1", "a", "Which bed?", 5, vec![]),
        super::asks::ask("ask-2", "z", "Which name?", 5, vec![]),
    ]);
    let pr = |id: &str, host: &str, number: i64| PR {
        id: id.into(),
        repo: "acme/app".into(),
        number,
        title: "Ship it".into(),
        url: format!("https://{host}/acme/app/pull/{number}"),
        author: "alice".into(),
        host: host.into(),
        role: attn_protocol::PRRole::Author,
        has_new_changes: true,
        approved_by_me: true,
        merge_queue_state: Some("MERGEABLE".into()),
        merge_queue_position: Some(1),
        ci_status: Some("success".into()),
        reason: "review_requested".into(),
        ..PR::default()
    };
    state.prs = Some(vec![
        pr("pr-1", "github.com", 1),
        pr("pr-2", "ghe.example", 2),
    ]);
    let mut world = started_with(state);
    world.daemon.emit(garden(vec![
        Seed {
            pulse: Some("Writing the guide".into()),
            reason: Some("Written".into()),
            status: "harvested".into(),
            state_changed_at: "2026-11-02T08:00:00Z".into(),
            last_execution_id: Some(attn_protocol::SessionID::new("a")),
            edges: vec![SeedEdge {
                kind: "part-of".into(),
                to: "s-2".into(),
            }],
            ..in_bed("s-1", "b-attn")
        },
        super::module_sessions_home::troubled("s-2", "Ship the release"),
    ]));
    world.daemon.emit(ModuleSourceEvent {
        version: 1,
        files: BTreeMap::from([("sessions.luau".to_owned(), FIELDS.to_owned())]),
        ..the_sessions_module()
    });
    world.daemon.emit(HarnessCatalogMessage {
        harnesses: attn_testkit::built_in_harnesses(),
        ..HarnessCatalogMessage::new()
    });
    world.daemon.emit(PhonesUpdatedMessage {
        pairings: vec![PhonePairing {
            device_id: "phone-1".into(),
            name: "Pocket".into(),
            profile_id: ProfileID::new("work"),
            connected: true,
            ..PhonePairing::default()
        }],
        ..PhonesUpdatedMessage::new()
    });
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.daemon.emit(BotVersionsMessage {
        bot: "ledger".into(),
        ..BotVersionsMessage::new()
    });
    world.daemon.emit(BotSkillsMessage {
        bot: "ledger".into(),
        ..BotSkillsMessage::new()
    });
    world.daemon.emit(BotMemoryMessage {
        bot: "ledger".into(),
        ..BotMemoryMessage::new()
    });
    world.daemon.emit(BotSkillChangeMessage {
        bot: "ledger".into(),
        skill: "compare-a-flat".into(),
        version: 1,
        change: Some(BotSkillChange::default()),
        ..BotSkillChangeMessage::new()
    });
    let chat_timeline = json!([{"_tag": "timeline", "timeline": {
        "conversation": "c1",
        "rows": [{"_tag": "card", "id": "card/guide", "entry": 1, "module": "sessions", "screen": "guide",
                  "subject": {"seed": "s-1"}, "text": "The guide"}],
        "state": {"model": {"harness": "claude", "model": "claude-sonnet-4-6", "effort": "medium"},
                  "permission": {"mode": "yolo", "modes": ["accept_edits", "yolo"]}}
    }}]);
    world
        .daemon
        .deliver("wire-client/c", 1, true, &chat_timeline);
    world.daemon.emit(GardenPlotReadMessage {
        seed_id: "s-1".into(),
        answers: Some(vec![SeedAnswer {
            seed_id: "s-1".into(),
            question: "How long?".into(),
            answer: "Two pages".into(),
            ..SeedAnswer::default()
        }]),
        results: Some(vec![SeedResult {
            seed_id: "s-1".into(),
            reader: Some(attn_protocol::SessionID::new("c")),
            ..SeedResult::default()
        }]),
        ..GardenPlotReadMessage::new()
    });
    let lists = [
        ("placements", "Placement"),
        ("desktops", "Desktop"),
        ("machines", "Machine"),
        ("open_asks", "Asks"),
        ("seeds", "Seed"),
        ("beds", "Bed"),
        ("shown", "Shown"),
        ("crew", "Crew"),
        ("bots", "Bot"),
        ("chats", "Chat"),
        ("harnesses", "Harness"),
        ("runs", "Run"),
        ("phones", "Phone"),
        ("pull_requests", "PullRequest"),
        ("asks", "Ask"),
        ("waits", "Wait"),
    ];
    world.settle_until("the screen saw an item of every list", |world| {
        lists.iter().all(|(list, _)| !fed(world, list).is_empty())
    });
    world.settle_until("the screen saw what the card's seed was told", |world| {
        fed(world, "seeds").contains(&"result".to_owned())
    });
    for (list, luau_type) in lists {
        assert_eq!(
            fed(&world, list),
            declared(luau_type),
            "attn.{list} items against attn.d.luau's {luau_type}"
        );
    }
}

const FLOW: &str = r#"
local ui = require("@rune/ui")
local pressed = 0
return {
	render = function()
		return ui.col({}, {
			ui.button({ key = "flow.press", label = "Pressed " .. pressed, onPress = function()
				pressed += 1
			end }),
		})
	end,
}
"#;

fn flow(world: &mut World, queue: bool) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("modules_enabled".to_owned(), "true".to_owned()),
            ("sidebar.screen".to_owned(), "sessions/sessions".to_owned()),
            ("queue_mode_enabled".to_owned(), queue.to_string()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn the_sidebar_screen_replaces_the_queue_flows_sidebar_alone_and_keeps_running_in_the_desktop_flow()
{
    let mut world = started(vec![turn("a", 5)]);
    world.daemon.emit(ModuleSourceEvent {
        version: 1,
        files: BTreeMap::from([("sessions.luau".to_owned(), FLOW.to_owned())]),
        ..the_sessions_module()
    });
    world.settle_until("the screen draws its button", |world| {
        world.screen().find(Target::key("flow.press")).is_some()
    });
    world.gesture(|app| app.click(Target::key("flow.press")));
    let pressed = |world: &World| {
        (sidebar(world).into_iter()).any(|node| node.name.as_deref() == Some("Pressed 1"))
    };
    world.settle_until("the press counts", pressed);

    assert!(
        palette_offers(&mut world, "Show attn's own sidebar"),
        "the queue flow's palette switches the sidebar back"
    );

    flow(&mut world, false);
    assert!(
        world.screen().find(Target::key("module.sidebar")).is_none(),
        "the desktop flow shows no module sidebar"
    );
    assert!(
        world.screen().find(Target::key("sidebar")).is_some(),
        "the desktop flow shows attn's own sidebar"
    );
    assert!(
        !palette_offers(&mut world, "Show attn's own sidebar"),
        "the desktop flow's palette offers no sidebar switch, as no module sidebar draws there"
    );

    flow(&mut world, true);
    world.settle_until("the queue flow shows the screen as it was", pressed);
}

fn palette_offers(world: &mut World, title: &str) -> bool {
    world
        .daemon
        .on("get_command_usage", |r| super::palette::history(r, vec![]));
    world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("sidebar"));
    let offers = super::palette::titles(world).iter().any(|t| t == title);
    world.gesture(|app| app.press("escape"));
    offers
}

#[test]
fn a_press_on_a_row_of_the_sessions_sidebar_opens_its_agent() {
    let mut world = started(vec![turn("a", 30), turn("b", 10)]);
    world.gesture(|app| app.click(Target::role("list-item").name("Open b")));
    world.settle_until("the row's agent shows", |world| shown(world) == ["b"]);
}
