use attn_protocol::SeedTransitionResultMessage;
use attn_testkit::{Request, Target, World};

use super::*;

const STATE: &str = "garden.head.state";

fn status(seed: Seed, status: &str) -> Seed {
    with(seed, |s| s.status = status.into())
}

fn page(seeds: Vec<Seed>, title: &str) -> World {
    let mut world = open_garden(seeds);
    open_row(&mut world, title);
    world
}

fn moves(world: &World) -> Vec<String> {
    world
        .screen()
        .all(Target::role("menu-item"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn focused_key(world: &World) -> Option<String> {
    focused(world).and_then(|n| n.key)
}

fn answer(world: &mut World, error: Option<&str>) {
    let request: Request = world
        .daemon
        .sent_of("seed_transition")
        .last()
        .unwrap()
        .clone();
    world.daemon.reply_to(
        &request,
        SeedTransitionResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            success: error.is_none(),
            error: error.map(str::to_owned),
            ..SeedTransitionResultMessage::new()
        },
    );
    world.settle();
}

fn alert(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::role("alert"))
        .and_then(|n| n.name)
}

#[test]
fn harvests_from_the_state_label_with_what_got_done() {
    let world = &mut page(
        vec![status(seed("s-grow11", "growing work"), "growing")],
        "growing work",
    );

    world.gesture(|app| app.click(Target::key(STATE)));
    assert_eq!(
        moves(world),
        ["Park…", "Harvest…", "Wither…", "Replant…"],
        "{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::role("menu-item").name("Harvest…")));
    assert!(moves(world).is_empty());
    assert_eq!(
        focused_key(world).as_deref(),
        Some("garden.state.harvest.field")
    );

    key(world, Key::Enter);
    assert!(world.daemon.sent_of("seed_transition").is_empty());
    assert_eq!(
        alert(world).as_deref(),
        Some("harvesting s-grow11 records what got done")
    );

    world.gesture(|app| app.type_text("shipped it"));
    key(world, Key::Enter);
    let sent = world.daemon.sent_of("seed_transition");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["seed_id"], "s-grow11");
    assert_eq!(sent[0]["verb"], "harvest");
    assert_eq!(sent[0]["reason"], "shipped it");
    assert!(sent[0].get("force").is_none());
    answer(world, None);

    assert!(
        world
            .screen()
            .find(Target::key("garden.state.harvest.field"))
            .is_none()
    );
    assert_eq!(focused_key(world).as_deref(), Some(STATE));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn shows_why_the_daemon_refuses_to_close_a_plot() {
    let world = &mut page(vec![plot("s-plot11", "open plot", "")], "open plot");

    world.gesture(|app| app.click(Target::key(STATE)));
    world.gesture(|app| app.click(Target::role("menu-item").name("Wither…")));
    key(world, Key::Enter);
    let sent = world.daemon.sent_of("seed_transition");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["verb"], "wither");
    assert!(sent[0].get("reason").is_none());
    answer(world, Some("plot s-plot11 has open children"));

    assert_eq!(
        alert(world).as_deref(),
        Some("plot s-plot11 has open children")
    );
    assert_eq!(
        focused_key(world).as_deref(),
        Some("garden.state.wither.field")
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn offers_a_parked_seed_the_moves_out_of_parked_and_escape_gives_the_keyboard_back_to_open_it_again()
 {
    let world = &mut page(
        vec![status(seed("s-park11", "paused work"), "parked")],
        "paused work",
    );
    let offered = ["Harvest…", "Wither…", "Replant…"];

    world.gesture(|app| app.click(Target::key(STATE)));
    assert_eq!(moves(world), offered);
    key(world, Key::Escape);
    assert!(moves(world).is_empty());
    assert_eq!(focused_key(world).as_deref(), Some(STATE));

    key(world, Key::Text(" ".into()));
    assert_eq!(moves(world), offered);
    assert!(world.runtime_is_at_rest());
}
