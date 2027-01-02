use attn_protocol::CommandUsage;

use attn_protocol::go_values::FEATURES;

use super::{Icon, Look, Pick, Row};
use crate::action::{Resize, Stacking};
use crate::desktop::{FocusStyle, TileLook};
use crate::module::offered::Offer;
use crate::setting;
use crate::sidebar::{model, queue, width};
use crate::{Action, State};

const AUTO_SETTLE: &str = "auto_settle_enabled";
pub(super) const ROUTE: &str = "route-delegations";

fn set(key: &str, on: bool) -> Action {
    Action::SetSetting {
        key: key.into(),
        value: if on { "true" } else { "false" }.into(),
    }
}

pub(crate) struct Command {
    id: String,
    title: String,
    description: Option<String>,
    keywords: Vec<String>,
    pinned: bool,
    search_only: bool,
    action: Action,
    shortcut: Option<Action>,
    icon: Option<Icon>,
    aside: Option<String>,
    /// The title of the module whose own command it is, which finds it as well as its own title.
    module: Option<String>,
}

impl Command {
    pub(crate) fn new(id: &str, title: &str, keywords: &[&str], action: Action) -> Command {
        Command {
            id: id.into(),
            title: title.into(),
            description: None,
            keywords: keywords.iter().map(|k| (*k).to_owned()).collect(),
            pinned: false,
            search_only: false,
            shortcut: None,
            icon: icon_of(id),
            aside: None,
            module: None,
            action,
        }
    }

    pub(crate) fn describe(mut self, description: &str) -> Command {
        self.description = Some(description.into());
        self
    }

    fn shortcut(mut self, action: Option<Action>) -> Command {
        self.shortcut = action;
        self
    }

    fn of_module(mut self, title: &str) -> Command {
        self.module = Some(title.to_lowercase());
        self
    }

    fn aside(mut self, said: Option<String>) -> Command {
        self.aside = said;
        self
    }

    fn search_only(mut self) -> Command {
        self.search_only = true;
        self
    }

    pub(crate) fn pin(mut self) -> Command {
        self.pinned = true;
        self
    }
}

fn has_delegate_on(
    facts: &attn_client::Facts,
    desktop: &attn_protocol::Desktop,
    leaf: &str,
) -> bool {
    let Some(agent) = desktop.panes.iter().find(|p| p.pane_id == leaf) else {
        return false;
    };
    facts
        .sessions
        .iter()
        .filter(|s| s.dispatcher_session_id.as_ref() == Some(&agent.session_id))
        .any(|delegate| desktop.panes.iter().any(|p| p.session_id == delegate.id))
}

