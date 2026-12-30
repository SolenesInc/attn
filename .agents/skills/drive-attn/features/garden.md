# Garden

The garden tracks the work of one profile so that you and your agents can hand work off, follow it, and find it again. Each unit of work is a seed with a title, a markdown body, a log of everything that happened to the seed, and the checks the seed must prove. A plot is a seed with child seeds below it, and an agent that claims a seed is its tender. You read the garden, move seeds, and judge checks in the app, while agents do the same with `attn seed`.

- **People:**
  - `board.open`, the garden button in the title bar, and the palette command "Open the garden" open the garden. Once the garden is open, `board.open` switches between the drawer beside your work and fullscreen. Fullscreen shows either the list or the board.
  - **A seed's page** opens from a row of the list. On the board, pressing a plot's card opens the plot, and pressing any other card opens the menu that moves the seed. On that page, you change the seed's state, judge its checks, set its authorization, open its files, and end its wait. "Resume" and "Handover" on that page belong to [delegation.md](delegation.md), "Send to Chief" belongs to [crew.md](crew.md), and "Annotate" belongs to [annotations.md](annotations.md).
  - **A seed tile** shows a seed's page beside an agent. You open a seed tile from "Open as tile" on the seed's page, from the seed chip in an agent's tile header, from "Open … stake" in the palette, or from a seed's id or slug in a terminal or a document. An agent can also open a seed tile with `attn open`.
  - **Beds** group the seeds of a project. You create, edit, and remove beds in the garden, and a seed planted in a bed's repository outside a plot goes into that bed automatically. A child seed is in its plot's bed.
  - "Wait until…" in an agent's snooze menu ([queue-flow.md](queue-flow.md)) asks that agent to set a wait on its seed.
  - **Settings → Agents and models → Waiting seeds** controls whether attn resumes a closed agent when its seed's wait ends.
  - The Garden tab in the phone app shows the profile's seeds ([phones.md](phones.md)).
  - In their own shell, people run the same `attn seed` commands as agents, except for commands that need a session.
- **Agents:** agents run `attn seed` or call the `seed_` tools ([agent-tools.md](agent-tools.md)). `attn seed prime` prints the rules that every agent also gets when its session starts, and `attn seed guide` prints how to write a seed.
- **Triggers:**
  - attn puts an update in the inbox of a seed's tender and of its watchers when somebody else moves the seed, reports or judges a check with a ring, leaves a note with a ring, or closes the seed that blocked it ([inbox.md](inbox.md)).
  - When a seed is armed to harvest on merge, attn harvests it at the first pull-request refresh after its pull request merges.
  - attn wakes the tender of a waiting seed at the wait's deadline, which attn checks once a minute, or earlier when mail about the seed arrives, when a seed that the wait names closes, or when a pull request that the wait names has news. attn watches that pull request for the seed itself, so the watch that the tender had on it moves to the seed and outlives the closed session.

## Differs

- **Who may move a claimed seed:** the tender, the sessions above the tender in the delegation chain, and the profile's chief move a claimed seed freely. Any other session needs `--force`, and so do you in your own shell. In the app you need no force. Instead, the seed's page shows who the move takes the seed from.
- **Who receives updates:** the tender of a plot receives updates about everything below the plot without watching it. An agent never receives updates about its own change. A shell never receives updates, and a note without `--ring` reaches nobody.
- **A crew member as tender:** `attn seed tend --for` assigns a seed to a crew member ([crew.md](crew.md)). News about the seed starts a session for that member even when Waiting seeds is off.
- **The lenses:** Now shows seeds waiting for your approval, seeds waiting on you, and claimed seeds, including a seed whose claim holds while its tender has no session, such as a crew member between sessions. Triage shows parked seeds and growing seeds that nobody claims any more. Once the profile has a bed, Triage also shows seeds in no bed, except the seeds of automations. All shows every open seed. The drawer has only Now and All.
- **Seeds of automations:** the row "All" in the beds leaves out every seed that an automation planted, in all three lenses. Those seeds are only under the row "Automations" ("Auto" in the drawer), or in a search for `bed:automations`.
- **Window width:** the bed rail and the two columns (list and reader) need a fullscreen garden at least 1160 points wide. Both a narrower fullscreen garden and the drawer show the beds as chips and show one level of a plot at a time.
- **The seed chip:** when an agent tends one seed, the seed chip shows that seed. When an agent tends several seeds, the chip shows either the plot that holds all of them or "tending" and their count, and pressing the chip opens a list. When an agent tends no seeds, the chip shows the seed that the agent was delegated, or disappears if the agent has none.
- **Seed body:** normally, a seed's body is a plan that you only read on the seed's page. While `attn_docs_enabled` is on, the page has a block editor instead. A body that was saved once in that editor keeps the editor even when `attn_docs_enabled` goes off.
- **Vim keys:** when `vim_mode_enabled` is on, you can use keys to scroll and step through headings in a seed tile and in the open seed, and move through the seed list with `j` and `k` ([markdown.md](markdown.md)). `terminal.find` finds words in a seed tile and in the seed that is open in the garden, even when `vim_mode_enabled` is off. In a garden with two columns, `terminal.find` goes to the search field instead unless the open seed has keyboard focus.
- **Restart:** seeds, their logs, their files, and unread updates survive a restart. The app also keeps whether the garden was in the drawer or fullscreen and the choice between the list and the board.
- **Outposts:** an agent on an outpost works in the home's garden. A bed's repository can be either a path on one machine or a bare repository name that matches on every machine.
- **Profiles:** a seed never leaves the profile where it was planted, and a command that names a seed in another profile finds nothing. `garden.tender_resume` is set per profile.
- **Resume limit:** attn resumes the tender of one seed at most 48 times in 24 hours, and then stops and sends a notification. No normal seed reaches the limit.
- **Idle cost:** the app holds every open seed of the profile. The app asks the daemon for closed seeds only when you look at them, and asks for word searches only when you search.

