//! The sign-in card a chat's dock shows above the composer while the chat's provider has no
//! account on the chat's machine, and the sign-in shell it holds while the provider signs in
//! in a terminal.

use attn_client::Facts;
use attn_ui::Tokens;
use attn_ui::blocks::Inline;
use attn_ui::blocks::SignInCard;
use attn_ui::system::{Button, FieldState, Look, Size, Type, keys_hint, line_box, words};
use rune::{El, Tx};

use crate::State;
use crate::accounts::{self, Card, Provider};
use crate::held_shell::{self, Owner, Shown};

/// What the card reads beside the chat's facts.
pub(crate) struct Signs<'a> {
    pub(crate) accounts: &'a accounts::Accounts,
    pub(crate) shells: &'a held_shell::Shells,
    pub(crate) terminals: &'a crate::terminal::Terminals,
    pub(crate) colors: &'a attn_ui::colors::TerminalColors,
    pub(crate) back: Option<String>,
    /// Whether the card draws its sign-in shell: a chat's leaves it to Settings while Settings
    /// shows the same card.
    pub(crate) draws_shell: bool,
    pub(crate) scale: f32,
}

/// How tall the sign-in shell stands in the card: the fix shell's height in Settings →
/// Machines, which holds a 24-row terminal.
const SHELL_HEIGHT: f32 = 320.0;

fn key(pane: &str) -> String {
    format!("tile.{pane}.chat.sign_in")
}

/// The card of the provider the chat of `session` asks, while it has no account.
pub(super) fn card(
    (pane, session): (&str, &str),
    facts: &Facts,
    signs: &Signs,
    t: &Tokens,
) -> Option<El> {
    let provider = accounts::in_dock(facts, signs.accounts, session)?;
    let place = Place {
        key: key(pane),
        chat: Some(session.to_owned()),
        asked: signs.accounts.asked(session) == Some(&provider),
        mid_chat: signs.accounts.signed_out_mid_chat(session),
        back_to: "back to the chat",
    };
    provider_card(&place, &provider, facts, signs, t)
}

/// Where a provider's card stands: its key, whether a chat there was signed out mid-way, and
/// what the chord that hands the keyboard back from its shell returns to.
pub(crate) struct Place {
    pub(crate) key: String,
    /// The session of the chat whose dock the card stands in; none in Settings.
    pub(crate) chat: Option<String>,
    /// The chat's model picker asked for this provider's card in place of the chat's own.
    pub(crate) asked: bool,
    pub(crate) mid_chat: bool,
    pub(crate) back_to: &'static str,
}

