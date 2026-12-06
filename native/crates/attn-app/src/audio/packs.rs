use super::{BuiltInPack, Channel};

const SUBTLE_APPROVAL: &[u8] = include_bytes!("sounds/subtle/approval.wav");
const SUBTLE_ERROR: &[u8] = include_bytes!("sounds/subtle/error.wav");
const SUBTLE_ASK: &[u8] = include_bytes!("sounds/subtle/ask.wav");
const SUBTLE_TURN_OWED: &[u8] = include_bytes!("sounds/subtle/turn_owed.wav");
const SUBTLE_DELEGATE_DONE: &[u8] = include_bytes!("sounds/subtle/delegate_done.wav");

const CRISP_APPROVAL: &[u8] = include_bytes!("sounds/crisp/approval.wav");
const CRISP_ERROR: &[u8] = include_bytes!("sounds/crisp/error.wav");
const CRISP_ASK: &[u8] = include_bytes!("sounds/crisp/ask.wav");
const CRISP_TURN_OWED: &[u8] = include_bytes!("sounds/crisp/turn_owed.wav");
const CRISP_DELEGATE_DONE: &[u8] = include_bytes!("sounds/crisp/delegate_done.wav");

const MACOS_SYSTEM_SOUNDS: &[&str] = &[
    "Basso",
    "Blow",
    "Bottle",
    "Frog",
    "Funk",
    "Glass",
    "Hero",
    "Morse",
    "Ping",
    "Pop",
    "Purr",
    "Sosumi",
    "Submarine",
    "Tink",
];

pub(crate) fn embedded_wav(pack: BuiltInPack, channel: Channel) -> &'static [u8] {
    match (pack, channel) {
        (BuiltInPack::Subtle, Channel::Approval) => SUBTLE_APPROVAL,
        (BuiltInPack::Subtle, Channel::Error) => SUBTLE_ERROR,
        (BuiltInPack::Subtle, Channel::Ask) => SUBTLE_ASK,
        (BuiltInPack::Subtle, Channel::TurnOwed) => SUBTLE_TURN_OWED,
        (BuiltInPack::Subtle, Channel::DelegateDone) => SUBTLE_DELEGATE_DONE,
        (BuiltInPack::Crisp, Channel::Approval) => CRISP_APPROVAL,
        (BuiltInPack::Crisp, Channel::Error) => CRISP_ERROR,
        (BuiltInPack::Crisp, Channel::Ask) => CRISP_ASK,
        (BuiltInPack::Crisp, Channel::TurnOwed) => CRISP_TURN_OWED,
        (BuiltInPack::Crisp, Channel::DelegateDone) => CRISP_DELEGATE_DONE,
    }
}

pub(crate) fn system_sound_for(channel: Channel) -> &'static str {
    match channel {
        Channel::Approval => "Glass",
        Channel::Error => "Basso",
        Channel::Ask => "Pop",
        Channel::TurnOwed => "Tink",
        Channel::DelegateDone => "Purr",
    }
}

pub(crate) fn canonical_system_sound(name: &str) -> Option<&'static str> {
    MACOS_SYSTEM_SOUNDS
        .iter()
        .copied()
        .find(|known| known.eq_ignore_ascii_case(name))
}