pub(crate) fn catalog(state: &State) -> Vec<Command> {
    let facts = &state.facts;
    let on_screen = state
        .window
        .on_screen(facts)
        .and_then(|id| facts.sessions.iter().find(|s| s.id == id));
    let turn_actions = on_screen.map(|s| queue::actions(facts, s, state.window.now_ms));
    let mut commands = chief_commands(state);
    commands.extend(crate::harness::codex::commands(state));
    commands.extend(tile_window_command(state));
    commands.extend([
        Command::new(
            "new-agent",
            "New agent",
            &["session", "spawn", "launch", "create"],
            Action::SessionNew,
        )
        .describe("Start an agent beside the active pane"),
        Command::new(
            "jump-to-waiting",
            "Jump to the oldest turn",
            &["queue", "waiting", "turn", "next"],
            Action::SessionJumpToWaiting,
        )
        .describe("Open the agent that has waited longest for you"),
        Command::new(
            "next-run-needing-you",
            "Jump to the oldest automation turn",
            &["automation", "run", "delegate", "waiting", "next"],
            Action::SessionNextRun,
        )
        .describe("Open the automation run or delegate that has waited longest for you"),
    ]);
    if turn_actions.as_ref().is_some_and(|a| a.settle) {
        commands.push(
            Command::new(
                "settle-active-session",
                "Settle this agent",
                &["settle", "done", "queue", "turn"],
                Action::SessionSettle,
            )
            .describe("Close the turn it owes you")
            .pin(),
        );
    }
    if on_screen.is_some_and(|s| crate::asks::tile::Track::of(facts, s).is_some()) {
        commands.extend([
            Command::new(
                "next-agent-item",
                "Next item on this agent",
                &["ask", "question", "terminal", "chat", "track"],
                Action::NextAgentItem,
            )
            .pin(),
            Command::new(
                "previous-agent-item",
                "Previous item on this agent",
                &["ask", "question", "terminal", "chat", "track"],
                Action::PreviousAgentItem,
            )
            .pin(),
        ]);
    }
    if let Some(session) = on_screen {
        commands.push(
            Command::new(
                "reload-active-session",
                "Reload this agent",
                &["session", "reload", "restart", "relaunch"],
                Action::ReloadSession {
                    session: session.id.clone(),
                },
            )
            .describe("Restart the agent in its current pane")
            .pin(),
        );
    }
    if let Some(session) = crate::chat::active_chat_session(state) {
        commands.push(
            Command::new(
                "chat-compact",
                "Compact this chat",
                &["shorten"],
                Action::CompactChat {
                    session: attn_protocol::SessionID::new(session),
                },
            )
            .describe("Summarize the conversation to free its context")
            .pin(),
        );
    }
    commands.push(
        Command::new(
            "whats-new",
            "What's new",
            &["whats new", "intro", "tour", "changes", "release", "help"],
            Action::OpenWhatsNew,
        )
        .describe("Replay the tour of the new look and how to switch back"),
    );
    commands.push(
        Command::new(
            "launcher-tips",
            "Launcher tips",
            &[
                "launcher",
                "tips",
                "help",
                "new agent",
                "onboarding",
                "keys",
            ],
            Action::OpenLauncherTips,
        )
        .describe("Show the new agent launcher's tips again"),
    );
    commands.push(
        Command::new(
            "create-diagnostic-report",
            "Create diagnostic report",
            &[
                "debug", "report", "logs", "dump", "keyboard", "typing", "stuck", "frozen", "error",
            ],
            Action::CreateDiagnosticReport,
        )
        .describe("Save a private troubleshooting report you can share"),
    );
    if crate::asks::available(facts) {
        commands.push(
            Command::new(
                "asks",
                "Open asks",
                &["ask", "asks", "questions", "answer", "reply", "inbox"],
                Action::ShowAsks { ask: None },
            )
            .describe("Answer what your agents asked, one ask after another")
            .shortcut(Some(Action::DockAsks)),
        );
    }
    commands.push(Command::new(
        "home",
        "Home",
        &["dashboard", "overview"],
        Action::SessionGoToDashboard,
    ));
    commands.push(
        Command::new(
            "desktop-overview",
            "Desktop overview",
            &["desktops", "workspaces"],
            Action::DesktopOverview,
        )
        .describe("Every desktop, with shortcuts and sending panes")
        .shortcut(Some(Action::DesktopOverview)),
    );
    let profile = &facts.profiles.selected;
    let desktops: Vec<_> = facts
        .desktops
        .iter()
        .filter(|d| d.profile_id.as_str() == profile)
        .cloned()
        .collect();
    if let Some(current) = facts.current_desktop().filter(|d| !d.is_home()) {
        commands.push(Command::new(
            "close-desktop",
            "Close desktop",
            &["desktop", "close"],
            Action::CloseDesktop {
                desktop: current.id.clone(),
            },
        ));
    }
    if !profile.is_empty() {
        commands.push(Command::new(
            "new-desktop",
            "New desktop",
            &["desktop", "create", "workspace"],
            Action::CreateDesktop,
        ));
        commands.push(
            Command::new(
                "sort-desktops",
                "Sort desktops",
                &["desktop", "order", "organize"],
                Action::SortDesktops {
                    profile: profile.clone(),
                },
            )
            .describe("Numbered desktops first, then names A–Z"),
        );
    }
    if facts.home_desktop().is_some() {
        commands.push(
            Command::new(
                "put-home-back",
                "Put Home back to its default",
                &["desktop", "home", "order", "default", "reset", "modules"],
                Action::PutHomeBack {
                    profile: profile.clone(),
                },
            )
            .describe("At the top, with attn, Sessions and Pull requests where they start"),
        );
    }
    for desktop in model::ordered_desktops(&desktops) {
        commands.push(
            Command::new(
                &format!("desktop-{}", desktop.id),
                &format!("Go to {}", model::desktop_title(desktop, &desktops)),
                &["desktop", "switch"],
                Action::GoToDesktop {
                    desktop: desktop.id.clone(),
                },
            )
            .shortcut(desktop.shortcut_slot.and_then(Action::desktop_select)),
        );
    }
    if let Some((current, leaf)) = state.window.acting(facts) {
        commands.push(
            Command::new(
                "move-to-desktop",
                "Move to desktop…",
                &[
                    "desktop",
                    "move",
                    "send",
                    "workspace",
                    "tile",
                    "window",
                    "pane",
                ],
                Action::MoveToDesktop {
                    desktop: current.id.clone(),
                    leaf: leaf.clone(),
                },
            )
            .describe("Move the active tile to another desktop"),
        );
        if has_delegate_on(facts, current, &leaf) {
            for desktop in model::ordered_desktops(&desktops)
                .into_iter()
                .filter(|d| d.id != current.id)
            {
                commands.push(Command::new(
                    &format!("move-with-delegates-{}", desktop.id),
                    &format!(
                        "Move with delegates to {}",
                        model::desktop_title(desktop, &desktops)
                    ),
                    &["desktop", "move", "send", "delegates"],
                    Action::MoveWithDelegates {
                        desktop: desktop.id.clone(),
                    },
                ));
            }
        }
    }
    commands.push(
        Command::new(
            "switch-profile",
            "Switch profile",
            &["profile", "setup"],
            Action::ProfileSwitch,
        )
        .shortcut(Some(Action::ProfileSwitch)),
    );
    for other in facts
        .profiles
        .all
        .iter()
        .filter(|p| p.id.as_str() != profile)
    {
        commands.push(Command::new(
            &format!("profile-{}", other.id),
            &format!("Switch to {}", other.name),
            &["profile", "setup"],
            Action::SwitchToProfile {
                profile: other.id.to_string(),
            },
        ));
    }
    commands.push(
        Command::new(
            "garden-frame",
            match crate::garden::mode(state) {
                crate::garden::Mode::Full => "Move the garden to the sidebar",
                crate::garden::Mode::Dock => "Open the garden fullscreen",
                crate::garden::Mode::Closed => "Open the garden",
            },
            &[
                "garden",
                "seed",
                "seeds",
                "plot",
                "board",
                "expand",
                "fullscreen",
            ],
            Action::BoardOpen,
        )
        .describe("Seeds and plots, the trail beside what you are reading")
        .shortcut(Some(Action::BoardOpen)),
    );
    commands.push(
        Command::new(
            "notebook",
            "Open the notebook",
            &["notebook", "journal", "knowledge", "fullscreen"],
            Action::NotebookOpenFullscreen,
        )
        .shortcut(Some(Action::NotebookOpenFullscreen)),
    );
    if crate::notebook::keys_act_on_one(state) {
        if crate::notebook::can_browse_files(state) {
            commands.push(
                Command::new(
                    "notebook-files",
                    "Toggle Notebook files",
                    &[
                        "notebook",
                        "files",
                        "tree",
                        "outline",
                        "headings",
                        "page",
                        "backlinks",
                    ],
                    Action::NotebookToggleFiles,
                )
                .describe("The note's folder, its headings and the notes that link to it")
                .shortcut(Some(Action::NotebookToggleFiles)),
            );
        }
        commands.push(
            Command::new(
                "notebook-next-review",
                "Next edit or suggestion to review",
                &[
                    "review", "edit", "agent", "changes", "next", "author", "notebook",
                    "suggestion", "refine",
                ],
                Action::NotebookNextReview,
            )
            .describe("Moves to the next edit someone else made, or suggestion, that waits for you in the note")
            .shortcut(Some(Action::NotebookNextReview)),
        );
        commands.push(
            Command::new(
                "notebook-comment",
                "Add comment on selection",
                &[
                    "comment",
                    "annotate",
                    "agent",
                    "draft",
                    "note",
                    "selection",
                    "notebook",
                ],
                Action::NotebookComment,
            )
            .describe("Adds a comment on the selected passage to the document's annotation draft")
            .shortcut(Some(Action::NotebookComment)),
        );
        if crate::notebook::can_browse_files(state) {
            commands.push(
                Command::new(
                    "notebook-choose-agent",
                    "Choose the note's agent",
                    &[
                        "agent", "session", "send", "comment", "to", "note", "notebook",
                    ],
                    Action::NotebookChooseAgent,
                )
                .describe("Picks the live session the note's annotations go to")
                .shortcut(Some(Action::NotebookChooseAgent)),
            );
        }
    }
    commands.push(
        Command::new(
            "note-new",
            "New note",
            &[
                "note", "new", "write", "create", "draft", "notebook", "inbox", "post",
            ],
            Action::NoteNew,
        )
        .describe("Names a note and opens it in the live editor beside the active session")
        .shortcut(Some(Action::NoteNew)),
    );
    commands.push(
        Command::new(
            "note-open",
            "Open a note",
            &["note", "notebook", "recent", "find", "write", "inbox"],
            Action::NoteOpen,
        )
        .describe("The notes used recently, the last one first")
        .shortcut(Some(Action::NoteOpen)),
    );
    commands.push(
        Command::new(
            "open-markdown-file",
            "Open a markdown file",
            &["open", "file", "markdown", "md", "recent", "doc", "find"],
            Action::FileOpen,
        )
        .describe("Recently opened documents, then a fuzzy search of this session’s folder")
        .shortcut(Some(Action::FileOpen)),
    );
    if crate::browser::hosts_pages() && facts.current_desktop().is_some() {
        commands.push(
            Command::new(
                "browser-tile",
                "Open the browser",
                &["browser", "web", "url", "address", "page", "tile", "dock"],
                Action::BrowserOpenTile,
            )
            .describe("This desktop's browser tile, with its address field ready to type")
            .shortcut(Some(Action::BrowserOpenTile)),
        );
        commands.push(
            Command::new(
                "browser-reopen-tab",
                "Reopen closed tab",
                &["browser", "reopen", "restore", "undo", "closed", "tab"],
                Action::BrowserReopenTab,
            )
            .describe("The browser tab or tile you closed last, with its page")
            .shortcut(Some(Action::BrowserReopenTab)),
        );
        commands.push(
            Command::new(
                "browser-pin",
                "Pin or unpin the browser tab",
                &["browser", "pin", "unpin", "tab", "keep"],
                Action::BrowserTogglePin,
            )
            .describe("A pinned tab keeps its page: links and agents open in another tab")
            .shortcut(Some(Action::BrowserTogglePin)),
        );
        commands.push(
            Command::new(
                "browser-find",
                "Find in the browser page",
                &["browser", "find", "search", "page", "text"],
                Action::BrowserFind,
            )
            .describe("Search the text of the page in this desktop's browser tile")
            .shortcut(Some(Action::BrowserFind)),
        );
    }
    if crate::browser::tile_that_offers_window(state).is_some() {
        commands.push(
            Command::new(
                "browser-window",
                "Open page with extension buttons",
                &["browser", "extension", "extensions", "button", "window", "popup", "chromium"],
                Action::OpenBrowserWindow,
            )
            .describe("The browser tile's page in a separate window, which has the buttons of your extensions"),
        );
    }
    if crate::browser::can_restart(state) {
        commands.push(
            Command::new(
                "browser-restart",
                "Restart browser",
                &["browser", "restart", "reload", "relaunch", "chromium", "stuck", "tab"],
                Action::RestartBrowser,
            )
            .describe("This profile's tabs and sign-ins come back. What you typed in pages is lost, and downloads stop"),
        );
    }
    commands.push(
        Command::new(
            "notebook-tile",
            "Open Editor tile",
            &[
                "notebook",
                "editor",
                "tile",
                "knowledge",
                "journal",
                "dock",
                "split",
            ],
            Action::NotebookOpenTile,
        )
        .describe("Dock an editor beside your terminals, opened on any folder")
        .shortcut(Some(Action::NotebookOpenTile)),
    );
    let offers = crate::module::offered::offers(facts);
    for screen in crate::module::screens(facts) {
        let is_opened_by = |offer: &Offer| {
            offer.module == screen.module && offer.command.screen.as_ref() == Some(&screen.name)
        };
        if screen.opens_alone_in_a_tile()
            && facts.current_desktop().is_some()
            && !offers.iter().any(is_opened_by)
        {
            let source = &facts.modules[&screen.module];
            commands.push(
                Command::new(
                    &format!("module-tile-{}", screen.named()),
                    &format!("Open {}", screen.title),
                    &[
                        "module",
                        "tile",
                        &screen.module,
                        &source.title,
                        &screen.name,
                    ],
                    Action::ShowModuleScreen {
                        module: screen.module.clone(),
                        screen: screen.name.clone(),
                        subject: None,
                    },
                )
                .of_module(&source.title)
                .aside((!source.built_in).then(|| "Module".to_owned())),
            );
        }
        if screen.place == attn_protocol::ModulePlace::Sidebar
            && crate::setting::on(&facts.settings, crate::sidebar::queue::QUEUE_MODE)
        {
            let shown =
                crate::module::sidebar_screen(facts).is_some_and(|s| s.named() == screen.named());
            let (title, value) = match shown {
                true => ("Show attn's own sidebar".to_owned(), String::new()),
                false => (
                    format!("Show {} in the sidebar", screen.title),
                    screen.named(),
                ),
            };
            commands.push(
                Command::new(
                    &format!("module-sidebar-{}", screen.named()),
                    &title,
                    &[
                        "module",
                        "screen",
                        "sidebar",
                        "queue",
                        &screen.module,
                        &screen.name,
                    ],
                    Action::SetSetting {
                        key: crate::module::SIDEBAR_SETTING.to_owned(),
                        value,
                    },
                )
                .describe("Switch the sidebar between the module's screen and attn's own"),
            );
        }
    }
    commands.extend(place_commands(facts));
    for offer in offers {
        if offer.command.screen.is_some() && facts.current_desktop().is_none() {
            continue;
        }
        let command = module_command(&offer);
        let active = crate::module::offered::acted(state, &offer.module).is_some_and(|a| a.active);
        commands.push(if active { command.pin() } else { command });
    }
    for (module, source) in &*facts.modules {
        let Some(origin) = source.origin.as_ref() else {
            continue;
        };
        let command = match origin.kind.as_str() {
            "folder" => Command::new(
                &format!("module-reload-{module}"),
                &format!("Reload {}", source.title),
                &[
                    "module",
                    "reload",
                    "refresh",
                    "folder",
                    module,
                    &source.title,
                ],
                Action::ReloadModule {
                    module: module.clone(),
                },
            ),
            "git" => Command::new(
                &format!("module-update-{module}"),
                &format!("Update {}", source.title),
                &["module", "update", "refresh", "git", module, &source.title],
                Action::UpdateModule {
                    module: module.clone(),
                },
            ),
            _ => continue,
        };
        let command = match crate::module::refresh::description(facts, origin) {
            Some(described) => command.describe(&described),
            None => command,
        };
        let active = crate::module::offered::acted(state, module).is_some_and(|a| a.active);
        commands.push(if active { command.pin() } else { command });
    }
    commands.push(
        Command::new(
            "sessions",
            "Open the sessions list",
            &["sessions", "ledger", "closed", "history", "reopen", "past"],
            Action::SessionsOpen,
        )
        .describe("Every session this machine ran, live and closed, with reopen")
        .shortcut(Some(Action::SessionsOpen)),
    );
    if facts.current_desktop().is_some() {
        commands.push(
            Command::new(
                "machines",
                "Open Machines",
                &[
                    "machines", "health", "cpu", "memory", "load", "outposts", "vitals",
                ],
                Action::MachinesOpen,
            )
            .describe("Each machine's health, vitals and agents, in a tile on this desktop")
            .shortcut(Some(Action::MachinesOpen)),
        );
    }
    commands.push(
        Command::new(
            "worktrees",
            "Open worktrees",
            &[
                "worktree",
                "worktrees",
                "sweep",
                "branch",
                "reclaim",
                "pin",
                "keep",
            ],
            Action::OpenWorktrees,
        )
        .describe("Every worktree, what the sweep decided, and why it kept the rest"),
    );
    commands.push(Command::new(
        "notifications",
        if crate::notifications::is_open(state) {
            "Hide notifications"
        } else {
            "Show notifications"
        },
        &["notifications", "alerts", "bell"],
        Action::ToggleNotifications,
    ));
    commands.push(Command::new(
        "automations",
        if crate::automations::is_open(state) {
            "Hide automations"
        } else {
            "Show automations"
        },
        &["automations", "schedule", "runs", "panel"],
        Action::ToggleAutomations,
    ));
    commands.push(Command::new(
        "toggle-sidebar",
        if state.window.sidebar_hidden {
            "Show the sidebar"
        } else {
            "Hide the sidebar"
        },
        &["sidebar", "collapse", "expand", "rail"],
        Action::SessionToggleSidebar,
    ));
    let behind_screen = crate::opener::behind_screen(state);
    if let (Some(session), None) = (behind_screen, crate::editor::unavailable(behind_screen)) {
        commands.push(
            Command::new(
                "open-in-editor",
                "Open in editor",
                &["editor", "zed", "code", "folder"],
                Action::OpenInEditor {
                    session: session.id.clone(),
                },
            )
            .describe("The active agent’s folder in your editor")
            .pin(),
        );
    }
    commands.push(Command::new(
        "keyboard-shortcuts",
        "Keyboard shortcuts",
        &["shortcuts", "keys", "cheatsheet", "help"],
        Action::UiShowShortcuts,
    ));
    commands.push(
        Command::new(
            "customize-shortcuts",
            "Customize keyboard shortcuts",
            &["keybindings", "shortcuts", "keyboard", "rebind", "hotkeys"],
            Action::OpenShortcutEditor,
        )
        .describe("Rebind shortcuts and restore defaults"),
    );
    commands.extend([
        Command::new(
            "sidebar-wider",
            "Widen the sidebar",
            &["sidebar", "width", "wider", "resize"],
            Action::SidebarWider,
        ),
        Command::new(
            "sidebar-narrower",
            "Narrow the sidebar",
            &["sidebar", "width", "narrower", "resize"],
            Action::SidebarNarrower,
        ),
        Command::new(
            "sidebar-reset-width",
            "Reset sidebar width",
            &["sidebar", "width", "default", "resize"],
            Action::SetSetting {
                key: width::SETTING.into(),
                value: String::new(),
            },
        ),
    ]);
    let width = ["shelf", "narrowest", "width", "tiles"];
    let along = ["shelf", "row", "move", "reorder"];
    if let Some((desktop, leaf)) = state.window.acting(facts)
        && state.window.tile.is_none()
        && crate::desktop::shown_alone(state).is_none()
    {
        let accordion_on = desktop
            .tree()
            .and_then(|tree| tree.main())
            .and_then(|tree| {
                attn_client::layout::read_row(&tree)
                    .into_iter()
                    .find(|c| c.holds(&leaf))
            })
            .is_some_and(|c| c.leaf_ids.len() > 1 && c.accordion);
        commands.extend([
            Command::new(
                "shelf-fewer-tiles",
                "Fewer, wider tiles",
                &width,
                Action::ShelfFewerTiles,
            ),
            Command::new(
                "shelf-more-tiles",
                "More, narrower tiles",
                &width,
                Action::ShelfMoreTiles,
            ),
            Command::new(
                "shelf-carry-left",
                "Carry tile left along the row",
                &along,
                Action::ShelfCarryLeft,
            ),
            Command::new(
                "shelf-carry-right",
                "Carry tile right along the row",
                &along,
                Action::ShelfCarryRight,
            ),
            Command::new(
                "shelf-send-to-shelf",
                "Send tile to the shelf",
                &["shelf", "row", "hide", "hold"],
                Action::ShelfSendToShelf,
            ),
            Command::new(
                "shelf-equalize-stack",
                "Equalize stacked tiles",
                &["stack", "height", "even", "equal", "divider", "reset"],
                Action::ShelfEqualizeStack,
            ),
            Command::new(
                "arrange-tiles",
                "Arrange tiles",
                &["arrange", "layout", "stack", "move", "resize", "tiles"],
                Action::ArrangeToggle,
            )
            .describe("Arrange the active tile with plain keys until Esc")
            .shortcut(Some(Action::ArrangeToggle)),
            Command::new(
                "tile-move-up-in-stack",
                "Move tile up in stack",
                &["stack", "move", "up", "order", "arrange"],
                Action::MoveInStack { down: false },
            ),
            Command::new(
                "tile-move-down-in-stack",
                "Move tile down in stack",
                &["stack", "move", "down", "order", "arrange"],
                Action::MoveInStack { down: true },
            ),
            Command::new(
                "tile-taller",
                "Make tile taller",
                &["resize", "height", "grow", "bigger", "arrange"],
                Action::ResizeTile {
                    step: Resize::Taller,
                },
            ),
            Command::new(
                "tile-shorter",
                "Make tile shorter",
                &["resize", "height", "shrink", "smaller", "arrange"],
                Action::ResizeTile {
                    step: Resize::Shorter,
                },
            ),
            Command::new(
                "tile-wider",
                "Make tile wider",
                &["resize", "width", "grow", "bigger", "arrange"],
                Action::ResizeTile {
                    step: Resize::Wider,
                },
            ),
            Command::new(
                "tile-narrower",
                "Make tile narrower",
                &["resize", "width", "shrink", "smaller", "arrange"],
                Action::ResizeTile {
                    step: Resize::Narrower,
                },
            ),
            Command::new(
                "tile-stack-left",
                "Stack into the left column",
                &["stack", "join", "column", "left", "arrange"],
                Action::Restack {
                    to: Stacking::IntoLeft,
                },
            ),
            Command::new(
                "tile-stack-right",
                "Stack into the right column",
                &["stack", "join", "column", "right", "arrange"],
                Action::Restack {
                    to: Stacking::IntoRight,
                },
            ),
            Command::new(
                "tile-unstack",
                "Unstack tile",
                &["unstack", "stack", "column", "own", "arrange"],
                Action::Restack { to: Stacking::Out },
            ),
            Command::new(
                "tile-accordion-stack",
                if accordion_on {
                    "Unfold accordion stack"
                } else {
                    "Fold accordion stack"
                },
                &[
                    "accordion",
                    "fold",
                    "unfold",
                    "collapse",
                    "stack",
                    "arrange",
                ],
                Action::AccordionStack {},
            ),
        ]);
    }
    commands.extend(
        facts
            .current_desktop()
            .filter(|desktop| desktop.narrowest_cols.is_some())
            .map(|desktop| {
                Command::new(
                    "shelf-use-default-tile-width",
                    "Use the default tile width",
                    &width,
                    Action::UseDefaultTileWidth {
                        desktop: desktop.id.clone(),
                    },
                )
            }),
    );
    commands.extend(facts.current_desktop().map(|desktop| {
        Command::new(
            "shelf-clear-dragged-widths",
            "Clear dragged widths",
            &["shelf", "row", "width", "divider", "reset"],
            Action::ClearDraggedWidths {
                desktop: desktop.id.clone(),
            },
        )
    }));
    if crate::settings::updatable(&facts.settings) {
        commands.push(Command::new(
            "update-attn",
            "Update attn",
            &["update", "upgrade", "install", "build"],
            Action::StartUpdate,
        ));
    }
    commands.push(Command::new(
        "settings",
        "Settings",
        &["settings", "preferences"],
        Action::UiOpenSettings,
    ));
    let settings = &facts.settings;
    let queue_on = setting::on(settings, queue::QUEUE_MODE);
    let crew_on = setting::on(settings, queue::QUEUE_CREW);
    let auto_settle_on = setting::on(settings, AUTO_SETTLE);
    let logos_on = setting::on(settings, crate::sidebar::HARNESS_LOGOS);
    let vim_on = crate::vim::enabled(settings);
    commands.extend([
        Command::new(
            "toggle-queue-mode",
            if queue_on {
                "Turn off the agent queue"
            } else {
                "Turn on the agent queue"
            },
            &["queue", "turn", "settle", "attention", "sidebar"],
            set(queue::QUEUE_MODE, !queue_on),
        )
        .describe("Swap the desktop tree for the queue sidebar: the turns you owe, your crew and your runs"),
        Command::new(
            "toggle-crew-queue",
            if crew_on {
                "Take the crew out of the queue"
            } else {
                "Put the crew in the queue"
            },
            &["crew", "chief", "queue", "turn", "member", "sidebar"],
            set(queue::QUEUE_CREW, !crew_on),
        )
        .describe("Whether a crew member or the Chief owing a turn also waits in the queue"),
        Command::new(
            "manage-crew",
            "Manage crew",
            &["crew", "member", "charter", "start", "close"],
            Action::OpenCrew,
        )
        .describe("Start, charter and hand off to crew members"),
        Command::new(
            "toggle-auto-settle",
            if auto_settle_on {
                "Turn off auto-settle"
            } else {
                "Turn on auto-settle"
            },
            &["auto", "settle", "turn", "countdown", "queue", "attention"],
            set(AUTO_SETTLE, !auto_settle_on),
        )
        .describe("Settle a turn once you have steered the agent and it goes back to work"),
        Command::new(
            "toggle-harness-logos",
            if logos_on {
                "Hide harness logos in the sidebar"
            } else {
                "Show harness logos in the sidebar"
            },
            &["harness", "logo", "icon", "sidebar"],
            set(crate::sidebar::HARNESS_LOGOS, !logos_on),
        )
        .describe("Each harness's mark beside its agent"),
        Command::new(
            "toggle-vim-mode",
            if vim_on {
                "Turn off vim keys for documents"
            } else {
                "Turn on vim keys for documents"
            },
            &["vim", "keys", "hjkl", "reading", "scroll", "markdown", "document"],
            set(crate::vim::SETTING, !vim_on),
        )
        .describe("j and k scroll, gg and G go to the ends, / finds"),
    ]);
    let focus_style = FocusStyle::chosen();
    commands.extend(FocusStyle::ALL.map(|style| {
        let name = style.name();
        Command::new(
            &format!("tile-focus-{name}"),
            &format!("Tile focus: {name}"),
            &[
                "tile",
                "focus",
                "style",
                "selection",
                "dim",
                "rail",
                "spotlight",
            ],
            Action::SetTileFocus { style },
        )
        .describe(&if style == focus_style {
            "Current tile focus style".to_owned()
        } else {
            format!("Use {name} to mark the selected tile")
        })
    }));
    let tile_look = TileLook::chosen();
    commands.extend(TileLook::ALL.map(|look| {
        let name = look.name();
        Command::new(
            &format!("tile-look-{name}"),
            &format!("Tile look: {name}"),
            &[
                "tile", "look", "islands", "flush", "rounded", "gaps", "backdrop", "style",
                "desktop",
            ],
            Action::SetTileLook { look },
        )
        .describe(match (look == tile_look, look) {
            (true, _) => "Current tile look",
            (false, TileLook::Islands) => {
                "Round the tiles of every desktop but Home and set them apart"
            }
            (false, TileLook::Flush) => "Set the tiles of every desktop but Home edge to edge",
        })
    }));
    for feature in FEATURES {
        let on = setting::on(settings, feature.key);
        let keywords: Vec<&str> = ["experimental", "feature"]
            .into_iter()
            .chain(feature.search.split(' '))
            .collect();
        commands.push(
            Command::new(
                &format!("feature-{}", feature.key),
                &format!(
                    "{} {}",
                    if on { "Turn off" } else { "Turn on" },
                    feature.name
                ),
                &keywords,
                set(feature.key, !on),
            )
            .search_only(),
        );
    }
    if let Some(session) = on_screen {
        let name = model::display_name(session, &state.facts.harnesses);
        commands.push(Command {
            id: "toggle-session-priority".into(),
            title: if session.priority.unwrap_or(false) {
                "Clear priority"
            } else {
                "Mark as priority"
            }
            .into(),
            description: Some(name.clone()),
            keywords: ["priority", "session", "agent", &name]
                .map(str::to_owned)
                .to_vec(),
            pinned: true,
            search_only: false,
            action: Action::SessionPriority,
            shortcut: None,
            icon: Some(Icon::Attention),
            aside: None,
            module: None,
        });
        commands.push(
            Command::new(
                "rename-active-session",
                "Rename this session…",
                &["rename", "name", "label", "agent", "session", "tile"],
                Action::RenameSession {
                    session: session.id.clone(),
                },
            )
            .describe("Change its name in the sidebar and tile")
            .pin(),
        );
        if crate::desktop::shows_usage(session) {
            commands.push(
                Command::new(
                    "show-session-usage",
                    &format!("Show {name}'s usage"),
                    &["usage", "tokens", "cost", "models", "agent", "session"],
                    Action::ShowSessionUsage {
                        session: session.id.clone(),
                    },
                )
                .describe("Token and cost totals for each model in this session")
                .pin(),
            );
        }
        if crate::desktop::shows_chain(session, &state.facts) {
            commands.push(
                Command::new(
                    "show-delegation-chain",
                    "Show agent chain",
                    &[
                        "delegation",
                        "role",
                        "orchestrator",
                        "builder",
                        "parent",
                        "children",
                        "agent",
                        "session",
                    ],
                    Action::ShowDelegationChain {
                        session: session.id.clone(),
                    },
                )
                .describe("Navigate this agent’s dispatcher, peers, and delegates")
                .pin(),
            );
        }
        if crate::routing::shown(facts) && session.agent != "shell" {
            commands.push(
                Command::new(
                    ROUTE,
                    &format!("Route {name}'s delegations…"),
                    &[
                        "route",
                        "routing",
                        "delegate",
                        "delegation",
                        "machine",
                        "outpost",
                        "host",
                        "group",
                        "auto",
                        "agent",
                        "session",
                    ],
                    Action::RouteDelegations {
                        session: session.id.clone(),
                    },
                )
                .describe("Where this agent and the agents it delegates to start their delegates")
                .pin(),
            );
        }
        if crate::desktop::shows_pull_requests(session) {
            commands.push(
                Command::new(
                    "show-pull-requests",
                    "Show pull requests",
                    &[
                        "pr", "prs", "github", "review", "checks", "merge", "agent", "session",
                    ],
                    Action::ShowPullRequests {
                        session: session.id.clone(),
                    },
                )
                .describe("Checks, review and merge of this agent’s pull requests")
                .pin(),
            );
        }
        if crate::harness::catalog::options(&state.facts.harnesses, &session.agent)
            .is_some_and(|o| o.context_cap)
        {
            commands.push(context_cap_command(session, &name));
        }
        if crate::desktop::seed_chip::shown(session, &state.facts) {
            commands.push(
                Command::new(
                    "show-tended-seeds",
                    &format!("Show {name}'s seeds"),
                    &[
                        "seed", "seeds", "tend", "tending", "garden", "plot", "agent", "session",
                    ],
                    Action::ShowSessionSeeds {
                        session: session.id.clone(),
                    },
                )
                .describe("The seeds this agent is tending, and what it reports to")
                .pin(),
            );
        }
        if let Some(stake) = session.seed_id.as_deref().filter(|id| !id.is_empty()) {
            commands.push(stake_command(state, session, &name, stake));
        }
        if crate::desktop::fork_offer::offered(session, &facts.desktops).is_some() {
            commands.extend(fork_offer_commands(&session.id));
        }
    }
    let snoozed = on_screen.filter(|s| {
        queue_on
            && queue::participates(s, crew_on, crate::sidebar::bots::enabled(facts))
            && queue::is_snoozed(s.turn_snoozed_until.as_deref(), state.window.now_ms)
    });
    if let Some(session) = snoozed {
        commands.push(
            Command::new(
                "unsnooze-active-session",
                "Unsnooze this agent",
                &["unsnooze", "snooze", "defer", "queue", "turn"],
                Action::UnsnoozeSession {
                    session: session.id.clone(),
                },
            )
            .describe("End the snooze and let it back into the queue")
            .pin(),
        );
        return commands;
    }
    if turn_actions.is_some_and(|a| a.snooze) {
        commands.push(
            Command::new(
                "snooze-active-session",
                "Snooze this agent…",
                &["snooze", "defer", "later", "queue", "turn"],
                Action::SessionSnooze,
            )
            .describe("Take it off your plate until a time you choose")
            .pin(),
        );
    }
    commands
}

