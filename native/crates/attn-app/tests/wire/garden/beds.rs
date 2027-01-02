use attn_protocol::{
    Ask, GardenBed, GardenBedDeleteResultMessage, GardenBedSaveResultMessage,
    GardenBedsUpdatedMessage, InitialStateMessage, PartyView, ProfileID, Seed,
    SeedBedSetResultMessage, SeedPlotProgress, Session,
};
use attn_testkit::{Daemon, Request, Target, message};
use rune::{Key, KeyEvent, Mods};

use super::*;

fn bed(id: &str, name: &str, repos: &[&str]) -> GardenBed {
    GardenBed {
        id: id.into(),
        profile_id: ProfileID::new(PROFILE),
        name: name.into(),
        slug: name.to_lowercase().replace(' ', "-"),
        note: None,
        repos: repos.iter().map(|r| (*r).to_owned()).collect(),
        created_at: "2026-11-13T09:00:00Z".into(),
        updated_at: "2026-11-13T09:00:00Z".into(),
    }
}

fn beds_daemon(
    beds: Vec<GardenBed>,
    seeds: Vec<Seed>,
    sessions: Vec<Session>,
    asks: Vec<Ask>,
) -> Daemon {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        asks: Some(asks),
        garden_beds: Some(beds.clone()),
        ..initial(seeds.clone(), sessions.clone())
    });
    attach_garden_handlers(&daemon, seeds, sessions, beds);
    daemon
}

fn text_key(ch: &str) -> KeyEvent {
    KeyEvent {
        key: Key::Text(ch.into()),
        mods: Mods::default(),
    }
}

