//! A provider's setup: what a chat harness's provider needs before its models run, and the next
//! step, drawn from what the window knows of the provider's account. The model picker shows it
//! in place of its models; Settings → Agents shows it under the provider's row while it runs.

use attn_client::Facts;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Setup, setup_terminal};
use attn_ui::system::{Button, FieldState, IconSize, Look, Type, icon, line_box, words};
use rune::{El, KeyEvent, Tx};

use crate::State;
use crate::accounts::{self, Card, Provider};
use crate::held_shell::{self, Owner, Shown};

/// Where a setup stands: its key, whether it draws the sign-in shell, which has one key wherever
/// it is drawn, and the keys its paste field hands on before it types.
pub(crate) struct Place<'a> {
    pub(crate) key: &'a str,
    pub(crate) draws_shell: bool,
    pub(crate) scale: f32,
    pub(crate) field_keys: Option<fn(&mut State, &KeyEvent, &mut Tx) -> bool>,
}

/// The key of the field a setup keyed `key` takes what the sign-in page gives back in.
pub(crate) fn paste_key(key: &str) -> String {
    format!("{key}.paste")
}

/// The setup of `provider` while it is not ready.
pub(crate) fn view(state: &State, place: &Place, provider: &Provider, t: &Tokens) -> Option<El> {
    let known = &state.window.accounts;
    let card = known.card(provider)?;
    let name = known.name(provider).to_owned();
    let machine = machine(provider, &state.facts);
    let key = place.key;
    let part = |name: &str| format!("{key}.{name}");
    let press = |label: String, look: Look, name: &str, run: fn(&mut State, Provider, &mut Tx)| {
        let provider = provider.clone();
        let button = Button::new(label).look(look);
        let mark = match name {
            "install" => Some(&attn_ui::icon::DOWNLOAD),
            "open" => Some(&attn_ui::icon::POP_OUT),
            "copy" => Some(&attn_ui::icon::COPY),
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
                .on_press_tx(move |state: &mut State, tx: &mut Tx| run(state, provider.clone(), tx))
                .build(t),
        )
        .key(part(name))
    };
    let cancel = || {
        press(
            "Cancel".to_owned(),
            Look::Plain,
            "cancel",
            |state, provider, tx| accounts::stop(state, &provider, tx),
        )
    };
    let listed = known.listed_provider(provider);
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
        Card::SignedOut => {
            let in_terminal = listed.is_some_and(|p| p.sign_in.iter().any(|m| m == "terminal"));
            let label = if in_terminal {
                "Sign in"
            } else {
                "Sign in with your browser"
            };
            setup(format!("Not signed in on {machine}")).line(press(
                label.to_owned(),
                Look::Primary,
                "sign_in",
                accounts::sign_in,
            ))
        }
        Card::Starting => setup("Starting the sign-in…".to_owned()),
        Card::Shell { command } => {
            let owner = provider.shell();
            if place.draws_shell {
                return Some(setup_terminal(
                    key,
                    command.join(" "),
                    machine,
                    shell(state, &owner, &part("shell"), place.scale, t),
                    t,
                ));
            }
            let signing = if known.signing_out(provider) {
                "Signing out"
            } else {
                "Signing in"
            };
            setup(format!("{signing} in a terminal on {machine}…")).line(cancel())
        }
        Card::Browser {
            url,
            paste: takes,
            refused,
        } => {
            let page = url.is_some().then(|| {
                Inline::loose()
                    .w_full()
                    .child(
                        press(
                            "Open again".to_owned(),
                            Look::Plain,
                            "open",
                            accounts::open_again,
                        )
                        .grow(1.0),
                    )
                    .child(
                        press(
                            "Copy link".to_owned(),
                            Look::Plain,
                            "copy",
                            accounts::copy_link,
                        )
                        .grow(1.0),
                    )
            });
            let page = page.unwrap_or_else(|| Inline::loose().w_full().child(cancel().grow(1.0)));
            if takes == Some("code") {
                let field = paste(state, place, provider, "Code", true, t);
                setup(format!("Paste the code {name}'s page shows you"))
                    .line(field)
                    .line(page)
                    .lines(refusal(key, refused, t))
            } else {
                let placeholder = match (takes, provider.host.is_empty()) {
                    (Some("address"), true) => "Page didn’t load? Paste its address",
                    (Some("address"), false) => "Paste the address the page ends on",
                    _ => "Paste what the page gives you",
                };
                let field = paste(state, place, provider, placeholder, false, t);
                let setup = setup("Finish signing in in your browser".to_owned())
                    .toward(&attn_ui::icon::BROWSER);
                let setup = if provider.host.is_empty() {
                    setup.line(page).line(field)
                } else {
                    setup.line(field).line(page)
                };
                setup.lines(refusal(key, refused, t))
            }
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

/// Where a setup's words name the provider's machine: the home's as a sentence names it, or the
/// outpost by name.
fn machine(provider: &Provider, facts: &Facts) -> String {
    if provider.host.is_empty() {
        crate::machine::Machines::of(facts).home_place()
    } else {
        crate::desktop::host::outpost_name(&provider.host, &facts.outposts)
    }
}

fn refusal(key: &str, refused: Option<&str>, t: &Tokens) -> Option<El> {
    refused.map(|why| {
        words(why.to_owned(), Type::Small, t.error)
            .key(format!("{key}.refused"))
            .wrap()
    })
}

/// The field the person pastes what the sign-in page gives back into, with Continue beside a
/// code's.
fn paste(
    state: &State,
    place: &Place,
    provider: &Provider,
    label: &str,
    code: bool,
    t: &Tokens,
) -> El {
    let (edited, sent) = (provider.clone(), provider.clone());
    let input = rune_kit::TextInput::new(&state.window.accounts.pasted(provider))
        .key(paste_key(place.key))
        .label(label)
        .placeholder(label)
        .on_edit(move |state: &mut State| accounts::paste_field(state, &edited))
        .on_submit(move |state: &mut State, tx: &mut Tx| {
            accounts::send_pasted(state, sent.clone(), tx)
        });
    let input = match place.field_keys {
        Some(keys) => input.on_key(keys),
        None => input,
    };
    let field = El::from(line_box(input, FieldState::Ready, t))
        .grow(1.0)
        .min_w(0.0);
    if !code {
        return field;
    }
    let sent = provider.clone();
    Inline::loose().w_full().child(field).child(
        El::from(
            Button::new("Continue")
                .look(Look::Primary)
                .keycap("↩")
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    accounts::send_pasted(state, sent.clone(), tx)
                })
                .build(t),
        )
        .key(format!("{}.continue", place.key)),
    )
}

