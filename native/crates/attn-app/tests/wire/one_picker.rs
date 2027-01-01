//! The agent search while the queue takes home's order: one list for the keyboard, the waiting
//! count and the pointer over it, with who started the agent it highlights.

use attn_app::Action;
use attn_protocol::{SessionUnregisteredMessage, SettingsUpdatedMessage};
use attn_testkit::{Target, World, key_event, platform};
use rune::Key;

use super::asks::{click, has, name};
use super::palette::press;
use super::queue::sent_ids;
use super::queue_v2::{List, a_family, with_settings};
use super::sidebar::chord;

const FIELD: &str = "palette.field";
const DIALOG: &str = "palette.dialog";
const COUNT_OF_MODULE: &str = "sessions-bar.pill";
const COUNT_OF_ATTN: &str = "queue-bar.pill";

fn keys(world: &mut World, action: Action) {
    world.gesture(|app| app.key(chord(action)));
}

fn rect(world: &World, key: &str) -> [f32; 4] {
    world.screen().bounds(Target::key(key)).unwrap()
}

fn point_at(world: &mut World, key: &str) {
    let [x, y, w, h] = rect(world, key);
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    world.settle();
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|node| node.key)
}

fn highlighted(world: &World) -> Option<String> {
    world.screen().active_option().and_then(|node| node.key)
}

fn row(agent: &str) -> String {
    format!("palette.row.agent:{agent}")
}

fn chain(world: &World, agent: &str) -> Vec<String> {
    let key = format!("palette.chain.{agent}");
    if !has(world, &key) {
        return Vec::new();
    }
    (world.screen().descendants(Target::key(key)).into_iter())
        .filter(|node| node.role == "list-item")
        .filter_map(|node| node.name)
        .collect()
}

fn type_text(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
    world.settle();
}

/// The family with the sidebar hidden, and the waiting count that the title bar shows for it.
fn sidebar_hidden(list: List) -> (World, &'static str) {
    let mut world = list.opened(a_family());
    keys(&mut world, Action::SessionToggleSidebar);
    let count = match list {
        List::Module => COUNT_OF_MODULE,
        List::Sidebar | List::Home => COUNT_OF_ATTN,
    };
    world.settle_until("the title bar counts who waits", |world| has(world, count));
    (world, count)
}

#[test]
fn the_list_under_the_waiting_count_becomes_the_search_in_its_place_with_the_agent_pointed_at() {
    for list in [List::Sidebar, List::Module] {
        for by in ["the keys", "the search", "the count"] {
            let (mut world, count) = sidebar_hidden(list);
            let keyboard = focused(&world);
            point_at(&mut world, count);
            assert_eq!(chain(&world, "search"), [""; 0]);
            point_at(&mut world, &row("search"));
            assert_eq!(
                chain(&world, "search"),
                [
                    "lead, Orchestrator",
                    "planner, Pathfinder",
                    "search, Builder, Waiting"
                ],
                "{list:?}"
            );
            assert_eq!(focused(&world), keyboard, "the pointer took the keyboard");
            let header = rect(&world, "palette.header");
            let listed = name(&world, "palette.count");

            match by {
                "the keys" => keys(&mut world, Action::UiActionMenu),
                "the search" => click(&mut world, "palette.header"),
                _ => click(&mut world, count),
            }
            world.settle();
            assert!(has(&world, DIALOG), "{list:?} by {by}");
            assert_eq!(rect(&world, "palette.header"), header, "{list:?} by {by}");
            assert_eq!(name(&world, "palette.count"), listed);
            assert_eq!(focused(&world).as_deref(), Some(FIELD));
            if by != "the count" {
                assert_eq!(highlighted(&world), Some(row("search")), "{list:?} by {by}");
                press(&mut world, Key::Enter);
                assert_eq!(sent_ids(&world, "desktop_show_session"), ["search"]);
            }
        }
    }
}

#[test]
fn leaving_the_list_under_the_waiting_count_forgets_the_agent_and_a_press_opens_only_it() {
    let (mut world, count) = sidebar_hidden(List::Sidebar);
    point_at(&mut world, count);
    point_at(&mut world, &row("search"));
    world.gesture(|app| app.move_to((20.0, 600.0)));
    world.settle();
    assert!(!has(&world, "palette.header"));
    point_at(&mut world, count);
    assert_eq!(chain(&world, "search"), [""; 0]);
    click(&mut world, &row("api"));
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["api"]);
    assert_eq!(sent_ids(&world, "settle_turn"), [""; 0]);
    assert!(!has(&world, "palette.header"));
}