/// The card of `provider` while it has no account, as the dock and Settings → Agents draw it.
pub(crate) fn provider_card(
    place: &Place,
    provider: &Provider,
    facts: &Facts,
    signs: &Signs,
    t: &Tokens,
) -> Option<El> {
    let card = signs.accounts.card(provider)?;
    let name = signs.accounts.name(provider);
    let on = if provider.host.is_empty() {
        String::new()
    } else {
        format!(" on {}", provider.host)
    };
    let key = &place.key;
    let part = |name: &str| format!("{key}.{name}");
    let press = |label: &str, look: Look, name: &str, run: fn(&mut State, Provider, &mut Tx)| {
        let provider = provider.clone();
        let button = Button::new(label.to_owned()).look(look).size(Size::Compact);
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
    let start = |label: &str, name: &str| {
        let provider = provider.clone();
        let chat = place.chat.clone();
        El::from(
            Button::new(label.to_owned())
                .look(Look::Primary)
                .size(Size::Compact)
                .keycap("↩")
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    accounts::sign_in_from(state, provider.clone(), chat.clone(), tx)
                })
                .build(t),
        )
        .key(part(name))
    };
    let resting = matches!(
        card,
        Card::SignedOut | Card::Failed(_) | Card::NotInstalled { .. } | Card::InstallFailed(_)
    );
    let not_now = (place.chat.clone())
        .filter(|_| place.asked && resting)
        .map(|session| {
            El::from(
                Button::new("Not now")
                    .look(Look::Plain)
                    .size(Size::Compact)
                    .on_press_tx(move |state: &mut State, _: &mut Tx| {
                        accounts::dock_own_provider(state, &session)
                    })
                    .build(t),
            )
            .key(part("not_now"))
        });
    let card = match card {
        Card::SignedOut if place.mid_chat => {
            SignInCard::new(key, format!("{name} signed you out{on}"))
                .said("Sign in again to carry on. Your chat is kept.")
                .action(start("Sign in", "sign_in"))
        }
        Card::SignedOut => SignInCard::new(key, format!("Sign in to {name}{on}"))
            .said(format!(
                "{name} has no account{on} yet. Send waits until it has one."
            ))
            .action(start("Sign in", "sign_in")),
        Card::Starting => {
            SignInCard::new(key, format!("Sign in to {name}{on}")).said("Starting the sign-in…")
        }
        Card::Shell => {
            let owner = provider.shell();
            let card = SignInCard::new(key, format!("Sign in to {name}{on}")).said(format!(
                "{name} signs in here. Follow it, and it opens its page in your browser."
            ));
            let card = if signs.draws_shell {
                card.body(shell(&owner, facts, signs, &part("shell"), t))
            } else {
                card
            };
            let card = card.action(press(
                "Cancel",
                Look::Plain,
                "cancel",
                |state, provider, tx| accounts::cancel(state, &provider, tx),
            ));
            match (&signs.back, signs.shells.holds_keys(&owner)) {
                (Some(back), true) => card.aside(keys_hint([back.as_str()], place.back_to, t)),
                _ => card,
            }
        }
        Card::Browser {
            url,
            paste: takes,
            refused,
        } => {
            let (said, label) = match takes {
                Some("code") => (
                    format!(
                        "{name}'s sign-in page opened in your browser. Once you've signed in, it shows a code: copy it and paste it here."
                    ),
                    "Code from the page",
                ),
                Some("address") => (
                    format!(
                        "{name}'s sign-in page opened in your browser. If it ends on a page that does not load, paste that page's address here."
                    ),
                    "Address of the page",
                ),
                _ => (
                    format!(
                        "{name}'s sign-in page opened in your browser. If it shows a code, or ends on a page that does not load, paste the code or that page's address here."
                    ),
                    "Code or address from the page",
                ),
            };
            let card = SignInCard::new(key, format!("Sign in to {name}{on}"))
                .said(said)
                .body(paste(provider, signs, key, label, refused, t));
            let card = match url {
                Some(_) => card
                    .action(press(
                        "Open the page again",
                        Look::Plain,
                        "open",
                        accounts::open_again,
                    ))
                    .action(press("Copy link", Look::Plain, "copy", accounts::copy_link)),
                None => card,
            };
            card.action(press(
                "Cancel",
                Look::Plain,
                "cancel",
                |state, provider, tx| accounts::cancel(state, &provider, tx),
            ))
        }
        Card::Checking => {
            SignInCard::new(key, format!("Sign in to {name}{on}")).said("Checking the account…")
        }
        Card::Failed(why) => SignInCard::new(key, format!("Sign in to {name}{on}"))
            .said(why.to_owned())
            .action(start("Try again", "retry")),
        Card::NotInstalled {
            can_install,
            message,
        } => {
            let card = SignInCard::new(key, format!("{name} is not installed{on}"));
            if can_install {
                card.said(format!(
                    "attn can download {name} and put it on {}.",
                    machine(provider)
                ))
                .action(press(
                    &format!("Download {name}"),
                    Look::Primary,
                    "install",
                    accounts::install,
                ))
            } else {
                card.said(message.map_or_else(
                    || format!("Install {name} on {} to chat with it.", machine(provider)),
                    str::to_owned,
                ))
            }
        }
        Card::Installing { refused } => SignInCard::new(key, format!("Installing {name}{on}"))
            .said(refused.map_or_else(
                || "Downloading…".to_owned(),
                |why| format!("Still downloading: the cancel was refused. {why}"),
            ))
            .action(press(
                "Cancel",
                Look::Plain,
                "cancel",
                accounts::cancel_install,
            )),
        Card::InstallFailed(why) => SignInCard::new(key, format!("{name} is not installed{on}"))
            .said(why.to_owned())
            .action(press(
                "Try again",
                Look::Primary,
                "retry",
                accounts::install,
            )),
    };
    let card = match not_now {
        Some(not_now) => card.action(not_now),
        None => card,
    };
    Some(card.build(t))
}

fn machine(provider: &Provider) -> &str {
    if provider.host.is_empty() {
        "this machine"
    } else {
        &provider.host
    }
}

