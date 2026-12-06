export const scenarioCatalog = [
  {
    id: 'native-chat-talk',
    runnerId: 'NATIVE-CHAT-TALK',
    label: 'A Sigma chat is talked to from its tile, all by keyboard: words typed are sent, words sent while it works steer it, Escape stops the run and gives the waiting words back, the continue chord runs it again, Return allows and Escape denies a call, the background chord moves the command a run waits on to a job, the stop chord stops the job the keyboard is on, and the model chord switches the model and effort',
    command: ['node', 'scripts/real-app-harness/scenario-native-chat-talk.mjs'],
    freshWorldAfter: true,
  },
  {
    id: 'native-chat-sign-in',
    runnerId: 'NATIVE-CHAT-SIGN-IN',
    label: 'A Sigma chat started from the launcher reaches its first answer by keyboard, on the home and on an outpost: signed in it sends at once, signed out the new chat opens the model picker on the provider\'s setup, signs in in a terminal and picks a model, and not installed it downloads the provider first',
    command: ['node', 'scripts/real-app-harness/scenario-native-chat-sign-in.mjs'],
    freshWorldAfter: true,
  },
  {
    id: 'native-sidebar-session',
    runnerId: 'NATIVE-SIDEBAR-SESSION',
    label: 'The native app launches parked, lists a shell session in its sidebar, takes a press on its row and paints the session menu row that keys reach',
    command: ['node', 'scripts/real-app-harness/scenario-native-sidebar-session.mjs'],
  },
  {
    id: 'native-terminal-core',
    runnerId: 'NATIVE-TERMINAL-CORE',
    label: 'A shell in the native app draws what is typed, and a program that tracks the mouse hears presses, releases and the wheel',
    command: ['node', 'scripts/real-app-harness/scenario-native-terminal-core.mjs'],
  },
  {
    id: 'native-codex-shared',
    runnerId: 'NATIVE-CODEX-SHARED',
    label: 'In the native app a shared Codex terminal moves between conversations in one tile; the session it leaves stays hidden in the queue and ledger, a hidden approval is answered from the queue and after /resume, and closing the last tile closes it',
    command: ['node', 'scripts/real-app-harness/scenario-native-codex-shared.mjs'],
    freshWorldAfter: true,
  },
  {
    id: 'native-crew-management',
    runnerId: 'NATIVE-CREW-MANAGEMENT',
    label: "Manage crew in the native app: members' seeds open as readers and Back returns, the member menu saves and clears launch settings, the full charter saves, recovers and meets an outside edit, a letter's seed link opens, a save lost with the daemon goes once it returns, and Close then Start carries the saved settings",
    command: ['node', 'scripts/real-app-harness/scenario-native-crew-management.mjs'],
    timeoutMs: 300_000,
    freshWorldAfter: true,
  },
  {
    id: 'native-analytics-settings',
    runnerId: 'NATIVE-ANALYTICS-SETTINGS',
    label: "The native app's Analytics settings: vents new then done, a tool vent kept here, dismiss and undo by key, plant a seed, records by stream with app actions, and clear the local record",
    command: ['node', 'scripts/real-app-harness/scenario-native-analytics-settings.mjs'],
  },
  {
    id: 'native-clear-opens-session',
    runnerId: 'NATIVE-CLEAR-OPENS-SESSION',
    label: 'In the native app /clear opens a new session in the same tile and sidebar row, typing goes on, and the ledger lists the cleared one closed',
    command: ['node', 'scripts/real-app-harness/scenario-native-clear-opens-session.mjs'],
  },
  {
    id: 'native-session-reopen',
    runnerId: 'NATIVE-SESSION-REOPEN',
    label: 'The native ledger reopens a closed worktree session under its own id, and recreates a deleted worktree only when its offered action is pressed',
    command: ['node', 'scripts/real-app-harness/scenario-native-session-reopen.mjs'],
  },
  {
    id: 'native-browser',
    runnerId: 'NATIVE-BROWSER',
    label: 'An agent drives a browser tile in the native app: open, wait, type, click, a dialog, history, captures, cookies, and the close key',
    command: ['node', 'scripts/real-app-harness/scenario-native-browser.mjs'],
    skipOn: { linux: 'The native app runs browser pages in WKWebView, which only macOS has; the Linux tile says browser tiles are unavailable' },
  },
  {
    id: 'native-browser-session-cookies',
    runnerId: 'NATIVE-BROWSER-SESSION-COOKIES',
    label: "A browser tile's session cookies outlive the native app: the Tauri app's session sign-in goes with the first page after cut-over, a native session cookie comes back after a relaunch, and one the page deletes in place stays deleted, even just before Quit",
    command: ['node', 'scripts/real-app-harness/scenario-native-browser-session-cookies.mjs'],
    skipOn: { linux: 'The native app runs browser pages in WKWebView, which only macOS has; the Linux tile says browser tiles are unavailable' },
  },
  {
    id: 'native-tile-windows',
    runnerId: 'NATIVE-TILE-WINDOWS',
    label: 'A document tile in the native app pops out into its own window, which hides when the tile comes back and shows again for the next pop-out',
    command: ['node', 'scripts/real-app-harness/scenario-native-tile-windows.mjs'],
  },
  {
    id: 'native-desktop-switching',
    runnerId: 'NATIVE-DESKTOP-SWITCHING',
    label: 'Desktop keys in the native app switch, move a tile following or staying, make a desktop on an empty digit and bounce; the overview switches, the app follows another client, and a document tile takes the keyboard',
    command: ['node', 'scripts/real-app-harness/scenario-native-desktop-switching.mjs'],
  },
  {
    id: 'native-row-overview',
    runnerId: 'NATIVE-ROW-OVERVIEW',
    label: "The native overview draws a row's terminals small, walks them, previews another desktop and comes back, draws a terminal never shown from its snapshot and one with none as a card, and lands, with no terminal resized",
    command: ['node', 'scripts/real-app-harness/scenario-native-row-overview.mjs'],
  },
  {
    id: 'native-shelf-peek',
    runnerId: 'NATIVE-SHELF-PEEK',
    label: 'Native app shelf peek: an entry shows a live terminal, a reply reaches it at its size, Enter opens the tile, an entry leaving the screen under a still pointer opens nothing, a stack peeks from its pill and its dots, and a stopped terminal keeps the reply',
    command: ['node', 'scripts/real-app-harness/scenario-native-shelf-peek.mjs'],
  },
  {
    id: 'native-close-pane',
    runnerId: 'NATIVE-CLOSE-PANE',
    label: 'Closing a native split keeps the remaining shell, the most recently used tile takes over, a desktop emptied by a close bounces back, and an agent ignoring SIGTERM leaves at once despite slow Git',
    command: ['node', 'scripts/real-app-harness/scenario-native-close-pane.mjs'],
  },
  {
    id: 'native-shelf-drags',
    runnerId: 'NATIVE-SHELF-DRAGS',
    label: 'Native app shelf drags: entries onto tiles, between entries and onto a sidebar desktop, a tile beside an entry, column dividers past the narrowest and after a window resize, and stack entries onto a tile edge',
    command: ['node', 'scripts/real-app-harness/scenario-native-shelf-drags.mjs'],
  },
  {
    id: 'native-shelf-moves',
    runnerId: 'NATIVE-SHELF-MOVES',
    label: 'Native app: a split at capacity keeps its anchor, close keeps focus in the slot, carry and send to the shelf, documents agents open wait off screen for the jump key, and entries and the sidebar go to a tile without reordering the row',
    command: ['node', 'scripts/real-app-harness/scenario-native-shelf-moves.mjs'],
  },
  {
    id: 'native-terminal-features',
    runnerId: 'NATIVE-TERMINAL-FEATURES',
    label: 'A shell in the native app scrolls, selects and copies, selects a command block, finds through its history and draws kitty images placed at a cell and by placeholders',
    command: ['node', 'scripts/real-app-harness/scenario-native-terminal-features.mjs'],
  },
  {
    id: 'native-terminal-annotations',
    runnerId: 'NATIVE-TERMINAL-ANNOTATIONS',
    label: 'An Alt-drag in the native app marks an agent message; a label, a comment and a note go to the agent with the send key',
    command: ['node', 'scripts/real-app-harness/scenario-native-terminal-annotations.mjs'],
  },
  {
    id: 'native-terminal-labels',
    runnerId: 'NATIVE-TERMINAL-LABELS',
    label: 'Holding Cmd+L (Ctrl+Shift+L on Linux) labels the ids in a native terminal, a label opens its card with the keyboard, letting go hides them, and no key reaches the shell',
    command: ['node', 'scripts/real-app-harness/scenario-native-terminal-labels.mjs'],
  },
  {
    id: 'native-notebook-live-cowrite',
    runnerId: 'NATIVE-NOTEBOOK-LIVE-COWRITE',
    label: 'An agent writes the note open in the fullscreen Notebook with its file tool while the user types: no changed-on-disk notice, both changes land in the file, and undo takes back only the typing',
    command: ['node', 'scripts/real-app-harness/scenario-native-notebook-live-cowrite.mjs'],
  },
  {
    id: 'native-notebook-review-marks',
    runnerId: 'NATIVE-NOTEBOOK-REVIEW-MARKS',
    label: "An agent's edits to the open Notebook note arrive marked and counted: the next-review key reaches each edit's card, R reviews one, holding Alt tints the authors' text, Revert puts back removed words, the outline's dots clear, and nothing repaints while idle",
    command: ['node', 'scripts/real-app-harness/scenario-native-notebook-review-marks.mjs'],
  },
  {
    id: 'native-notebook-link-nav',
    runnerId: 'NATIVE-NOTEBOOK-LINK-NAV',
    label: 'An editor tile follows links on a modifier press: to a sibling note, into a folder, to a heading, and up to a note whose image draws',
    command: ['node', 'scripts/real-app-harness/scenario-native-notebook-link-nav.mjs'],
  },
  {
    id: 'native-notebook-refine',
    runnerId: 'NATIVE-NOTEBOOK-REFINE',
    label: 'A selection refines through Mod+K into a working card while typing goes on; the next-review key gives the card the keyboard and its word changes show in the passage, Tab accepts it, Esc drops another, and a narrow editor tile puts the card under its passage',
    command: ['node', 'scripts/real-app-harness/scenario-native-notebook-refine.mjs'],
  },
  {
    id: 'native-notebook-new-note',
    runnerId: 'NATIVE-NOTEBOOK-NEW-NOTE',
    label: "New agent's Note kind writes a note in writing-inbox and opens it beside the active agent, bound to it; a comment on a typed sentence arrives in that agent's terminal",
    command: ['node', 'scripts/real-app-harness/scenario-native-notebook-new-note.mjs'],
  },
  {
    id: 'native-notebook-tile-close',
    runnerId: 'NATIVE-NOTEBOOK-TILE-CLOSE',
    label: 'The close key with an editor tile active closes the tile and keeps the shell beside it',
    command: ['node', 'scripts/real-app-harness/scenario-native-notebook-tile-close.mjs'],
  },
  {
    id: 'native-garden-seed-reopen',
    runnerId: 'NATIVE-GARDEN-SEED-REOPEN',
    label: 'A closed delegate resumes from its seed in the garden and reports to it again, then Handover gives the same seed to a new agent with the user’s note',
    command: ['node', 'scripts/real-app-harness/scenario-native-garden-seed-reopen.mjs'],
  },
  {
    id: 'native-self-update',
    runnerId: 'NATIVE-SELF-UPDATE',
    label: 'Native self-update: Settings and the palette each update a named instance, and its band follows the run to the relaunched app',
    command: ['node', 'scripts/real-app-harness/scenario-native-self-update.mjs'],
    freshWorldAfter: true,
    skipOn: { darwin: 'Patches the daemon binary in place, which breaks its code signature on macOS' },
  },
  {
    id: 'native-quick-capture',
    runnerId: 'NATIVE-QUICK-CAPTURE',
    label: 'Native Quick Capture: system-wide shortcut, keys without activating attn, paste and drop, delivery, Recent and a draft across a restart',
    command: ['node', 'scripts/real-app-harness/scenario-native-quick-capture.mjs'],
    skipOn: { linux: 'Quick Capture uses a macOS nonactivating panel' },
    timeoutMs: 600_000,
  },
  {
    id: 'native-agent-queue',
    runnerId: 'NATIVE-AGENT-QUEUE',
    label: 'The native queue lists turns oldest first, opens a row, hands over on settle and snooze, lands on home and takes a woken agent back',
    command: ['node', 'scripts/real-app-harness/scenario-native-agent-queue.mjs'],
  },
  {
    id: 'native-session-creation',
    runnerId: 'NATIVE-SESSION-CREATION',
    label: 'The native launcher, on an empty desktop and as the dialog both new-session keys open, starts terminals in typed folders',
    command: ['node', 'scripts/real-app-harness/scenario-native-session-creation.mjs'],
  },
  {
    id: 'native-launch-tile',
    runnerId: 'NATIVE-LAUNCH-TILE',
    label: 'A launching session draws a launch tile: a shell held on a stopped outpost lists its steps and the stall until its terminal replaces the tile, and a failed launch retries into its terminal',
    command: ['node', 'scripts/real-app-harness/scenario-native-launch-tile.mjs'],
  },
  {
    id: 'native-launcher-one-spawn',
    runnerId: 'NATIVE-LAUNCHER-ONE-SPAWN',
    label: 'The launcher names a new worktree of a repository and starts a terminal there with one spawn: it closes at Enter and the tile becomes the terminal',
    command: ['node', 'scripts/real-app-harness/scenario-native-launcher-one-spawn.mjs'],
  },
  {
    id: 'native-outposts-settings',
    runnerId: 'NATIVE-OUTPOSTS-SETTINGS',
    label: 'Native outposts: add and answer ssh, remote shell, split and agent, stalled, unreachable and connecting tiles, offline queue, Home and palette, Re-pair and Remove',
    command: ['node', 'scripts/real-app-harness/scenario-native-outposts-settings.mjs'],
  },
  {
    id: 'native-automation-surface',
    runnerId: 'NATIVE-AUTOMATION-SURFACE',
    label: 'The native automations drawer runs a definition at once, shows the run on its desktop, in the palette, the queue sidebar and the queue bar, says why a disabled run is refused, and keeps runs across a restart',
    command: ['node', 'scripts/real-app-harness/scenario-native-automation-surface.mjs'],
    timeoutMs: 240_000,
  },
];