fn module_command(offer: &Offer) -> Command {
    let declared = &offer.command;
    let own = ["module", "command", &offer.module, &offer.module_title];
    let search = declared.search.iter().flatten().map(String::as_str);
    let command = Command {
        icon: Some(Icon::declared(declared.icon.as_deref())),
        ..Command::new(
            &module_command_id(&offer.module, &declared.name),
            &declared.title,
            &own.into_iter().chain(search).collect::<Vec<_>>(),
            offer.action.clone(),
        )
    }
    .of_module(&offer.module_title)
    .aside((!offer.built_in).then(|| offer.module_title.clone()));
    match &declared.description {
        Some(description) => command.describe(description),
        None => command,
    }
}

pub(super) fn module_command_id(module: &str, command: &str) -> String {
    format!("module-command-{module}/{command}")
}

/// A place of attn's that one module screen fills, which the person picks.
struct Place {
    setting: &'static str,
    is: attn_protocol::ModulePlace,
    /// What leads the ids of its commands that pick a screen.
    id: &'static str,
    shown: fn(&attn_client::Facts) -> Option<crate::module::Screen>,
    words: &'static [&'static str],
    title: fn(&str) -> String,
    description: &'static str,
    /// The id, title and description of the command that takes the pick back.
    own: [&'static str; 3],
}