fn plain_key(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

#[test]
fn fullscreen_list_separates_automations_filters_beds_and_lenses_and_shows_pulse() {
    let beds = vec![
        bed("b-attn01", "attn", &["attn"]),
        bed("b-pay001", "Payments", &["payments-api"]),
    ];
    let waiting_session = Session {
        id: attn_protocol::SessionID::new("sess-wait"),
        label: "garden-cleanup".into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::WaitingInput,
        turn_owed: Some(true),
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    };
    let working_session = Session {
        id: attn_protocol::SessionID::new("sess-work"),
        label: "checkout-worker".into(),
        agent: "codex".into(),
        state: attn_protocol::SessionState::Working,
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    };

    let waiting_seed = with(seed("s-wait01", "Garden beds & lenses"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
        s.pulse = Some("Awaiting UI sign-off".into());
        s.tender = Some(PartyView {
            name: "garden-cleanup".into(),
            r#ref: attn_protocol::PartyRef::new("session:sess-wait"),
            session_id: Some(attn_protocol::SessionID::new("sess-wait")),
        });
    });
    let live_seed = with(seed("s-live01", "Idempotent Stripe retries"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.bed_id = Some("b-pay001".into());
        s.bed = Some("Payments".into());
        s.pulse = Some("Running integration suite".into());
        s.tender = Some(PartyView {
            name: "checkout-worker".into(),
            r#ref: attn_protocol::PartyRef::new("session:sess-work"),
            session_id: Some(attn_protocol::SessionID::new("sess-work")),
        });
    });
    let quiet_seed = with(seed("s-quiet1", "Detached HEAD sweep guard"), |s| {
        s.status = "growing".into();
        s.claimed = false;
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
    });
    let unassigned_ready = with(seed("s-un0001", "Tax docs cleanup"), |s| {
        s.ready = true;
    });
    let auto_seed = with(seed("s-auto01", "Daily main review"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.automation_id = Some(42);
        s.pulse = Some("Scanning 6 commits".into());
    });

    let mut world = open_garden_on_now(
        beds_daemon(
            beds,
            vec![
                waiting_seed,
                live_seed,
                quiet_seed,
                unassigned_ready,
                auto_seed,
            ],
            vec![waiting_session, working_session],
            Vec::new(),
        ),
        TWO_COLUMNS,
    );
    world.gesture(|app| app.key(board()));

    assert!(world.screen().find(Target::key("garden.beds")).is_some());
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed.b-attn01"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed.b-pay001"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed.unassigned"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed.automations"))
            .is_some()
    );

    assert!(has_row(&world, "Garden beds & lenses"));
    assert!(has_row(&world, "Idempotent Stripe retries"));
    assert!(!has_row(&world, "Detached HEAD sweep guard"));
    assert!(!has_row(&world, "Tax docs cleanup"));
    assert!(!has_row(&world, "Daily main review"));
    assert!(row_says(&world, "s-wait01", "Awaiting UI sign-off"));
    assert!(
        world
            .screen()
            .find(Target::key("garden.group.waiting"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.group.rest"))
            .is_some()
    );

    world.gesture(|app| app.click(Target::key("garden.lens.triage")));
    assert!(has_row(&world, "Detached HEAD sweep guard"));
    assert!(has_row(&world, "Tax docs cleanup"));
    assert!(!has_row(&world, "Garden beds & lenses"));
    assert!(!has_row(&world, "Daily main review"));

    world.gesture(|app| app.click(Target::key("garden.lens.all")));
    assert!(has_row(&world, "Garden beds & lenses"));
    assert!(has_row(&world, "Idempotent Stripe retries"));
    assert!(has_row(&world, "Detached HEAD sweep guard"));
    assert!(has_row(&world, "Tax docs cleanup"));
    assert!(!has_row(&world, "Daily main review"));

    world.gesture(|app| app.click(Target::key("garden.bed.b-pay001")));
    assert_eq!(rows(&world), vec!["Idempotent Stripe retries"]);

    world.gesture(|app| app.click(Target::key("garden.bed.automations")));
    assert_eq!(rows(&world), vec!["Daily main review"]);

    world.gesture(|app| app.click(Target::key("garden.bed.all")));
    open_row(&mut world, "Garden beds & lenses");
    assert!(
        world
            .screen()
            .find(Target::key("garden.head.bed"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.head.pulse"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.head.pulse.session"))
            .is_some()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_bed_dialog_creates_edits_and_removes_beds_over_ws() {
    let existing = bed("b-attn01", "attn", &["attn"]);
    let daemon = beds_daemon(
        vec![existing.clone()],
        vec![seed("s-one001", "Seed one")],
        Vec::new(),
        Vec::new(),
    );
    daemon.on("garden_bed_save", |r: &Request| {
        let name = r["name"].as_str().unwrap_or("").to_owned();
        let id = r["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| "b-new001".to_owned());
        message(GardenBedSaveResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            bed: Some(GardenBed {
                id,
                profile_id: ProfileID::new(PROFILE),
                name: name.clone(),
                slug: name.to_lowercase(),
                note: r["note"].as_str().map(str::to_owned),
                repos: r["repos"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                created_at: "2026-11-13T09:00:00Z".into(),
                updated_at: "2026-11-13T09:00:00Z".into(),
            }),
            ..GardenBedSaveResultMessage::new()
        })
    });
    daemon.on("garden_bed_delete", |r: &Request| {
        message(GardenBedDeleteResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            unassigned_seeds: Some(0),
            ..GardenBedDeleteResultMessage::new()
        })
    });

    let mut world = open_garden_on_now(daemon, TWO_COLUMNS);
    world.gesture(|app| app.key(board()));
    world.gesture(|app| app.click(Target::key("garden.beds.add")));
    assert!(world.screen().find(Target::key("dialog")).is_some());

    world.gesture(|app| app.type_text("Relay"));
    world.gesture(|app| app.click(Target::key("dialog/dialog.body/repos")));
    world.gesture(|app| {
        app.type_text("cloud-relay");
        app.key(plain_key(Key::Enter));
        app.type_text("/work/payments,eu");
    });
    assert!(world.daemon.sent_of("garden_bed_save").is_empty());
    world.gesture(|app| app.click(Target::key("tile.dialog:yes")));

    let sent = world.daemon.sent_of("garden_bed_save");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].get("id").is_none() || sent[0]["id"].is_null());
    assert_eq!(sent[0]["name"], "Relay");
    assert_eq!(
        sent[0]["repos"],
        serde_json::json!(["cloud-relay", "/work/payments,eu"])
    );
    assert!(world.screen().find(Target::key("dialog")).is_none());

    world.daemon.emit(GardenBedsUpdatedMessage {
        profile_id: ProfileID::new(PROFILE),
        beds: vec![
            existing.clone(),
            bed("b-new001", "Relay", &["cloud-relay", "/work/payments,eu"]),
        ],
        ..GardenBedsUpdatedMessage::new()
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed.b-new001"))
            .is_some()
    );

    let [x, y, w, h] = world
        .screen()
        .bounds(Target::key("garden.bed.b-new001"))
        .unwrap();
    world.gesture(|app| app.move_to((x + w * 0.5, y + h * 0.5)));
    world.gesture(|app| app.click(Target::key("garden.bed.b-new001.edit")));
    assert_eq!(
        world
            .screen()
            .get(Target::role("text-input").name("Name"))
            .value
            .as_deref(),
        Some("Relay")
    );
    assert_eq!(
        world
            .screen()
            .get(Target::role("multiline-text-input").name("Repositories (optional)"))
            .value
            .as_deref(),
        Some("cloud-relay\n/work/payments,eu")
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.dialog:button.remove"))
            .is_some()
    );

    world.gesture(|app| app.type_text("Cloud Relay"));
    world.gesture(|app| app.click(Target::key("tile.dialog:yes")));
    let saves = world.daemon.sent_of("garden_bed_save");
    assert_eq!(saves.len(), 2);
    assert_eq!(saves[1]["id"], "b-new001");
    assert_eq!(saves[1]["name"], "Cloud Relay");
    assert_eq!(saves[1]["repos"], sent[0]["repos"]);
    assert!(world.screen().find(Target::key("dialog")).is_none());

    world.gesture(|app| app.move_to((x + w * 0.5, y + h * 0.5)));
    world.gesture(|app| app.click(Target::key("garden.bed.b-new001.edit")));
    world.gesture(|app| app.click(Target::key("tile.dialog:button.remove")));

    let deleted = world.daemon.sent_of("garden_bed_delete");
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0]["id"], "b-new001");
    assert!(world.screen().find(Target::key("dialog")).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_bed_dialog_waits_for_the_home_and_shows_why_it_refused() {
    let held = bed("b-attn01", "attn", &["attn"]);
    let daemon = beds_daemon(
        vec![held.clone()],
        vec![seed("s-one001", "Seed one")],
        Vec::new(),
        Vec::new(),
    );
    daemon.answer_in_turn("garden_bed_save", [attn_testkit::Answer::Hold]);
    daemon.answer_in_turn("garden_bed_delete", [attn_testkit::Answer::Hold]);
    let mut world = open_garden_on_now(daemon, TWO_COLUMNS);
    world.gesture(|app| app.key(board()));
    let [x, y, w, h] = (world.screen())
        .bounds(Target::key("garden.bed.b-attn01"))
        .unwrap();
    world.gesture(|app| app.move_to((x + w * 0.5, y + h * 0.5)));
    world.gesture(|app| app.click(Target::key("garden.bed.b-attn01.edit")));
    let said = |world: &World| world.screen().find(Target::role("alert"))?.name;
    let is_disabled = |world: &World, key: &str| {
        let states = world.screen().get(Target::key(key)).states;
        states.iter().any(|state| state == "disabled")
    };
    let name = |world: &World| {
        (world.screen())
            .get(Target::role("text-input").name("Name"))
            .value
    };

    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
        app.click(Target::key("tile.dialog:yes"));
    });
    assert_eq!(said(&world).as_deref(), Some("Enter a value"));
    assert!(world.daemon.sent_of("garden_bed_save").is_empty());

    world.gesture(|app| app.type_text("Payments"));
    world.gesture(|app| app.click(Target::key("tile.dialog:yes")));
    for key in [
        "tile.dialog:yes",
        "tile.dialog:button.remove",
        "tile.dialog:cancel",
    ] {
        assert!(is_disabled(&world, key), "{key} waits for the home");
    }
    world.gesture(|app| app.click(Target::key("tile.dialog:button.remove")));
    assert!(
        world.daemon.sent_of("garden_bed_delete").is_empty(),
        "one answer at a time"
    );
    let save = world.daemon.sent_of("garden_bed_save").remove(0);
    world.daemon.reply_to(
        &save,
        GardenBedSaveResultMessage {
            request_id: save["request_id"].as_str().unwrap().into(),
            success: false,
            error: Some("a bed named Payments exists".into()),
            ..GardenBedSaveResultMessage::new()
        },
    );
    world.settle();
    assert_eq!(said(&world).as_deref(), Some("a bed named Payments exists"));
    assert_eq!(name(&world).as_deref(), Some("Payments"));

    world.gesture(|app| app.click(Target::key("tile.dialog:button.remove")));
    let remove = world.daemon.sent_of("garden_bed_delete").remove(0);
    world.daemon.reply_to(
        &remove,
        GardenBedDeleteResultMessage {
            request_id: remove["request_id"].as_str().unwrap().into(),
            success: false,
            error: Some("the store is busy".into()),
            ..GardenBedDeleteResultMessage::new()
        },
    );
    world.settle();
    assert_eq!(said(&world).as_deref(), Some("the store is busy"));
    assert_eq!(name(&world).as_deref(), Some("Payments"));

    world.daemon.emit(GardenBedsUpdatedMessage {
        profile_id: ProfileID::new(PROFILE),
        beds: Vec::new(),
        ..GardenBedsUpdatedMessage::new()
    });
    world.settle();
    assert!(
        world.screen().find(Target::key("dialog")).is_none(),
        "a bed removed elsewhere takes its dialog with it"
    );
}

