use attn_protocol::SessionID;

use crate::desktop::layout::Toward;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Sessions,
    Panes,
    Markdown,
    Review,
    App,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Sessions => "Desktops & Sessions",
            Category::Panes => "Panes & Terminals",
            Category::Markdown => "Markdown & Annotations",
            Category::Review => "Review & Git",
            Category::App => "App",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Resize {
    Taller,
    Shorter,
    Wider,
    Narrower,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stacking {
    IntoLeft,
    IntoRight,
    Out,
}

macro_rules! actions {
    ($($variant:ident = $id:literal, $category:ident, $label:literal;)*) => {
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Action {
            $($variant,)*
            OpenAgent { session: SessionID },
            StartCrewMember { member: String },
            OpenTile { desktop: String, tile: String },
            GoToDesktop { desktop: String },
            MoveWithDelegates { desktop: String },
            MoveInStack { down: bool },
            ResizeTile { step: Resize },
            Restack { to: Stacking },
            AccordionStack {},
            MoveToDesktop { desktop: String, leaf: String },
            SwitchToProfile { profile: String },
            RenameSession { session: SessionID },
            ShowSessionUsage { session: SessionID },
            ShowDelegationChain { session: SessionID },
            RouteDelegations { session: SessionID },
            ShowPullRequests { session: SessionID },
            /// Ask for the token budget an agent compacts at.
            CapContextWindow { session: SessionID },
            ShowSessionSeeds { session: SessionID },
            OpenStake { session: SessionID, seed: String },
            ReloadSession { session: SessionID },
            OpenForkOriginal { session: SessionID },
            DismissForkOffer { session: SessionID },
            OpenInEditor { session: SessionID },
            UnsnoozeSession { session: SessionID },
            ResumeSession { session: SessionID },
            ShowUnkeptTyping { slot: u64 },
            SetSetting { key: String, value: String },
            SetTileFocus { style: crate::desktop::FocusStyle },
            SetTileLook { look: crate::desktop::TileLook },
            ClearDraggedWidths { desktop: String },
            UseDefaultTileWidth { desktop: String },
            /// `subject`: what the screen is opened for, as JSON text.
            ShowModuleScreen { module: String, screen: String, subject: Option<String> },
            /// A module's titled command, offered only in the profile that runs the module.
            RunModuleCommand { profile: String, module: String, command: String },
            ReloadModule { module: String },
            UpdateModule { module: String },
            SortDesktops { profile: String },
            PutHomeBack { profile: String },
            SetDesktopOrder { profile: String, desktops: Vec<String> },
            CloseDesktop { desktop: String },
            ShowAsks { ask: Option<String> },
            OpenWorktrees,
            /// Sessions with a search for what was said, on one of the conversations it finds.
            SearchSessions { query: String, conversation: Option<SessionID> },
            OpenCrew,
            OpenChiefSetup,
            StartChief,
            AskChiefToClose,
            ToggleNotifications,
            OpenShortcutEditor,
            OpenQuickCapture,
            StartUpdate,
            InstallCodexUpdate { machine: Option<String> },
            RetrySharedCodex,
            ConfirmSharedCodexRestart,
            ConfirmReloadCodexTiles,
            ToggleAutomations,
            CreateDesktop,
            OpenWhatsNew,
            OpenLauncherTips,
            NextAgentItem,
            PreviousAgentItem,
            RestartBrowser,
            OpenBrowserWindow,
            CreateDiagnosticReport,
            CompactChat { session: SessionID },
        }

        impl Action {
            /// The actions a key can bind.
            pub const ALL: &[Action] = &[$(Action::$variant,)*];

            pub fn id(&self) -> &'static str {
                match self {
                    $(Action::$variant => $id,)*
                    Action::OpenAgent { .. } => "agent.open",
                    Action::StartCrewMember { .. } => "crew.start",
                    Action::OpenTile { .. } => "tile.open",
                    Action::GoToDesktop { .. } => "desktop.goTo",
                    Action::MoveWithDelegates { .. } => "desktop.moveWithDelegates",
                    Action::MoveInStack { .. } => "tile.moveInStack",
                    Action::ResizeTile { .. } => "tile.resize",
                    Action::Restack { .. } => "tile.restack",
                    Action::AccordionStack {} => "tile.accordionStack",
                    Action::MoveToDesktop { .. } => "desktop.moveTo",
                    Action::SwitchToProfile { .. } => "profile.switchTo",
                    Action::RenameSession { .. } => "session.rename",
                    Action::ReloadSession { .. } => "session.reload",
                    Action::OpenForkOriginal { .. } => "session.openForkOriginal",
                    Action::DismissForkOffer { .. } => "session.dismissForkOffer",
                    Action::OpenInEditor { .. } => "session.openInEditor",
                    Action::ShowSessionUsage { .. } => "session.showUsage",
                    Action::ShowDelegationChain { .. } => "session.showDelegationChain",
                    Action::RouteDelegations { .. } => "session.routeDelegations",
                    Action::ShowPullRequests { .. } => "session.showPullRequests",
                    Action::CapContextWindow { .. } => "session.capContextWindow",
                    Action::ShowSessionSeeds { .. } => "session.showSeeds",
                    Action::OpenStake { .. } => "session.openStake",
                    Action::UnsnoozeSession { .. } => "session.unsnooze",
                    Action::ResumeSession { .. } => "session.resume",
                    Action::ShowUnkeptTyping { .. } => "notebook.showUnkeptTyping",
                    Action::SetSetting { .. } => "setting.set",
                    Action::SetTileFocus { .. } => "tileFocus.set",
                    Action::SetTileLook { .. } => "tileLook.set",
                    Action::ClearDraggedWidths { .. } => "shelf.clearDraggedWidths",
                    Action::UseDefaultTileWidth { .. } => "shelf.useDefaultTileWidth",
                    Action::ShowModuleScreen { .. } => "module.showScreen",
                    Action::RunModuleCommand { .. } => "module.runCommand",
                    Action::ReloadModule { .. } => "module.reload",
                    Action::UpdateModule { .. } => "module.update",
                    Action::SortDesktops { .. } => "desktop.sort",
                    Action::PutHomeBack { .. } => "desktop.putHomeBack",
                    Action::SetDesktopOrder { .. } => "desktop.setOrder",
                    Action::CloseDesktop { .. } => "desktop.close",
                    Action::ShowAsks { .. } => "asks.show",
                    Action::OpenWorktrees => "ledger.worktrees",
                    Action::SearchSessions { .. } => "ledger.search",
                    Action::OpenCrew => "crew.manage",
                    Action::OpenChiefSetup => "chief.setup",
                    Action::StartChief => "chief.start",
                    Action::AskChiefToClose => "chief.close",
                    Action::ToggleNotifications => "notifications.toggle",
                    Action::OpenShortcutEditor => "shortcuts.edit",
                    Action::OpenQuickCapture => "quickCapture.open",
                    Action::StartUpdate => "update.start",
                    Action::InstallCodexUpdate { .. } => "codex.installUpdate",
                    Action::RetrySharedCodex => "codex.retryRestart",
                    Action::ConfirmSharedCodexRestart => "codex.restartNow",
                    Action::ConfirmReloadCodexTiles => "codex.reloadOldTiles",
                    Action::ToggleAutomations => "automations.toggle",
                    Action::CreateDesktop => "desktop.create",
                    Action::OpenWhatsNew => "whatsNew.open",
                    Action::OpenLauncherTips => "launcherTips.open",
                    Action::NextAgentItem => "session.nextItem",
                    Action::PreviousAgentItem => "session.previousItem",
                    Action::RestartBrowser => "browser.restart",
                    Action::OpenBrowserWindow => "browser.openWindow",
                    Action::CreateDiagnosticReport => "diagnosticReport.create",
                    Action::CompactChat { .. } => "chat.compact",
                }
            }

            pub fn label(&self) -> &'static str {
                match self {
                    $(Action::$variant => $label,)*
                    Action::OpenAgent { .. } => "Go to an agent",
                    Action::StartCrewMember { .. } => "Start a crew member",
                    Action::OpenTile { .. } => "Go to a tile",
                    Action::GoToDesktop { .. } => "Go to a desktop",
                    Action::MoveWithDelegates { .. } => "Move with delegates to a desktop",
                    Action::MoveInStack { down: false } => "Move tile up in stack",
                    Action::MoveInStack { down: true } => "Move tile down in stack",
                    Action::ResizeTile { step: Resize::Taller } => "Make tile taller",
                    Action::ResizeTile { step: Resize::Shorter } => "Make tile shorter",
                    Action::ResizeTile { step: Resize::Wider } => "Make tile wider",
                    Action::ResizeTile { step: Resize::Narrower } => "Make tile narrower",
                    Action::Restack { to: Stacking::IntoLeft } => "Stack into the left column",
                    Action::Restack { to: Stacking::IntoRight } => "Stack into the right column",
                    Action::Restack { to: Stacking::Out } => "Unstack tile",
                    Action::AccordionStack {} => "Accordion stack",
                    Action::MoveToDesktop { .. } => "Move to desktop…",
                    Action::SwitchToProfile { .. } => "Switch to a profile",
                    Action::RenameSession { .. } => "Rename an agent",
                    Action::ReloadSession { .. } => "Reload an agent",
                    Action::OpenForkOriginal { .. } => "Open a fork's original beside it",
                    Action::DismissForkOffer { .. } => "Dismiss a fork offer",
                    Action::OpenInEditor { .. } => "Open in editor",
                    Action::ShowSessionUsage { .. } => "Show an agent's usage",
                    Action::ShowDelegationChain { .. } => "Show an agent's chain",
                    Action::RouteDelegations { .. } => "Route an agent's delegations…",
                    Action::ShowPullRequests { .. } => "Show an agent's pull requests",
                    Action::CapContextWindow { .. } => "Cap an agent's context window",
                    Action::ShowSessionSeeds { .. } => "Show an agent's seeds",
                    Action::OpenStake { .. } => "Open an agent's stake",
                    Action::UnsnoozeSession { .. } => "Unsnooze an agent",
                    Action::ResumeSession { .. } => "Resume an agent the supervisor closed",
                    Action::ShowUnkeptTyping { .. } => "Show typing a note could not take",
                    Action::SetSetting { .. } => "Change a setting",
                    Action::SetTileFocus { .. } => "Change the tile focus style",
                    Action::SetTileLook { .. } => "Change the tile look",
                    Action::ClearDraggedWidths { .. } => "Clear dragged widths",
                    Action::UseDefaultTileWidth { .. } => "Use the default tile width",
                    Action::ShowModuleScreen { .. } => "Show a module screen",
                    Action::RunModuleCommand { .. } => "Run a module's command",
                    Action::ReloadModule { .. } => "Reload a module",
                    Action::UpdateModule { .. } => "Update a module",
                    Action::SortDesktops { .. } => "Sort desktops",
                    Action::PutHomeBack { .. } => "Put Home back to its default",
                    Action::SetDesktopOrder { .. } => "Restore an order of desktops",
                    Action::CloseDesktop { .. } => "Close desktop",
                    Action::ShowAsks { .. } => "Open asks",
                    Action::OpenWorktrees => "Open worktrees",
                    Action::SearchSessions { .. } => "Search what was said",
                    Action::OpenCrew => "Manage crew",
                    Action::OpenChiefSetup => "Set up the Chief",
                    Action::StartChief => "Start the Chief",
                    Action::AskChiefToClose => "Ask the Chief to close",
                    Action::ToggleNotifications => "Show or hide notifications",
                    Action::OpenShortcutEditor => "Customize keyboard shortcuts",
                    Action::OpenQuickCapture => "Quick Capture",
                    Action::StartUpdate => "Update attn",
                    Action::InstallCodexUpdate { .. } => "Install Codex update",
                    Action::RetrySharedCodex => "Retry shared Codex restart",
                    Action::ConfirmSharedCodexRestart => "Restart shared Codex now",
                    Action::ConfirmReloadCodexTiles => "Reload old Codex tiles",
                    Action::ToggleAutomations => "Show or hide automations",
                    Action::CreateDesktop => "New desktop",
                    Action::OpenWhatsNew => "What's new",
                    Action::OpenLauncherTips => "Launcher tips",
                    Action::NextAgentItem => "Next item on this agent",
                    Action::PreviousAgentItem => "Previous item on this agent",
                    Action::RestartBrowser => "Restart browser",
                    Action::OpenBrowserWindow => "Open page with extension buttons",
                    Action::CreateDiagnosticReport => "Create diagnostic report",
                    Action::CompactChat { .. } => "Compact this chat",
                }
            }

            pub fn category(&self) -> Category {
                match self {
                    $(Action::$variant => Category::$category,)*
                    _ => Category::Sessions,
                }
            }

            pub fn from_id(id: &str) -> Option<Action> {
                match id {
                    $($id => Some(Action::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

actions! {
    SidebarWider = "sidebar.wider", Sessions, "Widen the sidebar";
    SidebarNarrower = "sidebar.narrower", Sessions, "Narrow the sidebar";
    SessionNew = "session.new", Sessions, "New session on this desktop";
    SessionNewTerminal = "session.newTerminal", Sessions, "New terminal on this desktop";
    SessionNewHorizontal = "session.newHorizontal", Sessions, "New session below";
    SessionClose = "session.close", Sessions, "Close session, focused pane or empty desktop";
    SessionPrev = "session.prev", Sessions, "Previous desktop (queue mode: previous agent in the queue)";
    SessionNext = "session.next", Sessions, "Next desktop (queue mode: next agent in the queue)";
    SessionHistoryBack = "session.historyBack", Sessions, "Back through agent history";
    SessionHistoryForward = "session.historyForward", Sessions, "Forward through agent history";
    SessionOrchestrator = "session.orchestrator", Sessions, "Jump to this session's dispatcher";
    SessionGoToDashboard = "session.goToDashboard", Sessions, "Go to dashboard (home)";
    DesktopOverview = "desktop.overview", Sessions, "Desktop overview";
    ProfileSwitch = "profile.switch", Sessions, "Switch profile";
    SessionJumpToWaiting = "session.jumpToWaiting", Sessions, "Jump to next waiting session";
    SessionNextRun = "session.nextRun", Sessions, "Jump to the oldest automation turn";
    SidebarAgentList = "sidebar.agentList", Sessions, "All agents";
    SessionSettle = "session.settle", Sessions, "Settle turn";
    SessionPriority = "session.priority", Sessions, "Toggle session priority";
    SessionSnooze = "session.snooze", Sessions, "Snooze this agent";
    SessionDetails = "session.details", Sessions, "Agent chain or pull requests";
    SessionCancelCountdown = "session.cancelCountdown", Sessions, "Stop the countdown, or keep the next turn";
    SessionToggleSidebar = "session.toggleSidebar", Sessions, "Toggle sidebar";
    DesktopSelect1 = "desktop.select1", Sessions, "Switch to desktop 1";
    DesktopSelect2 = "desktop.select2", Sessions, "Switch to desktop 2";
    DesktopSelect3 = "desktop.select3", Sessions, "Switch to desktop 3";
    DesktopSelect4 = "desktop.select4", Sessions, "Switch to desktop 4";
    DesktopSelect5 = "desktop.select5", Sessions, "Switch to desktop 5";
    DesktopSelect6 = "desktop.select6", Sessions, "Switch to desktop 6";
    DesktopSelect7 = "desktop.select7", Sessions, "Switch to desktop 7";
    DesktopSelect8 = "desktop.select8", Sessions, "Switch to desktop 8";
    DesktopSelect9 = "desktop.select9", Sessions, "Switch to desktop 9";
    DesktopSend1 = "desktop.send1", Sessions, "Move this to desktop 1 and follow";
    DesktopSend2 = "desktop.send2", Sessions, "Move this to desktop 2 and follow";
    DesktopSend3 = "desktop.send3", Sessions, "Move this to desktop 3 and follow";
    DesktopSend4 = "desktop.send4", Sessions, "Move this to desktop 4 and follow";
    DesktopSend5 = "desktop.send5", Sessions, "Move this to desktop 5 and follow";
    DesktopSend6 = "desktop.send6", Sessions, "Move this to desktop 6 and follow";
    DesktopSend7 = "desktop.send7", Sessions, "Move this to desktop 7 and follow";
    DesktopSend8 = "desktop.send8", Sessions, "Move this to desktop 8 and follow";
    DesktopSend9 = "desktop.send9", Sessions, "Move this to desktop 9 and follow";
    DesktopSendStay1 = "desktop.sendStay1", Sessions, "Move this to desktop 1";
    DesktopSendStay2 = "desktop.sendStay2", Sessions, "Move this to desktop 2";
    DesktopSendStay3 = "desktop.sendStay3", Sessions, "Move this to desktop 3";
    DesktopSendStay4 = "desktop.sendStay4", Sessions, "Move this to desktop 4";
    DesktopSendStay5 = "desktop.sendStay5", Sessions, "Move this to desktop 5";
    DesktopSendStay6 = "desktop.sendStay6", Sessions, "Move this to desktop 6";
    DesktopSendStay7 = "desktop.sendStay7", Sessions, "Move this to desktop 7";
    DesktopSendStay8 = "desktop.sendStay8", Sessions, "Move this to desktop 8";
    DesktopSendStay9 = "desktop.sendStay9", Sessions, "Move this to desktop 9";
    DockAsks = "dock.asks", Sessions, "Asks";

    TerminalOpen = "terminal.open", Panes, "Focus utility terminal";
    TerminalSplitVertical = "terminal.splitVertical", Panes, "New shell beside";
    TerminalSplitHorizontal = "terminal.splitHorizontal", Panes, "New shell below";
    TerminalToggleZoom = "terminal.toggleZoom", Panes, "Zoom active pane";
    TerminalToggleMaximize = "terminal.toggleMaximize", Panes, "Focus active pane";
    TerminalClose = "terminal.close", Panes, "Close focused pane";
    TerminalFocusLeft = "terminal.focusLeft", Panes, "Move focus left";
    TerminalFocusRight = "terminal.focusRight", Panes, "Move focus right";
    TerminalFocusUp = "terminal.focusUp", Panes, "Move focus up";
    TerminalFocusDown = "terminal.focusDown", Panes, "Move focus down";
    ShelfFewerTiles = "shelf.fewerTiles", Panes, "Fewer, wider tiles";
    ShelfMoreTiles = "shelf.moreTiles", Panes, "More, narrower tiles";
    ShelfCarryLeft = "shelf.carryLeft", Panes, "Carry tile left along the row";
    ShelfCarryRight = "shelf.carryRight", Panes, "Carry tile right along the row";
    ShelfSendToShelf = "shelf.sendToShelf", Panes, "Send tile to the shelf";
    ShelfEqualizeStack = "shelf.equalizeStack", Panes, "Equalize stacked tiles";
    TilePopOut = "tile.popOut", Panes, "Pop out or bring back tile";
    TerminalFind = "terminal.find", Panes, "Find in terminal or document";
    TerminalLabelIds = "terminal.labelIds", Panes, "Label ids, links and commands on screen";
    ArrangeToggle = "arrange.toggle", Panes, "Arrange tiles";

    MarkdownSendAnnotations = "markdown.sendAnnotations", Markdown, "Send annotations to session";
    TerminalSendAnnotations = "terminal.sendAnnotations", Markdown, "Send terminal annotations to session";

    SessionRefreshPrs = "session.refreshPRs", Review, "Refresh PRs";

    AppQuit = "app.quit", App, "Quit attn";
    UiActionMenu = "ui.actionMenu", App, "Agent palette";
    UiCommandPalette = "ui.commandPalette", App, "Command palette";
    UiOpenSettings = "ui.openSettings", App, "Settings";
    UiShowShortcuts = "ui.showShortcuts", App, "Keyboard shortcuts";
    UiIncreaseFontSize = "ui.increaseFontSize", App, "Increase font size";
    UiDecreaseFontSize = "ui.decreaseFontSize", App, "Decrease font size";
    UiResetFontSize = "ui.resetFontSize", App, "Reset font size";
    BrowserOpenTile = "browser.openTile", App, "Open the browser";
    BrowserNewTab = "browser.newTab", App, "New browser tab";
    BrowserReopenTab = "browser.reopenTab", App, "Reopen closed tab";
    BrowserFind = "browser.find", App, "Find in the browser page";
    BrowserPreviousTab = "browser.previousTab", App, "Show the browser's previous tab";
    BrowserNextTab = "browser.nextTab", App, "Show the browser's next tab";
    BrowserTogglePin = "browser.togglePin", App, "Pin or unpin the browser tab";
    BrowserDevTools = "browser.devTools", App, "Show or hide the browser's DevTools";
    NotebookOpenTile = "notebook.openTile", App, "Open Editor tile";
    NotebookOpenFullscreen = "notebook.openFullscreen", App, "Open Notebook fullscreen";
    NotebookToggleFiles = "notebook.toggleFiles", App, "Toggle Notebook files";
    NotebookNextReview = "notebook.nextReview", App, "Next edit or suggestion to review";
    NotebookComment = "notebook.comment", App, "Add comment on selection";
    NotebookChooseAgent = "notebook.chooseAgent", App, "Choose the note's agent";
    NoteOpen = "note.open", App, "Open or make a note";
    NoteNew = "note.new", App, "New note";
    FileOpen = "file.open", App, "Open a markdown file";
    BoardOpen = "board.open", App, "Open the garden";
    SessionsOpen = "sessions.open", App, "Open the sessions list";
    MachinesOpen = "machines.open", App, "Open Machines";
    MachinesKill = "machines.kill", App, "Stop the chosen process, then kill it";
    MachinesSort = "machines.sort", App, "Sort processes by memory or CPU";
    MachinesRoute = "machines.route", App, "Choose where new delegations go";
}

impl Action {
    /// The name a module's command has in `module.keys`: `<module>/<command>`.
    pub(crate) fn module_command(&self) -> Option<String> {
        match self {
            Action::RunModuleCommand {
                module, command, ..
            } => Some(format!("{module}/{command}")),
            _ => None,
        }
    }

    pub fn is_protected(&self) -> bool {
        matches!(
            self,
            Action::UiOpenSettings | Action::UiShowShortcuts | Action::AppQuit
        )
    }

    pub fn yields_to_overlays(&self) -> bool {
        match self.category() {
            Category::Sessions | Category::Review => {
                !matches!(self, Action::SidebarWider | Action::SidebarNarrower)
            }
            Category::App => matches!(
                self,
                Action::FileOpen
                    | Action::BrowserOpenTile
                    | Action::BrowserNewTab
                    | Action::BrowserReopenTab
                    | Action::BrowserFind
                    | Action::BrowserPreviousTab
                    | Action::BrowserNextTab
                    | Action::BrowserTogglePin
                    | Action::BrowserDevTools
                    | Action::NotebookOpenTile
                    | Action::NotebookOpenFullscreen
                    | Action::NotebookToggleFiles
                    | Action::NotebookNextReview
                    | Action::NotebookComment
                    | Action::NotebookChooseAgent
                    | Action::NoteOpen
                    | Action::NoteNew
                    | Action::BoardOpen
                    | Action::MachinesOpen
                    | Action::MachinesRoute
            ),
            Category::Markdown | Category::Panes => false,
        }
    }

    pub fn takes_sequences(&self) -> bool {
        !matches!(
            self,
            Action::MachinesKill | Action::MachinesSort | Action::MachinesRoute
        )
    }

    pub(crate) fn walks_toward(&self) -> Option<Toward> {
        match self {
            Action::TerminalFocusLeft => Some(Toward::Left),
            Action::TerminalFocusRight => Some(Toward::Right),
            Action::TerminalFocusUp => Some(Toward::Up),
            Action::TerminalFocusDown => Some(Toward::Down),
            _ => None,
        }
    }

    pub fn requires_terminal(&self) -> bool {
        matches!(
            self,
            Action::TerminalOpen
                | Action::TerminalSplitVertical
                | Action::TerminalSplitHorizontal
                | Action::TerminalToggleZoom
                | Action::TerminalToggleMaximize
                | Action::TerminalClose
                | Action::TerminalFocusLeft
                | Action::TerminalFocusRight
                | Action::TerminalFocusUp
                | Action::TerminalFocusDown
                | Action::TerminalLabelIds
                | Action::TerminalSendAnnotations
        )
    }

    pub fn desktop_select(slot: i64) -> Option<Action> {
        Action::from_id(&format!("desktop.select{slot}")).filter(|_| (1..=9).contains(&slot))
    }
}
