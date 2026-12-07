use std::time::Duration;

use attn_testkit::{Daemon, Marker, Target, World};

fn facts(world: &World) -> Vec<String> {
    world
        .screen()
        .children(Target::key("migration-failure.facts"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn launch(marker: Marker) -> World {
    let daemon = Daemon::scripted();
    daemon.fail_migration(marker);
    World::start(daemon)
}

#[test]
fn a_failed_migration_stops_the_app_on_its_details_instead_of_retrying_the_daemon() {
    let mut world = launch(Marker::Text(
        r#"{"error":"conversion aborted","database_path":"/tmp/attn/attn.db"}"#,
    ));
    let marker = world.daemon.migration_marker().display().to_string();

    assert_eq!(
        world
            .screen()
            .find(Target::key("migration-failure.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("attn seems broken after migration")
    );
    assert_eq!(
        facts(&world),
        [
            "Database: /tmp/attn/attn.db".to_owned(),
            "Error: conversion aborted".to_owned(),
            format!("Failure marker: {marker}"),
        ]
    );
    world.advance(Duration::from_secs(60));
    assert_eq!(world.daemon.starts(), 1);
    assert_eq!(world.daemon.attempts(), 0);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_marker_the_app_cannot_read_still_stops_it_and_says_why() {
    let world = launch(Marker::Unreadable);

    let facts = facts(&world);
    assert_eq!(facts.len(), 2, "{facts:?}");
    assert!(
        facts[0].starts_with("Marker could not be read: "),
        "{facts:?}"
    );
    assert_eq!(world.daemon.starts(), 1);
}

#[test]
fn a_path_with_backticks_is_drawn_and_named_as_written() {
    let path = "/Users/u/.attn/attn`previous`.db";
    let world = launch(Marker::Text(&format!(
        r#"{{"error":"conversion aborted","database_path":"{path}"}}"#
    )));

    let drawn = world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("migration-failure.fact.0/"))
        .filter_map(|e| e.text)
        .collect::<Vec<_>>();
    assert_eq!(drawn.last().map(String::as_str), Some(path), "{drawn:?}");
    assert_eq!(
        world
            .screen()
            .find(Target::key("migration-failure.fact.0"))
            .and_then(|n| n.name),
        Some(format!("Database: {path}"))
    );
}