/// The field the person pastes the page's code or address into, with Continue, and why the
/// last paste was refused.
fn paste(
    provider: &Provider,
    signs: &Signs,
    key: &str,
    label: &str,
    refused: Option<&str>,
    t: &Tokens,
) -> El {
    let edited = provider.clone();
    let sent = provider.clone();
    let input = rune_kit::TextInput::new(&signs.accounts.pasted(provider))
        .key(format!("{key}.paste"))
        .label(label)
        .placeholder(label)
        .on_edit(move |state: &mut State| accounts::paste_field(state, &edited))
        .on_change(|state: &mut State, _: &mut Tx| accounts::paste_changed(state))
        .on_submit(move |state: &mut State, tx: &mut Tx| {
            accounts::send_pasted(state, sent.clone(), tx)
        });
    let sent = provider.clone();
    let field = Inline::loose()
        .w_full()
        .child(
            El::from(line_box(input, FieldState::Ready, t))
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            El::from(
                Button::new("Continue")
                    .look(Look::Primary)
                    .size(Size::Compact)
                    .keycap("↩")
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        accounts::send_pasted(state, sent.clone(), tx)
                    })
                    .build(t),
            )
            .key(format!("{key}.continue")),
        );
    attn_ui::blocks::Stack::tight()
        .w_full()
        .child(field)
        .children(refused.map(|why| {
            words(why.to_owned(), Type::Small, t.error)
                .key(format!("{key}.refused"))
                .wrap()
        }))
}

fn shell(owner: &Owner, facts: &Facts, signs: &Signs, key: &str, t: &Tokens) -> El {
    let screen = match held_shell::shown(facts, signs.shells, owner) {
        Shown::Held(binding) => crate::desktop::embedded_terminal(
            signs.terminals,
            signs.colors,
            (&binding.terminal_id, &binding.session_id),
            signs.shells.holds_keys(owner),
            signs.scale,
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
            words("Starting a shell…".to_owned(), Type::Small, t.text_tertiary)
        }
    };
    held_shell::holding_keys(screen, owner)
        .h(SHELL_HEIGHT)
        .border(1.0, t.border)
}

/// The cards shown now, by their keys, with the provider each draws: Settings → Agents',
/// which stand over the chats' while the dialog is open, then the chats'.
fn cards_shown(state: &State) -> Vec<(String, Provider)> {
    let chats = (crate::desktop::terminal_panes(&state.facts, &state.window).into_iter())
        .filter(|pane| pane.is_chat())
        .filter_map(|pane| {
            let provider =
                accounts::in_dock(&state.facts, &state.window.accounts, &pane.session_id)?;
            Some((key(&pane.pane_id), provider))
        });
    (crate::settings::accounts::cards_shown(state).into_iter())
        .chain(chats)
        .collect()
}

/// The sign-in shells the cards shown hold.
pub(crate) fn shells_shown(state: &State) -> Vec<Owner> {
    (cards_shown(state).into_iter())
        .filter(|(_, provider)| matches!(state.window.accounts.card(provider), Some(Card::Shell)))
        .map(|(_, provider)| provider.shell())
        .collect()
}

/// Hands the keyboard to the composer of the chat of `session`, whose dock started the sign-in
/// of `provider`, while it is in that chat's card: the card's controls go as the sign-in moves
/// on, and Return in the composer then sends the words that waited. The sign-in shell has one
/// key wherever it is drawn, so the keyboard in it is in that card only when no other card
/// shown draws it.
pub(crate) fn hand_keyboard_to_chat(
    state: &State,
    provider: &Provider,
    session: &str,
    tx: &mut Tx,
) {
    let Some(focused) = tx.focused().map(str::to_owned) else {
        return;
    };
    let shell = provider.shell();
    let in_shell = focused == shell.terminal_key();
    let drawn_in: Vec<String> = (crate::settings::accounts::cards_shown(state).into_iter())
        .chain(
            (crate::desktop::shown_panes(&state.facts, &state.window).into_iter())
                .filter(|pane| pane.is_chat())
                .filter_map(|pane| {
                    let provider =
                        accounts::in_dock(&state.facts, &state.window.accounts, &pane.session_id)?;
                    Some((key(&pane.pane_id), provider))
                }),
        )
        .filter(|(_, shown)| shown.shell() == shell)
        .map(|(card, _)| card)
        .collect();
    let panes = (crate::desktop::terminal_panes(&state.facts, &state.window).into_iter())
        .filter(|pane| pane.is_chat() && pane.session_id == session);
    for pane in panes {
        let card = key(&pane.pane_id);
        if focused.starts_with(&card) || (in_shell && drawn_in == [card]) {
            tx.focus(super::talk::composer_key(&pane.pane_id), true);
            return;
        }
    }
}

/// The Settings chord hands the keyboard back from the sign-in shell to its card's Cancel.
pub(crate) fn hand_back(state: &State, owner: &Owner, tx: &mut Tx) {
    if let Some((key, _)) = (cards_shown(state).into_iter()).find(|(_, p)| p.shell() == *owner) {
        tx.focus(format!("{key}.cancel"), false);
    }
}

/// The chord that hands the keyboard back from a sign-in shell, as the card names it.
pub(crate) fn back_chord(state: &State) -> Option<String> {
    let chord = (state.keymap).binding(&crate::action::Action::UiOpenSettings)?;
    Some(state.keymap.label(chord))
}