export function resolveScenarios(selected, catalog = scenarioCatalog) {
  return selected.length ? selected.map((id) => resolveScenario(id, catalog)) : catalog;
}

export function scenariosAllowingRealAgents(catalog = scenarioCatalog) {
  return catalog.filter((scenario) => scenario.allowRealAgents !== undefined);
}

export function allowRealAgentsForRunner(runnerId, catalog = scenarioCatalog) {
  const entries = typeof runnerId === 'string' && runnerId
    ? catalog.filter((scenario) => scenario.runnerId === runnerId)
    : [];
  if (entries.length === 0) {
    throw new Error([
      `agent tripwire: runner ${JSON.stringify(runnerId)} has no scenarioCatalog.mjs entry, so nothing declares whether it may run a real agent.`,
      `declare it: add a catalog entry carrying runnerId ${JSON.stringify(runnerId)}, or pass allowRealAgents to createScenarioRunner —`,
      '  false to arm the tripwire, true for every binary, or an array naming the agent binaries the scenario needs.',
    ].join('\n'));
  }
  if (entries.some((scenario) => scenario.allowRealAgents === true)) {
    return true;
  }
  const named = entries.flatMap((scenario) => (Array.isArray(scenario.allowRealAgents) ? scenario.allowRealAgents : []));
  return named.length > 0 ? [...new Set(named)] : undefined;
}

export function resolveScenario(id, catalog = scenarioCatalog) {
  const scenario = catalog.find((entry) => entry.id === id);
  if (!scenario) {
    throw new Error(`Unknown scenario id: ${id}`);
  }
  return scenario;
}
