use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem};
use attn_ui::system::{Button, Look, Size, Tone, tag};
use rune::{El, Tx};

use super::browser::{profile_name, shortened};
use crate::State;
use crate::browser::Devices;
use crate::browser::permissions::{self, site_name};

const KEY: &str = "settings.chromium.permissions";

/// Why the last change to a site's choice was not kept.
#[derive(Default)]
pub(crate) struct Permissions {
    refused: Option<String>,
}

fn choose(state: &mut State, site: &str, devices: Devices, allowed: Option<bool>) {
    let profile = state.facts.profiles.selected.clone();
    let refused = permissions::choose(state, &profile, site, devices, allowed).err();
    state.window.settings.permissions.refused = refused;
}

pub(super) fn follow(state: &State) {
    permissions::follow(state, &state.facts.profiles.selected);
}

pub(super) fn group(state: &State, t: &Tokens) -> Block {
    let name = profile_name(state);
    let mut rows: Vec<SettingItem> = (permissions::choices(state, &state.facts.profiles.selected)
        .into_iter())
    .flat_map(|(site, choice)| {
        permissions::each(choice)
            .map(|(devices, device, allowed)| row(&site, devices, device, allowed, t))
            .collect::<Vec<_>>()
    })
    .collect();
    if rows.is_empty() {
        rows.push(SettingItem::empty(
            format!("{KEY}.empty"),
            format!("No choice for a site in {name} yet."),
        ));
    }
    let mut rows = shortened(state, KEY, rows, t);
    if let Some(why) = &state.window.settings.permissions.refused {
        let refused = Notice::error(format!("{KEY}.error"), why.clone()).build(t);
        let last = rows.pop().map(|row| row.under_blocks([refused]));
        rows.extend(last);
    }
    SettingGroup::new(KEY, "Camera and microphone")
        .aside(format!("in {name}"))
        .description(
            "A change counts from the site's next request. To stop a site that uses the camera \
             or the microphone now, reload or close its page. Remove a choice to be asked again.",
        )
        .list(format!("Camera and microphone in {name}"))
        .rows(rows)
        .build(t)
}

fn row(site: &str, devices: Devices, device: &str, allowed: bool, t: &Tokens) -> SettingItem {
    let key = format!("{KEY}.{site}.{device}");
    let press = |name: &str, label: &'static str, look, next: Option<bool>| {
        let site = site.to_owned();
        El::from(
            Button::new(label)
                .look(look)
                .size(Size::Compact)
                .help(format!("{label}: {device} for {}", site_name(&site)))
                .on_press(move |state: &mut State, _: &mut Tx| {
                    choose(state, &site, devices, next);
                })
                .build(t),
        )
        .key(format!("{key}.{name}"))
    };
    let (said, tone) = if allowed {
        ("Allowed", Tone::Good)
    } else {
        ("Blocked", Tone::Neutral)
    };
    let change = if allowed {
        press("block", "Block", Look::Quiet, Some(false))
    } else {
        press("allow", "Allow", Look::Quiet, Some(true))
    };
    SettingItem::item(key.clone(), site_name(site).to_owned())
        .subtitle_keyed(format!("{key}.device"), device.to_owned(), t)
        .actions([
            El::from(tag(format!("{key}.choice"), said, tone, t)).role("status"),
            change,
            press("remove", "Remove", Look::Danger, None),
        ])
}
