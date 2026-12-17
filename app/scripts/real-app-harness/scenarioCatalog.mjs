export const scenarioCatalog = [
  {
    id: 'native-acp-chat',
    runnerId: 'NATIVE-ACP-CHAT',
    label: 'A chat started from the launcher\'s Chat entry opens on Claude Code over ACP, the new chat default, and leaves the launcher\'s last harness alone; it is talked to from its tile, all by keyboard: the model chord opens on the model the agent\'s "Default (recommended)" runs, with no row named Default, and picks the model and effort before the first turn, which runs on them; a model of another chat harness switches the chat to it behind a dim row, and back; words sent while it works steer it, Escape stops the run, and the continue chord runs it again',
    command: ['node', 'scripts/real-app-harness/scenario-native-acp-chat.mjs'],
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
    id: 'native-browser',
    runnerId: 'NATIVE-BROWSER',
    label: 'An agent drives a browser tile in the native app: open, wait, type, click, a dialog, history, captures, cookies, and the close key',
    command: ['node', 'scripts/real-app-harness/scenario-native-browser.mjs'],
    skipOn: { linux: 'The native app runs browser pages in WKWebView, which only macOS has; the Linux tile says browser tiles are unavailable' },
  },
  {
    id: 'native-browser-chromium',
    runnerId: 'NATIVE-BROWSER-CHROMIUM',
    label: 'The native-browser journey with browser tiles on the Chromium engine the app bundle carries',
    command: ['node', 'scripts/real-app-harness/scenario-native-browser.mjs', '--chromium'],
    skipOn: { linux: 'The Chromium engine for browser tiles is macOS-only' },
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
    id: 'native-row-overview',
    runnerId: 'NATIVE-ROW-OVERVIEW',
    label: "The native overview draws a row's terminals small, walks them, previews another desktop and comes back, draws a terminal never shown from its snapshot and one with none as a card, and lands, with no terminal resized",
    command: ['node', 'scripts/real-app-harness/scenario-native-row-overview.mjs'],
  },
  {
    id: 'native-notebook-review-marks',
    runnerId: 'NATIVE-NOTEBOOK-REVIEW-MARKS',
    label: "An agent's edits to the open Notebook note arrive marked and counted: the next-review key reaches each edit's card, R reviews one, holding Alt tints the authors' text, Revert puts back removed words, the outline's dots clear, and nothing repaints while idle",
    command: ['node', 'scripts/real-app-harness/scenario-native-notebook-review-marks.mjs'],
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
