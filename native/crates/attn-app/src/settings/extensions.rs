use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem, Status};
use attn_ui::system::{Button, FieldState, Look, Size, TextInput, Tone, tag};
use rune::{El, TextEdit, Tx};

use super::browser::{profile_name, shortened};
use super::controls::text_control;
use crate::State;
use crate::browser::extensions::{Added, ExtensionId, STORE, Wanted, store_search};

const KEY: &str = "settings.chromium.extensions";
const PASTED: &str = "settings.chromium.extensions.pasted";
const ADD: &str = "settings.chromium.extensions.add";
const OPEN_STORE: &str = "settings.chromium.extensions.store.open";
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

fn submit(state: &mut State, tx: &mut Tx) {
    match Wanted::read(&panel(state).pasted.text) {
        Wanted::Extension(id) => add(state, id),
        Wanted::Words(words) => open_store(state, store_search(&words), tx),
        Wanted::Nothing | Wanted::LinkWithoutId => {
            panel(state).refused = Some(
                "Type a name to search for, or paste an extension's Chrome Web Store link or \
                 its 32-letter id."
                    .into(),
            );
        }
    }
}

fn add(state: &mut State, id: ExtensionId) {
    let profile = state.facts.profiles.selected.clone();
    let extensions = panel(state);
    extensions.refused = None;
    extensions.adding = Some(id.clone());
    if let Err(why) = crate::browser::add_extension(&profile, id) {
        let extensions = panel(state);
        extensions.adding = None;
        extensions.refused = Some(why);
    }
}

fn visit_store(state: &mut State, tx: &mut Tx) {
    let url = match Wanted::read(&panel(state).pasted.text) {
        Wanted::Words(words) => store_search(&words),
        Wanted::Nothing | Wanted::Extension(_) | Wanted::LinkWithoutId => STORE.to_owned(),
    };
    open_store(state, url, tx);
}

fn open_store(state: &mut State, url: String, tx: &mut Tx) {
    if !crate::browser::open_on_current_desktop(state, url, tx) {
        panel(state).refused =
            Some("The Chrome Web Store opens in a browser tile, and no desktop is open.".into());
        return;
    }
    let extensions = panel(state);
    extensions.refused = None;
    if matches!(Wanted::read(&extensions.pasted.text), Wanted::Words(_)) {
        extensions.pasted = TextEdit::default();
    }
    super::close(state, tx);
}

fn remove(state: &mut State, id: &ExtensionId) {
    let profile = state.facts.profiles.selected.clone();
    let refused = crate::browser::remove_extension(&profile, id).err();
    panel(state).refused = refused;
    reread(state);
}

/// The download of an extension the person added in `profile` ended.
pub(crate) fn added(state: &mut State, profile: &str, result: Result<Added, String>) {
    if result.is_ok() {
        state.window.settings.whole.show(KEY);
    }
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

pub(super) fn group(state: &State, t: &Tokens) -> Block {
    let extensions = &state.window.settings.extensions;
    let profile = &state.facts.profiles.selected;
    let name = profile_name(state);
    let busy = extensions.adding.is_some();
    let mut rows: Vec<SettingItem> = (extensions.added.iter())
        .map(|added| {
            let waits = crate::browser::extension_waits(&state.shared, profile, &added.id);
            row(added, waits, busy, t)
        })
        .collect();
    if rows.is_empty() {
        rows.push(SettingItem::empty(
            format!("{KEY}.empty"),
            format!("No Chrome extensions in {name}."),
        ));
    }
    SettingGroup::new(KEY, "Extensions")
        .aside(format!("in {name}"))
        .description(format!(
            "Extensions from the Chrome Web Store run only in {name}'s browser tiles."
        ))
        .rows(shortened(state, KEY, rows, t))
        .row(store_row(t))
        .row(add_row(state, name, t))
        .row(
            SettingItem::item(format!("{KEY}.1password"), "Using 1Password").subtitle_keyed(
                format!("{KEY}.1password.steps"),
                "Add its extension, restart attn, then in 1Password open Settings, Browser, Add \
                 Browser and choose attn. A released attn is in /Applications, and one built \
                 from source is in the Applications folder in your home folder. 1Password \
                 accepts an attn signed with an Apple certificate.",
                t,
            ),
        )
        .build(t)
}

fn store_row(t: &Tokens) -> SettingItem {
    SettingItem::item(format!("{KEY}.store"), "Find an extension")
        .subtitle_keyed(
            format!("{KEY}.store.steps"),
            "Settings closes and the Chrome Web Store opens in a browser tile. Copy the link of \
             the extension's page there, then come back and paste it below.",
            t,
        )
        .actions([Button::new("Open Web Store")
            .on_press(visit_store)
            .build(t)
            .key(OPEN_STORE)
            .into()])
}

fn add_row(state: &State, name: &str, t: &Tokens) -> SettingItem {
    let extensions = &state.window.settings.extensions;
    let busy = extensions.adding.is_some();
    let searches = matches!(Wanted::read(&extensions.pasted.text), Wanted::Words(_));
    let label = if searches {
        "Search Web Store"
    } else {
        "Add Extension"
    };
    let input = TextInput::new(&extensions.pasted)
        .key(PASTED)
        .label("Extension name, Chrome Web Store link or id")
        .placeholder("Name, Web Store link or id")
        .on_edit(|state: &mut State| &mut panel(state).pasted)
        .on_submit(submit);
    let button = Button::new(label)
        .look(Look::Primary)
        .disabled(busy)
        .on_press(submit)
        .build(t)
        .key(ADD);
    let adding = extensions.adding.as_ref().map(|id| {
        Status::new(
            format!("{KEY}.adding"),
            format!("Downloading {id} from the Chrome Web Store…"),
            true,
        )
        .build(t)
    });
    let refused =
        (extensions.refused.as_ref()).map(|why| Notice::error(ERROR, why.clone()).build(t));
    let settled = crate::browser::extensions_refused(&state.shared, &state.facts.profiles.selected)
        .map(|why| {
            Notice::error(
                format!("{KEY}.settled"),
                format!("Chromium did not take {name}'s extensions: {why}"),
            )
            .build(t)
        });
    SettingItem::new(
        format!("{KEY}.new"),
        "Add an extension",
        text_control(
            input,
            FieldState::disabled_if(busy),
            Some(button.into()),
            None,
            t,
        ),
    )
    .copy(
        "It runs from when attn next starts. Chromium saves an added or removed extension about \
         10 seconds later, so keep attn open that long before you restart it. To update one, \
         remove it, restart attn and add it again.",
    )
    .under_blocks(adding.into_iter().chain(refused).chain(settled))
}

fn row(added: &Added, waits: bool, busy: bool, t: &Tokens) -> SettingItem {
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
    SettingItem::item(format!("{KEY}.{id}"), added.name.clone())
        .subtitle_keyed(key("version"), format!("{} · {id}", added.version), t)
        .actions(
            when.map(|when| El::from(tag(key("when"), when, Tone::Neutral, t)).role("status"))
                .into_iter()
                .chain((!added.removed).then(|| {
                    Button::new("Remove")
                        .look(Look::Danger)
                        .size(Size::Compact)
                        .disabled(busy)
                        .on_press(move |state: &mut State, _: &mut Tx| remove(state, &removing))
                        .build(t)
                        .key(key("remove"))
                        .into()
                })),
        )
}