#[test]
fn the_b_key_assigns_bed_over_ws_and_board_scopes_by_bed() {
    let beds = vec![
        bed("b-attn01", "attn", &["attn"]),
        bed("b-pay001", "Payments", &["payments-api"]),
    ];
    let s1 = with(seed("s-one001", "Card one"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
        s.pulse = Some("Testing shortcut".into());
    });
    let s2 = with(seed("s-two002", "Card two"), |s| {
        s.status = "planted".into();
        s.ready = true;
        s.bed_id = Some("b-pay001".into());
        s.bed = Some("Payments".into());
    });
    let auto = with(seed("s-auto01", "Nightly job"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.automation_id = Some(9);
    });
    let daemon = beds_daemon(beds, vec![s1.clone(), s2, auto], Vec::new(), Vec::new());
    daemon.on("seed_bed_set", move |r: &Request| {
        let mut updated = s1.clone();
        updated.bed_id = r["bed_id"].as_str().map(str::to_owned);
        updated.bed = Some("Payments".into());
        message(SeedBedSetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seed: Some(updated),
            ..SeedBedSetResultMessage::new()
        })
    });

    let mut world = open_garden_on_now(daemon, TWO_COLUMNS);
    world.gesture(|app| app.key(board()));
    open_row(&mut world, "Card one");
    world.gesture(|app| app.key(text_key("b")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-picker"))
            .is_some()
    );
    world.gesture(|app| app.click(Target::key("garden.bed-picker.item.b-pay001")));
    let assigns = world.daemon.sent_of("seed_bed_set");
    assert_eq!(assigns.len(), 1);
    assert_eq!(assigns[0]["seed_id"], "s-one001");
    assert_eq!(assigns[0]["bed_id"], "b-pay001");
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-picker"))
            .is_none()
    );

    click(&mut world, "board");
    assert!(world.screen().find(Target::key("garden.beds")).is_some());
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.card.s-one001"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.card.s-two002"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.card.s-auto01"))
            .is_none()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.pulse.s-one001"))
            .is_some()
    );

    world.gesture(|app| app.click(Target::key("garden.bed.b-pay001")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.card.s-one001"))
            .is_none()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.card.s-two002"))
            .is_some()
    );

    world.gesture(|app| app.click(Target::key("garden.bed.automations")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.card.s-auto01"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.card.s-two002"))
            .is_none()
    );

    world.gesture(|app| app.key(plain_key(Key::Down)));
    world.gesture(|app| app.key(text_key("b")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-picker"))
            .is_none()
    );

    world.gesture(|app| app.click(Target::key("garden.bed.b-pay001")));
    world.gesture(|app| app.key(plain_key(Key::Down)));
    world.gesture(|app| app.key(text_key("b")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-picker"))
            .is_some()
    );
    world.gesture(|app| app.key(plain_key(Key::Escape)));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-picker"))
            .is_none()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn dock_shows_bed_chips_and_now_all_toggle_and_plot_bubbles_child_waiting() {
    let beds = vec![
        bed("b-attn01", "attn", &["attn"]),
        bed("b-mob001", "Mobile", &["mobile"]),
    ];
    let plot_seed = with(plot("s-plot01", "Auth rollout", ""), |s| {
        s.status = "planted".into();
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
        s.plot_progress = Some(SeedPlotProgress {
            total: 2,
            done: 1,
            growing: 1,
            ..SeedPlotProgress::default()
        });
    });
    let child_ask = with(part_of("s-plot01", "s-kid001", "Confirm prod key"), |s| {
        s.status = "planted".into();
        s.claimed = false;
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
    });
    let open_ask = Ask {
        id: "ask-1".into(),
        seed_id: Some("s-kid001".into()),
        subject: "Approve key rotation?".into(),
        ..Ask::default()
    };
    let ready_mobile = with(seed("s-mob001", "Swipe to settle"), |s| {
        s.ready = true;
        s.bed_id = Some("b-mob001".into());
        s.bed = Some("Mobile".into());
    });

    let mut world = open_garden_on_now(
        beds_daemon(
            beds,
            vec![plot_seed, child_ask, ready_mobile],
            Vec::new(),
            vec![open_ask],
        ),
        DOCKED,
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.dock.beds"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.dock.lens"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.group.waiting"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.group.rest"))
            .is_none()
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.dock.bed.b-attn01"))
            .description
            .as_deref(),
        Some("Waiting on you")
    );
    assert!(has_row(&world, "Auth rollout"));
    assert!(!has_row(&world, "Swipe to settle"));

    world.gesture(|app| app.click(Target::key("garden.dock.lens")));
    assert!(has_row(&world, "Auth rollout"));
    assert!(has_row(&world, "Swipe to settle"));

    world.gesture(|app| app.click(Target::key("garden.dock.bed.b-mob001")));
    assert_eq!(rows(&world), vec!["Swipe to settle"]);
    assert!(world.runtime_rests_for(std::time::Duration::from_secs(30)));
}

