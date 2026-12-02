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
    let provider = accounts::of_chat(facts, session)?;
    let place = Place {
        key: key(pane),
        mid_chat: signs.accounts.signed_out_mid_chat(session),
        back_to: "back to the chat",
    };
    provider_card(&place, &provider, facts, signs, t)
}

/// Where a provider's card stands: its key, whether a chat there was signed out mid-way, and
/// what the chord that hands the keyboard back from its shell returns to.
pub(crate) struct Place {
    pub(crate) key: String,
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
    let name = accounts::name(provider);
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
    let card = match card {
        Card::SignedOut if place.mid_chat => {
            SignInCard::new(key, format!("{name} signed you out{on}"))
                .said("Sign in again to carry on. Your chat is kept.")
                .action(press(
                    "Sign in",
                    Look::Primary,
                    "sign_in",
                    accounts::sign_in,
                ))
        }
        Card::SignedOut => SignInCard::new(key, format!("Sign in to {name}{on}"))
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
        Card::Browser(url) => {
            let card = SignInCard::new(key, format!("Sign in to {name}{on}")).said(format!(
                "{name}'s sign-in page opened in your browser. Finish signing in there."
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
            SignInCard::new(key, format!("Sign in to {name}{on}")).said("Checking the account…")
        }
        Card::Failed(why) => SignInCard::new(key, format!("Sign in to {name}{on}"))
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

/// The cards shown now, by their keys, with the provider each draws: Settings → Agents',
/// which stand over the chats' while the dialog is open, then the chats'.
fn cards_shown(state: &State) -> Vec<(String, Provider)> {
    let chats = (crate::desktop::terminal_panes(&state.facts, &state.window).into_iter())
        .filter(|pane| pane.is_chat())
        .filter_map(|pane| {
            let provider = accounts::of_chat(&state.facts, &pane.session_id)?;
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