const PLACES: [Place; 2] = [
    Place {
        setting: crate::module::SHELF_SETTING,
        is: attn_protocol::ModulePlace::Shelf,
        id: "module-shelf",
        shown: crate::module::shelf_screen,
        words: &["module", "screen", "shelf", "title", "bar"],
        title: |screen| format!("Show {screen} as the shelf"),
        description: "Show the module's screen in the title bar in place of attn's own shelf",
        own: [
            "shelf-own",
            "Show attn's own shelf",
            "Put attn's own shelf back in the title bar",
        ],
    },
    Place {
        setting: crate::module::DIALOG_SETTING,
        is: attn_protocol::ModulePlace::Dialog,
        id: "module-dialog",
        shown: crate::module::dialog_screen,
        words: &["module", "screen", "dialog", "question", "confirm"],
        title: |screen| format!("Show dialogs with {screen}"),
        description: "Use the module's screen for dialogs in this profile",
        own: [
            "dialog-own",
            "Show attn's own dialogs",
            "Use the built-in dialogs module again",
        ],
    },
];

/// Which module screens fill the places that take one, in either flow. A pick can be taken back also
/// once its screen is gone.
fn place_commands(facts: &attn_client::Facts) -> Vec<Command> {
    let screens = crate::module::screens(facts);
    (PLACES.iter())
        .flat_map(|place| picks(facts, &screens, place))
        .collect()
}

