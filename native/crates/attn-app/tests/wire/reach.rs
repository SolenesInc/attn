use std::collections::BTreeSet;

use attn_testkit::{Daemon, Target, World};

use super::sidebar::{desktop, pane, session, state};

/// The buttons on screen that Tab never reaches: the keys of every enabled button, less those
/// that held the keyboard while Tab walked the window once round.
pub(super) fn unreached_by_tab(world: &mut World) -> Vec<String> {
    let buttons: BTreeSet<String> = world
        .screen()
        .all(Target::role("button"))
        .into_iter()
        .filter(|n| !n.is("disabled"))
        .filter_map(|n| n.key)
        .collect();
    let mut reached = BTreeSet::new();
    let mut first = None;
    for _ in 0..(buttons.len() * 3 + 20) {
        world.gesture(|app| app.press("tab"));
        let Some(key) = world.screen().focused().and_then(|n| n.key) else {
            continue;
        };
        if first.as_ref() == Some(&key) {
            break;
        }
        first.get_or_insert_with(|| key.clone());
        reached.insert(key);
    }
    buttons.difference(&reached).cloned().collect()
}

fn two_desktops_with_agents() -> attn_protocol::InitialStateMessage {
    let mut desktops = vec![
        desktop("d1", "a", "API", vec![pane("d1", "p1", "api")]),
        desktop("d2", "b", "Web", vec![pane("d2", "p2", "web")]),
    ];
    for (slot, d) in desktops.iter_mut().enumerate() {
        d.shortcut_slot = Some(slot as i64 + 1);
    }
    state(
        vec![session("api", "working"), session("web", "waiting_input")],
        desktops,
    )
}

#[test]
fn tab_reaches_every_button_at_home_in_the_collapsed_rail_and_in_the_queue_flow() {
    let mut world = World::start(Daemon::scripted().state(two_desktops_with_agents()));
    assert_eq!(unreached_by_tab(&mut world), Vec::<String>::new());

    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    assert_eq!(unreached_by_tab(&mut world), Vec::<String>::new());

    world.gesture(|app| app.click(Target::role("button").name("Show sidebar")));
    world.gesture(|app| app.click(Target::role("button").name("Switch to queue flow")));
    assert_eq!(unreached_by_tab(&mut world), Vec::<String>::new());
}

#[test]
fn tab_reaches_every_button_of_the_desktop_sidebar_and_title_bar() {
    let mut world = World::start(Daemon::scripted().state(two_desktops_with_agents()));
    world.open_desktop();

    assert_eq!(unreached_by_tab(&mut world), Vec::<String>::new());
}
