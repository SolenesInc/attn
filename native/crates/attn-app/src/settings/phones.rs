use std::collections::BTreeMap;

use attn_client::{Connection, Slices};
use attn_protocol::{
    PhoneLink, PhoneLinkState, PhonePairBeginMessage, PhonePairCancelMessage, PhonePairing,
    PhonePairingCode, PhonePairingPushPrefsSetMessage, PhonePairingRevokeMessage, PhonePushLevel,
    PhonesGetMessage, Profile, ProfileID,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem, Stack, Status};
use attn_ui::system::{Button, Segment, Segmented, Size, Type, words};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};
use rune::{El, Pixels, Tx};

use super::autosave::Cause;
use super::controls::setting_switch;
use crate::State;
use crate::sidebar::queue::epoch_ms;

const PAIRING_LIFETIME_MINUTES: u32 = 10;

const HOLD_AT_COMPUTER: &str = "phone_hold_at_computer";

#[derive(Default)]
pub(crate) struct Phones {
    errors: BTreeMap<String, String>,
    images: BTreeMap<String, Pixels>,
    in_view: bool,
}

/// Modules of light margin around the symbol.
const QR_BORDER: i32 = 2;
/// Image pixels per module, so the image scales down to its box without blurring the modules.
const QR_MODULE_PX: i32 = 16;
const QR_SIZE: f32 = 176.0;

fn qr_image(text: &str) -> Option<Pixels> {
    let segments = QrSegment::make_segments(text);
    let qr = QrCode::encode_segments_advanced(
        &segments,
        QrCodeEcc::Medium,
        Version::MIN,
        Version::MAX,
        None,
        false,
    )
    .ok()?;
    let modules = qr.size() + 2 * QR_BORDER;
    let side = (modules * QR_MODULE_PX) as usize;
    let mut rgba = vec![255u8; side * side * 4];
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if !qr.get_module(x, y) {
                continue;
            }
            let (left, top) = (
                (x + QR_BORDER) * QR_MODULE_PX,
                (y + QR_BORDER) * QR_MODULE_PX,
            );
            for py in top..top + QR_MODULE_PX {
                let row = py as usize * side;
                for px in left..left + QR_MODULE_PX {
                    let at = (row + px as usize) * 4;
                    rgba[at..at + 3].fill(0);
                }
            }
        }
    }
    let pixels = Pixels::new();
    pixels.set(side as u32, side as u32, rgba);
    Some(pixels)
}

fn follow_images(state: &mut State) {
    let codes: Vec<String> = state
        .facts
        .phones
        .as_ref()
        .iter()
        .flat_map(|p| p.pairing_codes.iter().map(|c| c.qr.clone()))
        .collect();
    let images = &mut state.window.settings.phones.images;
    images.retain(|qr, _| codes.contains(qr));
    for qr in codes {
        if !images.contains_key(&qr)
            && let Some(image) = qr_image(&qr)
        {
            images.insert(qr, image);
        }
    }
}

fn shown(state: &State) -> bool {
    super::is_open(state) && state.window.settings.section == super::Section::Phones
}

fn read(state: &mut State) {
    let _ = state.daemon.send(&PhonesGetMessage::new());
}

pub(super) fn arrive(state: &mut State) {
    if shown(state) {
        state.window.settings.phones.errors.clear();
        read(state);
    }
}

pub(super) fn follow(state: &mut State, changed: Slices) {
    if changed.intersects(Slices::PHONES) {
        follow_images(state);
    }
    if changed.intersects(Slices::CONNECTION)
        && state.facts.connection == Connection::Connected
        && shown(state)
    {
        read(state);
    }
}

pub(super) fn poll(state: &mut State, tx: &mut Tx) {
    let in_view = shown(state);
    let was = std::mem::replace(&mut state.window.settings.phones.in_view, in_view);
    if !was || in_view {
        return;
    }
    let profiles: Vec<String> = state
        .facts
        .phones
        .as_ref()
        .iter()
        .flat_map(|p| {
            p.pairing_codes
                .iter()
                .map(|c| c.profile_id.as_str().to_owned())
        })
        .collect();
    for profile in profiles {
        cancel_quietly(state, profile, tx);
    }
}

