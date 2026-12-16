# Worktrees

The git worktrees agents work in. attn creates them for delegations, then
keeps or sweeps them when the work is done. Once attn creates a worktree in a
repository, attn tracks every worktree of that repository. A background sweep
reclaims a worktree whose work has landed and that nothing holds. The list shows
why the sweep keeps each of the others. People and agents can pin a worktree so the
sweep never takes it, delete a worktree now, and read what the sweep removed.

## Sub-features

- `worktree-create`: a delegation, the launcher's Where list or opening a pull request makes a worktree, and attn tracks that repository from then on.
- `worktree-list`: every worktree of every tracked repository, with its branch, state and why the sweep keeps it.
- `worktree-keep`: pin a worktree so the sweep never reclaims it, and unpin it.
- `worktree-sweep`: the background pass that reclaims merged, clean, idle worktrees nothing holds, on by default.
- `worktree-refresh`: run a pass now instead of on the hourly tick.
- `worktree-delete`: remove a worktree now, from the Worktrees list, the shell or the launcher's Where list. Attn saves the checkout first and keeps the branch; a dirty worktree is refused with nothing to override, and its sessions close with a clean one.
- `worktree-log`: what the sweep or a person removed, and why, and the repositories the sweep stopped tracking because their folder is gone. attn also adds a note about each removal to the seeds that worked there.
- `worktree-preview`: what an idle or low-space cleanup would remove now, how much space each removal frees, and what keeps every other worktree, without changing anything. Nothing removes on its verdict yet.
- `worktree-names`: the generated branch name the launcher offers for a new worktree until you type another.

## How to get to it

### People

- Palette (`native/crates/attn-app/src/palette/commands.rs`): `worktrees` ("Open worktrees") opens the Worktrees list.
- ⌘⇧L (`sessions.open`, `native/crates/attn-app/src/keymap.rs`) opens the ledger surface on Sessions, and `]` switches to Worktrees (`native/crates/attn-app/src/ledger/worktrees/`). A worktree session's row there has "Show worktree" (`native/crates/attn-app/src/ledger/mod.rs`), unless the session ran on an outpost. The surface itself is [ledger.md](ledger.md)'s.
- The Worktrees list (`native/crates/attn-app/src/ledger/worktrees/view.rs`): Active and Removed scopes (`ledger.scope.active`, `ledger.scope.removed`), the query (`repo:` and words), "refresh" (`ledger.refresh`), and per row Keep or Unpin, "Sessions here", "Go to <session>" for each live session, and "Delete…", which asks for "Delete for real".
- ⌘N (`session.new`): the launcher's Where list, which Tab opens on a repository (`native/crates/attn-app/src/launcher/`). It offers a new worktree from the default branch, and from the branch the main checkout is on when that differs, under a heading that names the generated branch name. Below them are the main checkout and each existing worktree. ⌘⌫ on an existing worktree asks to delete it: `y` deletes, and `n` or Escape keeps it. A refusal, such as for a dirty worktree, shows the daemon's words. The launcher is [agent-launch.md](agent-launch.md)'s.
- The home screen's "New worktree session" on a pull request card, driven in [pull-requests.md](pull-requests.md).
- **Settings → Files and locations** (`native/crates/attn-app/src/settings/desktop.rs`): the "Reclaim merged worktrees in the background" switch, `settings.switch.worktree_sweep_enabled`, and the Projects Directory, `settings.setting.projects_directory`.
- Where people see what agents do: the list names the live sessions running in each worktree and the open seeds that point at the worktree, and attn adds a note to a seed's log when attn removes the seed's worktree.
- Their own shell: the `attn worktree` verbs below.

### Agents

- `attn worktree` (`cli/attn/src/commands/worktree.rs`): `list` and `log` (with `--repo`, `--limit`, `--json`), `keep`, `unkeep`, `delete`, `refresh` and `preview` (with `--json`). None needs a session.
- `attn delegate --new-worktree` creates the worktree a delegate works in (`--branch` with `--from`, or `--existing-branch`, and `--worktree-path`). [delegation.md](delegation.md) covers the verb.
- What agents read: when attn removes a worktree, the daemon adds the note "attn <removed|deleted> the worktree <path> (branch <branch> of <repository>): <reason>." to the log of each seed that worked there (`internal/daemon/worktree_sweep.go`).

