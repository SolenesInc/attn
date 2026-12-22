Fix P1 bug `5dee175` found in review-main pass 179 (unit H):

- Guard `Action::SidebarAgentList`'s native inline agent-list toggle with `!crate::module::draws_sidebar(state)` so the shortcut opens the Agents palette when a module draws the sidebar, and remove the misleading `sidebar.agentList` keycap and tooltip from the Sessions module's inline toggle button.
- (`c9b35c3` was already fixed on `main` in `738008b6cc`.)