fn cancel_quietly(state: &mut State, profile_id: String, tx: &mut Tx) {
    state.ask(
        |request_id| PhonePairCancelMessage {
            profile_id: ProfileID::new(profile_id),
            request_id,
            ..PhonePairCancelMessage::new()
        },
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    let phones = state.facts.phones.as_ref().as_ref()?;
    let codes = phones
        .pairing_codes
        .iter()
        .filter_map(|c| epoch_ms(&c.expires_at));
    let pauses = shown(state)
        .then(|| {
            phones
                .pairings
                .iter()
                .filter(|p| p.push_paused == Some(true))
                .filter_map(|p| p.push_paused_until.as_deref().and_then(epoch_ms))
        })
        .into_iter()
        .flatten();
    codes.chain(pauses).filter(|at| *at > now_ms).min()
}

fn failed(state: &mut State, profile_id: &str, why: String, cause: &Cause, tx: &mut Tx) {
    state
        .window
        .settings
        .phones
        .errors
        .insert(profile_id.to_owned(), why);
    cause.show(format!("settings.phones.{profile_id}.error"), tx);
}

fn pair(state: &mut State, profile_id: &str, tx: &mut Tx) {
    state.window.settings.phones.errors.remove(profile_id);
    let profile = profile_id.to_owned();
    let answered = profile.clone();
    let cause = Cause::here(tx);
    state.ask(
        |request_id| PhonePairBeginMessage {
            profile_id: ProfileID::new(profile),
            request_id,
            ..PhonePairBeginMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(_) if !shown(state) => cancel_quietly(state, answered, tx),
            Ok(_) => {}
            Err(why) => failed(state, &answered, why, &cause, tx),
        },
        tx,
    );
}

fn cancel(state: &mut State, profile_id: &str, tx: &mut Tx) {
    let profile = profile_id.to_owned();
    let answered = profile.clone();
    let cause = Cause::here(tx);
    state.ask(
        |request_id| PhonePairCancelMessage {
            profile_id: ProfileID::new(profile),
            request_id,
            ..PhonePairCancelMessage::new()
        },
        move |state, answer, tx| {
            if let Err(why) = answer.outcome() {
                failed(state, &answered, why, &cause, tx);
            }
        },
        tx,
    );
}

fn revoke(state: &mut State, device_id: &str, profile_id: &str, tx: &mut Tx) {
    if state.requests.waits_for(|c| {
        c["cmd"] == "phone_pairing_revoke"
            && c["device_id"] == device_id
            && c["profile_id"] == profile_id
    }) {
        return;
    }
    let (device, profile) = (device_id.to_owned(), profile_id.to_owned());
    let answered = profile.clone();
    let cause = Cause::here(tx);
    state.ask(
        |request_id| PhonePairingRevokeMessage {
            device_id: device,
            profile_id: ProfileID::new(profile),
            request_id,
            ..PhonePairingRevokeMessage::new()
        },
        move |state, answer, tx| {
            if let Err(why) = answer.outcome() {
                failed(state, &answered, why, &cause, tx);
            }
        },
        tx,
    );
}

fn link_text(link: &PhoneLink) -> (String, bool) {
    let error = link.error.as_deref().filter(|e| !e.is_empty());
    match (&link.state, error) {
        (PhoneLinkState::Connected, _) => (
            format!("Connected to Attn Cloud at {}", link.cloud_url),
            false,
        ),
        (PhoneLinkState::Connecting, Some(error)) => (
            format!(
                "Reconnecting to Attn Cloud at {}. Last error: {error}",
                link.cloud_url
            ),
            true,
        ),
        (PhoneLinkState::Connecting, None) => (
            format!("Connecting to Attn Cloud at {}…", link.cloud_url),
            false,
        ),
        (PhoneLinkState::Off | PhoneLinkState::Unrecognized(_), Some(error)) => {
            (error.to_owned(), true)
        }
        (PhoneLinkState::Off | PhoneLinkState::Unrecognized(_), None) => (
            "Phone access is off, so this home holds no connection to Attn Cloud.".into(),
            false,
        ),
    }
}

const PUSH_DEFAULT_LEVELS: [(PhonePushLevel, &str); 3] = [
    (PhonePushLevel::All, "All"),
    (PhonePushLevel::Attention, "Attention"),
    (PhonePushLevel::None, "Mute"),
];

fn set_push_prefs(
    state: &mut State,
    device_id: &str,
    profile_id: &str,
    default_level: Option<PhonePushLevel>,
    paused: Option<bool>,
    tx: &mut Tx,
) {
    if state.requests.waits_for(|c| {
        c["cmd"] == "phone_pairing_push_prefs_set"
            && c["device_id"] == device_id
            && c["profile_id"] == profile_id
    }) {
        return;
    }
    state.window.settings.phones.errors.remove(profile_id);
    let (device, profile) = (device_id.to_owned(), profile_id.to_owned());
    let answered = profile.clone();
    let cause = Cause::here(tx);
    state.ask(
        |request_id| PhonePairingPushPrefsSetMessage {
            device_id: device,
            profile_id: ProfileID::new(profile),
            default_level,
            paused,
            request_id,
            ..PhonePairingPushPrefsSetMessage::new()
        },
        move |state, answer, tx| {
            if let Err(why) = answer.outcome() {
                failed(state, &answered, why, &cause, tx);
            }
        },
        tx,
    );
}

fn paired_phone(pairing: &PhonePairing, now_ms: i64, t: &Tokens) -> SettingItem {
    let paused_until = pairing.push_paused_until.as_deref().and_then(epoch_ms);
    let paused = pairing.push_paused == Some(true) && paused_until.is_none_or(|at| at > now_ms);
    let base_seen = if pairing.old_phone_app == Some(true) {
        "Refused: its attn app is too old for this home. Update the attn app on this phone."
            .to_owned()
    } else if pairing.connected {
        "Connected now".to_owned()
    } else {
        let at = epoch_ms(&pairing.last_seen_at)
            .map_or_else(|| pairing.last_seen_at.clone(), crate::calendar::date_time);
        format!("Last seen {at}")
    };
    let seen = if paused {
        match paused_until {
            Some(at) => format!(
                "{base_seen} · Paused until {}",
                crate::calendar::time_of_day(at)
            ),
            None => format!("{base_seen} · Paused"),
        }
    } else {
        base_seen
    };
    let key = format!(
        "settings.phone.{}.{}",
        pairing.profile_id, pairing.device_id
    );
    let chosen_default = pairing.push_default.clone().unwrap_or(PhonePushLevel::All);
    let default_control: El = Segmented::new(
        format!("{key}.default"),
        format!("Default notifications for {}", pairing.name),
    )
    .options(PUSH_DEFAULT_LEVELS.into_iter().map(|(value, label)| {
        let (device, profile) = (pairing.device_id.clone(), pairing.profile_id.clone());
        let is_chosen = value == chosen_default;
        Segment::new(format!("{key}.default.{value}"), label)
            .chosen(is_chosen)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                if !is_chosen {
                    set_push_prefs(
                        state,
                        &device,
                        profile.as_str(),
                        Some(value.clone()),
                        None,
                        tx,
                    );
                }
            })
    }))
    .build(t)
    .into();
    let (pause_device, pause_profile) = (pairing.device_id.clone(), pairing.profile_id.clone());
    let pause_button: El = Button::new(if paused { "Resume" } else { "Pause" })
        .size(Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            set_push_prefs(
                state,
                &pause_device,
                pause_profile.as_str(),
                None,
                Some(!paused),
                tx,
            )
        })
        .build(t)
        .key(format!("{key}.pause"))
        .into();
    let (device, profile) = (pairing.device_id.clone(), pairing.profile_id.clone());
    let revoke_button: El = Button::new("Revoke")
        .size(Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            revoke(state, &device, profile.as_str(), tx)
        })
        .build(t)
        .key(format!("{key}.revoke"))
        .into();
    SettingItem::item(key.clone(), pairing.name.clone())
        .subtitle_keyed(format!("{key}.seen"), seen, t)
        .actions([default_control, pause_button, revoke_button])
}

