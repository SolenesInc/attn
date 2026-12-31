use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    AsksUpdatedMessage, BotsUpdatedMessage, Desktop, InitialStateMessage, Profile, ProfileID,
    Session, SessionDelegationRole, SessionStateChangedMessage,
};
use attn_testkit::tree::{below, pane as leaf, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::Value;

use super::asks::{ask, cache_store};
use super::bots::{bot, bot_session, with_bots};
use super::keys::press;
use super::queue::turn;
use super::sidebar::{pane, session};

const BOTS: [(&str, &str); 5] = [
    ("iris", "Iris"),
    ("atlas", "Atlas"),
    ("wren", "Wren"),
    ("juno", "Juno"),
    ("nils", "Nils"),
];

/// A row of every bot in `BOTS` at rest, then a waiting agent with a role and a working one
/// without.
fn a_row_of_bots_and_agents() -> World {
    let ids = BOTS.iter().map(|(id, _)| *id).chain(["builder", "scout"]);
    bots_and_agents_in(row(ids.map(leaf)))
}

fn bots_and_agents_in(tree: Value) -> World {
    let mut sessions: Vec<Session> = BOTS
        .iter()
        .map(|(id, name)| bot_session(id, id, name, "idle"))
        .collect();
    sessions.push(Session {
        delegation_role: Some(SessionDelegationRole {
            name: "Builder".into(),
            ..SessionDelegationRole::default()
        }),
        ..turn("builder", 5)
    });
    sessions.push(session("scout", "working"));
    let desktop = Desktop {
        id: "work/desktop_1".into(),
        profile_id: ProfileID::new("work"),
        name: "Work".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "scout".into(),
        panes: (sessions.iter())
            .map(|s| pane("work/desktop_1", s.id.as_str(), s.id.as_str()))
            .collect(),
        revision: 1,
        ..Desktop::default()
    };
    let initial = InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![desktop]),
        sessions: Some(sessions),
        bots: Some(BOTS.map(|(id, name)| bot(id, name, id)).to_vec()),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(
        Daemon::scripted().state(with_bots(initial, true)),
        (2000.0, 900.0),
    );
    world.open_desktop();
    world
}

/// Iris is busy, Atlas has two messages, a worker runs for Wren, Juno asks, and Nils has nothing.
fn give_the_bots_something_to_show(world: &mut World) {
    set_iris_and_wren_to_work(world);
    bring_messages_and_a_question(world);
}

fn set_iris_and_wren_to_work(world: &mut World) {
    let changed = |session| SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    };
    let iris = bot_session("iris", "iris", "Iris", "working");
    let worker = Session {
        worker_of: Some("wren".into()),
        hidden: Some(true),
        ..session("w-wren", "working")
    };
    world.daemon.emit(changed(iris));
    world.daemon.emit(changed(worker));
    world.settle();
}

fn bring_messages_and_a_question(world: &mut World) {
    let mut bots = BOTS.map(|(id, name)| bot(id, name, id)).to_vec();
    bots[1].unread = Some(2);
    bots[3].unread = Some(1);
    world.daemon.emit(BotsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        bots,
        ..BotsUpdatedMessage::new()
    });
    let asks = vec![ask("a-1", "juno", "Friday?", 1, cache_store().parts)];
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks,
        ..AsksUpdatedMessage::new()
    });
    world.settle();
}

fn said(world: &World, key: String) -> String {
    let element = world.screen().get(Target::key(&key));
    element.value.unwrap_or_default()
}

