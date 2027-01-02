use attn_protocol::SetSettingMessage;
use rune::Tx;

use crate::State;
use crate::action::Action;
use crate::launcher::other::Aim;
use crate::palette::Face;
use crate::picker::{self, Direction};
use crate::shell::{Layer, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ran,
    Unavailable,
    Pending,
}

impl Outcome {
    fn from_bool(ran: bool) -> Outcome {
        if ran {
            Outcome::Ran
        } else {
            Outcome::Unavailable
        }
    }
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
    crate::crash_log::acts(action.id());
    if let Some(outcome) = dispatch_surface(state, &action, tx) {
        return outcome;
    }
    if state.window.tile.is_some() {
        return dispatch_tile_window(state, action, tx);
    }
    if crate::palette::queue_action(state, &action, tx)
        || crate::module::take_action(state, &action, tx)
        || crate::sidebar::dispatch(state, &action, tx)
        || crate::desktop::run(state, &action, tx)
        || crate::settings::dispatch(state, &action, tx)
    {
        return Outcome::Ran;
    }
    dispatch_global(state, action, tx)
}

fn dispatch_surface(state: &mut State, action: &Action, tx: &mut Tx) -> Option<Outcome> {
    if let Some(ran) =
        crate::module::step(state, action, tx).or_else(|| crate::machines::run(state, action, tx))
    {
        return Some(Outcome::from_bool(ran));
    }
    match action {
        Action::RunModuleCommand {
            profile,
            module,
            command,
        } => Some(Outcome::from_bool(crate::module::offered::run(
            state, profile, module, command, tx,
        ))),
        Action::NotebookNextReview => {
            Some(Outcome::from_bool(crate::notebook::review::next(state, tx)))
        }
        Action::NotebookComment => Some(Outcome::from_bool(
            crate::markdown::annotating::comment(state, tx)
                || crate::notebook::agent::comment(state, tx),
        )),
        Action::NotebookChooseAgent => Some(Outcome::from_bool(crate::notebook::agent::choose(
            state, tx,
        ))),
        Action::NotebookToggleFiles => {
            Some(Outcome::from_bool(crate::notebook::toggle_files(state, tx)))
        }
        Action::SessionHistoryBack if crate::notebook::walk_history(state, -1, tx) => {
            Some(Outcome::Ran)
        }
        Action::SessionHistoryForward if crate::notebook::walk_history(state, 1, tx) => {
            Some(Outcome::Ran)
        }
        Action::MarkdownSendAnnotations if crate::notebook::agent::send_active(state, tx) => {
            Some(Outcome::Ran)
        }
        Action::BrowserNewTab => {
            let Some(page) = crate::browser::tile_with_keys(state, tx) else {
                return Some(Outcome::Unavailable);
            };
            crate::browser::new_tab(state, &page, tx);
            Some(Outcome::Ran)
        }
        Action::BrowserReopenTab => {
            let keys = crate::browser::tile_with_keys(state, tx);
            Some(Outcome::from_bool(crate::browser::closed::reopen_last(
                state, keys, tx,
            )))
        }
        Action::BrowserFind => Some(Outcome::from_bool(crate::browser::find::open_in_front(
            state, tx,
        ))),
        Action::BrowserPreviousTab => Some(Outcome::from_bool(crate::browser::step_tab(state, -1))),
        Action::BrowserNextTab => Some(Outcome::from_bool(crate::browser::step_tab(state, 1))),
        Action::BrowserTogglePin => Some(Outcome::from_bool(crate::browser::toggle_shown_pin(
            state, tx,
        ))),
        Action::SessionClose | Action::TerminalClose
            if crate::browser::close_shown_tab_out(state, tx) =>
        {
            Some(Outcome::Ran)
        }
        Action::TerminalLabelIds => Some(Outcome::from_bool(crate::hints::start(state, tx))),
        _ => None,
    }
}

fn dispatch_tile_window(state: &mut State, action: Action, tx: &mut Tx) -> Outcome {
    match action {
        Action::FileOpen if crate::notebook::find_note(state, tx) => Outcome::Ran,
        Action::TerminalFind => Outcome::from_bool(crate::desktop::find_in_tile(state, tx)),
        Action::SessionDetails if crate::desktop::shows_card_in_tile_window(state) => {
            crate::desktop::header_pop::take_keyboard(state, tx);
            Outcome::Ran
        }
        Action::ProfileSwitch => {
            crate::profile_switcher::cycle_from_tile(state, tx);
            Outcome::Ran
        }
        Action::TerminalSendAnnotations | Action::MarkdownSendAnnotations
            if crate::desktop::run(state, &action, tx) =>
        {
            Outcome::Ran
        }
        other => Outcome::from_bool(crate::desktop::forward_to_main(state, other)),
    }
}

fn dispatch_global(state: &mut State, action: Action, tx: &mut Tx) -> Outcome {
    match action {
        Action::SessionToggleSidebar => {
            state.window.sidebar_hidden = !state.window.sidebar_hidden;
            if !state.window.sidebar_hidden {
                crate::sidebar::bar_peek::dismiss(state);
            }
        }
        Action::ToggleAutomations => crate::automations::toggle(state, tx),
        Action::SessionNextRun => crate::automations::runs::open_oldest(state, tx),
        Action::CreateDesktop => crate::desktop::create_desktop(state, tx),
        Action::OpenWhatsNew => crate::whats_new::open(state, tx),
        Action::OpenLauncherTips => crate::launcher::show_tips(state, tx),
        Action::BrowserOpenTile => crate::browser::open_for_address(state, tx),
        Action::BrowserDevTools => return Outcome::Unavailable,
        Action::OpenBrowserWindow => {
            let page = crate::browser::tile_that_offers_window(state);
            return Outcome::from_bool(crate::browser::open_window(state, page.as_ref()));
        }
        Action::RestartBrowser => return Outcome::from_bool(crate::browser::restart(state, tx)),
        Action::NotebookOpenTile => crate::notebook::open_tile(state, tx),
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
        Action::ReloadModule { module } => crate::module::refresh::reload(state, &module, tx),
        Action::UpdateModule { module } => crate::module::refresh::update(state, &module, tx),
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
        Action::FileOpen if state.window.layer() == Some(Layer::Palette(Palette::Files)) => {
            crate::opener::close(state, tx)
        }
        Action::FileOpen => {
            if !crate::notebook::find_note(state, tx) {
                crate::opener::open(state, tx);
            }
        }
        Action::SessionsOpen => crate::ledger::toggle(state, tx),
        Action::MachinesOpen => crate::machines::open(state, tx),
        Action::SearchSessions {
            query,
            conversation,
        } => crate::ledger::open_search(state, &query, conversation, tx),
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
            crate::harness::codex::open_confirm(state, crate::harness::codex::Confirm::Restart, tx)
        }
        Action::ConfirmReloadCodexTiles => {
            crate::harness::codex::open_confirm(state, crate::harness::codex::Confirm::Reload, tx)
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
            picker::notes(state, Aim::New, tx)
        }
        Action::SessionNew => picker::new_session(state, Direction::Vertical, None, tx),
        Action::NoteOpen => picker::notes(state, Aim::Latest, tx),
        Action::NoteNew => picker::notes(state, Aim::New, tx),
        Action::SessionNewHorizontal => picker::new_session(state, Direction::Horizontal, None, tx),
        Action::SessionNewTerminal => {
            picker::new_session(state, Direction::Vertical, Some(picker::TERMINAL), tx)
        }
        _ => return Outcome::Pending,
    }
    Outcome::Ran
}
