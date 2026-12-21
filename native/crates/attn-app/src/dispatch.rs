use attn_protocol::SetSettingMessage;
use rune::Tx;

use crate::State;
use crate::action::Action;
use crate::palette::Face;
use crate::picker::{self, Direction};
use crate::shell::{Layer, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ran,
    Unavailable,
    Pending,
}

pub fn dispatch(state: &mut State, action: Action, tx: &mut Tx) -> bool {
    match run(state, action.clone(), tx) {
        Outcome::Ran => true,
        Outcome::Unavailable => false,
        Outcome::Pending => {
            state
                .window
                .notify(format!("Not in the native app yet: {}", action.label()), tx);
            false
        }
    }
}

pub(crate) fn run(state: &mut State, action: Action, tx: &mut Tx) -> Outcome {
    if let Some(ran) =
        crate::module::step(state, &action, tx).or_else(|| crate::machines::run(state, &action, tx))
    {
        return if ran {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if action == Action::NotebookNextReview {
        return if crate::notebook::review::next(state, tx) {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if action == Action::NotebookComment {
        return if crate::notebook::agent::comment(state, tx) {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if action == Action::NotebookChooseAgent {
        return if crate::notebook::agent::choose(state, tx) {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if action == Action::SessionHistoryBack && crate::notebook::walk_history(state, -1, tx) {
        return Outcome::Ran;
    }
    if action == Action::SessionHistoryForward && crate::notebook::walk_history(state, 1, tx) {
        return Outcome::Ran;
    }
    if action == Action::MarkdownSendAnnotations && crate::notebook::agent::send_active(state, tx) {
        return Outcome::Ran;
    }
    if action == Action::NotebookToggleFiles {
        return if crate::notebook::toggle_files(state, tx) {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if action == Action::BrowserNewTab {
        let Some(page) = crate::browser::tile_with_keys(state, tx) else {
            return Outcome::Unavailable;
        };
        crate::browser::new_tab(state, &page, tx);
        return Outcome::Ran;
    }
    if matches!(action, Action::BrowserPreviousTab | Action::BrowserNextTab) {
        let by = if action == Action::BrowserNextTab {
            1
        } else {
            -1
        };
        return if crate::browser::step_tab(state, by) {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if matches!(action, Action::SessionClose | Action::TerminalClose)
        && crate::browser::close_shown_tab_out(state)
    {
        return Outcome::Ran;
    }
    if action == Action::TerminalLabelIds {
        return if crate::hints::start(state, tx) {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if state.window.tile.is_some() {
        if action == Action::FileOpen && crate::notebook::find_note(state, tx) {
            return Outcome::Ran;
        }
        if action == Action::TerminalFind {
            return if crate::desktop::find_in_tile(state, tx) {
                Outcome::Ran
            } else {
                Outcome::Unavailable
            };
        }
        if action == Action::SessionDetails && crate::desktop::shows_mark_card(state) {
            crate::desktop::header_pop::take_keyboard(state, tx);
            return Outcome::Ran;
        }
        if action == Action::ProfileSwitch {
            crate::profile_switcher::cycle_from_tile(state, tx);
            return Outcome::Ran;
        }
        if matches!(
            action,
            Action::TerminalSendAnnotations | Action::MarkdownSendAnnotations
        ) && crate::desktop::run(state, &action, tx)
        {
            return Outcome::Ran;
        }
        return if crate::desktop::forward_to_main(state, action) {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        };
    }
    if crate::palette::queue_action(state, &action, tx)
        || crate::sidebar::dispatch(state, &action, tx)
        || crate::desktop::run(state, &action, tx)
        || crate::settings::dispatch(state, &action, tx)
    {
        return Outcome::Ran;
    }
    let window = &mut state.window;
    match action {
        Action::SessionToggleSidebar => window.sidebar_hidden = !window.sidebar_hidden,
        Action::ToggleAutomations => crate::automations::toggle(state, tx),
        Action::SessionNextRun => crate::automations::runs::open_oldest(state, tx),
        Action::CreateDesktop => crate::desktop::create_desktop(state, tx),
        Action::OpenWhatsNew => crate::whats_new::open(state, tx),
        Action::OpenLauncherTips => crate::launcher::show_tips(state, tx),
        Action::BrowserOpenTile => crate::browser::open_for_address(state, tx),
        Action::BrowserDevTools => return Outcome::Unavailable,
        Action::NotebookOpenTile => crate::notebook::open_tile(state, tx),
        Action::ShowView { view } => crate::home::show_tile(state, view, tx),
        Action::ShowModuleScreen {
            module,
            screen,
            subject,
        } => {
            if let Err(why) =
                crate::module::show_tile(state, &module, &screen, subject.as_deref(), tx)
            {
                state.window.notify(why, tx);
            }
        }
        Action::OpenInEditor { session } => crate::editor::open_session(state, &session, tx),
        Action::OpenStake { session, seed } => {
            crate::garden::open_tile_beside(state, &seed, Some(session), tx)
        }
        Action::CapContextWindow { session } => crate::context_cap::open(state, &session, tx),
        Action::CompactChat { session } => crate::chat::compact(state, &session, tx),
        Action::NotebookOpenFullscreen => crate::notebook::open_fullscreen(state, tx),
        Action::ShowUnkeptTyping { slot } => crate::notebook::show_unkept(state, slot, tx),
        Action::CreateDiagnosticReport => crate::diagnostic_report::open(state, tx),
        Action::SessionRefreshPrs => crate::home::pull_requests::refresh(state, tx),
        Action::DockAsks if crate::asks::available(&state.facts) => crate::asks::toggle(state, tx),
        Action::DockAsks => return Outcome::Unavailable,
        Action::ShowAsks { ask } if crate::asks::available(&state.facts) => {
            crate::asks::show(state, ask.as_deref(), tx)
        }
        Action::ShowAsks { .. } => return Outcome::Unavailable,
        Action::BoardOpen => crate::garden::toggle_frame(state, tx),
        Action::UiActionMenu => crate::palette::open(state, Face::Agents, tx),
        Action::UiCommandPalette => crate::palette::open(state, Face::Commands, tx),
        Action::FileOpen if window.layer == Some(Layer::Palette(Palette::Files)) => {
            crate::opener::close(state, tx)
        }
        Action::FileOpen => {
            if !crate::notebook::find_note(state, tx) {
                crate::opener::open(state, tx);
            }
        }
        Action::SessionsOpen => crate::ledger::toggle(state, tx),
        Action::MachinesOpen if crate::machines::enabled(&state.facts) => {
            crate::machines::open(state, tx)
        }
        Action::MachinesOpen => return Outcome::Unavailable,
        Action::OpenWorktrees => crate::ledger::open(state, crate::ledger::Tab::Worktrees, tx),
        Action::OpenCrew => crate::crew::open(state, None, tx),
        Action::OpenChiefSetup => crate::chief::open_setup(state, tx),
        Action::StartChief => crate::chief::start(state, tx),
        Action::AskChiefToClose => crate::chief::close(state, tx),
        Action::StartCrewMember { member } => crate::crew::start(state, &member, tx),
        Action::ToggleNotifications => crate::notifications::toggle(state, tx),
        Action::StartUpdate => crate::update_run::start(state, None, tx),
        Action::InstallCodexUpdate { machine } => {
            crate::harness::codex::install_on(state, machine, tx)
        }
        Action::RetrySharedCodex => crate::harness::codex::retry(state, tx),
        Action::ConfirmSharedCodexRestart => {
            crate::harness::codex::open_confirm(state, crate::harness::codex::Confirm::Restart)
        }
        Action::ConfirmReloadCodexTiles => {
            crate::harness::codex::open_confirm(state, crate::harness::codex::Confirm::Reload)
        }
        Action::UiShowShortcuts => crate::focus::toggle_layer(state, Layer::Shortcuts, tx),
        Action::OpenShortcutEditor => crate::shortcut_editor::open(state, tx),
        Action::OpenQuickCapture => crate::quick_capture::open(state),
        Action::ProfileSwitch => crate::profile_switcher::toggle(state, tx),
        Action::SwitchToProfile { profile } => crate::profile_switcher::select(state, &profile, tx),
        Action::AppQuit => tx.quit(),
        Action::SetTileFocus { style } => style.choose(),
        Action::SetTileLook { look } => look.choose(),
        Action::SetSetting { key, value } => {
            let _ = state.daemon.send(&SetSettingMessage {
                key,
                value,
                ..SetSettingMessage::new()
            });
        }
        Action::SessionNew if crate::notebook::in_notebook(state, tx) => {
            picker::new_note(state, tx)
        }
        Action::SessionNew => picker::new_session(state, Direction::Vertical, None, tx),
        Action::NoteNew => picker::new_note(state, tx),
        Action::SessionNewHorizontal => picker::new_session(state, Direction::Horizontal, None, tx),
        Action::SessionNewTerminal => {
            picker::new_session(state, Direction::Vertical, Some(picker::TERMINAL), tx)
        }
        _ => return Outcome::Pending,
    }
    Outcome::Ran
}
