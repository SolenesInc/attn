use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    InitialStateMessage, PhoneLink, PhonePairBeginResultMessage, PhonePairCancelResultMessage,
    PhonePairing, PhonePairingCode, PhonePairingPushPrefsSetResultMessage,
    PhonePairingRevokeResultMessage, PhonesUpdatedMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, SettingsUpdatedMessage,
};
use attn_testkit::{Answer, Daemon, Target, World, message};
use rune::Key;
use serde_json::Value;

use super::{accepting, click, edged_as_error, named, open, press, rest};

/// Ten minutes after the world's wall clock starts: a fresh code's expiry.
const EXPIRES_AT: &str = "2026-11-12T09:10:00Z";
const PAIR: &str = "settings.phones.work.pair";
const CODE: &str = "settings.phones.work.code";
const QR: &str = "settings.phones.work.code.qr";

fn link() -> PhoneLink {
    PhoneLink {
        state: attn_protocol::PhoneLinkState::Connected,
        cloud_url: "https://cloud.attn.codes".into(),
        home_id: Some("home-1".into()),
        ..PhoneLink::default()
    }
}

fn phones(codes: Vec<PhonePairingCode>, pairings: Vec<PhonePairing>) -> PhonesUpdatedMessage {
    PhonesUpdatedMessage {
        link: link(),
        pairing_codes: codes,
        pairings,
        ..PhonesUpdatedMessage::new()
    }
}

fn code() -> PhonePairingCode {
    PhonePairingCode {
        profile_id: ProfileID::new("work"),
        expires_at: EXPIRES_AT.into(),
        qr: r#"{"v":1,"pairing_id":"p1","secret":"s"}"#.into(),
        ..PhonePairingCode::default()
    }
}

fn phone(connected: bool) -> PhonePairing {
    PhonePairing {
        device_id: "device-1".into(),
        profile_id: ProfileID::new("work"),
        name: "Victor’s iPhone".into(),
        created_at: "2026-11-02T10:00:00Z".into(),
        last_seen_at: "2026-11-02T10:00:00Z".into(),
        connected,
        ..PhonePairing::default()
    }
}

type Listed = Arc<Mutex<PhonesUpdatedMessage>>;

/// A home with phone access on and the profile Work, whose daemon lists `listed` on each read.
fn home(listed: PhonesUpdatedMessage) -> (Daemon, Listed) {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some([("phone_access_enabled".into(), "true".into())].into()),
        ..InitialStateMessage::new()
    });
    let listed = Arc::new(Mutex::new(listed));
    let read = listed.clone();
    daemon.on("phones_get", move |_| message(read.lock().unwrap().clone()));
    (daemon, listed)
}

fn on_phones(world: &mut World) {
    open(world);
    click(world, "settings.nav.phones");
}

fn cancels(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("phone_pair_cancel")
        .iter()
        .map(|r| r["profile_id"].as_str().unwrap().to_owned())
        .collect()
}