#[test]
fn a_bot_says_its_own_signs_in_the_title_bar_the_overview_and_the_agents_list() {
    let mut world = a_row_of_bots_and_agents();
    give_the_bots_something_to_show(&mut world);
    let signs = [
        ("iris", "busy"),
        ("atlas", "2 unread messages"),
        ("wren", "working in the background"),
        ("juno", "a question for you"),
    ];

    for (id, sign) in signs {
        assert_eq!(said(&world, format!("shelf.entry.{id}")), sign);
    }
    assert_eq!(said(&world, "shelf.entry.nils".into()), "idle");
    let builder = said(&world, "shelf.entry.builder".into());
    assert_eq!(builder, "on screen, needs you");
    assert_eq!(said(&world, "shelf.entry.scout".into()), "current");

    press(&mut world, &Action::DesktopOverview);
    for (id, sign) in signs {
        assert_eq!(said(&world, format!("overview.miniature.{id}")), sign);
    }
    let builder = said(&world, "overview.miniature.builder".into());
    assert_eq!(builder, "on screen, needs you");
    press(&mut world, &Action::DesktopOverview);

    press(&mut world, &Action::UiActionMenu);
    for (id, sign) in signs.into_iter().chain([("nils", "idle")]) {
        let row = format!("palette.row.agent:{id}");
        assert_eq!(said(&world, row.clone()), sign);
        let word = Target::key(format!("{row}.status"));
        assert!(world.screen().find(word).is_none(), "{id} has no word");
    }
    for (id, word) in [("builder", "waiting"), ("scout", "working")] {
        let row = format!("palette.row.agent:{id}");
        assert_eq!(said(&world, row.clone()), word);
        let shown = world.screen().get(Target::key(format!("{row}.status")));
        assert_eq!(shown.name.unwrap_or_default().to_lowercase(), word);
    }
}

#[test]
fn a_bot_that_waits_for_approval_says_so_in_the_agents_list() {
    let mut world = a_row_of_bots_and_agents();
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            turn_owed: Some(true),
            ..bot_session("nils", "nils", "Nils", "pending_approval")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    let entry = said(&world, "shelf.entry.nils".into());
    assert_eq!(entry, "pending approval");

    press(&mut world, &Action::UiActionMenu);
    let word = world
        .screen()
        .get(Target::key("palette.row.agent:nils.status"));
    assert_eq!(word.name.unwrap_or_default().to_lowercase(), "approval");
}

#[test]
fn the_box_under_a_bots_name_says_what_the_bot_has_for_the_person() {
    let mut world = a_row_of_bots_and_agents();
    give_the_bots_something_to_show(&mut world);
    world.gesture(|app| {
        let entry = app.runtime.find("shelf.entry.juno");
        app.move_to(entry.expect("the bot's name is in the title bar"));
    });
    world.advance(Duration::from_secs(1));
    let picture = world.screen().get(Target::key("shelf.peek.bot"));
    assert_eq!(picture.name.as_deref(), Some("a question for you"));
}

#[test]
fn the_question_of_a_busy_bot_behind_another_tile_shows_on_the_columns_name() {
    let mut world = bots_and_agents_in(row([
        below(leaf("nils"), leaf("juno")),
        leaf("iris"),
        leaf("atlas"),
        leaf("wren"),
        leaf("builder"),
        leaf("scout"),
    ]));
    let question = Target::key("shelf.entry.nils.ask.0");
    assert!(world.screen().find(question.clone()).is_none());

    world.daemon.emit(SessionStateChangedMessage {
        session: bot_session("juno", "juno", "Juno", "working"),
        ..SessionStateChangedMessage::new()
    });
    bring_messages_and_a_question(&mut world);
    assert!(world.screen().find(question).is_some());
}

#[test]
fn a_bots_name_in_the_title_bar_stays_where_it_is_when_its_signs_come() {
    let mut world = a_row_of_bots_and_agents();
    let places = |world: &World| {
        BOTS.map(|(id, _)| {
            let entry = world.runtime().presented(&format!("shelf.entry.{id}"));
            entry.expect("the bot's name is in the title bar").0
        })
    };
    world.advance(Duration::from_secs(2));
    let before = places(&world);
    give_the_bots_something_to_show(&mut world);
    world.advance(Duration::from_secs(2));
    assert_eq!(places(&world), before);
}

#[test]
fn a_window_with_bots_in_its_title_bar_paints_only_while_one_works() {
    let mut world = a_row_of_bots_and_agents();
    bring_messages_and_a_question(&mut world);
    world.advance(Duration::from_secs(2));
    let paints = world.runtime().paint_count();
    for _ in 0..30 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(world.runtime().paint_count(), paints);

    set_iris_and_wren_to_work(&mut world);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime().paint_count() > paints);
}
