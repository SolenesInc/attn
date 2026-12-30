# Pull requests

attn lets you act on GitHub pull requests from Home and lets agents track and watch the pull requests they open. Home and agents track pull requests apart from each other. Home lists your own pull requests and the pull requests others asked you to review, straight from GitHub, so you can approve, merge, mute, or start an agent on one. Each agent also records the pull request it opened, so its tile and sidebar row show how that pull request is doing, and a watch sends the agent a message when there is something to act on.

- **People:**
  - The Pull Requests card on Home (`home.prs`) holds Home's list of pull requests. Resting the pointer on a row shows its buttons: new worktree session, the choice of its harness, approve, merge, mute, and mute author. While `modules_enabled` is on, the Home desktop has a tile with the same list and its own keys ([modules.md](modules.md)).
  - `session.refreshPRs` and the card's refresh button ask GitHub for Home's list right away.
  - **Settings → Attention queue** lists muted repositories and authors. **Settings → Files and locations** holds the Projects folder. **Settings → Agents and models** sets whether the user's own comments ring a watching agent.
  - An agent's tile header (`tile.<pane>.details`) and its sidebar row (`sidebar.session.<id>.pr`) name the pull request the agent recorded. `session.details` and the palette's "Show pull requests" open the pull request details with keyboard focus inside them. On macOS, the bottom of those details names a key that opens the selected pull request in the browser tile ([browser.md](browser.md)) and closes the details.
- **Agents:**
  - `attn pr` records, lists, watches, and forgets pull requests. An agent's script has the same functions as `attn pr`, except `wait-ready`.
  - `attn pr wait-ready` waits in the foreground using the caller's own `gh`, without the daemon.
  - News about a watched pull request arrives in the inbox as a message that starts with "Pull request monitor:" ([inbox.md](inbox.md)).
- **Triggers:**
  - Claude Code and Codex record a pull request when `gh pr create` prints its address.
  - The daemon polls GitHub for Home's list of pull requests every 90 seconds.
  - The daemon polls GitHub for each recorded pull request every 30 seconds while someone watches the pull request or after a recent change. After that, the daemon slows to every 2 minutes, then every 10 minutes, and stops polling once the pull request is merged or closed. The daemon polls a closed session's pull request only while someone watches it or a seed's harvest waits for it.

## Differs

- **What a refresh reads:** a refresh that the user asks for reads Home's pull request list, comment counts, and merge queue. Checks and new commits come from a second read. attn makes that read with every 90-second poll for 3 minutes after the user opens, approves, or unmutes a pull request, and then less often, down to every 10 minutes.
- **Updated:** a row on Home gets the Updated mark when its pull request has a new commit or more comments since the user's last visit. The user's own pull requests, and pull requests the user approved, also get the Updated mark when checks finish.
- **The count:** the Pull Requests card's count leaves out approved pull requests until those pull requests change again.
- **Several pull requests:** an agent's tile names only one of the agent's recorded pull requests. The tile picks an open pull request over a merged one, picks the newest first within that order, and names none when all of the agent's pull requests were closed without being merged.
- **Watches:** a watch started by the chief or a crew member belongs to that member's mailbox and outlives the session. A watch for a seed reports to whoever tends the seed at the time. A watch ends on its own when GitHub cannot find the pull request for 10 minutes.
- **`wait-ready`:** because `attn pr wait-ready` keeps its place in the data folder, a later run reports only what is new. The command also reports the user's own comments, regardless of the own-comments setting.
- **New worktree session:** attn searches across all of the user's machines and finds the matching clone by its remotes rather than its folder name. When a checkout is already on the pull request's branch, the session starts in that checkout and attn makes no worktree.
- **Durability:** recorded pull requests, watches, and mutes survive any restart.
- **Hosts:** a GitHub host keeps its rows on Home if the host fails or refuses its token. A host loses its rows only when `gh` no longer lists that host while `gh` still lists other hosts.
- **Outposts:** an agent on an outpost runs `attn pr` through the outpost's daemon, and the agent's pull requests reach home with the rest of its state.
- **Profiles:** all profiles share Home's pull request list, mutes, and visits. Each recorded pull request belongs to its session's profile, and a session in another profile gets "unknown session" when asking about that session. The setting for the user's own comments also belongs to one profile.
- **Harnesses:** plugin harnesses cannot report a pull request on their own, so their launch text asks the agent to record it.
- **Keyboard:** `session.refreshPRs` does nothing while a terminal has keyboard focus. In a browser page or an artifact, `session.refreshPRs` reloads that page or artifact instead.
- **Idle cost:** two sessions that track the same pull request share one GitHub request. When a GitHub host rate-limits attn, attn's own polls skip that host until the limit resets, while a refresh that the user asks for still asks it.

## Traps

- attn allows itself a burst of 60 requests to a host, and one request per second after that. Each Home refresh costs four requests, so after about 15 refreshes in a row, each refresh takes four seconds. Pressing refresh while another refresh runs is ignored. Wait until the button is named "Refresh PRs" again before reading the list.
- Refreshing Home with `session.refreshPRs` does not ask GitHub about the pull requests that agents recorded. When the refresh finds a change to one of them, that pull request goes back to its 30-second pace.
- A named instance polls GitHub only with the mock GitHub or with `ATTN_GITHUB_POLLING=on`. **Settings → GitHub hosts** says when polling is off.
- The Approve and Merge buttons read "Approved" and "Merged" for 1.5 seconds only. Check the mock GitHub's request log to prove what reached GitHub.
- The mock GitHub keeps a merged pull request open. Its row disappears for the current run of the app, then comes back after a relaunch.
- The mock GitHub does not answer the readiness question that a watch asks, so every watch against the mock GitHub reads `delayed`.
- attn records a pull request even on a host it does not know, and never refreshes that pull request.
- An agent running on the mock harness fires no tool-use hook to record a pull request. Call `attn _hook-tool-use` with the tool call instead, as a real harness would.
- A row below the visible part of the Pull Requests card cannot be pressed until it scrolls into view. Give the mock GitHub only a few pull requests.
- Muting a repository also hides the user's own pull requests in that repository.
- A pull request muted by itself has no way to be unmuted, because Settings lists only muted repositories and authors.
- **Known fault:** the merge dialog says that attn deletes the branch, but attn only merges the pull request and leaves the branch behind.
- **Known fault:** a pull request on which the user asked for changes reads "Approved" and leaves the card's count, because attn treats any review by the user as an approval. A pull request that the user approves on GitHub's own page after attn already listed it stays without that mark.

## By hand

- **What a watch reports:** this check needs a real GitHub, or a mock that answers the readiness question. The agent's inbox gets one message each for ready, a failed check, new feedback, and a merge. With `pull_requests.own_comments` set to `ring`, the agent's inbox gets a message for a comment by the user's own account too.
- **A delayed watch:** watch a pull request on the mock GitHub for 10 minutes without restarting the daemon. The agent's inbox receives "monitoring is delayed".
- **The rate limit of GitHub** on Home is in [home.md](home.md).
