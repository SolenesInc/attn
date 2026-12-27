use attn_ui::Tokens;
use attn_ui::system::{self, IconSize};
use rune::{Color, El, Tx};

use crate::State;
use crate::sidebar::actions;

pub(crate) fn title_tools(state: &State, t: &Tokens) -> Vec<El> {
    let queue = actions::queue_flow(state);
    let flow = if queue {
        "Switch to desktop flow"
    } else {
        "Switch to queue flow"
    };
    let collapsed = state.window.sidebar_hidden;
    let sidebar = if collapsed {
        "Show sidebar"
    } else {
        "Collapse sidebar"
    };
    vec![
        system::Button::new("New")
            .size(system::Size::Compact)
            .on_press(|state: &mut State, tx: &mut Tx| {
                crate::dispatch(state, crate::Action::SessionNew, tx);
            })
            .build(t)
            .key("titlebar.new")
            .label("New agent")
            .into(),
        tool(
            "titlebar.commands",
            "Commands",
            &attn_ui::icon::COMMANDS,
            |state, tx| {
                crate::dispatch(state, crate::Action::UiCommandPalette, tx);
            },
        )
        .ink(tool_ink(false, t))
        .build(t)
        .into(),
        tool(
            "titlebar.flow",
            flow,
            if queue {
                &attn_ui::icon::DESKTOP_FLOW
            } else {
                &attn_ui::icon::QUEUE_FLOW
            },
            actions::toggle_flow,
        )
        .ink(tool_ink(false, t))
        .build(t)
        .into(),
        tool(
            "titlebar.sidebar",
            sidebar,
            if collapsed {
                &attn_ui::icon::EXPAND
            } else {
                &attn_ui::icon::COLLAPSE
            },
            |state, tx| {
                crate::dispatch(state, crate::Action::SessionToggleSidebar, tx);
            },
        )
        .ink(tool_ink(false, t))
        .build(t)
        .into(),
        crate::notifications::title_button(state, t),
    ]
    .into_iter()
    .chain(crate::module::title_bar(state, crate::module::At::Start, t))
    .collect()
}

pub(crate) fn title_panels(state: &State, t: &Tokens) -> Vec<El> {
    let garden_open = crate::garden::mode(state) != crate::garden::Mode::Closed;
    let automations_open = crate::automations::is_open(state);
    crate::module::title_bar(state, crate::module::At::End, t)
        .into_iter()
        .chain(std::iter::once(crate::machines::button(state, t)))
        .chain(
            [
                (
                    tool(
                        "titlebar.garden",
                        if garden_open {
                            "Hide the garden"
                        } else {
                            "Show the garden"
                        },
                        &attn_ui::icon::GARDEN,
                        crate::garden::toggle_from_icon,
                    ),
                    garden_open,
                ),
                (
                    tool(
                        "titlebar.notebook",
                        &format!(
                            "Open Notebook{}",
                            keys_of(state, &crate::Action::NotebookOpenFullscreen)
                        ),
                        &attn_ui::icon::NOTEBOOK,
                        |state, tx| {
                            crate::dispatch(state, crate::Action::NotebookOpenFullscreen, tx);
                        },
                    ),
                    state.window.layer() == Some(crate::shell::Layer::Notebook),
                ),
                (
                    tool(
                        "titlebar.ledger",
                        &format!(
                            "Open Ledger{}",
                            keys_of(state, &crate::Action::SessionsOpen)
                        ),
                        &attn_ui::icon::LEDGER,
                        crate::ledger::open_last,
                    ),
                    crate::ledger::is_open(state),
                ),
                (
                    tool(
                        "titlebar.automations",
                        if automations_open {
                            "Hide Automations"
                        } else {
                            "Show Automations"
                        },
                        &attn_ui::icon::AUTOMATIONS,
                        crate::automations::toggle,
                    ),
                    automations_open,
                ),
            ]
            .into_iter()
            .map(|(button, open)| {
                let button = button.selected(open).ink(tool_ink(open, t));
                opens(button.build(t).into(), open)
            }),
        )
        .chain(crate::asks::title_button(state, t))
        .collect()
}

fn keys_of(state: &State, action: &crate::Action) -> String {
    state
        .keymap
        .binding(action)
        .map(|b| format!(" ({})", state.keymap.label(b)))
        .unwrap_or_default()
}

pub(crate) fn tool_ink(open: bool, t: &Tokens) -> Color {
    if open {
        t.text_primary
    } else {
        t.text_tertiary
    }
}

pub(crate) fn opens(button: El, open: bool) -> El {
    button.checked(open)
}

fn tool(
    key: &str,
    label: &str,
    glyph: impl Into<attn_ui::Glyph>,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> system::IconButton {
    system::icon_button(key, label, glyph, IconSize::Regular).on_press(press)
}