fn shell(state: &State, owner: &Owner, key: &str, scale: f32, t: &Tokens) -> El {
    let screen = match held_shell::shown(&state.facts, &state.window.shells, owner) {
        Shown::Held(binding) => {
            let colors = crate::color_scheme(&state.facts.settings)
                .colors(t.dark)
                .terminal;
            crate::desktop::embedded_terminal(
                &state.terminals,
                &colors,
                (&binding.terminal_id, &binding.session_id),
                state.window.shells.holds_keys(owner),
                scale,
            )
        }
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
            words("Starting a shell…".to_owned(), Type::Small, t.text_tertiary)
        }
    };
    held_shell::holding_keys(screen, owner)
}

/// The sign-in shells whose sign-in runs, drawn or not: the window keeps each attached, so its
/// command's exit answers the sign-in while the picker is closed.
pub(crate) fn shells_running(state: &State) -> Vec<Owner> {
    (state.window.accounts.in_shells())
        .map(Provider::shell)
        .collect()
}

/// The setups shown now, with the provider each draws: the model picker's by its key, then
/// Settings → Agents' by the key of the Cancel that stops each.
fn shown(state: &State) -> Vec<(String, Provider)> {
    (crate::settings::route::setup_shown(state).into_iter())
        .chain(crate::settings::accounts::setups_shown(state))
        .collect()
}

/// The sign-in shells the setups shown draw.
pub(crate) fn shells_shown(state: &State) -> Vec<Owner> {
    let mut owners: Vec<Owner> = (shown(state).into_iter())
        .filter(|(_, provider)| {
            matches!(
                state.window.accounts.card(provider),
                Some(Card::Shell { .. })
            )
        })
        .map(|(_, provider)| provider.shell())
        .collect();
    owners.dedup();
    owners
}

/// The Settings chord hands the keyboard back from the sign-in shell to the setup that draws it.
pub(crate) fn hand_back(state: &mut State, owner: &Owner, tx: &mut Tx) {
    if crate::settings::route::take_back_from_shell(state, owner, tx) {
        return;
    }
    let settings = crate::settings::accounts::setups_shown(state);
    if let Some((cancel, _)) = (settings.into_iter()).find(|(_, p)| p.shell() == *owner) {
        tx.focus(cancel, false);
    }
}