#[test]
fn virtualizes_large_gardens_and_rebuilds_only_one_changed_row_and_card() {
    let beds = vec![bed("b-attn01", "attn", &["attn"])];
    let seeds: Vec<Seed> = (0..250)
        .map(|i| {
            with(
                seed(&format!("s-v2r{i:03}"), &format!("Large seed {i}")),
                |s| {
                    s.ready = true;
                    s.bed_id = Some("b-attn01".into());
                    s.bed = Some("attn".into());
                },
            )
        })
        .collect();
    let mut world = open_garden_on_now(
        beds_daemon(beds, seeds.clone(), Vec::new(), Vec::new()),
        TWO_COLUMNS,
    );
    world.gesture(|app| app.key(board()));
    let before_all = attn_app::garden::rows_built();
    world.gesture(|app| app.click(Target::key("garden.lens.all")));
    let built_initial = attn_app::garden::rows_built() - before_all;
    assert!(
        built_initial > 0 && built_initial < 80,
        "expected virtualized list to build only visible rows, built {built_initial}"
    );

    let before_change = attn_app::garden::rows_built();
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: seeds.iter().map(|s| s.id.clone()).collect(),
        seeds: vec![with(seeds[2].clone(), |s| {
            s.pulse = Some("Updated pulse".into());
        })],
        total: 250,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(attn_app::garden::rows_built() - before_change, 1);

    click(&mut world, "board");
    let before_board = attn_app::garden::rows_built();
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: seeds.iter().map(|s| s.id.clone()).collect(),
        seeds: vec![with(seeds[1].clone(), |s| {
            s.pulse = Some("Board pulse".into());
        })],
        total: 250,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(attn_app::garden::rows_built() - before_board, 1);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keyboard_picker_assigns_root_for_child_clears_and_walks_with_jk() {
    let beds = vec![
        bed("b-attn01", "attn", &["attn"]),
        bed("b-pay001", "Payments", &["payments-api"]),
    ];
    let plot_seed = with(plot("s-plot01", "Checkout plot", ""), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
        s.plot_progress = Some(SeedPlotProgress {
            total: 1,
            growing: 1,
            ..SeedPlotProgress::default()
        });
    });
    let child = with(part_of("s-plot01", "s-kid001", "Webhook step"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
    });
    let quiet_other = with(seed("s-pay009", "Ready billing task"), |s| {
        s.ready = true;
        s.bed_id = Some("b-pay001".into());
        s.bed = Some("Payments".into());
    });
    let daemon = beds_daemon(
        beds,
        vec![plot_seed.clone(), child, quiet_other],
        Vec::new(),
        Vec::new(),
    );
    daemon.on("seed_bed_set", move |r: &Request| {
        let mut updated = plot_seed.clone();
        updated.bed_id = r["bed_id"].as_str().map(str::to_owned);
        message(SeedBedSetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seed: Some(updated),
            ..SeedBedSetResultMessage::new()
        })
    });

    let mut world = open_garden_on_now(daemon, TWO_COLUMNS);
    world.gesture(|app| app.key(board()));
    world.gesture(|app| app.click(Target::key("garden.bed.b-pay001")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.empty.show-all"))
            .is_some()
    );
    world.gesture(|app| app.click(Target::key("garden.empty.show-all")));
    assert!(has_row(&world, "Ready billing task"));

    world.gesture(|app| app.click(Target::key("garden.bed.all")));
    world.gesture(|app| app.key(text_key("j")));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("garden.row.s-plot01")
    );
    world.gesture(|app| app.key(text_key("j")));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("garden.row.s-pay009")
    );
    world.gesture(|app| app.key(text_key("k")));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("garden.row.s-plot01")
    );

    open_row(&mut world, "Checkout plot");
    world.gesture(|app| app.click(Target::key("garden.row.s-kid001")));
    assert_ne!(
        world.screen().get(Target::key("garden.head.bed")).role,
        "button"
    );
    world.gesture(|app| app.key(text_key("b")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-picker"))
            .is_some()
    );
    world.gesture(|app| app.key(plain_key(Key::Down)));
    world.gesture(|app| app.key(plain_key(Key::Enter)));
    let assigns = world.daemon.sent_of("seed_bed_set");
    assert_eq!(assigns.len(), 1);
    assert_eq!(assigns[0]["seed_id"], "s-plot01");
    assert_eq!(assigns[0]["bed_id"], "b-pay001");

    world.gesture(|app| app.key(text_key("b")));
    world.gesture(|app| app.click(Target::key("garden.bed-picker.clear")));
    let assigns = world.daemon.sent_of("seed_bed_set");
    assert_eq!(assigns.len(), 2);
    assert_eq!(assigns[1]["seed_id"], "s-plot01");
    assert!(assigns[1].get("bed_id").is_none() || assigns[1]["bed_id"].is_null());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn bed_search_autocomplete_pulse_session_jump() {
    let beds = vec![
        bed("b-attn01", "attn", &["attn"]),
        bed("b-pay001", "Cloud Payments", &["payments-api"]),
        bed("b-pay002", "Cloud Payments Express", &["payments-express"]),
    ];
    let s1 = with(seed("s-one001", "Auth work"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.bed_id = Some("b-attn01".into());
        s.bed = Some("attn".into());
        s.pulse = Some("Waiting on OAuth callback".into());
        s.tender = Some(PartyView {
            name: "auth-agent".into(),
            r#ref: attn_protocol::PartyRef::new("session:sess-1"),
            session_id: Some(attn_protocol::SessionID::new("sess-1")),
        });
    });
    let s2 = with(seed("s-two002", "Stripe retry"), |s| {
        s.ready = true;
        s.bed_id = Some("b-pay001".into());
        s.bed = Some("Cloud Payments".into());
    });
    let express = with(seed("s-exp001", "Express checkout"), |s| {
        s.bed_id = Some("b-pay002".into());
        s.bed = Some("Cloud Payments Express".into());
    });
    let sess = Session {
        id: attn_protocol::SessionID::new("sess-1"),
        label: "auth-agent".into(),
        state: attn_protocol::SessionState::WaitingInput,
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    };

    let mut world = open_garden_on_now(
        beds_daemon(
            beds.clone(),
            vec![s1.clone(), s2.clone(), express],
            vec![sess],
            Vec::new(),
        ),
        TWO_COLUMNS,
    );
    world.gesture(|app| app.key(board()));
    world.gesture(|app| app.click(Target::key("garden.bed.b-attn01")));
    world.gesture(|app| app.click(Target::key("garden.search.field")));
    world.gesture(|app| app.type_text("OAuth"));
    assert_eq!(rows(&world), vec!["Auth work"]);
    assert!(row_says(&world, "s-one001", "Waiting on OAuth callback"));
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("bed:payments");
    });
    assert!(has_row(&world, "Stripe retry"));
    assert!(has_row(&world, "Express checkout"));
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("bed:");
    });
    assert!(
        world
            .screen()
            .find(Target::key("garden.search.bed.b-pay001"))
            .is_some()
    );
    world.gesture(|app| app.click(Target::key("garden.search.bed.b-pay001")));
    assert_eq!(rows(&world), vec!["Stripe retry"]);
    world.gesture(|app| app.key(plain_key(Key::Enter)));
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.head.title"))
            .name
            .as_deref(),
        Some("Stripe retry")
    );
    assert!(has_row(&world, "Stripe retry"));

    world.gesture(|app| app.click(Target::key("garden.bed.b-attn01")));
    open_row(&mut world, "Auth work");
    world.gesture(|app| app.click(Target::key("garden.head.pulse.session")));
    assert!(world.screen().find(Target::key("garden.body")).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn bed_search_keeps_a_delegated_seed_in_its_root_automations_bed() {
    let run = with(plot("s-auto01", "Daily automation", ""), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.automation_id = Some(1);
    });
    let child = part_of(&run.id, "s-kid001", "Delegated work");
    let ordinary = seed("s-plain1", "Unassigned work");
    let mut world = open_garden_on_now(
        beds_daemon(
            Vec::new(),
            vec![run, child, ordinary],
            Vec::new(),
            Vec::new(),
        ),
        TWO_COLUMNS,
    );
    world.gesture(|app| app.key(board()));
    world.gesture(|app| app.click(Target::key("garden.bed.automations")));
    open_row(&mut world, "Daily automation");
    assert!(has_row(&world, "Delegated work"));

    world.gesture(|app| app.click(Target::key("garden.search.field")));
    world.gesture(|app| app.type_text("bed:automations"));
    let screen = world.screen();
    let results = Target::key("garden.results");
    assert!(screen.find(results.clone()).is_some());
    assert!(
        screen
            .descendants(results)
            .iter()
            .any(|row| row.name.as_deref() == Some("Delegated work"))
    );
    let last = world
        .daemon
        .sent_of("garden_search")
        .into_iter()
        .last()
        .expect("garden_search for bed:automations");
    assert_eq!(last["beds"], serde_json::json!(["automations"]));
    assert!(last.get("bed_scope").is_none());

    world.gesture(|app| app.click(Target::key("garden.bed.all")));
    world.gesture(|app| app.click(Target::key("garden.search.field")));
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("bed:unassigned");
    });
    assert_eq!(rows(&world), vec!["Unassigned work"]);
    let last = world
        .daemon
        .sent_of("garden_search")
        .into_iter()
        .last()
        .expect("garden_search for bed:unassigned");
    assert_eq!(last["beds"], serde_json::json!(["unassigned"]));
    assert!(last.get("bed_scope").is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn closed_automation_history_is_reachable_from_its_bed_and_an_exact_id() {
    let run = with(seed("s-auto01", "Nightly review"), |s| {
        s.status = "harvested".into();
        s.automation_id = Some(1);
    });
    let mut world = open_garden_on_now(
        beds_daemon(Vec::new(), vec![run], Vec::new(), Vec::new()),
        TWO_COLUMNS,
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.dock.bed.automations"))
            .is_some()
    );
    world.gesture(|app| app.key(board()));
    assert!(!has_row(&world, "Nightly review"));
    world.gesture(|app| app.click(Target::key("garden.bed.automations")));
    world.gesture(|app| app.click(Target::key("garden.closed")));
    assert_eq!(rows(&world), vec!["Nightly review"]);

    world.gesture(|app| app.click(Target::key("garden.bed.all")));
    assert!(!has_row(&world, "Nightly review"));
    world.gesture(|app| app.click(Target::key("garden.search.field")));
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("s-auto01 is:any");
    });
    assert_eq!(rows(&world), vec!["Nightly review"]);
    let last = world
        .daemon
        .sent_of("garden_search")
        .into_iter()
        .last()
        .expect("garden_search for exact automation ID");
    assert_eq!(last["bed_scope"], "all");
    assert_eq!(last["terms"], serde_json::json!(["s-auto01"]));
    assert_eq!(last["is"], serde_json::json!(["any"]));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn uses_bed_scoped_closed_counts_shows_archived_automations_rail_and_pages_by_bed() {
    let beds = vec![bed("b-pay001", "Payments", &["payments-api"])];
    let open_pay = with(seed("s-open01", "Active payment"), |s| {
        s.bed_id = Some("b-pay001".into());
        s.bed = Some("Payments".into());
    });
    let archived_pay = with(
        closed(seed("s-payold", "Archived payment"), "harvested"),
        |s| {
            s.bed_id = Some("b-pay001".into());
            s.bed = Some("Payments".into());
        },
    );
    let archived_auto = with(
        closed(seed("s-autold", "Archived cron"), "harvested"),
        |s| {
            s.automation_id = Some(9);
        },
    );
    let d = Daemon::scripted().state(InitialStateMessage {
        seeds_total: Some(13),
        garden_beds: Some(beds),
        garden_closed_counts: Some(GardenClosedCounts {
            all: GardenClosedTally {
                harvested: 10,
                withered: 0,
            },
            automations: GardenClosedTally {
                harvested: 2,
                withered: 0,
            },
            unassigned: GardenClosedTally {
                harvested: 3,
                withered: 0,
            },
            by_bed: vec![GardenBedClosedTally {
                bed_id: "b-pay001".into(),
                harvested: 7,
                withered: 0,
            }],
        }),
        ..initial(vec![open_pay], Vec::new())
    });
    let (ap, aa) = (archived_pay.clone(), archived_auto.clone());
    d.on("garden_seeds_page", move |r: &Request| {
        let seeds = match r["bed"].as_str() {
            Some("b-pay001") => vec![ap.clone()],
            Some("automations") => vec![aa.clone()],
            _ => Vec::new(),
        };
        let total = seeds.len() as i64;
        message(GardenSeedsPageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds,
            total,
            harvested: total,
            ..GardenSeedsPageResultMessage::new()
        })
    });
    let mut world = open_garden_on_now(d, TWO_COLUMNS);
    world.gesture(|app| app.key(board()));
    assert!(!shows(&world, "The garden holds"));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed.automations"))
            .is_some()
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.closed"))
            .name
            .as_deref(),
        Some("10 closed")
    );

    world.gesture(|app| app.click(Target::key("garden.bed.b-pay001")));
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.closed"))
            .name
            .as_deref(),
        Some("7 closed")
    );
    assert!(world.daemon.sent_of("garden_seeds_page").is_empty());
    world.gesture(|app| app.click(Target::key("garden.closed")));
    assert!(has_row(&world, "Archived payment"));

    world.gesture(|app| app.click(Target::key("garden.bed.automations")));
    assert!(has_row(&world, "Archived cron"));
    let pages = world.daemon.sent_of("garden_seeds_page");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["bed"], "b-pay001");
    assert_eq!(pages[1]["bed"], "automations");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opening_archived_search_hit_aligns_bed_and_lens_from_ancestors_and_cached_readings() {
    let beds = vec![bed("b-pay001", "Payments", &["payments-api"])];
    let open_other = with(seed("s-open01", "Other open"), |s| s.ready = true);
    let archived_auto_root = with(
        closed(plot("s-aroot1", "Nightly plot", ""), "harvested"),
        |s| s.automation_id = Some(4),
    );
    let archived_auto_child = closed(
        part_of("s-aroot1", "s-akid01", "Archived automation step"),
        "harvested",
    );
    let archived_pay_root = with(
        closed(seed("s-apay01", "Archived payment root"), "harvested"),
        |s| {
            s.bed_id = Some("b-pay001".into());
            s.bed = Some("Payments".into());
        },
    );
    let d = Daemon::scripted().state(InitialStateMessage {
        seeds_total: Some(4),
        garden_beds: Some(beds),
        garden_closed_counts: Some(GardenClosedCounts {
            all: GardenClosedTally {
                harvested: 1,
                withered: 0,
            },
            automations: GardenClosedTally {
                harvested: 1,
                withered: 0,
            },
            by_bed: vec![GardenBedClosedTally {
                bed_id: "b-pay001".into(),
                harvested: 1,
                withered: 0,
            }],
            ..GardenClosedCounts::default()
        }),
        ..initial(vec![open_other], Vec::new())
    });
    let (hit_child, hit_pay) = (archived_auto_child.clone(), archived_pay_root.clone());
    d.on("garden_search", move |r: &Request| {
        let terms: Vec<&str> = r["terms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect();
        let hits = if terms.contains(&"s-akid01") {
            vec![GardenSearchHit {
                seed: hit_child.clone(),
                r#where: "id".into(),
                id_hit: true,
                title_ranges: None,
                snippet: None,
                snippet_ranges: None,
                plot_title: Some("Nightly plot".into()),
            }]
        } else if terms.contains(&"s-apay01") {
            vec![GardenSearchHit {
                seed: hit_pay.clone(),
                r#where: "id".into(),
                id_hit: true,
                title_ranges: None,
                snippet: None,
                snippet_ranges: None,
                plot_title: None,
            }]
        } else {
            Vec::new()
        };
        message(GardenSearchResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            total: hits.len() as i64,
            hits,
            ..GardenSearchResultMessage::new()
        })
    });
    let (doc_root, doc_child, doc_pay) = (
        archived_auto_root.clone(),
        archived_auto_child.clone(),
        archived_pay_root.clone(),
    );
    d.on("seed_document_get", move |r: &Request| {
        match r["seed_id"].as_str() {
            Some("s-akid01") => message(SeedDocumentGetResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                document: Some(SeedDocument {
                    seed: doc_child.clone(),
                    ancestors: Some(vec![doc_root.clone()]),
                    ..SeedDocument::default()
                }),
                ..SeedDocumentGetResultMessage::new()
            }),
            Some("s-apay01") => message(SeedDocumentGetResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                document: Some(SeedDocument {
                    seed: doc_pay.clone(),
                    ..SeedDocument::default()
                }),
                ..SeedDocumentGetResultMessage::new()
            }),
            _ => document_reply(r, None),
        }
    });
    let mut world = open_garden_on_now(d, TWO_COLUMNS);
    world.gesture(|app| app.key(board()));
    assert!(
        world
            .screen()
            .get(Target::key("garden.lens.now"))
            .is("checked")
    );

    world.gesture(|app| app.click(Target::key("garden.search.field")));
    world.gesture(|app| app.type_text("s-akid01 is:any"));
    open_row(&mut world, "Archived automation step");
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.head.title"))
            .name
            .as_deref(),
        Some("Archived automation step")
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.bed.automations"))
            .value
            .as_deref(),
        Some("selected")
    );
    assert!(
        world
            .screen()
            .get(Target::key("garden.lens.all"))
            .is("checked")
    );

    world.gesture(|app| app.click(Target::key("garden.search.field")));
    world.gesture(|app| app.type_text("s-apay01 is:any"));
    open_row(&mut world, "Archived payment root");
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.bed.b-pay001"))
            .value
            .as_deref(),
        Some("selected")
    );
    let doc_gets_before = world.daemon.sent_of("seed_document_get").len();
    world.gesture(|app| app.click(Target::key("garden.lens.now")));
    assert!(
        world
            .screen()
            .get(Target::key("garden.lens.now"))
            .is("checked")
    );
    world.gesture(|app| app.click(Target::key("garden.search.field")));
    world.gesture(|app| app.type_text("s-apay01 is:any"));
    open_row(&mut world, "Archived payment root");
    assert_eq!(
        world.daemon.sent_of("seed_document_get").len(),
        doc_gets_before,
        "reopening an archived root already cached in readings must align without re-reading"
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.bed.b-pay001"))
            .value
            .as_deref(),
        Some("selected")
    );
    assert!(
        world
            .screen()
            .get(Target::key("garden.lens.all"))
            .is("checked")
    );
    assert!(world.runtime_is_at_rest());
}
