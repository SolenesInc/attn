# Shared Codex

Shared Codex runs all Codex terminals of one profile on one machine through one Codex app-server, which attn starts, updates, and restarts. Because the terminals share that app-server, a conversation can outlive the tile that showed it. When a tile moves to another conversation, the session that the tile leaves stays open as a hidden session: its turn keeps running, and the session still receives messages and can still wait for an approval. When a newer Codex version is out, attn offers to install that version and moves the app-server to it once no turn is running. The [user's guide](../../../../docs/guide/reference/using-shared-codex.md) describes the whole feature.

- **People:**
  - **The band above the desktop** shows one stage at a time: an update offer, an install, a waiting restart, a restart in progress, a failed restart, or tiles that still run an older Codex. Its buttons are Install, Restart now, Retry, and Reload tiles, and each session that a restart waits for is a link to that session. A session that is still starting also has a Relaunch button.
  - **The palette** has a command for each of those buttons, shown only while that button applies: "Install Codex update", "Restart shared Codex now", "Retry shared Codex restart", and "Reload old Codex tiles". With an outpost, the palette instead offers "Install Codex update on home", the same command for each outpost, and "Install Codex update on all machines", even when no update is out.
  - **In a Codex tile**, `/new`, `/fork`, `/resume`, and `/agents` move the tile to another conversation, and `/side` opens a side conversation.
  - **The bell** keeps the offer of a new version, with its Install button, after you dismiss the band.
  - **The ledger and the attention queue** show hidden sessions. The ledger marks hidden sessions as `hidden`. In the attention queue, hidden sessions have no desktop, and pressing a hidden session opens it in a tile. **Settings → Attention queue** has "Show hidden sessions in the queue", which is on by default.
  - **Their own shell:** people run `attn codex status`, `update`, and `restart`.
- **Agents:** agents can run the same three commands. When attn opens a conversation itself, the agent receives `attn opened this conversation.`
- **Triggers:**
  - The first Codex terminal in a profile starts the app-server. The app-server stops once no open Codex session, including hidden sessions, needs it.
  - attn asks `codex doctor` for the latest version once a day. attn reads the installed version when a Codex terminal opens, when the app-server starts, once a day, when an update that attn ran finishes, and when the executable changes in Settings.
  - attn restarts the app-server on its own when the installed Codex version differs from the running version, or when the configuration that attn passes to the app-server has changed. attn waits until no turn is running and no Codex terminal is starting.
  - When Codex asks whether to trust a folder, attn answers if Codex's config saves the folder or its repository as trusted, or if the config says nothing and attn knows that the user trusts the folder. Otherwise, the session waits for the user.

## Differs

- **Restart of the app or the daemon:** because the app-server runs in a terminal of its own, both the app-server and its turns keep running through an app restart or a daemon restart. The Codex tiles reconnect afterward.
- **Restart now** immediately stops a turn that waits for an approval or an answer, and gives a running turn 60 seconds to finish before stopping that turn. The dialog first names what each session loses. `attn codex restart --now` does the same without a dialog.
- **A Codex that does not start:** attn starts the new Codex beside the running Codex first. If the new version fails to start, the running version keeps going and nothing is interrupted.
- **An app-server that crashes** stops its turns, and hidden sessions go idle. The next connection starts the app-server again.
- **Old tiles:** a tile keeps the Codex version that it started with, even after the app-server has moved to another version, until the tile is reloaded. An old tile denies an approval of a kind that it does not know.
- **Dismissals:** the app remembers a dismissed offer for that version only, and remembers dismissed old tiles for that version and those sessions.
- **Names:** `/rename` in Codex names the session in attn only while nobody has named the session. A name that a person gave stays. Renaming a session in attn also renames it in Codex.
- **Approvals:** a session keeps the approval mode that it was launched with, including when another tile shows that session later. Changing Auto-approve affects only new sessions.
- **Closing:** closing the last tile of a session closes the session and archives its conversation in Codex. Resuming the session takes the conversation out of the archive.
- **Profiles:** each profile has its own app-server. Inside a session, `attn codex` acts on that session's profile. Outside a session, `attn codex` needs `--profile` when more than one profile exists.
- **Outposts:** each machine has its own Codex and its own app-server. When an outpost is present, Install opens the palette, which offers home, each outpost, and all machines. Because the band follows home only, check an outpost's restart with `attn codex status --all`.
- **Harnesses:** Codex is the only harness whose sessions can be hidden. In Claude Code, a second tile on a conversation starts a second session ([harnesses.md](harnesses.md)).

## Traps

- **Switch back by id:** in the stand-in, `/resume` and `/agents` take a conversation id, which neither `attn session show` nor `attn conversation list` prints. Read the id from the tile's screen, where it appears as `Conversation mock-<id>`, before you leave the conversation. Without an id, the stand-in treats either command as an ordinary prompt.
- Send a prompt before you type `/new` in a new tile, because a tile that leaves a conversation without a prompt leaves no hidden session behind.
- After the app-server or the daemon restarts, the stand-in's tile does not reconnect and keeps its old screen. Reload the tile, or open the session from the attention queue, to see the conversation again.
- The stand-in named by the environment cannot update itself. For a stand-in with versions, point the setting `codex_terminal_executable` at a script, as the checks do. That setting overrides `ATTN_CODEX_EXECUTABLE`, and changing the setting makes attn read both the installed and latest versions again, so the daemon can keep running.
- A new version installed or written outside attn does not appear until attn's next read. `attn codex restart` reads the installed version at once.
- `attn codex restart` restarts the app-server even when the app-server already runs the installed Codex version. Because the version stays the same in that case, install another version when you want to see that the restart happened.
- After the last tile leaves a conversation, the app-server holds that conversation for about a minute. Until then, a Codex outside attn cannot resume that conversation and reports `already has an active writer`.
- Before a new conversation shows, attn has the app-server write that conversation to disk, and gives the app-server 60 seconds to do so. When the write fails or takes longer, a Codex that is starting exits with `thread/start failed during TUI bootstrap`, and a Codex that is already running stays on its previous conversation. `attn debug daemon-log --grep 'shared Codex materialize'` shows how long each write took and how it ended.
- The stand-in's app-server needs `app/node_modules`. In a fresh worktree, run `pnpm --dir app install` first, or every Codex launch fails with `exited before answering`.

## By hand

The stand-in does not model the first four checks below, so they need a Codex that the user has signed in to. Ask before you use one.

- **Reconnecting:** run `attn codex restart` while a Codex tile is idle. The tile shows its conversation again on its own, and text that you typed and did not send is still there.
- **A side conversation:** type `/side` in a Codex tile and have the side agent run `attn agent list`. The command acts as the tile's session, and the side conversation's turn does not change the state of that session.
- **Folder trust:** start Codex in a folder that attn does not know. The session waits, and `attn state explain` names `folder_trust_question`. In a folder that you trust, Codex starts without the question.
- **A tile that is stuck on `working`:** when a Codex tile still shows a running turn after the app-server has ended that turn, attn corrects the state about 5 seconds later. `attn state explain` then shows `app_server idle` after `program_status working`. Nothing triggers this state on purpose.
- **Updates on several machines:** pair an outpost and give each machine a script like the one in the checks. Install on the outpost from the palette, and check that only the outpost's version changes in `attn codex status --all`. Make one machine's script fail and run `attn codex update --all`: the command reports both machines, names the failure, and exits 1.
