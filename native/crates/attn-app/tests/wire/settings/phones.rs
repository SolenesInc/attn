use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    InitialStateMessage, PhoneLink, PhonePairBeginResultMessage, PhonePairCancelResultMessage,
    PhonePairing, PhonePairingCode, PhonePairingPushPrefsSetResultMessage,
    PhonePairingRevokeResultMessage, PhonesUpdatedMessage, Profile,
};
use attn_testkit::{Daemon, Target, World, message};
use rune::Key;
use serde_json::Value;

use attn_app::Action;

use super::{accepting, click, edged_as_error, named, open, press, press_action, rest, tab_to};

/// Ten minutes after the world's wall clock starts: a fresh code's expiry.
const EXPIRES_AT: &str = "2026-11-12T09:10:00Z";
const PAIR: &str = "settings.phones.work.pair";
const CODE: &str = "settings.phones.work.code";
const QR: &str = "settings.phones.work.code.qr";

fn link() -> PhoneLink {
    PhoneLink {
        state: "connected".into(),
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
        profile_id: "work".into(),
        expires_at: EXPIRES_AT.into(),
        qr: r#"{"v":1,"pairing_id":"p1","secret":"s"}"#.into(),
        ..PhonePairingCode::default()
    }
}

fn phone(connected: bool) -> PhonePairing {
    PhonePairing {
        device_id: "device-1".into(),
        profile_id: "work".into(),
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
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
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
    assert_eq!(world.daemon.sent_of("phones_get").len(), 1);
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
fn cancel_takes_the_shown_code_away() {
    let (daemon, listed) = home(phones(vec![code()], vec![]));
    let kept = listed.clone();
    daemon.on("phone_pair_cancel", move |_| {
        *kept.lock().unwrap() = phones(vec![], vec![]);
        vec![cancelled(), message(phones(vec![], vec![]))]
    });
    let mut world = World::start(daemon);
    on_phones(&mut world);
    click(&mut world, &format!("{CODE}.cancel"));
    assert_eq!(cancels(&world), ["work"]);
    assert!(!shows(&world, CODE));
    let pair = world.screen().get(Target::key(PAIR));
    assert_eq!(pair.name.as_deref(), Some("Pair a phone"));
    assert!(!pair.is("disabled"));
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
fn another_layer_opened_over_settings_cancels_the_shown_code() {
    let (daemon, _) = home(phones(vec![code()], vec![]));
    daemon.on("phone_pair_cancel", |_| cancelled());
    let mut world = World::start(daemon);
    on_phones(&mut world);
    assert!(cancels(&world).is_empty());

    press_action(&mut world, Action::ProfileSwitch);
    assert!(
        world
            .screen()
            .find(Target::key("profile-switcher"))
            .is_some()
    );
    assert_eq!(cancels(&world), ["work"]);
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
fn says_to_update_the_phone_app_on_the_code_and_the_phone_the_home_refused() {
    let refused_code = PhonePairingCode {
        old_phone_app: Some(true),
        ..code()
    };
    let refused_phone = PhonePairing {
        old_phone_app: Some(true),
        ..phone(false)
    };
    let (daemon, _) = home(phones(vec![refused_code], vec![refused_phone]));
    let mut world = World::start(daemon);
    on_phones(&mut world);
    assert_eq!(
        named(&world, &format!("{CODE}.old_app")).as_deref(),
        Some(
            "A phone with an older attn app scanned this code, and this home refused it. Update the attn app on that phone, then scan again."
        )
    );
    assert_eq!(
        named(&world, "settings.phone.work.device-1.seen").as_deref(),
        Some("Refused: its attn app is too old for this home. Update the attn app on this phone.")
    );

    world.daemon.emit(phones(vec![code()], vec![phone(true)]));
    world.settle();
    assert!(!shows(&world, &format!("{CODE}.old_app")));
    assert_eq!(
        named(&world, "settings.phone.work.device-1.seen").as_deref(),
        Some("Connected now")
    );
}

#[test]
fn a_pairing_code_says_it_expired_after_its_ten_minutes() {
    let (daemon, _) = home(phones(vec![code()], vec![]));
    let mut world = World::start(daemon);
    on_phones(&mut world);
    assert_eq!(named(&world, QR).as_deref(), Some("Pairing code for Work"));

    world.advance(Duration::from_secs(10 * 60));
    assert!(!shows(&world, CODE));
    assert_eq!(
        named(&world, &format!("{CODE}.expired")).as_deref(),
        Some("Pairing code expired after 10 min; show a new one.")
    );
    let pair = world.screen().get(Target::key(PAIR));
    assert_eq!(pair.name.as_deref(), Some("Show a new pairing code"));
    assert!(!pair.is("disabled"));
    assert!(world.daemon.sent_of("phone_pair_begin").is_empty());
}

#[test]
fn shows_why_the_link_is_down_and_why_a_code_could_not_be_shown() {
    let down = PhoneLink {
        state: "connecting".into(),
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

    *listed.lock().unwrap() = phones(vec![], vec![phone(false)]);
    world.reconnect();
    world.settle();
    assert!(!shows(&world, CODE));
    assert!(
        named(&world, "settings.phone.work.device-1.seen")
            .unwrap()
            .starts_with("Last seen ")
    );
    assert_eq!(world.daemon.sent_of("phones_get").len(), 2);
}

#[test]
fn a_refused_revoke_in_the_smallest_window_shows_its_whole_reason_and_keeps_the_keyboard() {
    let ipad = PhonePairing {
        device_id: "device-2".into(),
        name: "iPad".into(),
        ..phone(false)
    };
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some(
            [
                ("phone_access_enabled".into(), "true".into()),
                ("uiScale".into(), "1.5".into()),
            ]
            .into(),
        ),
        ..InitialStateMessage::new()
    });
    let listed = phones(vec![], vec![phone(true), ipad]);
    daemon.on("phones_get", move |_| message(listed.clone()));
    let refusal = r#"phone device-1 has no pairing with profile "work" on this home; it was revoked or never paired"#;
    daemon.on("phone_pairing_revoke", move |_| {
        message(PhonePairingRevokeResultMessage {
            success: false,
            error: Some(refusal.into()),
            ..PhonePairingRevokeResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    world.resize((800.0, 600.0));
    on_phones(&mut world);
    let revoke = "settings.phone.work.device-1.revoke";
    tab_to(&mut world, revoke);
    press(&mut world, Key::Text(" ".into()));
    let error = "settings.phones.work.error";
    let body = world.rect("settings.body");
    let reason = world.rect(error);
    assert!(
        reason[1] >= body[1] && reason[1] + reason[3] <= body[1] + body[3],
        "the refusal at {reason:?} lies whole inside the page's view {body:?}"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(revoke),
        "Revoke keeps the keyboard through the refusal"
    );
    assert_eq!(named(&world, error).as_deref(), Some(refusal));
    assert!(edged_as_error(&world, error));
    press(&mut world, Key::Text(" ".into()));
    assert_eq!(world.daemon.sent_of("phone_pairing_revoke").len(), 2);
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
            entry.push_default = Some(level.to_owned());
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
    timed.push_default = Some("attention".into());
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