fn picks(
    facts: &attn_client::Facts,
    screens: &[crate::module::Screen],
    place: &Place,
) -> Vec<Command> {
    let pick = |id: &str, title: &str, words: &[&str], value: String| {
        let action = Action::SetSetting {
            key: place.setting.to_owned(),
            value,
        };
        Command::new(id, title, words, action)
    };
    let shown = (place.shown)(facts).map(|screen| screen.named());
    let set = (facts.settings.get(place.setting)).is_some_and(|named| !named.trim().is_empty());
    let [own_id, own_title, own_description] = place.own;
    let own =
        set.then(|| pick(own_id, own_title, place.words, String::new()).describe(own_description));
    (screens.iter())
        .filter(|screen| screen.place == place.is && shown.as_ref() != Some(&screen.named()))
        .map(|screen| {
            pick(
                &format!("{}-{}", place.id, screen.named()),
                &(place.title)(&screen.title),
                &[place.words, &[&screen.module, &screen.name]].concat(),
                screen.named(),
            )
            .describe(place.description)
        })
        .chain(own)
        .collect()
}

fn stake_command(
    state: &State,
    session: &attn_protocol::Session,
    name: &str,
    stake: &str,
) -> Command {
    let facts = &state.facts;
    let title = facts
        .garden
        .of(&facts.profiles.selected)
        .iter()
        .find(|s| s.id == stake)
        .map_or(stake, |s| s.title.as_str());
    Command::new(
        "open-stake",
        &format!("Open {name}'s stake"),
        &[
            "seed", "stake", "brief", "task", "garden", "read", "agent", "session",
        ],
        Action::OpenStake {
            session: session.id.clone(),
            seed: stake.to_owned(),
        },
    )
    .describe(title)
    .pin()
}

