use std::collections::BTreeSet;

use attn_protocol::{MuteAuthorMessage, MuteRepoMessage};
use attn_ui::Tokens;
use rune::El;

use attn_ui::system::{Button, Segment, Segmented, Size, Tone, Type, stepper, tag, words};

use attn_ui::blocks::{Block, Inline, SettingGroup, SettingItem};

use super::autosave;
use super::controls::{NumberRow, feature_row, segmented, setting_switch};
use crate::action::Action;
use crate::audio::{self, Channel, Gate, Pack};
use crate::{State, setting};

pub(super) const AUTO_SETTLE_ARM: &str = "auto_settle_arm_seconds";
pub(super) const AUTO_SETTLE_COUNTDOWN: &str = "auto_settle_countdown_seconds";
const AUTO_SETTLE: &str = "auto_settle_enabled";
const QUIET_NOTIFICATIONS: &str = "queue_quiet_notifications";
const HIDDEN_SESSIONS: &str = "queue_show_hidden_sessions";
const CREW: &str = "queue_crew_enabled";

#[derive(Default)]
pub(super) struct Hygiene {
    unmuting_repos: BTreeSet<String>,
    unmuting_authors: BTreeSet<String>,
}

pub(super) fn forget(state: &mut State) {
    state.window.settings.hygiene = Hygiene::default();
}

pub(super) fn arrive(state: &mut State) {
    if state.window.settings.section == super::Section::Hygiene {
        state.audio.look_for_player();
    }
}

pub(super) fn poll(state: &mut State) {
    let prs = &state.facts.pull_requests;
    let hygiene = &mut state.window.settings.hygiene;
    hygiene
        .unmuting_repos
        .retain(|name| prs.repos.iter().any(|r| &r.repo == name && r.muted));
    hygiene
        .unmuting_authors
        .retain(|name| prs.authors.iter().any(|a| &a.author == name && a.muted));
}

fn muted_repos(state: &State) -> Vec<String> {
    let unmuting = &state.window.settings.hygiene.unmuting_repos;
    state
        .facts
        .pull_requests
        .repos
        .iter()
        .filter(|r| r.muted && !unmuting.contains(&r.repo))
        .map(|r| r.repo.clone())
        .collect()
}

fn muted_authors(state: &State) -> Vec<String> {
    let unmuting = &state.window.settings.hygiene.unmuting_authors;
    state
        .facts
        .pull_requests
        .authors
        .iter()
        .filter(|a| a.muted && !unmuting.contains(&a.author))
        .map(|a| a.author.clone())
        .collect()
}

fn unmute_repo(state: &mut State, repo: &str) {
    if state.window.settings.hygiene.unmuting_repos.contains(repo) {
        return;
    }
    let sent = state.daemon.send(&MuteRepoMessage {
        repo: repo.to_owned(),
        ..MuteRepoMessage::new()
    });
    if sent.is_ok() {
        state
            .window
            .settings
            .hygiene
            .unmuting_repos
            .insert(repo.to_owned());
    }
}

fn unmute_author(state: &mut State, author: &str) {
    if state
        .window
        .settings
        .hygiene
        .unmuting_authors
        .contains(author)
    {
        return;
    }
    let sent = state.daemon.send(&MuteAuthorMessage {
        author: author.to_owned(),
        ..MuteAuthorMessage::new()
    });
    if sent.is_ok() {
        state
            .window
            .settings
            .hygiene
            .unmuting_authors
            .insert(author.to_owned());
    }
}

fn muted_group(
    block_key: &'static str,
    kind: &str,
    title: &'static str,
    names: Vec<String>,
    empty: &'static str,
    t: &Tokens,
    unmute: fn(&mut State, &str),
) -> Block {
    let group =
        SettingGroup::new(block_key, title).list_keyed(format!("settings.muted.{kind}"), title);
    if names.is_empty() {
        return group
            .row(SettingItem::empty(
                format!("settings.muted.{kind}.empty"),
                empty,
            ))
            .build(t);
    }
    group
        .rows(names.into_iter().map(|name| {
            let pressed = name.clone();
            SettingItem::item(format!("settings.muted.{kind}.{name}"), name.clone()).actions([
                Button::new("Unmute")
                    .size(Size::Compact)
                    .on_press(move |state: &mut State, _: &mut rune::Tx| unmute(state, &pressed))
                    .build(t)
                    .key(format!("settings.unmute.{kind}.{name}"))
                    .label("Unmute")
                    .into(),
            ])
        }))
        .build(t)
}

fn shortcut(state: &State, action: &Action) -> String {
    state
        .keymap
        .binding(action)
        .map(|b| state.keymap.label(b))
        .unwrap_or_default()
}

const VOLUME_STEP: f32 = 0.1;

fn format_volume(volume: f32) -> String {
    let rounded = (volume.clamp(0.0, 1.0) * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded:.1}")
    }
}

fn step_volume(state: &mut State, by: f32, tx: &mut rune::Tx) {
    let current = audio::master_volume(&state.facts.settings);
    let next = ((current + by) * 10.0).round() / 10.0;
    let clamped = next.clamp(0.0, 1.0);
    if (clamped - current).abs() < 0.001 {
        return;
    }
    autosave::apply(state, audio::VOLUME, &format_volume(clamped), tx);
}

fn choose_pack(state: &mut State, value: &'static str, tx: &mut rune::Tx) {
    if audio::pack(&state.facts.settings).id() == value {
        return;
    }
    autosave::apply(state, audio::PACK, value, tx);
}

fn choose_channel_gate(state: &mut State, channel: Channel, gate: Gate, tx: &mut rune::Tx) {
    if audio::channel_gate(&state.facts.settings, channel) == gate {
        return;
    }
    let encoded = audio::with_channel_gate(&state.facts.settings, channel, gate);
    autosave::apply(state, audio::CHANNELS, &encoded, tx);
}

