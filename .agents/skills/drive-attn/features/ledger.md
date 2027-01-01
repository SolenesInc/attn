# Ledger

The ledger lists every session, live and closed, like a chat history. It lets you find a session, go to a live session, resume a closed session as itself with its conversation, and decide which conversations attn keeps a copy of.

- **People:**
  - `sessions.open` and "Open the sessions list" in the palette open Sessions, and "Open worktrees" in the palette opens Worktrees ([worktrees.md](worktrees.md)). The title bar's ledger button opens whichever list the ledger showed last, which can also be Conversations. "Ledger" on a closed agent's id card opens Sessions with that agent alone ([terminals.md](terminals.md)).
  - While `conversation_search_enabled` is on, typing at least 2 characters in the Sessions tab's filter field also searches saved messages under "Said in conversations" and shows the selected conversation beside the list, with its state, agent, folder and branch, and its machine when that is another one, on one line (`ledger.inspector.kicker`). Picking a conversation or `palette.row.said-all` under "Said in conversations" in the palette's agent list also opens Sessions with that search ([palette.md](palette.md)). Use ↑ and ↓ to move, Enter for the next match (and then the next conversation), Shift+Enter for the previous match, Cmd+Enter (Ctrl+Enter on Linux) to go to a live agent or resume a closed one, and the row's ··· menu (or `.`) for "Forget…".
  - "Rename this session…" in the palette, "Rename session" in the sidebar row's menu, and "Rename session <name>" on the tile's header rename a session.
  - A closed agent also resumes from its id card ([terminals.md](terminals.md)), and from a pinned chain card or its seed's page ([delegation.md](delegation.md)).
  - `fork-offer`: after Claude Code's `/branch` or shared Codex's `/fork`, a notice on the tile offers to open the original conversation beside the fork or dismiss the offer. The palette offers those same two choices.
  - When the attention supervisor closes an agent on its own, a notice offers "Resume" for ten seconds, and Notifications keeps that offer.
- **Agents:** agents run `attn session` and `attn conversation`, and they can also run `attn list`, which prints JSON. The launch instructions ask an agent to rename its session when its work drifts from its first name.
- **Triggers:** when a harness moves a terminal to another conversation, such as with `/clear` or `/resume`, attn shows that conversation's session in the tile. Every hour, attn runs a pass that copies conversations worth keeping and deletes copies whose time has passed.

## Differs

- **Moving a terminal to another conversation:** `/clear`, `/resume`, and `/branch` move a terminal in Claude Code, and `/new`, `/resume`, `/fork`, and `/agents` move one in shared Codex. When a terminal moves on, Claude Code's old session closes, while shared Codex's old session stays live and is marked hidden ([shared-codex.md](shared-codex.md)).
- **When a fork offer ends:** a fork offer ends when you open the original, dismiss the notice, close the fork, or restart the daemon. While the original already has a tile, the offer waits instead of showing.
- **Resuming in the app:** resuming a closed session with Reopen brings it back under its own id, in its own profile, on its last desktop or else the current desktop. A session from a deleted profile stays closed.
- **When a session's folder is gone:** if a session's worktree was deleted, resuming recreates the worktree from its branch. When the branch exists only on a remote, or when the branch no longer holds the subfolder where the session ran, the ledger asks first by offering another action. If the branch is gone everywhere, nothing brings the session back.
- **When a conversation is gone:** if the harness has deleted its own copy of the conversation, resuming uses attn's copy instead. When neither copy exists, the session stays closed.
- **What attn copies:** attn copies Claude Code conversations that ran on the home. It copies a conversation that you keep, that a crew letter points at, or that a delegate's open seed continues from. Once the last of those reasons ends, the copy stays for 14 days. A copy that you keep stays until you change your mind.
- **When attn copies:** for a live session, attn copies the conversation only after the conversation has been quiet for a day. For a closed session, attn copies the conversation on the next pass, and keeping a conversation starts a pass at once.
- **Forget:** forgetting deletes attn's copy and the messages that conversation search saved, and never the harness's own files. In the app, the Conversations tab offers "Forget…" only for a kept copy with no open seed, and a row under "Said in conversations" always offers it in its ··· menu. An open seed keeps the copy: the question in Sessions says so, and the status line then says that only the messages went. Crew letters keep the copy in the shell until you pass `--unlink-crew-letters`, and the app asks first by naming the letters and unlinks them on confirm. The letters themselves stay. The saved messages go in every case, and `attn conversation forget` also takes a session that has saved messages and no copy.
- **Conversation search:** message search works in the palette's agent list ([palette.md](palette.md)), in Sessions, and in `attn session search` only while `conversation_search_enabled` is on. While it is off, the palette and Sessions filter names only, and `attn session search` refuses. The instructions of an agent name the command only while the setting is on. attn saves only what is said from then on, and what open sessions said before. A chat, a terminal, and a session on an outpost are all saved at the home. In the app, message search starts after at least 2 characters of search words and a 120 ms pause, and shows "Searching…" while dimming older rows after 150 ms. A found row (`ledger.row.said.<session>`, `palette.row.said:<session>`) shows its title and age, then who spoke and the block of the best message with the most search words (`<row>.excerpt`), drawn as prose, heading, list item, code or table row and never as Markdown source. A table keeps every column in the palette and two in Sessions. Sessions loads 60 conversations per page and searches everything saved in the current profile that passes Live, Closed, or All, `repo:`, `dir:`, and dates, while the sessions found by name come only from the loaded rows. `profile:` with another profile filters names only and notes under "Said in conversations" that message search covers only this profile. Reading a found conversation never starts or resumes its session.
- **Who closed a session:** for a closed session, the app shows "you", "itself", or the name of the session that closed it. `attn session` prints `user`, `itself`, the id of the session that closed it, or `attn` when a terminal moved on.
- **Shells:** because a shell has no conversation, it leaves the ledger when it closes. `attn session show` can still read a closed shell by its id.
- **Names:** a crew member's session shows the crew member's name. A session name holds at most 48 characters, and once a person or an agent has named a session, attn never names it again.
- **The session tree:** `attn session list --tree` shows live sessions, closed agents whose seed is waiting, and any closed agents above either kind, with each session placed below the session that dispatched it.
- **Questions about a session:** `attn session instructions` asks a model a question about a Codex session's conversation. Despite its name, this command never prints the instructions that attn gave the session.
- **Outposts:** the row for a session on an outpost names the outpost and offers neither "Show worktree" nor "Keep conversation". Resuming brings the session back on that outpost, and attn refuses to resume it while the outpost cannot be reached ([outposts.md](outposts.md)).
- **Profiles:** each profile has its own ledger. Inside attn, `attn session list` reads the calling session's profile. Outside attn, `attn session list` reads the profile used last, while the tree view covers every profile.
- **Restart:** closed rows, session names, and conversation copies survive every restart. After a machine restarts, agents come back on their own, and shells wait to be started again.
- **Accessibility:** the ledger list keeps keyboard focus and names the highlighted row as its active descendant.

