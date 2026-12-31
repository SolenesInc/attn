use attn_client::Facts;
use attn_ui::Tokens;
use attn_ui::blocks::{Setup, SetupTerminal};
use attn_ui::colors::TerminalColors;
use attn_ui::system::{Button, IconSize, Look, Type, icon, words};
use rune::{El, Tx, col};

use crate::State;
use crate::accounts::{self, Card, Harness};
use crate::held_shell::{self, Owner, Shown};

pub(crate) struct Place<'a> {
    pub(crate) key: &'a str,
    pub(crate) draws_shell: bool,
    pub(crate) inset_shell: bool,
    pub(crate) scale: f32,
}

pub(crate) fn view(state: &State, place: &Place, harness: &Harness, t: &Tokens) -> Option<El> {
    let known = &state.window.accounts;
    let card = known.card(harness)?;
    let name = known.name(harness).to_owned();
    let machine = machine(harness, &state.facts);
    let key = place.key;
    let part = |name: &str| format!("{key}.{name}");
    let press = |label: String, look: Look, name: &str, run: fn(&mut State, Harness, &mut Tx)| {
        let harness = harness.clone();
        let button = Button::new(label).look(look);
        let mark = match name {
            "install" => Some(&attn_ui::icon::DOWNLOAD),
            _ => None,
        };
        let ink = if look == Look::Primary {
            t.on_primary
        } else {
            t.text_secondary
        };
        let button = match mark {
            Some(mark) => button.leading(icon(mark, IconSize::Small, ink).a11y_hidden()),
            None => button,
        };
        let button = if look == Look::Primary {
            button.keycap("↩")
        } else {
            button
        };
        El::from(
            button
                .on_press(move |state: &mut State, tx: &mut Tx| run(state, harness.clone(), tx))
                .build(t),
        )
        .key(part(name))
    };
    let cancel = || {
        press(
            "Cancel".to_owned(),
            Look::Plain,
            "cancel",
            |state, harness, tx| accounts::stop(state, &harness, tx),
        )
    };
    let listed = known.listed(harness);
    let setup = |said: String| {
        let setup = Setup::new(key, name.clone(), said);
        match listed {
            Some(listed) => setup.mark(crate::harness::logo::provider(
                state,
                listed.logo.as_deref(),
            )),
            None => setup,
        }
    };
    let pane = match card {
        Card::SignedOut => setup(format!("Not connected on {machine}")).line(press(
            "Connect".to_owned(),
            Look::Primary,
            "sign_in",
            accounts::sign_in,
        )),
        Card::Starting => setup("Starting the sign-in…".to_owned()),
        Card::Shell { command } => {
            let owner = harness.shell();
            if place.draws_shell {
                let colors = crate::color_scheme(&state.facts.settings)
                    .colors(t.dark)
                    .terminal;
                return Some(
                    SetupTerminal::new(
                        key,
                        short_command(command),
                        machine,
                        shell(state, &owner, &colors, &part("shell"), place.scale, t),
                    )
                    .ground(attn_ui::colors::rgb(colors.bg))
                    .focused(held_shell::holds_keys(state, &owner))
                    .hint(link_hint())
                    .inset(place.inset_shell)
                    .build(t),
                );
            }
            let signing = if known.signing_out(harness) {
                "Signing out"
            } else {
                "Signing in"
            };
            setup(format!("{signing} in a terminal on {machine}…")).line(cancel())
        }
        Card::Checking => setup("Checking your account…".to_owned()),
        Card::Failed(why) => setup(why.to_owned()).line(press(
            "Try again".to_owned(),
            Look::Primary,
            "retry",
            accounts::sign_in,
        )),
        Card::NotInstalled {
            can_install: true, ..
        } => setup(format!("Not installed on {machine}")).line(press(
            listed
                .and_then(|p| p.version.as_deref())
                .map_or_else(|| "Download".to_owned(), |v| format!("Download {v}")),
            Look::Primary,
            "install",
            accounts::install,
        )),
        Card::NotInstalled { message, .. } => setup(message.map_or_else(
            || format!("Install {name} on {machine} to chat with it."),
            str::to_owned,
        )),
        Card::Installing { refused } => setup(refused.map_or_else(
            || format!("Downloading to {machine}…"),
            |why| format!("Still downloading: the cancel was refused. {why}"),
        ))
        .line(cancel()),
        Card::InstallFailed(why) => setup(why.to_owned()).line(press(
            "Try again".to_owned(),
            Look::Primary,
            "retry",
            accounts::install,
        )),
    };
    Some(pane.build(t))
}

pub(crate) fn machine(harness: &Harness, facts: &Facts) -> String {
    if harness.host.is_empty() {
        crate::machine::Machines::of(facts).home_place()
    } else {
        crate::desktop::host::outpost_name(&harness.host, &facts.outposts)
    }
}

fn short_command(command: &[String]) -> String {
    let Some((first, rest)) = command.split_first() else {
        return String::new();
    };
    let program = std::path::Path::new(first)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(first);
    std::iter::once(program)
        .chain(rest.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

fn link_hint() -> &'static str {
    if attn_ui::platform() == rune::KeyPlatform::Mac {
        "⌘-click links"
    } else {
        "Ctrl-click links"
    }
}

fn shell(
    state: &State,
    owner: &Owner,
    colors: &TerminalColors,
    key: &str,
    scale: f32,
    t: &Tokens,
) -> El {
    let screen = match held_shell::shown(&state.facts, &state.window.shells, owner) {
        Shown::Held(binding) => crate::desktop::embedded_terminal(
            state,
            colors,
            (binding.terminal_id.as_str(), binding.session_id.as_str()),
            held_shell::holds_keys(state, owner),
            scale,
        ),
        Shown::Refused(why) => {
            return words(
                format!("Could not start the shell: {why}"),
                Type::Small,
                t.text_secondary,
            )
            .key(key.to_owned())
            .wrap();
        }
        Shown::Starting | Shown::None => {
            let starting = owner.clone();
            col()
                .key(key.to_owned())
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .on_layout_tx(move |state: &mut State, [_, _, w, h], tx: &mut Tx| {
                    held_shell::start_sized(state, &starting, (w, h), scale, tx);
                })
                .child(words(
                    "Starting a shell…".to_owned(),
                    Type::Small,
                    t.text_tertiary,
                ))
        }
    };
    held_shell::holding_keys(screen, owner)
}

pub(crate) fn shells_running(state: &State) -> Vec<Owner> {
    (state.window.accounts.in_shells())
        .map(Harness::shell)
        .collect()
}

fn shown(state: &State) -> Vec<(String, Harness)> {
    (crate::settings::route::setup_shown(state).into_iter())
        .chain(crate::settings::chat::setups_shown(state))
        .collect()
}

pub(crate) fn shells_shown(state: &State) -> Vec<Owner> {
    let mut owners: Vec<Owner> = (shown(state).into_iter())
        .filter(|(_, harness)| {
            matches!(
                state.window.accounts.card(harness),
                Some(Card::Shell { .. })
            )
        })
        .map(|(_, harness)| harness.shell())
        .collect();
    owners.dedup();
    owners
}

pub(crate) fn hand_back(state: &mut State, owner: &Owner, tx: &mut Tx) {
    if crate::settings::route::take_back_from_shell(state, owner, tx) {
        return;
    }
    let settings = crate::settings::chat::setups_shown(state);
    if let Some((cancel, _)) = (settings.into_iter()).find(|(_, p)| p.shell() == *owner) {
        tx.focus_and_reveal(cancel, false);
    }
}
