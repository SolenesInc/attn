use crate::desktop::layout::Toward;

/// What the cheat sheet groups an action under.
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

/// One step of resizing the active tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Resize {
    Taller,
    Shorter,
    Wider,
    Narrower,
}

/// Where the active tile goes between the columns of its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stacking {
    /// To the bottom of the column on its left.
    IntoLeft,
    /// To the bottom of the column on its right.
    IntoRight,
    /// Out of its stack, into its own column on the right.
    Out,
}

macro_rules! actions {
    ($($variant:ident = $id:literal, $category:ident, $label:literal;)*) => {
        /// Everything a person can ask the app to do by key, menu or palette. A unit variant is
        /// one the keymap can bind: its id is the shortcut id the daemon's `keybindings_config`
        /// setting keys rebinds by. A variant with data names what
        /// it acts on, as a palette row does, and no key binds it.
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Action {
            $($variant,)*
            /// Go to an agent: its desktop and its tile.
            OpenAgent { session: String },
            /// Start a session for a crew member between sessions.
            StartCrewMember { member: String },
            /// Go to a tile that is not an agent, on its desktop.
            OpenTile { desktop: String, tile: String },
            GoToDesktop { desktop: String },
            /// Move the active tile and its delegates to a desktop.
            MoveWithDelegates { desktop: String },
            /// Trade the active tile's place with its neighbour in its stack: Arrange mode's
            /// arrows hold its keys.
            MoveInStack { down: bool },
            /// Resize the active tile one step: Arrange mode's shifted arrows hold its keys.
            ResizeTile { step: Resize },
            /// Stack the active tile into a column beside it, or take it out of its stack: Arrange
            /// mode's left and right arrows hold its keys.
            Restack { to: Stacking },
            /// Turn the accordion on or off for the active tile's stack: A in Arrange mode is
            /// its key.
            AccordionStack {},
            /// Choose a desktop to move a tile to, in the palette.
            MoveToDesktop { desktop: String, leaf: String },
            SwitchToProfile { profile: String },
            /// Rename an agent, in the rename popover over its tile.
            RenameSession { session: String },
            /// Pin the usage breakdown in an agent's tile header.
            ShowSessionUsage { session: String },
            /// Pin the delegation chain in an agent's tile header.
            ShowDelegationChain { session: String },
            /// Choose where an agent's delegations go, in the palette.
            RouteDelegations { session: String },
            /// Pin the pull requests in an agent's tile header.
            ShowPullRequests { session: String },
            /// Ask for the token budget an agent compacts at.
            CapContextWindow { session: String },
            /// Pin the seeds an agent tends, and the one it reports to, in its tile header.
            ShowSessionSeeds { session: String },
            /// Open the seed an agent reports to in a tile beside it, or focus that tile.
            OpenStake { session: String, seed: String },
            /// Restart an agent in its pane.
            ReloadSession { session: String },
            /// Open the original a fork came from in the column after the fork.
            OpenForkOriginal { session: String },
            /// End a fork's offer to open its original, in every window.
            DismissForkOffer { session: String },
            /// Open an agent's folder in the user's editor.
            OpenInEditor { session: String },
            /// End an agent's snooze.
            WakeSession { session: String },
            /// Resume an agent the attention supervisor closed, from the notice that says so.
            ResumeSession { session: String },
            /// Show the typing a Notebook note could not take, from the notice that says so.
            ShowUnkeptTyping { slot: u64 },
            /// Store a daemon setting.
            SetSetting { key: String, value: String },
            /// Mark the active tile among several in this style from now on.
            SetTileFocus { style: crate::desktop::FocusStyle },
            /// Set the tiles of every desktop but Home in this look from now on.
            SetTileLook { look: crate::desktop::TileLook },
            /// Forget every column width dragged on a desktop.
            ClearDraggedWidths { desktop: String },
            /// Let a desktop follow the home's narrowest tile width again.
            UseDefaultTileWidth { desktop: String },
            /// Show one of attn's views in a tile on the current desktop.
            ShowView { view: crate::home::BuiltInView },
            /// Order a profile's desktops by number, then by name.
            SortDesktops { profile: String },
            /// Put a profile's Home desktop back as it starts: at the top, holding attn's views.
            PutHomeBack { profile: String },
            /// Put a profile's desktops in this order, as Undo after a sort does.
            SetDesktopOrder { profile: String, desktops: Vec<String> },
            /// Close a desktop, asking first when it holds tiles.
            CloseDesktop { desktop: String },
            /// Open the asks sheet on an ask, or on the ask it shows.
            ShowAsks { ask: Option<String> },
            /// Open the ledger on its Worktrees list.
            OpenWorktrees,
            /// Open Manage crew.
            OpenCrew,
            /// Open the Chief's setup: its harness, model and effort.
            OpenChiefSetup,
            /// Start the Chief's session.
            StartChief,
            /// Ask the Chief's session to close.
            AskChiefToClose,
            /// Open the notifications panel, or close it.
            ToggleNotifications,
            /// Open the editor that rebinds shortcuts.
            OpenShortcutEditor,
            /// Open Quick Capture over the app in front.
            OpenQuickCapture,
            /// Ask the daemon to update attn.
            StartUpdate,
            /// Install the newer Codex in a terminal tile.
            InstallCodexUpdate { machine: Option<String> },
            /// Try starting the installed Codex again after it failed.
            RetrySharedCodex,
            /// Ask before restarting the shared Codex without waiting for idle agents.
            ConfirmSharedCodexRestart,
            /// Ask before reloading the Codex tiles on an older Codex.
            ConfirmReloadCodexTiles,
            /// Open the automations drawer, or close it.
            ToggleAutomations,
            /// Make a desktop and switch to it.
            CreateDesktop,
            /// Replay the tour of what this release brings.
            OpenWhatsNew,
            /// Show the launcher's tips again and open the launcher.
            OpenLauncherTips,
            /// Save a report for tracing a stuck terminal.
            CreateDiagnosticReport,
            SetChatDetail { session: String, preset: crate::chat::DetailPreset },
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
                    Action::WakeSession { .. } => "session.wake",
                    Action::ResumeSession { .. } => "session.resume",
                    Action::ShowUnkeptTyping { .. } => "notebook.showUnkeptTyping",
                    Action::SetSetting { .. } => "setting.set",
                    Action::SetTileFocus { .. } => "tileFocus.set",
                    Action::SetTileLook { .. } => "tileLook.set",
                    Action::ClearDraggedWidths { .. } => "shelf.clearDraggedWidths",
                    Action::UseDefaultTileWidth { .. } => "shelf.useDefaultTileWidth",
                    Action::ShowView { .. } => "view.show",
                    Action::SortDesktops { .. } => "desktop.sort",
                    Action::PutHomeBack { .. } => "desktop.putHomeBack",
                    Action::SetDesktopOrder { .. } => "desktop.setOrder",
                    Action::CloseDesktop { .. } => "desktop.close",
                    Action::ShowAsks { .. } => "asks.show",
                    Action::OpenWorktrees => "ledger.worktrees",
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
                    Action::CreateDiagnosticReport => "diagnosticReport.create",
                    Action::SetChatDetail { .. } => "chat.detail.set",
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
                    Action::ShowDelegationChain { .. } => "Show an agent's delegation chain",
                    Action::RouteDelegations { .. } => "Route an agent's delegations…",
                    Action::ShowPullRequests { .. } => "Show an agent's pull requests",
                    Action::CapContextWindow { .. } => "Cap an agent's context window",
                    Action::ShowSessionSeeds { .. } => "Show an agent's seeds",
                    Action::OpenStake { .. } => "Open an agent's stake",
                    Action::WakeSession { .. } => "Unsnooze an agent",
                    Action::ResumeSession { .. } => "Resume an agent the supervisor closed",
                    Action::ShowUnkeptTyping { .. } => "Show typing a note could not take",
                    Action::SetSetting { .. } => "Change a setting",
                    Action::SetTileFocus { .. } => "Change the tile focus style",
                    Action::SetTileLook { .. } => "Change the tile look",
                    Action::ClearDraggedWidths { .. } => "Clear dragged widths",
                    Action::UseDefaultTileWidth { .. } => "Use the default tile width",
                    Action::ShowView { .. } => "Show a view",
                    Action::SortDesktops { .. } => "Sort desktops",
                    Action::PutHomeBack { .. } => "Put Home back to its default",
                    Action::SetDesktopOrder { .. } => "Restore an order of desktops",
                    Action::CloseDesktop { .. } => "Close desktop",
                    Action::ShowAsks { .. } => "Open asks",
                    Action::OpenWorktrees => "Open worktrees",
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
                    Action::CreateDiagnosticReport => "Create diagnostic report",
                    Action::SetChatDetail { .. } => "Set chat detail",
                }
            }

            pub fn category(&self) -> Category {
                match self {
                    $(Action::$variant => Category::$category,)*
                    _ => Category::Sessions,
                }
            }

            /// The bindable action with this id.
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
    SessionDetails = "session.details", Sessions, "Delegation chain or pull requests";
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
    BrowserPreviousTab = "browser.previousTab", App, "Show the browser's previous tab";
    BrowserNextTab = "browser.nextTab", App, "Show the browser's next tab";
    NotebookOpenTile = "notebook.openTile", App, "Open Editor tile";
    NotebookOpenFullscreen = "notebook.openFullscreen", App, "Open Notebook fullscreen";
    NotebookToggleFiles = "notebook.toggleFiles", App, "Toggle Notebook files";
    NotebookNextReview = "notebook.nextReview", App, "Next edit or suggestion to review";
    NotebookComment = "notebook.comment", App, "Add comment on selection";
    NotebookChooseAgent = "notebook.chooseAgent", App, "Choose the note's agent";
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
    /// Settings, Keyboard shortcuts and Quit can be rebound but never unbound: they are the
    /// way back to every other binding.
    pub fn is_protected(&self) -> bool {
        matches!(
            self,
            Action::UiOpenSettings | Action::UiShowShortcuts | Action::AppQuit
        )
    }

    /// Whether an overlay that captures navigation holds the action's keys. The palettes, Settings,
    /// Keyboard shortcuts, font size, the sessions list, Quit, the sidebar's width and every
    /// pane, markdown and annotation key go on acting.
    pub fn yields_to_overlays(&self) -> bool {
        match self.category() {
            Category::Sessions | Category::Review => {
                !matches!(self, Action::SidebarWider | Action::SidebarNarrower)
            }
            Category::App => matches!(
                self,
                Action::FileOpen
                    | Action::BrowserOpenTile
                    | Action::BrowserPreviousTab
                    | Action::BrowserNextTab
                    | Action::NotebookOpenTile
                    | Action::NotebookOpenFullscreen
                    | Action::NotebookToggleFiles
                    | Action::NotebookNextReview
                    | Action::NotebookComment
                    | Action::NotebookChooseAgent
                    | Action::NoteNew
                    | Action::BoardOpen
                    | Action::MachinesOpen
                    | Action::MachinesRoute
            ),
            Category::Markdown | Category::Panes => false,
        }
    }

    /// Whether a two-key sequence may run the action. One that acts only in a text field takes
    /// chords alone, because a field never starts a sequence.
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

    /// Whether the action only acts on a terminal, so its keys do nothing without one open.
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

    /// The action that switches to the desktop on `slot`, for the slots a key reaches.
    pub fn desktop_select(slot: i64) -> Option<Action> {
        Action::from_id(&format!("desktop.select{slot}")).filter(|_| (1..=9).contains(&slot))
    }
}