### Triggers

- The sweep runs every hour on each tracked repository and refreshes every worktree. A worktree stays if it has any of these: a pin, a live session, an open seed, local changes, stashes, unpushed commits, unmerged commits, or a recent change. The sweep removes every other worktree once the worktree has been idle for 14 days (`internal/daemon/worktree_sweep.go`). To change the hour or the 14 days, set `ATTN_WORKTREE_SWEEP_INTERVAL` or `ATTN_WORKTREE_SWEEP_IDLE_DAYS` in the daemon's environment.
- When a tracked repository's folder is gone, the pass runs no git there. It stops tracking the repository, drops its worktree rows, and logs each row and the repository with ACTION `forgotten` (`internal/daemon/worktree_sweep.go`). Creating a worktree there with attn tracks it again, and the next pass rediscovers the worktrees git still lists with their pins.
- Foreground work in a repository, such as creating or deleting a worktree, preempts an automatic removal there (`internal/daemon/worktree_maintenance.go`).

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, then `bridge wait '{"target":{"key":"home"}}'`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`. The steps press the macOS chords. On Linux press `mod+shift+n` for `mod+n`, `mod+alt+l` for `mod+shift+l`, `mod+alt+k` for `mod+shift+k` and `mod+shift+,` for `mod+,`.
- Start the daemon with `export ATTN_WORKTREE_SWEEP_IDLE_DAYS=0` appended to the env file, so a merged, clean worktree is eligible at once. Without it, the removal steps see "too young for deep inspection".
- Make a repository on its real path, so the paths you type match the ones attn prints: run `W=$(cd "$(mktemp -d /tmp/drive-attn-worktrees.XXXX)" && pwd -P) && echo "export W=$W" >> $DRIVE_ENV`, `git init -q -b main $W/repo` and `git -C $W/repo commit -q --allow-empty -m seed`.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-worktrees-proof.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Save this fixture as `$W/repo/.attn-mock-agent.json` for an agent in that repository to delegate from. The fixture stays untracked in the main checkout, which the sweep never touches:

```json
{"version": 1, "turns": [
  {"includes": "make a worktree", "actions": [
    {"type": "attn", "args": ["delegate", "--agent", "codex", "--model", "default", "--new-worktree", "--branch", "drive-wt", "--from", "main", "--cwd", ".", "--name", "wt-drive", "--brief", "Own a worktree for the drive"]}]}
]}
```

- Start the agent with `wsctl add-session --cwd $W/repo --agent claude --label wt-owner --id wt-owner --place`. `<terminal>` is the `runtime_id` of the agent's pane in `wsctl list`.
- The Where list is `new-session.where`, with one `new-session.where.row.<n>` per row, counting from 0: the new worktree rows first (`from main`), then `main checkout`, then the existing worktrees by branch. The heading `new-session.where.new` names the new worktree's branch, and the field `new-session.path.field` holds the name you type.
- The Worktrees list keys a row `ledger.row.<path>` with the path written out, its words `ledger.row.<path>.meta`, its first verb `ledger.row.<path>.verb`, its More button `ledger.row.<path>.more`, and the menu that `.` or More opens, `ledger.row.<path>-menu`, with its items `ledger.row.<path>.menu.<n>`, counting from 0. The open menu holds the keyboard: arrows and Enter or a digit run a verb, and Escape closes it and gives the keyboard back to the list. A repository's heading is `ledger.group.<repository>`, with the repository's path written out, and a removal's row is `ledger.row.<entry id>`.

`<delegated>` below is the delegated worktree's path, as `./attn worktree list --repo $W/repo --json` prints it. `<delegate>` is the delegate's session id and `<seed>` the delegation's seed id.

- **A delegation creates a worktree.** Run `wsctl input --id <terminal> --text "make a worktree" --enter`. `./attn agent peek wt-owner` shows the delegation's result, with `"branch": "drive-wt"`, `"worktree_created": true`, its `directory`, `seed_id` and `session_id`. `wsctl list` shows the new session in that directory. `./attn worktree list --repo $W/repo` prints `$W/repo` as the heading and a table whose BRANCH column holds `drive-wt`. The WORKTREE column shows folder names, not paths.
- **Refresh and read why it is kept.** Run `./attn worktree refresh`. It prints ``refreshing worktree state in the background; `attn worktree list` shows the result``. Re-read `./attn worktree list --repo $W/repo` until the `drive-wt` row's WHY names the delegate session as `... is running in it`, with SWEEP `kept_live_session`.
- **The sweep reclaims a merged worktree.** Run `git -C $W/repo worktree add -q -b drive-merged $W/wt-merged main`, then `./attn worktree refresh`. Re-read `./attn worktree log --repo $W/repo` until it lists `$W/wt-merged` with ACTION `removed` and WHY `merged (ancestor) and clean, idle 0 days`. The folder is gone.
- **Turn the sweep off and on.** Run `./attn settings set worktree_sweep_enabled false`. It prints `worktree_sweep_enabled = false`. Add `git -C $W/repo worktree add -q -b drive-held $W/wt-held main` and run `./attn worktree refresh`: the `drive-held` row's WHY reads `eligible now; the sweep is off (Settings › Files and locations › Worktree sweep)`. Press `mod+,` and `settings.nav.desktop`: `bridge tree` shows `settings.switch.worktree_sweep_enabled` unchecked. Press it: `./attn settings get worktree_sweep_enabled` prints `true`. Close Settings with `Escape`. The next `./attn worktree refresh` removes `$W/wt-held`.
- **A new worktree from the launcher.** Press `bridge key '{"chord":"mod+n"}'`, type `$W/repo` written out with `bridge type` and press `tab`. `bridge wait '{"target":{"key":"new-session.where"}}'` answers, `new-session.where.new` reads `New worktree · <name> · type to rename` with an adjective-animal name, and `new-session.where.row.0` is named `from main`. Type `drive-new` with `bridge type`: the heading reads `New worktree · drive-new` and the tree marks `new-session.where.row.0` `selected`. Press `enter`: the dialog closes at once, the session's tile is placed, and the session starts in `$W/repo--drive-new` on the branch `drive-new`. `./attn worktree list --repo $W/repo` lists it, and `wsctl list` shows the session in it.
- **Open an existing worktree.** Press `mod+n`, type `$W/repo` and press `tab`, then type `drive-new`: the tree marks the `new-session.where.row.<n>` named `drive-new` `selected`. Press `enter`: a session starts in that worktree, and `./attn worktree list --repo $W/repo` lists no new one. Close that second session with `wsctl rm-session --id <second>`. `<new>` below is the worktree the first step made, as `./attn worktree list --repo $W/repo --json` prints its path, and `<session>` is the first step's session.
- **Delete from the launcher.** Run `git -C $W/repo worktree add -q -b drive-launcher $W/wt-launcher main`. Press `mod+n`, type `$W/repo`, press `tab` and type `drive-launcher`: its row is `selected`. Press `mod+backspace`: the row is named `Delete drive-launcher?`, described as `<W>/wt-launcher (y/n)`, and `new-session.hints` offers `y` and `n`. Press `n`: the row reads `drive-launcher` again. Press `mod+backspace` and `y`: the row leaves the list, the folder is gone, and `./attn worktree log --repo $W/repo` lists `$W/wt-launcher` with ACTION `deleted`. Press `escape` three times to close the launcher.
- **Open the list from the palette.** Press `mod+shift+k`, type `open worktrees` and press `enter`. `bridge wait '{"target":{"key":"ledger.row.<new>"}}'` answers, where `<new>` is the worktree the first step made. Its row is `selected` under `ledger.group.<W>/repo`, focus is on `ledger.list`, and `ledger.row.<new>.meta` holds its branch, `1 live session` and the sweep's word. Capture `bridge shot '{"path":"<P>/native-worktrees.png"}'`, with `<P>` written out.
- **Keep from the app.** Press `enter`: `bridge wait` until `ledger.row.<new>.verb` is named `Unpin`, the meta holds `kept`, and `./attn worktree list --repo $W/repo --json` shows `"pinned": true` for it. Press `enter` again: the verb is named `Keep`.
- **Sessions here and Go to.** Press `.`: `ledger.row.<new>.menu.1` is named `Sessions here` and `menu.2` `Go to <session>`. Press `2`: the ledger shows Sessions, `ledger.query.field` holds `dir:<new>`, and the only row is the session. Press `]`, then `3` on the worktree's row: the ledger closes and `bridge state '{"of":"window"}'` shows the session on screen.
- **Show a session's worktree.** Press `mod+shift+l`, then `.` on `<session>`'s row: one menu item is named `Show worktree`. Press its digit, counting from 1: the ledger shows Worktrees with `ledger.row.<new>` `selected`.
- **Refresh from the app.** Press `ledger.refresh`: it is named `refresh · asked now`.
- **Unpin and pin from the shell.** Run `./attn worktree keep <new>`: it prints `pinned <new>; the sweep will never reclaim it`, and `ledger.row.<new>.verb` is named `Unpin`. `./attn worktree unkeep <new>` prints `unpinned <new>; the next sweep decides again`, and the verb is named `Keep` again.
- **Delete from the app.** Run `git -C $W/repo worktree add -q -b drive-gone $W/wt-gone main` and `echo wip > $W/wt-gone/wip.txt`, then `./attn worktree refresh` until `./attn worktree list --repo $W/repo` shows `drive-gone` with SWEEP `kept_dirty`. The row `ledger.row.<W>/wt-gone` appears on its own, its meta holding `dirty 1`. Press the row, then `3`, its third verb, `Delete…`: `ledger.row.<W>/wt-gone.verb` is named `Delete for real`. Press `enter`: the row keeps the daemon's refusal, `kept <W>/wt-gone: it has unfinished changes; commit or stash them, then delete it`. Run `git -C $W/wt-gone add wip.txt` and `git -C $W/wt-gone commit -qm wip`, then delete again: the row leaves the list, the folder is gone, the branch `drive-gone` stays, `git -C $W/repo for-each-ref refs/attn/worktrees/` lists one saved checkout, and `./attn worktree log --repo $W/repo` lists it with ACTION `deleted`.
- **The removal log.** Press `ledger.scope.removed`: a `ledger.row.<entry id>.meta` begins `drive-gone  ·  deleted  ·  at your request`, the list holds the sweep's removals of `$W/wt-merged` and `$W/wt-held`, and `ledger.counts` names how many. Press `ledger.scope.active` to go back.
- **What holds a worktree.** A pin overrides every other hold on a worktree, so unpin the worktree first. Run `./attn worktree unkeep <delegated>` and `./attn worktree refresh`, and re-read `./attn worktree list --repo $W/repo` until the `drive-wt` row's SWEEP reads `kept_live_session`. While the delegate runs, `ledger.row.<delegated>.meta` holds `1 live session`. Close the delegate with `wsctl rm-session --id <delegate>` and run `./attn worktree refresh`: the row's WHY reads `an open seed points at it` with SWEEP `kept_open_seed`. A held worktree keeps STATE `not refreshed`: the sweep reads git state deeply only for worktrees nothing holds.
- **Delete from the shell.** Run `echo wip > <delegated>/wip.txt`, then `./attn worktree delete <delegated>`. It exits 1 and the error names unfinished changes. Run `rm <delegated>/wip.txt`, and `./attn worktree delete <delegated>` prints `deleted <delegated>`. The delegate session is gone from `wsctl list`, `./attn worktree log --repo $W/repo` lists the path with ACTION `deleted` and WHY `at your request`, and `./attn seed notes <seed>` ends with `attn deleted the worktree <delegated> (branch drive-wt of <W>/repo): at your request.`, where `<W>` is the folder's path written out.
- **Projects Directory.** In **Settings → Files and locations**, press `settings.setting.projects_directory`, press `mod+a`, type `$W` written out and press `enter`: `settings.saved.projects_directory` shows "Saved" and `./attn settings get projects_directory` prints it. Set `projects_directory` back to its earlier value from the shell. `~/projects` is the default.
- **Preview a cleanup.** Run `git -C $W/repo worktree add -q -b drive-preview $W/wt-preview main`, `./attn worktree refresh`, and `(cd $W/wt-preview && sleep 600 &)`. `./attn worktree preview` prints the idle window, the low-space line and each volume's free space, then a row for `$W/wt-preview` with ACTION `keep` and WHY naming `git lists it but no attn session or seed ever worked in it` and `sleep (pid <pid>) works inside it`. `--json` prints `worktree_removal_preview` with `decisions`, `volumes`, `idle_days`, `recent_floor_days` and `low_space_bytes`. The folder, `./attn worktree list` and `./attn worktree log` are the same before and after. Stop the `sleep` by the PID the row names.
- **The hourly sweep.** Append `export ATTN_WORKTREE_SWEEP_INTERVAL=15s` to the env file and restart the daemon as the preconditions do. Add `git -C $W/repo worktree add -q -b drive-tick $W/wt-tick main` and run no refresh: within about 15 seconds `./attn worktree log --repo $W/repo` lists `$W/wt-tick` as `removed`, `merged (ancestor) and clean, idle 0 days`.
- **A tracked repository whose folder is gone.** Run `git init -q -b main $W/lost` and `git -C $W/lost commit -q --allow-empty -m seed`, then create a worktree there with `wsctl request --json '{"cmd":"create_worktree","main_repo":"<W>/lost","branch":"drive-lost","request_id":"c1"}' --event create_worktree_result`, where `<W>` is the folder's path written out, and keep it with `./attn worktree keep $W/lost--drive-lost`. Run `mv $W/lost $W/lost-away` and `./attn worktree refresh`. `./attn worktree list --repo $W/lost` lists nothing, and `./attn worktree log --repo $W/lost` lists `$W/lost` and `$W/lost--drive-lost` with ACTION `forgotten` and WHY `its repository folder is gone; attn tracks the repository again when you create a worktree there`. Another refresh adds no entries. Move the folder back: a refresh still lists nothing. Create a second worktree the same way on branch `drive-back`, refresh, and the list shows both worktrees, `$W/lost--drive-lost` still `pinned`.
- **An existing branch at a chosen path.** A second agent's fixture runs `delegate --agent codex --model default --new-worktree --existing-branch drive-wt --worktree-path <W>/wt-existing --cwd . --name wt-existing --brief ...` once `drive-wt` has no worktree: its result shows `"branch": "drive-wt"`, `"worktree_created": true` and that `directory`. Delete the new worktree afterwards.
- **A new worktree from a pull request.** The recipe for the home screen's "New worktree session" is in [pull-requests.md](pull-requests.md). On the baseline it fails before any worktree exists, because the mock GitHub serves no Git.
- **Proof.** In `$P`, keep these:
  - each `./attn worktree` command's output with its exit code
  - `./attn agent peek wt-owner` after the delegation
  - `./attn seed notes <seed>` after the delete
  - `./attn worktree list --repo $W/repo --json` after each refresh, start, keep and delete
  - `./attn worktree log --repo $W/repo --json` at the end
  - `bridge tree` with the Where list open, after typing the name, after each step of the delete and after each step of the Worktrees list
  - `bridge shot '{"path":"<P>/worktrees.png"}'` with the list open and `<P>/worktree-where.png` with the Where list open, where `<P>` is the folder's path written out

  Name each file for its way in, such as `worktrees-palette-tree.txt`.

## Contexts

- **Durability across restarts**: tracked repositories, pins, verdicts and the removal log are daemon records and come back after any restart. A repository stays tracked after its last worktree is gone, and until its folder is gone.
- **Linux**: `attn worktree` and the sweep work the same where the daemon runs on Linux. `session.new` is Ctrl+Shift+N and `sessions.open` is Ctrl+Alt+L there (the `LINUX` table in `native/crates/attn-app/src/keymap.rs`).
- **Outposts**: `worktree_sweep_enabled` is a machine setting, so each machine decides for itself. A delegation with `--host` creates its worktree on that outpost, and the outpost checks the folder, refs and worktree path. When you resume a closed outpost session whose worktree was deleted and whose branch is still local there, plain Reopen recreates the worktree on that outpost and starts in the same subfolder; the home gives up on an outpost that stops answering after `outpostWorktreeReturnTripwire` and retries, leaving waiting mail queued. "Recreate the worktree" (`recreate_worktree_and_reopen`) remains for a branch that lost that subfolder, and "Fetch, recreate, reopen" (`fetch_recreate_and_reopen`) for a branch only on a remote. For resume, see [ledger.md](ledger.md). The Worktrees list covers only the home's repositories, so it never shows a worktree on an outpost, and an outpost session's ledger row has no "Show worktree".
- **Profiles**: worktrees belong to the machine, not to a profile. The list covers every tracked repository, and a live session in any profile keeps the worktree it runs in.
- **Performance and idle cost**: a pass reads git state for every worktree of every tracked repository. The pass does not inspect a worktree younger than the idle floor deeply.
- **Harnesses**: a plugin can create and remove worktrees in place of git, and one that set a worktree up keeps it on disk unless it handles `worktree.capture` and `worktree.restore`. See [harnesses.md](harnesses.md) for plugins.
- **Keyboard and native input**: in the list, ↑ and ↓ (or j and k) move, Enter runs the first verb (Keep or Unpin), `.` or → opens the other verbs, 1 to 9 pick the nth verb, `/` filters, `y` copies the path, `[` and `]` switch lists, and Escape backs out. In the launcher's Where list, typing names the new worktree, ↑ and ↓ choose a row, Enter starts there, ⌘Enter starts a terminal there, ⌘⌫ asks to delete the highlighted existing worktree, and Escape, or Backspace in an empty name, goes back to the path.

## Tests

- Wire: `native/crates/attn-app/tests/wire/ledger/worktrees.rs`, `native/crates/attn-app/tests/wire/launcher.rs` (the Where list), `internal/daemon/launch_worktree_wire_test.go`, `internal/daemon/worktree_*_wire_test.go`, `internal/daemon/worktree_wire_test.go`, `internal/daemon/plugin_worktree_wire_test.go`, `internal/daemon/plugin_worktree_setup_wire_test.go`, `internal/daemon/delegate_checkout_wire_test.go`.
- Stack: `cmd/attnd/session_reopen_outpost_stack_test.go`.
- Kernel: `internal/git/worktree_test.go`.

## Gotchas

- `attn worktree refresh` and the list's "refresh" run a whole sweep pass. With the sweep on, they remove what is eligible, though the help says only that refresh updates state.
- Without `ATTN_WORKTREE_SWEEP_IDLE_DAYS=0`, nothing on a fresh instance is old enough: every row that nothing holds says `too young for deep inspection; age floor is 0 of 14 days`. With the variable set, the next refresh removes every merged, clean worktree that nothing holds. Hold any worktree a step needs to keep first: make the worktree dirty, pin it once listed, or keep a session running in it.
- `attn worktree keep` refuses a worktree attn has not listed yet (`worktree not found in registry`). Refresh after `git worktree add` before you pin.
- Only tracked repositories are listed. A `git worktree add` in a repository attn never created a worktree in stays invisible, however often you refresh.
- On macOS, `/tmp` is a link to `/private/tmp`, and attn prints and matches real paths. Build the folder with `pwd -P` as above, or the paths you pass and the paths it prints differ.
- Deleting a worktree closes every session running in it, the delegate included. Delete the delegated worktree last.
- The launcher remembers where each repository's last agent start went. After the start in a new worktree, a bare Enter on that repository's recent row makes another new worktree, and the Where list opens with the new worktree row highlighted. Type the branch of an existing worktree to highlight its row.
- A delegation inside Git needs a complete checkout form, and `--new-worktree --branch` with `--from` is one. From a plain shell instead of an agent, the delegation also needs `--source-session`. Use `--agent codex --model default` for the baseline mock. `--agent shell` is normalized to Codex, and `--model none` is a literal model name, not a request for no model.
- The delegated worktree is held twice, by its live session and by the delegation's open seed. Closing the session alone leaves it kept as `an open seed points at it`. The reason names no seed, because the Worktrees surface shows it to every profile.
- The verbs a row offers depend on its sessions: each live session adds a "Go to <session>" before "Delete…". Count the verbs, or read the row's menu, before pressing a digit.
- No step drives the preemption trigger. The trigger needs an automatic removal held part-way while foreground work starts in the same repository, and only the wire tests' pause point holds a removal there.
- Working but wrong: with no tracked repository, `attn worktree list` says ``no worktrees tracked yet; run `attn worktree refresh` if a repository is missing``, but a refresh never tracks a repository.