fn fork_offer_commands(fork: &attn_protocol::SessionID) -> [Command; 2] {
    [
        Command::new(
            "open-fork-original",
            "Open original beside this",
            &[
                "fork",
                "branch",
                "original",
                "open",
                "beside",
                "conversation",
            ],
            Action::OpenForkOriginal {
                session: fork.clone(),
            },
        )
        .describe("The conversation this one was forked from, in the next column")
        .pin(),
        Command::new(
            "dismiss-fork-offer",
            "Dismiss fork offer",
            &["fork", "branch", "original", "dismiss", "notice"],
            Action::DismissForkOffer {
                session: fork.clone(),
            },
        )
        .describe("Stop offering to open the original, in every window")
        .pin(),
    ]
}

fn tile_window_command(state: &State) -> Option<Command> {
    let (desktop, leaf) = state.window.acting(&state.facts)?;
    let popped = crate::desktop::is_popped(state, &desktop.id, &leaf);
    if !popped && !crate::desktop::pops_out(state, &desktop.id, &leaf) {
        return None;
    }
    let (id, title, verb) = if popped {
        ("tile-bring-back", "Bring back tile", "bring back")
    } else {
        ("tile-pop-out", "Pop out tile", "pop out")
    };
    Some(
        Command::new(
            id,
            title,
            &["tile", "window", verb, "detach"],
            Action::TilePopOut,
        )
        .shortcut(Some(Action::TilePopOut)),
    )
}

