use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Field, List, Notice, Prose, Status};
use attn_ui::system::{Button, FieldState, ListRow, Look, Reveal, Size, Tone, line_box, tag};
use rune::{El, TextEdit, Tx};
use rune_kit::TextInput;

use crate::State;
use crate::browser::extensions::{Added, ExtensionId};

const KEY: &str = "settings.chromium.extensions";
const PASTED: &str = "settings.chromium.extensions.pasted";
const ADD: &str = "settings.chromium.extensions.add";
const ERROR: &str = "settings.chromium.extensions.error";

/// The Chrome extensions of the selected attn profile, as its Chromium profile folder holds
/// them.
#[derive(Default)]
pub(crate) struct Extensions {
    pasted: TextEdit,
    profile: Option<String>,
    added: Vec<Added>,
    adding: Option<ExtensionId>,
    refused: Option<String>,
}

fn panel(state: &mut State) -> &mut Extensions {
    &mut state.window.settings.extensions
}

/// Reads the selected profile's extensions again when it is not the profile they were read for.
pub(super) fn follow(state: &mut State) {
    if state.window.settings.extensions.profile.as_ref() != Some(&state.facts.profiles.selected) {
        reread(state);
    }
}

pub(super) fn reread(state: &mut State) {
    let profile = state.facts.profiles.selected.clone();
    let added = crate::browser::chromium_profile(&profile)
        .map(|folder| crate::browser::extensions::listed(&folder))
        .unwrap_or_default();
    let extensions = panel(state);
    if extensions.profile.as_ref() != Some(&profile) {
        extensions.refused = None;
    }
    extensions.added = added;
    extensions.profile = Some(profile);
}

fn add(state: &mut State, _: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    let extensions = panel(state);
    let Some(id) = ExtensionId::find(&extensions.pasted.text) else {
        extensions.refused =
            Some("Paste a Chrome Web Store link, or the 32-letter id at the end of one.".into());
        return;
    };
    extensions.refused = None;
    extensions.adding = Some(id.clone());
    if let Err(why) = crate::browser::add_extension(&profile, id) {
        let extensions = panel(state);
        extensions.adding = None;
        extensions.refused = Some(why);
    }
}

fn remove(state: &mut State, id: &ExtensionId) {
    let profile = state.facts.profiles.selected.clone();
    let refused = crate::browser::remove_extension(&profile, id).err();
    panel(state).refused = refused;
    reread(state);
}

/// The download of an extension the person added in `profile` ended.
pub(crate) fn added(state: &mut State, profile: &str, result: Result<Added, String>) {
    let extensions = panel(state);
    extensions.adding = None;
    match result {
        Ok(_) => extensions.pasted = TextEdit::default(),
        Err(why) => extensions.refused = Some(why),
    }
    if extensions.profile.as_deref() == Some(profile) {
        reread(state);
    }
}

pub(super) fn blocks(state: &State, t: &Tokens) -> Vec<Block> {
    let extensions = &state.window.settings.extensions;
    let profile = &state.facts.profiles.selected;
    let name = state
        .facts
        .profiles
        .all
        .iter()
        .find(|shown| shown.id == *profile)
        .map_or("this profile", |shown| shown.name.as_str());
    let busy = extensions.adding.is_some();
    let list = extensions.added.iter().fold(
        List::new(KEY, format!("Chrome extensions in {name}")).heading(),
        |list, added| {
            let waits = crate::browser::extension_waits(&state.shared, profile, &added.id);
            list.row(row(added, waits, busy, t))
        },
    );
    let list = if extensions.added.is_empty() {
        list.empty(
            format!("{KEY}.empty"),
            format!("No Chrome extensions in {name}."),
            None,
        )
    } else {
        list
    };
    let mut blocks = vec![
        list.build(t),
        Field::new(PASTED, "Add an extension")
            .control(line_box(
                TextInput::new(&extensions.pasted)
                    .key(PASTED)
                    .label("Chrome Web Store link or extension id")
                    .placeholder("https://chromewebstore.google.com/detail/…")
                    .on_edit(|state: &mut State| &mut panel(state).pasted)
                    .on_submit(add),
                FieldState::disabled_if(busy),
                t,
            ))
            .build(t),
        Actions::new(format!("{KEY}.actions"))
            .push(
                Button::new("Add Extension")
                    .look(Look::Primary)
                    .disabled(busy)
                    .on_press_tx(add)
                    .build(t)
                    .key(ADD),
            )
            .build(),
    ];
    if let Some(id) = &extensions.adding {
        blocks.push(
            Status::new(
                format!("{KEY}.adding"),
                format!("Downloading {id} from the Chrome Web Store…"),
                true,
            )
            .build(t),
        );
    }
    if let Some(why) = &extensions.refused {
        blocks.push(Notice::error(ERROR, why.clone()).build(t));
    }
    if let Some(why) = crate::browser::extensions_refused(&state.shared, profile) {
        blocks.push(
            Notice::error(
                format!("{KEY}.settled"),
                format!("Chromium did not take {name}'s extensions: {why}"),
            )
            .build(t),
        );
    }
    blocks.push(
        Prose::hint(
            format!("{KEY}.about"),
            format!(
                "Extensions come from the Chrome Web Store and run only in {name}'s browser tiles, \
                 from when attn next starts. Chromium saves an added or removed extension about \
                 10 seconds later, so keep attn open that long before you restart it. Chromium \
                 runs in developer mode in a profile with extensions. Extensions do not update \
                 themselves: to update one, remove it, restart attn and add it again."
            ),
        )
        .build(t),
    );
    blocks.push(
        Prose::hint(
            format!("{KEY}.1password"),
            "To use 1Password: add its extension, restart attn, then in 1Password open \
             Settings, Browser, Add Browser and choose attn. 1Password connects only to a copy \
             of attn signed with a Developer ID.",
        )
        .build(t),
    );
    blocks
}

fn row(added: &Added, waits: bool, busy: bool, t: &Tokens) -> El {
    let id = &added.id;
    let key = |part: &str| format!("{KEY}.{id}.{part}");
    let when = if added.removed {
        Some("Removed when attn next starts")
    } else if waits {
        Some("Runs when attn next starts")
    } else {
        None
    };
    let removing = id.clone();
    ListRow::new(format!("{KEY}.{id}"), added.name.clone())
        .still()
        .wrap()
        .title(added.name.clone())
        .subtitle(format!("{} · {id}", added.version), t)
        .controls(
            when.map(|when| El::from(tag(key("when"), when, Tone::Neutral, t)).role("status"))
                .into_iter()
                .chain((!added.removed).then(|| {
                    Button::new("Remove")
                        .look(Look::Danger)
                        .size(Size::Compact)
                        .disabled(busy)
                        .on_press_tx(move |state: &mut State, _: &mut Tx| remove(state, &removing))
                        .build(t)
                        .key(key("remove"))
                        .into()
                })),
            Reveal::Always,
        )
        .build(t)
}