## Traps

- An agent cannot close itself into a wait unless attn can resume it, all of its other claimed seeds are waiting or finished, and Waiting seeds is on. A mock agent also needs `"resumable": true` in its fixture. Otherwise, use `--stay` to keep the session open.
- A wait does not end when its deadline arrives or its event occurs. The wait ends only when the tender reads what woke it, so the seed and "Wake now" still show the wait until then.
- When Waiting seeds is turned off while a closed agent is waiting on a seed, the seed reads "wake at risk". Turning Waiting seeds on again does not make up for a missed resume, but `attn seed wait --wake-now` does.
- "rang" names who receives an update, not who has read it.
- Text typed into a terminal by `wsctl input` holds the inbox line back for 30 seconds.
- `attn open` leaves keyboard focus where it was, in the agent's terminal. Press the title in the seed tile before pressing `terminal.close`, or `terminal.close` closes the agent instead.
- Pressing Escape in the garden closes the garden from any depth, whereas pressing Escape in a seed tile climbs one level up the plot. Pressing `board.open` next returns to the seed that was open, with the same search, bed, and lens.
- The list and the board each remember their own place in the plots.
- The board has no button to return to the drawer, so switch to the list first or press `board.open`.
- A seed that you just harvested or withered leaves the list, and the board folds it away under Closed. Search for `is:closed` or `is:any` to find it.
- `garden.check.<id>.uncheck` exists only on a rejected check. To take back a confirmed check, press its box again.
- While attn saves a check verdict, the check's other buttons are disabled and the check's box keeps keyboard focus. Wait for `garden.check.<id>.field` before you type a reason, because pressing Space or Return while focus is on the box judges the check.
- The number of a new check is one above the highest number ever used, so removing a check does not free its number.
- Seed slugs leave out short words, so "In the repo" becomes `repo`. Read ids and slugs from what `attn seed plant` prints.
- A seed update names a bookmark, and running `attn seed show --since` with that bookmark reads only what is new. Reading part of a seed with `--section` leaves the update unread.
- attn learns of a pull-request merge at its next pull-request refresh, which starts every 30 seconds and takes longer on a loaded machine. `wsctl refresh-prs` does not speed up that refresh.

## By hand

- **Dragging a card on the board:** `bridge drag` presses, moves, and releases in one step, while the drop zones appear only while you hold a card. In the macOS VM ([macos-vm.md](../../../../docs/internal/macos-vm.md)) or on a screen, drag a card to another column. The drop zone under the pointer names the move, dropping the card asks for the reason, and `attn seed notes` shows the move by the user.
- **A file that attn does not draw:** this check needs the VM because opening the file starts another app. Attach a PDF to a seed and press "Open in default app" on the seed's page. The PDF opens in the default macOS app.
- **A bed on an outpost** ([outposts.md](outposts.md)): give a bed the path of a checkout on an outpost, written as `<machine>:<path>`. A seed that an agent plants in that checkout goes into the bed, while a seed planted at the same path on the home does not.
- **A tender that attn cannot resume:** set a wait on a resumable agent, let the session close, and make the session's folder unreadable to attn, for example by removing its worktree. When the wait ends, a notification says that the resume is blocked. Pressing "Open seed" on that notification opens the seed, which has no "Wake now".