## Traps

- A message is found a moment after it was said, because a listener saves it. Repeat the search until it shows.
- The ledger opens with the scope, days, profile, and repository filters it was left with, so a session can look missing. Press the scope you need first, or set `sessions.filters`.
- Working but wrong: the ledger's row and `attn session reopen` say Reopen for resuming a session.
- While `conversation_search_enabled` is on, one session can appear as two rows in Sessions: one under "Sessions" (found by name, where Enter opens or resumes it) and one under "Said in conversations" (found by message, where Enter steps through matches and Cmd+Enter or Ctrl+Enter opens or resumes it).
- In the Conversations tab, when the app asks whether to forget a conversation copy, pressing Enter cancels and pressing `2` forgets the copy.
- "Show worktree" finds only worktrees that attn tracks. For a worktree made by hand, it opens Worktrees with another row highlighted or with no rows at all.
- In the ledger query, `repo:<name>` finds nothing and is marked when two repositories in the ledger share that name, as folders from earlier runs often do. Give the whole path instead.
- `attn session list` prints short ids and pads its columns, and `attn session show` pads its labels. Match a label and its value with any number of spaces between them.
- `attn conversation list` shows only conversations that attn keeps or plans to keep, so an ordinary closed session does not appear there.
- Running `attn conversation keep` on a live session copies nothing until the conversation has been quiet for a day. Close the session first, or start the daemon with `ATTN_CONVERSATION_KEEP_QUIET=0s`.
- The mock agent needs `"resumable": true` in its fixture to keep a conversation where a real harness would. Without `"resumable": true`, a closed session cannot be resumed.
- `attn session rename` acts on the calling session, so a shell outside attn must name a session with `--session`.
- After `/clear` in the mock agent, wait until the tile shows the new session before you read the old session's row.
- `attn session list --since` and `--until` leave out a live session that nobody has seen yet, such as a session that `/clear` has just started.

## By hand

- **Resume after the attention supervisor closes an agent:** this check needs the attention supervisor's real judgment of a finished delegate ([queue-flow.md](queue-flow.md)). The notice "attn closed <name>" offers "Resume" for ten seconds, and the same offer waits under the bell.
- **A fork of a real Claude Code conversation:** the mock agent has no `/branch`. In a real Claude Code agent, send a prompt, run `/branch`, and open the original from the notice. The original session comes back as itself beside the fork.
- **An answer from `attn session instructions`:** this check needs a real Codex conversation and a real model. Ask a question that the conversation answers. The output holds the answer and exact excerpts.
- **Older pages in the app:** the ledger loads 50 rows at a time. When you have more than 50 closed sessions, press "older" in the bottom line until no older rows remain.
- **A session on an outpost:** see `ledger-resume` in [outposts.md](outposts.md).
