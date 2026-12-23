use attn_ui::Tokens;
use attn_ui::blocks::{Block, List, Notice, Prose};
use attn_ui::system::{Button, ListRow, Look, Reveal, Size, Tone, tag};
use rune::{El, Tx};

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

pub(super) fn blocks(state: &State, t: &Tokens) -> Vec<Block> {
    let profile = &state.facts.profiles.selected;
    let name = (state.facts.profiles.all.iter())
        .find(|shown| shown.id == *profile)
        .map_or("this profile", |shown| shown.name.as_str());
    let rows: Vec<El> = (permissions::choices(state, profile).into_iter())
        .flat_map(|(site, choice)| {
            permissions::each(choice)
                .map(|(devices, device, allowed)| row(&site, devices, device, allowed, t))
                .collect::<Vec<El>>()
        })
        .collect();
    let list = List::new(KEY, format!("Camera and microphone in {name}")).heading();
    let list = if rows.is_empty() {
        list.empty(
            format!("{KEY}.empty"),
            format!("No choice for a site in {name} yet."),
            None,
        )
    } else {
        rows.into_iter().fold(list, |list, row| list.row(row))
    };
    let mut blocks = vec![list.build(t)];
    if let Some(why) = &state.window.settings.permissions.refused {
        blocks.push(Notice::error(format!("{KEY}.error"), why.clone()).build(t));
    }
    blocks.push(
        Prose::hint(
            format!("{KEY}.about"),
            "A change counts from the site's next request. To stop a site that uses the camera or \
             the microphone now, reload or close its page. Remove a choice to be asked again.",
        )
        .build(t),
    );
    blocks
}

fn row(site: &str, devices: Devices, device: &str, allowed: bool, t: &Tokens) -> El {
    let key = format!("{KEY}.{site}.{device}");
    let press = |name: &str, label: &'static str, look, next: Option<bool>| {
        let site = site.to_owned();
        El::from(
            Button::new(label)
                .look(look)
                .size(Size::Compact)
                .help(format!("{label}: {device} for {}", site_name(&site)))
                .on_press_tx(move |state: &mut State, _: &mut Tx| {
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
    ListRow::new(key.clone(), site_name(site).to_owned())
        .still()
        .title(site_name(site).to_owned())
        .detail(device.to_owned())
        .controls(
            [
                El::from(tag(format!("{key}.choice"), said, tone, t)).role("status"),
                change,
                press("remove", "Remove", Look::Danger, None),
            ],
            Reveal::Always,
        )
        .build(t)
}