fn no_sound_player(state: &State, t: &Tokens) -> Option<El> {
    state.audio.lacks_player().then(|| {
        words(
            "No sound plays on this computer, including Test, because attn did not find pw-play or paplay in PATH. Install the PipeWire or PulseAudio command-line tools, then reopen this page.",
            Type::Small,
            t.text_primary,
        )
        .wrap()
        .key("settings.desktop-audio.no-player")
        .role("status")
    })
}

fn sounds_section(state: &State, t: &Tokens) -> Block {
    let settings = &state.facts.settings;
    let on = audio::enabled(settings);
    let current_pack = audio::pack(settings);
    let volume = audio::master_volume(settings);
    let mut group = SettingGroup::new("settings.block.sounds", "Sounds")
        .row(feature_row(state, audio::ENABLED, t).note(no_sound_player(state, t)))
        .row(
            SettingItem::new(
                "settings.row.desktop_audio_pack",
                "Sound pack",
                segmented(
                    audio::PACK,
                    "Sound pack",
                    &Pack::CHOICES,
                    current_pack.id(),
                    t,
                    choose_pack,
                ),
            )
            .dimmed(!on),
        )
        .row(
            SettingItem::new(
                "settings.row.desktop_audio_volume",
                "Volume",
                stepper(
                    "settings.desktop-audio.volume",
                    "sound volume",
                    format!("{}%", (volume * 100.0).round() as i64),
                    false,
                    t,
                    |state, tx| step_volume(state, -VOLUME_STEP, tx),
                    |state, tx| step_volume(state, VOLUME_STEP, tx),
                ),
            )
            .dimmed(!on),
        );
    for channel in Channel::ALL {
        let current_gate = audio::channel_gate(settings, channel);
        let picker = Segmented::new(
            format!("settings.choice.desktop_audio_channel.{}", channel.id()),
            channel.label(),
        )
        .options(Gate::CHOICES.iter().map(|&(value, name)| {
            let gate = Gate::from_id(value).expect("valid gate choice");
            Segment::new(
                format!("settings.desktop-audio.channel.{}.{value}", channel.id()),
                name,
            )
            .chosen(gate == current_gate)
            .on_press(move |state: &mut State, tx: &mut rune::Tx| {
                choose_channel_gate(state, channel, gate, tx)
            })
        }))
        .build(t);
        let test_button = Button::new("Test")
            .size(Size::Compact)
            .on_press(move |state: &mut State, _: &mut rune::Tx| audio::preview(state, channel))
            .build(t)
            .key(format!("settings.desktop-audio.test.{}", channel.id()))
            .label(format!("Test {}", channel.label()));
        group = group.row(
            SettingItem::new(
                format!("settings.row.desktop_audio_channel.{}", channel.id()),
                channel.label(),
                Inline::loose()
                    .child(El::from(picker))
                    .child(El::from(test_button)),
            )
            .dimmed(!on),
        );
    }
    group.build(t)
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let keep = shortcut(state, &Action::SessionCancelCountdown);
    let settle_copy = if keep.is_empty() {
        "Settles after work resumes.".to_owned()
    } else {
        format!("Settles after work resumes; {keep} cancels.")
    };
    let switch_row = |key: &'static str, title: &'static str, copy: &str| {
        SettingItem::new(
            format!("settings.row.{key}"),
            title,
            setting_switch(state, key, title, t),
        )
        .copy(copy.to_owned())
    };
    vec![
        SettingGroup::new("settings.block.queue", "Queue")
            .row(switch_row(
                QUIET_NOTIFICATIONS,
                "Quiet notifications in the queue",
                "Agents that only read a notification stay out of your queue.",
            ))
            .row(switch_row(
                HIDDEN_SESSIONS,
                "Show hidden sessions in the queue",
                "Shared Codex sessions without a tile.",
            ))
            .row(switch_row(CREW, "Put the crew in the queue", ""))
            .build(t),
        SettingGroup::new("settings.block.auto-settle", "Auto-settle")
            .row(switch_row(
                AUTO_SETTLE,
                "Settle a turn once you have steered the agent",
                &settle_copy,
            ))
            .row(
                NumberRow::new(AUTO_SETTLE_ARM, "Wait before counting down", 5.0)
                    .unit("s")
                    .build(state, t),
            )
            .row(
                NumberRow::new(AUTO_SETTLE_COUNTDOWN, "Countdown before settling", 1.0)
                    .unit("s")
                    .build(state, t),
            )
            .build(t),
        sounds_section(state, t),
        muted_group(
            "settings.block.muted-repositories",
            "repo",
            "Muted repositories",
            muted_repos(state),
            "No muted repositories",
            t,
            unmute_repo,
        ),
        muted_group(
            "settings.block.muted-authors",
            "author",
            "Muted authors",
            muted_authors(state),
            "No muted authors",
            t,
            unmute_author,
        ),
    ]
}

pub(super) fn pills(state: &State, t: &Tokens) -> Vec<El> {
    let on = setting::on(&state.facts.settings, AUTO_SETTLE);
    let (settle, tone) = if on {
        ("auto-settle on", Tone::Good)
    } else {
        ("auto-settle off", Tone::Neutral)
    };
    vec![
        El::from(tag("settings.pill.hygiene.auto-settle", settle, tone, t)).role("status"),
        El::from(tag(
            "settings.pill.hygiene.repos",
            format!("{} repos", muted_repos(state).len()),
            Tone::Neutral,
            t,
        ))
        .role("status"),
        El::from(tag(
            "settings.pill.hygiene.authors",
            format!("{} authors", muted_authors(state).len()),
            Tone::Neutral,
            t,
        ))
        .role("status"),
    ]
}