fn pairing_code(state: &State, code: &PhonePairingCode, profile: &Profile, t: &Tokens) -> Block {
    let key = format!("settings.phones.{}.code", profile.id);
    let expires = epoch_ms(&code.expires_at);
    if expires.is_some_and(|at| at <= state.window.now_ms) {
        let said =
            format!("Pairing code expired after {PAIRING_LIFETIME_MINUTES} min; show a new one.");
        return Notice::warn(format!("{key}.expired"), said).build(t);
    }
    let until = expires.map_or_else(|| code.expires_at.clone(), crate::calendar::time_of_day);
    let id = profile.id.clone();
    let image = state
        .window
        .settings
        .phones
        .images
        .get(&code.qr)
        .map(|pixels| {
            rune::el()
                .key(format!("{key}.qr"))
                .role("img")
                .label(format!("Pairing code for {}", profile.name))
                .w(QR_SIZE)
                .h(QR_SIZE)
                .pixels(pixels)
        });
    Block::custom(
        format!("{key}.block"),
        Stack::tight()
            .key(key.clone())
            .children(image)
            .child(
                words(
                    format!("Scan with the attn app. The code works once, until {until}."),
                    Type::Small,
                    t.text_tertiary,
                )
                .wrap(),
            )
            .child(
                El::from(
                    Button::new("Cancel")
                        .on_press(move |state: &mut State, tx: &mut Tx| {
                            cancel(state, id.as_str(), tx)
                        })
                        .build(t)
                        .key(format!("{key}.cancel")),
                )
                .self_start(),
            ),
    )
}