fn cancelled() -> Value {
    message(PhonePairCancelResultMessage {
        success: true,
        ..PhonePairCancelResultMessage::new()
    })
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

#[test]
fn shows_the_link_a_pairing_code_for_the_profile_then_the_paired_phone_and_revokes_it() {
    let (daemon, _) = home(phones(vec![], vec![]));
    daemon.on("phone_pair_begin", |_| {
        vec![
            message(PhonePairBeginResultMessage {
                success: true,
                pairing_code: Some(code()),
                ..PhonePairBeginResultMessage::new()
            }),
            message(phones(vec![code()], vec![])),
        ]
    });
    daemon.on("phone_pairing_revoke", |_| {
        vec![
            message(PhonePairingRevokeResultMessage {
                success: true,
                ..PhonePairingRevokeResultMessage::new()
            }),
            message(phones(vec![], vec![])),
        ]
    });
    let mut world = World::start(daemon);
    on_phones(&mut world);
    let asked = world.daemon.sent_of("phones_get").len();
    assert_eq!(
        named(&world, "settings.phones.link").as_deref(),
        Some("Connected to Attn Cloud at https://cloud.attn.codes")
    );
    assert_eq!(
        named(&world, "settings.block.phones.work").as_deref(),
        Some("Phones for Work")
    );

    click(&mut world, PAIR);
    let begun: Vec<_> = world
        .daemon
        .sent_of("phone_pair_begin")
        .iter()
        .map(|r| r["profile_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(begun, ["work"]);
    let qr = world.screen().get(Target::key(QR));
    assert_eq!(qr.role, "image");
    assert_eq!(qr.name.as_deref(), Some("Pairing code for Work"));
    assert_eq!(
        named(&world, PAIR).as_deref(),
        Some("Show a new pairing code")
    );

    world.daemon.emit(phones(vec![], vec![phone(true)]));
    world.settle();
    assert!(!shows(&world, CODE));
    let row = "settings.phone.work.device-1";
    assert_eq!(named(&world, row).as_deref(), Some("Victor’s iPhone"));
    assert_eq!(
        named(&world, &format!("{row}.seen")).as_deref(),
        Some("Connected now")
    );

    click(&mut world, &format!("{row}.revoke"));
    let revoked: Vec<_> = world
        .daemon
        .sent_of("phone_pairing_revoke")
        .iter()
        .map(|r| (r["device_id"].clone(), r["profile_id"].clone()))
        .collect();
    assert_eq!(revoked, [("device-1".into(), "work".into())]);
    assert!(!shows(&world, row));
    assert_eq!(world.daemon.sent_of("phones_get").len(), asked);
    world.advance(Duration::from_secs(10 * 60));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn holding_notifications_at_the_computer_is_on_until_the_switch_saves_false() {
    let (daemon, settings) = accepting(&[("phone_access_enabled", "true")]);
    daemon.on("phones_get", |_| message(phones(vec![], vec![])));
    let mut world = World::start(daemon);
    on_phones(&mut world);
    let switch = "settings.switch.phone_hold_at_computer";
    assert_eq!(
        named(&world, switch).as_deref(),
        Some("Hold notifications while I'm at the computer")
    );
    assert!(world.screen().get(Target::key(switch)).is("checked"));

    click(&mut world, switch);
    assert!(!world.screen().get(Target::key(switch)).is("checked"));
    assert_eq!(settings.lock().unwrap()["phone_hold_at_computer"], "false");
    rest(&mut world);
}

#[test]
fn leaving_the_page_cancels_the_shown_code_and_staying_does_not() {
    let (daemon, _) = home(phones(vec![code()], vec![]));
    daemon.on("phone_pair_cancel", |_| cancelled());
    let mut world = World::start(daemon);
    on_phones(&mut world);
    world.daemon.emit(phones(vec![code()], vec![phone(true)]));
    world.settle();
    assert!(cancels(&world).is_empty());

    click(&mut world, "settings.nav.experimental");
    assert_eq!(cancels(&world), ["work"]);

    click(&mut world, "settings.nav.phones");
    assert!(shows(&world, CODE));
    press(&mut world, Key::Escape);
    assert_eq!(cancels(&world), ["work", "work"]);
}

#[test]
fn a_code_that_arrives_after_the_person_left_is_cancelled() {
    let (daemon, _) = home(phones(vec![], vec![]));
    daemon.on("phone_pair_begin", |_| ());
    daemon.on("phone_pair_cancel", |_| cancelled());
    let mut world = World::start(daemon);
    on_phones(&mut world);
    click(&mut world, PAIR);
    click(&mut world, "settings.nav.experimental");
    assert!(cancels(&world).is_empty());

    let begun = world.daemon.sent_of("phone_pair_begin")[0].clone();
    world.daemon.reply_to(
        &begun,
        PhonePairBeginResultMessage {
            success: true,
            pairing_code: Some(code()),
            ..PhonePairBeginResultMessage::new()
        },
    );
    world.settle();
    assert_eq!(cancels(&world), ["work"]);
}

#[test]
fn shows_why_the_link_is_down_and_why_a_code_could_not_be_shown() {
    let down = PhoneLink {
        state: attn_protocol::PhoneLinkState::Connecting,
        error: Some(
            "dialing the Cloud Relay at wss://cloud.attn.codes/v1/homes/x/home: connection refused"
                .into(),
        ),
        ..link()
    };
    let (daemon, _) = home(PhonesUpdatedMessage {
        link: down,
        ..phones(vec![], vec![])
    });
    daemon.on("phone_pair_begin", |_| {
        message(PhonePairBeginResultMessage {
            success: false,
            error: Some("this home has not registered with Attn Cloud yet (connection refused); a QR code needs its home id".into()),
            ..PhonePairBeginResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    on_phones(&mut world);
    assert!(
        named(&world, "settings.phones.link")
            .unwrap()
            .ends_with("Last error: dialing the Cloud Relay at wss://cloud.attn.codes/v1/homes/x/home: connection refused")
    );
    click(&mut world, PAIR);
    let error = world
        .screen()
        .get(Target::key("settings.phones.work.error"));
    assert_eq!(error.role, "alert");
    assert!(
        error
            .name
            .unwrap()
            .starts_with("this home has not registered with Attn Cloud yet")
    );
    assert!(edged_as_error(&world, "settings.phones.work.error"));
}

#[test]
fn reads_the_phones_again_after_the_connection_comes_back() {
    let (daemon, listed) = home(phones(vec![code()], vec![]));
    let mut world = World::start(daemon);
    on_phones(&mut world);
    assert!(shows(&world, CODE));
    let asked = world.daemon.sent_of("phones_get").len();

    *listed.lock().unwrap() = phones(vec![], vec![phone(false)]);
    world.reconnect();
    world.settle();
    assert!(!shows(&world, CODE));
    assert!(
        named(&world, "settings.phone.work.device-1.seen")
            .unwrap()
            .starts_with("Last seen ")
    );
    assert_eq!(world.daemon.sent_of("phones_get").len(), asked + 1);
}

#[test]
fn a_second_revoke_before_the_answer_sends_nothing() {
    let (daemon, _) = home(phones(vec![], vec![phone(true)]));
    daemon.on("phone_pairing_revoke", |_| ());
    let mut world = World::start(daemon);
    on_phones(&mut world);
    click(&mut world, "settings.phone.work.device-1.revoke");
    click(&mut world, "settings.phone.work.device-1.revoke");
    assert_eq!(world.daemon.sent_of("phone_pairing_revoke").len(), 1);
}

#[test]
fn changes_pairing_push_default_and_toggles_pause_with_timed_expiry_and_refusal() {
    let (daemon, listed) = home(phones(vec![], vec![phone(true)]));
    let current = listed.clone();
    daemon.on("phone_pairing_push_prefs_set", move |req| {
        let mut guard = current.lock().unwrap();
        let entry = &mut guard.pairings[0];
        if let Some(level) = req["default_level"].as_str() {
            entry.push_default = Some(attn_protocol::PhonePushLevel::from_wire(level));
        }
        if let Some(paused) = req["paused"].as_bool() {
            entry.push_paused = if paused { Some(true) } else { None };
            entry.push_paused_until = None;
        }
        vec![
            message(PhonePairingPushPrefsSetResultMessage {
                success: true,
                ..PhonePairingPushPrefsSetResultMessage::new()
            }),
            message(guard.clone()),
        ]
    });
    let mut world = World::start(daemon);
    on_phones(&mut world);
    let row = "settings.phone.work.device-1";

    click(&mut world, &format!("{row}.default.attention"));
    let sent = world.daemon.sent_of("phone_pairing_push_prefs_set");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["device_id"], "device-1");
    assert_eq!(sent[0]["profile_id"], "work");
    assert_eq!(sent[0]["default_level"], "attention");
    assert!(sent[0].get("paused").is_none());

    click(&mut world, &format!("{row}.default.attention"));
    assert_eq!(
        world.daemon.sent_of("phone_pairing_push_prefs_set").len(),
        1,
        "clicking the already-selected default level sends nothing"
    );

    click(&mut world, &format!("{row}.pause"));
    let sent = world.daemon.sent_of("phone_pairing_push_prefs_set");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["paused"], true);
    assert_eq!(
        named(&world, &format!("{row}.seen")).as_deref(),
        Some("Connected now · Paused")
    );
    assert_eq!(
        named(&world, &format!("{row}.pause")).as_deref(),
        Some("Resume")
    );

    click(&mut world, &format!("{row}.pause"));
    let sent = world.daemon.sent_of("phone_pairing_push_prefs_set");
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[2]["paused"], false);
    assert_eq!(
        named(&world, &format!("{row}.seen")).as_deref(),
        Some("Connected now")
    );
    assert_eq!(
        named(&world, &format!("{row}.pause")).as_deref(),
        Some("Pause")
    );

    let mut timed = phone(true);
    timed.push_default = Some(attn_protocol::PhonePushLevel::Attention);
    timed.push_paused = Some(true);
    timed.push_paused_until = Some(EXPIRES_AT.into());
    world.daemon.emit(phones(vec![], vec![timed]));
    world.settle();
    assert!(
        named(&world, &format!("{row}.seen"))
            .unwrap()
            .contains("Paused until "),
        "timed pause shows its deadline"
    );
    world.advance(Duration::from_secs(10 * 60 + 1));
    assert_eq!(
        named(&world, &format!("{row}.seen")).as_deref(),
        Some("Connected now")
    );
    assert_eq!(
        named(&world, &format!("{row}.pause")).as_deref(),
        Some("Pause")
    );

    world.daemon.on("phone_pairing_push_prefs_set", |_| {
        message(PhonePairingPushPrefsSetResultMessage {
            success: false,
            error: Some("pairing gone".into()),
            ..PhonePairingPushPrefsSetResultMessage::new()
        })
    });
    click(&mut world, &format!("{row}.default.none"));
    assert_eq!(
        named(&world, "settings.phones.work.error").as_deref(),
        Some("pairing gone")
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn choosing_which_agents_notify_saves_the_profiles_roles_and_asks() {
    let (daemon, settings) = accepting(&[("phone_access_enabled", "true")]);
    daemon.on("phones_get", |_| message(phones(vec![], vec![])));
    let mut world = World::start(daemon);
    on_phones(&mut world);
    let builder = "settings.switch.phone_push.roles.builder";
    let asks = "settings.switch.phone_push.asks_always";
    assert!(!shows(&world, builder));
    assert!(world.screen().get(Target::key(asks)).is("checked"));

    click(&mut world, "settings.choice.phone_push.roles.roles");
    assert_eq!(
        settings.lock().unwrap()["phone_push.roles"],
        "crew,orchestrator,builder,pathfinder,prototyper,other"
    );
    assert!(world.screen().get(Target::key(builder)).is("checked"));

    click(&mut world, builder);
    assert_eq!(
        settings.lock().unwrap()["phone_push.roles"],
        "crew,orchestrator,pathfinder,prototyper,other"
    );
    assert!(!world.screen().get(Target::key(builder)).is("checked"));

    click(&mut world, "settings.choice.phone_push.roles.roles");
    assert_eq!(
        settings.lock().unwrap()["phone_push.roles"],
        "crew,orchestrator,pathfinder,prototyper,other"
    );
    assert!(!world.screen().get(Target::key(builder)).is("checked"));

    click(&mut world, asks);
    assert_eq!(settings.lock().unwrap()["phone_push.asks_always"], "off");

    click(&mut world, "settings.choice.phone_push.roles.none");
    assert_eq!(settings.lock().unwrap()["phone_push.roles"], "none");
    assert!(!shows(&world, builder));
    rest(&mut world);
}

#[test]
fn rapidly_toggling_two_roles_in_phone_rules_keeps_both_changes() {
    let initial_roles = "crew,orchestrator,builder,pathfinder,prototyper,other";
    let (daemon, _) = accepting(&[
        ("phone_access_enabled", "true"),
        ("phone_push.roles", initial_roles),
    ]);
    daemon.on("phones_get", |_| message(phones(vec![], vec![])));
    daemon.answer_in_turn("set_setting", [Answer::Hold, Answer::Hold]);
    let mut world = World::start(daemon);
    on_phones(&mut world);

    let builder = "settings.switch.phone_push.roles.builder";
    let crew = "settings.switch.phone_push.roles.crew";
    let pathfinder = "settings.switch.phone_push.roles.pathfinder";
    assert!(world.screen().get(Target::key(builder)).is("checked"));
    assert!(world.screen().get(Target::key(crew)).is("checked"));

    click(&mut world, builder);
    assert!(!world.screen().get(Target::key(builder)).is("checked"));
    assert!(world.screen().get(Target::key(crew)).is("checked"));

    click(&mut world, crew);
    assert!(!world.screen().get(Target::key(builder)).is("checked"));
    assert!(!world.screen().get(Target::key(crew)).is("checked"));

    let sent = world.daemon.sent_of("set_setting");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["value"],
        "crew,orchestrator,pathfinder,prototyper,other"
    );

    let first_value = sent[0]["value"].as_str().unwrap().to_owned();
    world.daemon.reply_to(
        &sent[0],
        message(SettingsUpdatedMessage {
            request_id: sent[0]["request_id"].as_str().map(str::to_owned),
            changed_key: Some("phone_push.roles".into()),
            success: Some(true),
            ..SettingsUpdatedMessage::new()
        }),
    );
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                ("phone_access_enabled".into(), "true".into()),
                ("phone_push.roles".into(), first_value),
            ]
            .into(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();

    let sent = world.daemon.sent_of("set_setting");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["value"], "orchestrator,pathfinder,prototyper,other");

    let second_value = sent[1]["value"].as_str().unwrap().to_owned();
    world.daemon.reply_to(
        &sent[1],
        message(SettingsUpdatedMessage {
            request_id: sent[1]["request_id"].as_str().map(str::to_owned),
            changed_key: Some("phone_push.roles".into()),
            success: Some(true),
            ..SettingsUpdatedMessage::new()
        }),
    );
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                ("phone_access_enabled".into(), "true".into()),
                ("phone_push.roles".into(), second_value),
            ]
            .into(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();

    assert!(!world.screen().get(Target::key(builder)).is("checked"));
    assert!(!world.screen().get(Target::key(crew)).is("checked"));
    assert!(world.screen().get(Target::key(pathfinder)).is("checked"));
    rest(&mut world);
}

#[test]
fn phone_rule_drafts_and_in_flight_replies_do_not_cross_profiles() {
    let work = Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        ..Profile::default()
    };
    let personal = Profile {
        id: ProfileID::new("personal"),
        name: "Personal".into(),
        ..Profile::default()
    };
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![work.clone(), personal.clone()]),
        settings: Some(
            [
                ("phone_access_enabled".into(), "true".into()),
                ("phone_push.roles".into(), "crew,builder".into()),
                ("phone_push.asks_always".into(), "on".into()),
            ]
            .into(),
        ),
        ..InitialStateMessage::new()
    });
    daemon.on("phones_get", |_| message(phones(vec![], vec![])));
    daemon.answer_in_turn("set_setting", [Answer::Hold, Answer::Hold]);
    let mut world = World::start(daemon);
    on_phones(&mut world);

    let builder = "settings.switch.phone_push.roles.builder";
    let asks = "settings.switch.phone_push.asks_always";
    assert!(world.screen().get(Target::key(builder)).is("checked"));

    click(&mut world, builder);
    let first = world.daemon.sent_of("set_setting")[0].clone();
    assert_eq!(first["key"], "phone_push.roles");
    assert_eq!(first["value"], "crew");
    assert_eq!(first["profile_id"], "work");
    world.daemon.reply_to(
        &first,
        message(SettingsUpdatedMessage {
            request_id: first["request_id"].as_str().map(str::to_owned),
            changed_key: Some("phone_push.roles".into()),
            success: Some(false),
            error: Some("work save refused".into()),
            ..SettingsUpdatedMessage::new()
        }),
    );
    world.settle();
    assert!(!world.screen().get(Target::key(builder)).is("checked"));
    assert_eq!(
        named(&world, "settings.refusal.phone_push.roles").as_deref(),
        Some("work save refused")
    );

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: personal.clone(),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(!shows(&world, builder));
    assert!(!shows(&world, asks));
    assert!(!shows(&world, "settings.refusal.phone_push.roles"));
    assert!(shows(&world, "settings.phones.personal.loading"));

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                ("phone_access_enabled".into(), "true".into()),
                ("phone_push.roles".into(), "crew,builder".into()),
                ("phone_push.asks_always".into(), "on".into()),
            ]
            .into(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();

    assert!(!shows(&world, "settings.phones.personal.loading"));
    assert!(world.screen().get(Target::key(builder)).is("checked"));
    assert!(!shows(&world, "settings.refusal.phone_push.roles"));

    click(&mut world, asks);
    let second = world.daemon.sent_of("set_setting")[1].clone();
    assert_eq!(second["key"], "phone_push.asks_always");
    assert_eq!(second["value"], "off");
    assert_eq!(second["profile_id"], "personal");
    assert_eq!(world.daemon.sent_of("set_setting").len(), 2);

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: work.clone(),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(shows(&world, "settings.phones.work.loading"));
    assert!(!shows(&world, asks));

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("phone_access_enabled".into(), "true".into())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(!shows(&world, "settings.phones.work.loading"));

    world.daemon.reply_to(
        &second,
        message(SettingsUpdatedMessage {
            request_id: second["request_id"].as_str().map(str::to_owned),
            changed_key: Some("phone_push.asks_always".into()),
            success: Some(false),
            error: Some("personal late refusal".into()),
            ..SettingsUpdatedMessage::new()
        }),
    );
    world.settle();

    assert!(!shows(&world, "settings.refusal.phone_push.asks_always"));
    assert!(world.screen().get(Target::key(asks)).is("checked"));
    assert!(!shows(&world, builder));

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: personal,
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(shows(&world, "settings.phones.personal.loading"));
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("phone_access_enabled".into(), "true".into())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(!shows(&world, "settings.phones.personal.loading"));
    assert!(world.screen().get(Target::key(asks)).is("checked"));
    rest(&mut world);
}

#[test]
fn a_late_snapshot_of_the_profile_left_behind_never_shows_in_the_one_switched_to() {
    let work = Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        ..Profile::default()
    };
    let personal = Profile {
        id: ProfileID::new("personal"),
        name: "Personal".into(),
        ..Profile::default()
    };
    let work_settings = || -> std::collections::BTreeMap<String, String> {
        [
            ("phone_access_enabled".into(), "true".into()),
            ("phone_push.roles".into(), "crew,builder".into()),
        ]
        .into()
    };
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![work, personal.clone()]),
        settings: Some(work_settings()),
        ..InitialStateMessage::new()
    });
    daemon.on("phones_get", |_| message(phones(vec![], vec![])));
    let mut world = World::start(daemon);
    on_phones(&mut world);
    let builder = "settings.switch.phone_push.roles.builder";
    assert!(world.screen().get(Target::key(builder)).is("checked"));

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: personal,
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(shows(&world, "settings.phones.personal.loading"));

    let late_work = || SettingsUpdatedMessage {
        settings: Some(work_settings()),
        profile_id: Some(ProfileID::new("work")),
        ..SettingsUpdatedMessage::new()
    };
    world.daemon.emit(late_work());
    world.settle();
    assert!(shows(&world, "settings.phones.personal.loading"));
    assert!(!shows(&world, builder));

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                ("phone_access_enabled".into(), "true".into()),
                ("phone_push.roles".into(), "crew".into()),
            ]
            .into(),
        ),
        profile_id: Some(ProfileID::new("personal")),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(!shows(&world, "settings.phones.personal.loading"));
    assert!(!world.screen().get(Target::key(builder)).is("checked"));

    world.daemon.emit(late_work());
    world.settle();
    assert!(!world.screen().get(Target::key(builder)).is("checked"));
    rest(&mut world);
}