#[test]
fn the_search_opens_under_the_waiting_count_only_where_the_title_bar_shows_one() {
    let (mut world, count) = sidebar_hidden(List::Sidebar);
    let [x, y, _, h] = rect(&world, count);
    keys(&mut world, Action::UiActionMenu);
    let [left, top, ..] = rect(&world, DIALOG);
    assert!((left - x).abs() < 2.0 && top > y + h && top < y + h + 20.0);
    press(&mut world, Key::Escape);
    assert!(!has(&world, DIALOG));

    keys(&mut world, Action::SessionToggleSidebar);
    keys(&mut world, Action::UiActionMenu);
    let [x, top, w, _] = rect(&world, DIALOG);
    let middle = rect(&world, "palette")[2] / 2.0;
    assert!((x + w / 2.0 - middle).abs() < 2.0 && top > 100.0);

    let settings = with_settings(a_family(), &[("queue_mode_enabled", "false")]).settings;
    press(&mut world, Key::Escape);
    keys(&mut world, Action::SessionToggleSidebar);
    keys(&mut world, Action::UiActionMenu);
    assert!(rect(&world, DIALOG)[1] < 100.0);
    world.daemon.emit(SettingsUpdatedMessage {
        settings,
        ..SettingsUpdatedMessage::default()
    });
    world.settle();
    assert!(
        rect(&world, DIALOG)[1] > 100.0,
        "the count went, and the search moves to the middle"
    );
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
}

#[test]
fn an_agent_that_leaves_while_highlighted_hands_its_keys_to_no_other() {
    let mut world = List::Sidebar.opened(a_family());
    keys(&mut world, Action::UiActionMenu);
    type_text(&mut world, "builder");
    let first = highlighted(&world).unwrap();
    assert_eq!(first, row("docs"));
    world.daemon.emit(SessionUnregisteredMessage {
        session: attn_protocol::Session {
            id: attn_protocol::SessionID::new("docs"),
            ..Default::default()
        },
        ..SessionUnregisteredMessage::default()
    });
    world.settle();
    assert!(!has(&world, &first));
    assert_eq!(highlighted(&world), None);
    press(&mut world, Key::Enter);
    keys(&mut world, Action::SessionSettle);
    assert!(has(&world, DIALOG));
    assert_eq!(sent_ids(&world, "desktop_show_session"), [""; 0]);
    assert_eq!(sent_ids(&world, "settle_turn"), [""; 0]);

    press(&mut world, Key::Down);
    let next = highlighted(&world).expect("the arrows reach the list again");
    press(&mut world, Key::Enter);
    let opened = sent_ids(&world, "desktop_show_session");
    assert_eq!(opened.iter().map(|id| row(id)).collect::<Vec<_>>(), [next]);
}

#[test]
fn the_name_of_an_agent_finds_those_it_started_and_their_chain_follows_the_arrows() {
    let mut world = List::Sidebar.opened(a_family());
    keys(&mut world, Action::UiActionMenu);
    type_text(&mut world, "planner");
    assert_eq!(name(&world, "palette.count"), "2 of 8");
    assert_eq!(highlighted(&world), Some(row("search")));
    assert_eq!(chain(&world, "search").len(), 3);
    press(&mut world, Key::Down);
    assert_eq!(highlighted(&world), Some(row("planner")));
    assert_eq!(
        chain(&world, "planner"),
        ["lead, Orchestrator", "planner, Pathfinder, Idle"]
    );
}

#[test]
fn the_list_of_all_agents_has_a_key_of_its_own_only_beside_the_old_queue() {
    let custom = r#"{"version":1,"overrides":{"sidebar.agentList":{"key":"y","meta":true,"alt":true}},"dock":{"collapsed":false,"items":[]}}"#;
    let list = "queue.filter.field";
    let all_agents = chord(Action::SidebarAgentList);
    let with = |v2: &str, keys: &str| {
        let settings = [("queue_v2_enabled", v2), ("keybindings_config", keys)];
        with_settings(a_family(), &settings).settings
    };
    let mut world = List::Sidebar.opened(a_family());
    let mut opens = |v2: &str, keys: &str, key: rune::KeyEvent| {
        world.daemon.emit(SettingsUpdatedMessage {
            settings: with(v2, keys),
            ..SettingsUpdatedMessage::default()
        });
        world.settle();
        assert!(!has(&world, list));
        world.gesture(|app| app.key(key.clone()));
        let opened = has(&world, list);
        if opened {
            world.gesture(|app| app.key(key));
        }
        world.gesture(|app| app.key(chord(Action::UiShowShortcuts)));
        let told = has(&world, "shortcut.sidebar.agentList");
        press(&mut world, Key::Escape);
        (opened, told)
    };
    let own = key_event(
        &match attn_app::Keymap::from_setting(Some(custom), platform())
            .binding(&Action::SidebarAgentList)
        {
            Some(attn_app::Binding::Chord(chord)) => chord,
            other => panic!("{other:?}"),
        },
    );
    assert_eq!(opens("true", "", all_agents.clone()), (false, false));
    assert_eq!(opens("false", "", all_agents.clone()), (true, true));
    assert_eq!(opens("true", "", all_agents.clone()), (false, false));
    assert_eq!(opens("true", custom, own.clone()), (true, true));
    assert_eq!(opens("false", custom, own), (true, true));
}