fn profile_block(
    state: &State,
    phones: &attn_protocol::PhonesUpdatedMessage,
    profile: &Profile,
    t: &Tokens,
) -> Block {
    let code = phones
        .pairing_codes
        .iter()
        .find(|c| c.profile_id == profile.id);
    let paired: Vec<&PhonePairing> = phones
        .pairings
        .iter()
        .filter(|p| p.profile_id == profile.id)
        .collect();
    let error = state.window.settings.phones.errors.get(profile.id.as_str());
    let id = profile.id.clone();
    let pair_button = Button::new(if code.is_some() {
        "Show a new pairing code"
    } else {
        "Pair a phone"
    })
    .size(Size::Compact)
    .disabled(phones.link.state == PhoneLinkState::Off)
    .on_press(move |state: &mut State, tx: &mut Tx| pair(state, id.as_str(), tx))
    .build(t)
    .key(format!("settings.phones.{}.pair", profile.id));
    let mut group = SettingGroup::new(
        format!("settings.block.phones.{}", profile.id),
        format!("Phones for {}", profile.name),
    )
    .description("Paired phones see only this profile's agents.")
    .control(pair_button);
    if !paired.is_empty() {
        group = group
            .list_keyed(
                format!("settings.phones.{}.list", profile.id),
                format!("Phones paired with {}", profile.name),
            )
            .rows(
                paired
                    .into_iter()
                    .map(|p| paired_phone(p, state.window.now_ms, t)),
            );
    } else if code.is_none() && error.is_none() {
        group = group.row(SettingItem::empty(
            format!("settings.phones.{}.empty", profile.id),
            "No phones paired.",
        ));
    }
    if let Some(code) = code {
        group = group.row(SettingItem::block(
            format!("settings.phones.{}.code.row", profile.id),
            pairing_code(state, code, profile, t),
        ));
        if code.old_phone_app == Some(true) {
            group = group.row(SettingItem::block(
                format!("settings.phones.{}.code.old_app.row", profile.id),
                Notice::warn(
                    format!("settings.phones.{}.code.old_app", profile.id),
                    "A phone with an older attn app scanned this code, and this home refused it. Update the attn app on that phone, then scan again.",
                )
                .build(t),
            ));
        }
    }
    if let Some(error) = error {
        group = group.row(SettingItem::block(
            format!("settings.phones.{}.error.row", profile.id),
            Notice::error(
                format!("settings.phones.{}.error", profile.id),
                error.clone(),
            )
            .build(t),
        ));
    }
    group.build(t)
}

fn notifications_block(state: &State, t: &Tokens) -> Block {
    let mut group = SettingGroup::new("settings.block.phones.notifications", "Notifications");
    if let Some(profile) = state
        .facts
        .profiles
        .all
        .iter()
        .find(|profile| profile.id.as_str() == state.facts.profiles.selected)
    {
        group = group.rows(super::phone_rules::rows(state, profile.id.as_str(), t));
    }
    let title = "Hold notifications while I'm at the computer";
    group
        .row(
            SettingItem::new(
                format!("settings.row.{HOLD_AT_COMPUTER}"),
                title,
                setting_switch(state, HOLD_AT_COMPUTER, title, t),
            )
            .copy("Sends once you step away or lock the screen."),
        )
        .build(t)
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let Some(phones) = state.facts.phones.as_ref() else {
        return vec![Status::new("settings.phones.loading", "Loading phones…", true).build(t)];
    };
    let (said, bad) = link_text(&phones.link);
    let link = if bad {
        Notice::warn("settings.phones.link", said).build(t)
    } else {
        Status::new("settings.phones.link", said, false).build(t)
    };
    let mut shown = vec![
        SettingGroup::new("settings.block.phones.cloud", "Attn Cloud")
            .description(
                "Paired phones connect through Attn Cloud. Attn Cloud cannot read their end-to-end encrypted traffic.",
            )
            .row(SettingItem::block("settings.phones.link.row", link))
            .build(t),
    ];
    shown.extend(
        state
            .facts
            .profiles
            .all
            .iter()
            .filter(|profile| profile.id.as_str() == state.facts.profiles.selected)
            .map(|profile| profile_block(state, phones, profile, t)),
    );
    shown.push(notifications_block(state, t));
    shown
}
