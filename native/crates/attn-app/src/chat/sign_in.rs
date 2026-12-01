//! The sign-in card a chat's dock shows above the composer while the chat's provider has no
//! account on the chat's machine, and the sign-in shell it holds while the provider signs in
//! in a terminal.

use attn_client::Facts;
use attn_ui::Tokens;
use attn_ui::blocks::SignInCard;
use attn_ui::system::{Button, Look, Size, Type, keys_hint, words};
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
    pub(crate) scale: f32,
}

/// How tall the sign-in shell stands in the card: the fix shell's height in Settings →
/// Machines, which holds a 24-row terminal.
const SHELL_HEIGHT: f32 = 320.0;

fn key(pane: &str) -> String {
    format!("tile.{pane}.chat.sign_in")
}

pub(super) fn cancel_key(pane: &str) -> String {
    format!("{}.cancel", key(pane))
}

/// The card of the provider the chat of `session` asks, while it has no account.
pub(super) fn card(
    (pane, session): (&str, &str),
    facts: &Facts,
    signs: &Signs,
    t: &Tokens,
) -> Option<El> {
    let provider = accounts::of_chat(facts, session)?;
    let card = signs.accounts.card(&provider)?;
    let name = accounts::name(&provider);
    let on = if provider.host.is_empty() {
        String::new()
    } else {
        format!(" on {}", provider.host)
    };
    let key = key(pane);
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
    let card = match card {
        Card::SignedOut if signs.accounts.signed_out_mid_chat(session) => {
            SignInCard::new(&key, format!("{name} signed you out{on}"))
                .said("Sign in again to carry on. Your chat is kept.")
                .action(press(
                    "Sign in",
                    Look::Primary,
                    "sign_in",
                    accounts::sign_in,
                ))
        }
        Card::SignedOut => SignInCard::new(&key, format!("Sign in to {name}{on}"))
            .said(format!(
                "{name} has no account{on} yet. Send waits until it has one."
            ))
            .action(press(
                "Sign in",
                Look::Primary,
                "sign_in",
                accounts::sign_in,
            )),
        Card::Starting => {
            SignInCard::new(&key, format!("Sign in to {name}{on}")).said("Starting the sign-in…")
        }
        Card::Shell => {
            let owner = provider.shell();
            let card = SignInCard::new(&key, format!("Sign in to {name}{on}"))
                .said(format!(
                    "{name} signs in here. Follow it, and it opens its page in your browser."
                ))
                .body(shell(&owner, facts, signs, &part("shell"), t))
                .action(press(
                    "Cancel",
                    Look::Plain,
                    "cancel",
                    |state, provider, tx| accounts::cancel(state, &provider, tx),
                ));
            match (&signs.back, signs.shells.holds_keys(&owner)) {
                (Some(back), true) => card.aside(keys_hint([back.as_str()], "back to the chat", t)),
                _ => card,
            }
        }
        Card::Browser(url) => {
            let card = SignInCard::new(&key, format!("Sign in to {name}{on}")).said(format!(
                "{name}'s sign-in page opened in your browser. Finish there, and Send goes on."
            ));
            let card = match url {
                Some(_) => card.action(press(
                    "Open the page again",
                    Look::Plain,
                    "open",
                    accounts::open_again,
                )),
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
            SignInCard::new(&key, format!("Sign in to {name}{on}")).said("Checking the account…")
        }
        Card::Failed(why) => SignInCard::new(&key, format!("Sign in to {name}{on}"))
            .said(why.to_owned())
            .action(press(
                "Try again",
                Look::Primary,
                "retry",
                accounts::sign_in,
            )),
    };
    Some(card.build(t))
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

/// The panes that show a chat, with the provider each asks.
fn chat_panes(state: &State) -> Vec<(String, Provider)> {
    (crate::desktop::terminal_panes(&state.facts, &state.window).into_iter())
        .filter(|pane| pane.is_chat())
        .filter_map(|pane| {
            let provider = accounts::of_chat(&state.facts, &pane.session_id)?;
            Some((pane.pane_id.clone(), provider))
        })
        .collect()
}

/// The sign-in shells the chats shown hold in their cards.
pub(crate) fn shells_shown(state: &State) -> Vec<Owner> {
    (chat_panes(state).into_iter())
        .filter(|(_, provider)| matches!(state.window.accounts.card(provider), Some(Card::Shell)))
        .map(|(_, provider)| provider.shell())
        .collect()
}

/// The Settings chord hands the keyboard back from the sign-in shell to its card's Cancel.
pub(crate) fn hand_back(state: &State, owner: &Owner, tx: &mut Tx) {
    if let Some((pane, _)) = (chat_panes(state).into_iter()).find(|(_, p)| p.shell() == *owner) {
        tx.focus(cancel_key(&pane), false);
    }
}

/// The chord that hands the keyboard back from a sign-in shell, as the card names it.
pub(crate) fn back_chord(state: &State) -> Option<String> {
    let chord = (state.keymap).binding(&crate::action::Action::UiOpenSettings)?;
    Some(state.keymap.label(chord))
}