/// Asks for the token budget the agent on screen compacts at, or changes the one it has.
fn context_cap_command(session: &attn_protocol::Session, name: &str) -> Command {
    let cap = session.context_window_cap.filter(|cap| *cap > 0);
    let (title, description) = match cap {
        Some(cap) => (
            format!("Change {name}'s context window cap"),
            format!(
                "Compacts at {} tokens — change or clear the cap",
                grouped(cap)
            ),
        ),
        None => (
            format!("Cap {name}'s context window"),
            "Make this agent compact at a token budget you choose".to_owned(),
        ),
    };
    Command::new(
        "set-session-context-cap",
        &title,
        &[
            "context",
            "window",
            "cap",
            "compact",
            "autocompact",
            "tokens",
            "agent",
            "session",
        ],
        Action::CapContextWindow {
            session: session.id.clone(),
        },
    )
    .describe(&description)
    .pin()
}

fn grouped(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn chief_commands(state: &State) -> Vec<Command> {
    use crate::chief::Phase;
    let Some(chief) = crate::chief::view(state) else {
        return Vec::new();
    };
    let name = &chief.name;
    let mut commands = Vec::new();
    match chief.phase {
        Phase::Unconfigured => commands.push(Command::new(
            "chief-setup",
            &format!("Set up {name}"),
            &["chief", "harness", "model"],
            Action::OpenChiefSetup,
        )),
        Phase::BetweenSessions => commands.push(Command::new(
            "chief-start",
            &format!("Start {name}"),
            &["chief", "start"],
            Action::StartChief,
        )),
        Phase::InSession => commands.push(Command::new(
            "chief-close",
            &format!("Ask {name} to close"),
            &["chief", "close"],
            Action::AskChiefToClose,
        )),
        Phase::Configuring | Phase::Starting | Phase::Closing => {}
    }
    if chief.agent.is_some() {
        commands.push(Command::new(
            "chief-route",
            &format!("Change {name}'s harness and model"),
            &["chief", "harness", "model", "effort"],
            Action::OpenChiefSetup,
        ));
    }
    commands
}

pub(crate) fn ranked(state: &State, query: &str, history: &[CommandUsage]) -> Vec<Row> {
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let used = |id: &str| {
        history
            .iter()
            .find(|u| u.command_id == id)
            .map_or((0.0, 0), |u| {
                (u.score, queue::epoch_ms(&u.last_used_at).unwrap_or(0))
            })
    };
    let mut scored: Vec<(u32, Command)> = catalog(state)
        .into_iter()
        .filter_map(|c| {
            let score = score(&c, &terms);
            (score > 0).then_some((score, c))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        let (a_used, a_at) = used(&a.id);
        let (b_used, b_at) = used(&b.id);
        b_score
            .cmp(a_score)
            .then(b.pinned.cmp(&a.pinned))
            .then(b_used.total_cmp(&a_used))
            .then(b_at.cmp(&a_at))
    });
    scored
        .into_iter()
        .map(|(_, c)| Row {
            key: format!("command:{}", c.id),
            look: Look::Command {
                icon: c.icon,
                description: c.description,
                aside: c.aside,
                shortcut: super::keycaps_of(state, c.shortcut.as_ref().unwrap_or(&c.action)),
            },
            label: c.title,
            pick: Some(Pick::Command {
                id: c.id,
                action: c.action,
            }),
        })
        .collect()
}

fn icon_of(id: &str) -> Option<Icon> {
    let desktops = ["desktop-", "move-with-delegates-"];
    if desktops.iter().any(|p| id.starts_with(p)) {
        return Some(Icon::Desktops);
    }
    if id.starts_with("feature-") {
        return Some(Icon::Attention);
    }
    if id.starts_with("profile-") {
        return Some(Icon::Context);
    }
    Some(match id {
        "update-attn" => return None,
        "close-desktop" | "new-desktop" | "sort-desktops" | "move-to-desktop" | "garden-frame" => {
            Icon::Desktops
        }
        "jump-to-waiting"
        | "next-run-needing-you"
        | "settle-active-session"
        | "attention"
        | "asks"
        | "toggle-queue-mode"
        | "toggle-crew-queue"
        | "toggle-auto-settle"
        | "toggle-session-priority"
        | "unsnooze-active-session"
        | "snooze-active-session" => Icon::Attention,
        "keyboard-shortcuts"
        | "tile-pop-out"
        | "tile-bring-back"
        | "whats-new"
        | "launcher-tips"
        | "sidebar-wider"
        | "sidebar-narrower"
        | "sidebar-reset-width"
        | "shelf-fewer-tiles"
        | "shelf-more-tiles"
        | "shelf-carry-left"
        | "shelf-carry-right"
        | "shelf-send-to-shelf"
        | "shelf-equalize-stack"
        | "arrange-tiles"
        | "tile-move-up-in-stack"
        | "tile-move-down-in-stack"
        | "tile-taller"
        | "tile-shorter"
        | "tile-wider"
        | "tile-narrower"
        | "tile-stack-left"
        | "tile-stack-right"
        | "tile-unstack"
        | "tile-accordion-stack"
        | "shelf-clear-dragged-widths"
        | "settings"
        | "customize-shortcuts"
        | "create-diagnostic-report" => Icon::Keys,
        "notebook" => Icon::Notebook,
        "notifications" => Icon::Notifications,
        "automations" => Icon::Automations,
        "show-tended-seeds" => Icon::Garden,
        "show-delegation-chain" => Icon::Delegation,
        "open-in-editor" => Icon::Editor,
        "chief-setup" | "chief-route" => Icon::ChiefSetup,
        "chief-start" => Icon::ChiefStart,
        "chief-close" => Icon::ChiefClose,
        _ => Icon::Context,
    })
}

fn names_module(command: &Command, term: &str) -> bool {
    let title = command.module.as_deref().unwrap_or_default();
    title.split_whitespace().any(|word| word.starts_with(term))
}

fn score(command: &Command, terms: &[String]) -> u32 {
    if terms.is_empty() {
        return u32::from(!command.search_only);
    }
    let title = command.title.to_lowercase();
    let searchable = format!(
        "{title} {} {}",
        command.description.as_deref().unwrap_or_default(),
        command.keywords.join(" ")
    )
    .to_lowercase();
    terms
        .iter()
        .map(|term| {
            if !searchable.contains(term.as_str()) {
                None
            } else if title.starts_with(term.as_str()) || names_module(command, term) {
                Some(4)
            } else if title.contains(term.as_str()) {
                Some(2)
            } else {
                Some(1)
            }
        })
        .sum::<Option<u32>>()
        .unwrap_or(0)
}
