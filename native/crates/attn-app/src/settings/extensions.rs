use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem, Status};
use attn_ui::system::{Button, FieldState, Look, Size, TextInput, Tone, tag};
use rune::{El, TextEdit, Tx};

use super::browser::{profile_name, shortened};
use super::controls::{OWN, same_or_own, text_control};
use crate::State;
use crate::browser::adding;
use crate::browser::extensions::{Added, ExtensionId, STORE, Wanted, store_search};

const KEY: &str = "settings.chromium.extensions";
const PASTED: &str = "settings.chromium.extensions.pasted";
const ADD: &str = "settings.chromium.extensions.add";
const OPEN_STORE: &str = "settings.chromium.extensions.store.open";
const SWITCH: &str = "chromium.extensions.list";
const ERROR: &str = "settings.chromium.extensions.error";

#[derive(Default)]
pub(crate) struct Extensions {
    pasted: TextEdit,
    /// Why the field's text is refused, in the profile it was typed for.
    refused: Option<(String, String)>,
}

fn panel(state: &mut State) -> &mut Extensions {
    &mut state.window.settings.extensions
}

fn refuse(state: &mut State, why: &str) {
    let profile = state.facts.profiles.selected.clone();
    panel(state).refused = Some((profile, why.to_owned()));
}

pub(super) fn follow(state: &State) {
    adding::follow_profile(state, &state.facts.profiles.selected);
}

pub(super) fn arrive(state: &State) {
    adding::list_again(state, &state.facts.profiles.selected);
}

fn submit(state: &mut State, tx: &mut Tx) {
    match Wanted::read(&panel(state).pasted.text) {
        Wanted::Extension(id) => {
            panel(state).refused = None;
            adding::add(state, &state.facts.profiles.selected, id);
        }
        Wanted::Words(words) => open_store(state, store_search(&words), tx),
        Wanted::Nothing | Wanted::LinkWithoutId => {
            refuse(
                state,
                "Type a name to search for, or paste an extension's Chrome Web Store link or its \
                 32-letter id.",
            );
        }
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
        return refuse(
            state,
            "The Chrome Web Store opens in a browser tile, and no desktop is open.",
        );
    }
    let extensions = panel(state);
    extensions.refused = None;
    if matches!(Wanted::read(&extensions.pasted.text), Wanted::Words(_)) {
        extensions.pasted = TextEdit::default();
    }
    super::close(state, tx);
}

pub(super) fn added(state: &mut State, added: &Added) {
    state.window.settings.whole.show(KEY);
    let extensions = panel(state);
    if ExtensionId::find(&extensions.pasted.text).as_ref() == Some(&added.id) {
        extensions.pasted = TextEdit::default();
    }
}

pub(super) fn group(state: &State, t: &Tokens) -> Block {
    let profile = &state.facts.profiles.selected;
    let name = profile_name(state);
    let busy = adding::adding(&state.shared, profile).is_some();
    let own = adding::runs_own(&state.shared, profile);
    let mut rows: Vec<SettingItem> = (adding::listed(&state.shared, profile).iter())
        .map(|added| {
            let waits = adding::waits(&state.shared, profile, &added.id);
            row(added, waits, busy, t)
        })
        .collect();
    if rows.is_empty() {
        rows.push(SettingItem::empty(
            format!("{KEY}.empty"),
            if own {
                format!("No Chrome extensions in {name}.")
            } else {
                "No Chrome extensions.".to_owned()
            },
        ));
    }
    SettingGroup::new(KEY, "Extensions")
        .aside(format!("in {name}"))
        .description(format!(
            "These Chrome Web Store extensions run in the browser tiles of {}. What an extension \
             stores, such as its sign-in, stays separate in each profile.",
            adding::reaches(state, profile)
        ))
        .row(list_row(name, own, busy, t))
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

fn list_row(name: &str, own: bool, busy: bool, t: &Tokens) -> SettingItem {
    let switch = same_or_own(
        SWITCH,
        "Extensions",
        own,
        busy,
        t,
        |state: &mut State, value, _| {
            let profile = &state.facts.profiles.selected;
            match adding::choose_list(state, profile, value == OWN) {
                Ok(()) => panel(state).refused = None,
                Err(why) => refuse(state, &why),
            }
        },
    );
    SettingItem::new(
        format!("{KEY}.list"),
        format!("Extensions in {name}"),
        switch,
    )
    .copy(
        "A list of its own starts as a copy of the shared one. If you switch back, attn keeps it \
         for next time. A switch takes effect when attn next starts.",
    )
}

fn store_row(t: &Tokens) -> SettingItem {
    SettingItem::item(format!("{KEY}.store"), "Find an extension")
        .subtitle_keyed(
            format!("{KEY}.store.steps"),
            "Settings closes and the Chrome Web Store opens in a browser tile. On an extension's \
             page there, press Add Extension in the bar under the address.",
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
    let profile = &state.facts.profiles.selected;
    let adding = adding::adding(&state.shared, profile);
    let busy = adding.is_some();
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
    let adding = adding.map(|id| {
        Status::new(
            format!("{KEY}.adding"),
            format!("Downloading {id} from the Chrome Web Store…"),
            true,
        )
        .build(t)
    });
    let refused = (extensions.refused.as_ref())
        .filter(|(refused_in, _)| refused_in == profile)
        .map(|(_, why)| why.clone())
        .or_else(|| adding::failed(&state.shared, profile))
        .map(|why| Notice::error(ERROR, why).build(t));
    let settled = adding::refused(&state.shared, profile, name)
        .map(|why| Notice::error(format!("{KEY}.settled"), why).build(t));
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
                        .on_press(move |state: &mut State, _: &mut Tx| {
                            adding::remove(state, &state.facts.profiles.selected, &removing);
                        })
                        .build(t)
                        .key(key("remove"))
                        .into()
                })),
        )
}
