# Worktrees

The git worktrees agents work in. attn creates them for delegations, then
keeps or sweeps them when the work is done. Once attn creates a worktree in a
repository, attn tracks every worktree of that repository. A background sweep
reclaims a worktree whose work has landed and that nothing holds, and the list
shows why each remaining worktree is kept. People and agents can pin, delete,
restore, discard, and inspect removed worktrees.

## Sub-features

- `worktree-create`: create a worktree from a delegation, the launcher's Where list, or a pull request card, tracking that repository from then on.
- `worktree-list`: list every worktree of every tracked repository with its branch, state, why the sweep keeps it, and when the sweep next checks it.
- `worktree-keep`: pin a worktree so the background sweep never reclaims it, or unpin it.
- `worktree-sweep`: background pass (on by default) that reclaims merged, clean, idle worktrees nothing holds.
- `worktree-refresh`: trigger a sweep pass immediately instead of waiting for the hourly tick.
- `worktree-delete`: remove a worktree (saving its checkout, keeping its branch, and closing its sessions), requiring confirmation with a preview token when unfinished changes exist.
- `worktree-restore`: list saved worktrees and restore one without starting a session, refusing if its path is taken or its branch is checked out elsewhere.
- `worktree-discard`: drop a saved checkout while keeping its branch and disk files, requiring a confirmation token after listing any unreachable commits or saved files.
- `worktree-log`: record removed and forgotten worktrees with reasons and post a removal note on the seeds that worked there.
- `worktree-preview`: preview what an idle or low-space cleanup would remove and how much space it would free without changing anything.
- `worktree-dirty-capture`: opt-in machine setting (`worktree_sweep_dirty_enabled`, off by default) reserved for letting the sweep save unfinished changes.
- `worktree-names`: generated adjective-animal branch name offered by the launcher for a new worktree until you type another.

## How to get to it

### People

- Palette (`native/crates/attn-app/src/palette/commands.rs`): `worktrees` ("Open worktrees").
- Ledger (`native/crates/attn-app/src/keymap.rs`, `native/crates/attn-app/src/ledger/mod.rs`): ⌘⇧L (`sessions.open`) opens Sessions, and `]` switches to Worktrees (`native/crates/attn-app/src/ledger/worktrees/`); a local worktree session's row offers "Show worktree" ([ledger.md](ledger.md)).
- Worktrees list (`native/crates/attn-app/src/ledger/worktrees/view.rs`): Active and Removed scopes (`ledger.scope.active`, `ledger.scope.removed`), query (`repo:` and words), "refresh" (`ledger.refresh`), "preview cleanup" (`ledger.preview`), per-row Keep/Unpin, "Sessions here", "Go to <session>", and "Delete" (becoming "Save changes and delete" after previewing unfinished changes); saved rows (`ledger.row.saved:<path>`) offer "Restore", "Finish removal", "Discard…" / "Discard for good", and "Show <checkout>".
- Launcher Where list (`native/crates/attn-app/src/launcher/`): ⌘N (`session.new`), then Tab on a repository to start a new worktree (from default or main branch), main checkout, or an existing worktree; ⌘⌫ deletes a clean existing worktree ([agent-launch.md](agent-launch.md)).
- Home screen: "New worktree session" on a pull request card ([pull-requests.md](pull-requests.md)).
- **Settings → Files and locations** (`native/crates/attn-app/src/settings/desktop.rs`): "Reclaim merged worktrees in the background" (`settings.switch.worktree_sweep_enabled`), "Save unfinished changes before removing" (`settings.switch.worktree_sweep_dirty_enabled`), and Projects Directory (`settings.setting.projects_directory`).
- Where people see what agents do: the list shows each worktree's live sessions and open seeds, and removals append a note to the seed's log.
- Their own shell: `attn worktree`, below.

### Agents

- `attn worktree` (`cli/attn/src/commands/worktree.rs`): `list` and `log` (`--repo`, `--limit`, `--json`), `keep`, `unkeep`, `delete` (`--save-changes <token>`), `restore`, `discard` (`--confirm <token>`), `refresh`, and `preview` (`--json`). `list`, `delete`, `restore`, and `discard` take `--profile` (overridden inside a session); none needs a session.
- `attn delegate --new-worktree` (`--branch` with `--from`, or `--existing-branch`, and `--worktree-path`) creates a worktree for a delegate ([delegation.md](delegation.md)).
- What agents read: removing a worktree logs `attn <removed|deleted> the worktree <path> (branch <branch> of <repository>): <reason>.` on each seed that worked there (`internal/daemon/worktree_sweep.go`).

### Triggers

- Hourly sweep refreshes tracked repositories and removes clean, merged worktrees idle for 14 days when nothing holds them (overridable via `ATTN_WORKTREE_SWEEP_INTERVAL` and `ATTN_WORKTREE_SWEEP_IDLE_DAYS`, `internal/daemon/worktree_sweep.go`).
- Missing repository folders stop being tracked and log `forgotten` until attn creates a worktree there again (`internal/daemon/worktree_sweep.go`).
- Foreground worktree operations preempt an in-progress automatic removal in the same repository (`internal/daemon/worktree_maintenance.go`).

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

- Start the agent with `wsctl add-session --cwd $W/repo --agent claude --label wt-owner --id wt-owner --place`. `<terminal>` is the `runtime_id` of the agent's tile in `wsctl list`.
- The Where list is `new-session.where`, with one `new-session.where.row.<n>` per row, counting from 0: the new worktree rows first (`from main`), then `main checkout`, then the existing worktrees by branch. The heading `new-session.where.new` names the new worktree's branch, and the field `new-session.path.field` holds the name you type.
- The Worktrees list keys a row `ledger.row.<path>` with the path written out, its words `ledger.row.<path>.meta`, its first verb `ledger.row.<path>.verb`, its More button `ledger.row.<path>.more`, and the menu that `.` or More opens, `ledger.row.<path>-menu`, with its items `ledger.row.<path>.menu.<n>`, counting from 0. The open menu holds the keyboard: arrows and Enter or a digit run a verb, and Escape closes it and gives the keyboard back to the list. A repository's heading is `ledger.group.<repository>`, with the repository's path written out, and a removal's row is `ledger.row.<entry id>`.

`<delegated>` below is the delegated worktree's path, as `./attn worktree list --repo $W/repo --json` prints it. `<delegate>` is the delegate's session id and `<seed>` the delegation's seed id.

- **A delegation creates a worktree.** Run `wsctl input --id <terminal> --text "make a worktree" --enter`. `./attn agent peek wt-owner` shows the delegation's result, with `"branch": "drive-wt"`, `"worktree_created": true`, its `directory`, `seed_id` and `session_id`. `wsctl list` shows the new session in that directory. `./attn worktree list --repo $W/repo` prints `$W/repo` as the heading and a table whose BRANCH column holds `drive-wt`. The WORKTREE column shows folder names, not paths.
- **Refresh and read why it is kept.** Run `./attn worktree refresh`. It prints ``refreshing worktree state in the background; `attn worktree list` shows the result``. Re-read `./attn worktree list --repo $W/repo` until the `drive-wt` row's WHY names the delegate session as `... is running in it`, with SWEEP `kept_live_session`.
- **The sweep reclaims a merged worktree.** Run `git -C $W/repo worktree add -q -b drive-merged $W/wt-merged main`, then `./attn worktree refresh`. Re-read `./attn worktree log --repo $W/repo` until it lists `$W/wt-merged` with ACTION `removed` and WHY `merged (ancestor) and clean, idle 0 days`. The folder is gone.
- **Turn the sweep off and on.** Run `./attn settings set worktree_sweep_enabled false`. It prints `worktree_sweep_enabled = false`. Add `git -C $W/repo worktree add -q -b drive-held $W/wt-held main` and run `./attn worktree refresh`: the `drive-held` row's WHY reads `eligible now; the sweep is off (Settings › Files and locations › Worktree sweep)`. Press `mod+,` and `settings.nav.desktop`: `bridge tree` shows `settings.switch.worktree_sweep_enabled` unchecked. Press it: `./attn settings get worktree_sweep_enabled` prints `true`. Close Settings with `Escape`. The next `./attn worktree refresh` removes `$W/wt-held`.
- **A new worktree from the launcher.** Press `bridge key '{"chord":"mod+n"}'`, type `$W/repo` written out with `bridge type` and press `tab`. `bridge wait '{"target":{"key":"new-session.where"}}'` answers, `new-session.where.new` reads `New worktree · <name> · type to rename` with an adjective-animal name, and `new-session.where.row.0` is named `from main`. Type `drive-new` with `bridge type`: the heading reads `New worktree · drive-new` and the tree marks `new-session.where.row.0` `selected`. Press `enter`: the dialog closes at once, the session's tile is placed, and the session starts in `$W/repo--drive-new` on the branch `drive-new`. `./attn worktree list --repo $W/repo` lists it, and `wsctl list` shows the session in it.
- **Open an existing worktree.** Press `mod+n`, type `$W/repo` and press `tab`, then type `drive-new`: the tree marks the `new-session.where.row.<n>` named `drive-new` `selected`. Press `enter`: a session starts in that worktree, and `./attn worktree list --repo $W/repo` lists no new one. Close that second session with `wsctl rm-session --id <second>`. `<new>` below is the worktree the first step made, as `./attn worktree list --repo $W/repo --json` prints its path, and `<session>` is the first step's session.
- **Delete from the launcher.** Run `git -C $W/repo worktree add -q -b drive-launcher $W/wt-launcher main`. Press `mod+n`, type `$W/repo`, press `tab` and type `drive-launcher`: its row is `selected`. Press `mod+backspace`: the row leaves the list, the folder is gone, and `./attn worktree log --repo $W/repo` lists `$W/wt-launcher` with ACTION `deleted`. Press `escape` three times to close the launcher.
- **Open the list from the palette.** Press `mod+shift+k`, type `open worktrees` and press `enter`. `bridge wait '{"target":{"key":"ledger.row.<new>"}}'` answers, where `<new>` is the worktree the first step made. Its row is `selected` under `ledger.group.<W>/repo`, focus is on `ledger.list`, and `ledger.row.<new>.meta` holds its branch, `1 live session` and the sweep's word. Capture `bridge shot '{"path":"<P>/native-worktrees.png"}'`, with `<P>` written out.
- **Keep from the app.** Press `enter`: `bridge wait` until `ledger.row.<new>.verb` is named `Unpin`, the meta holds `kept`, and `./attn worktree list --repo $W/repo --json` shows `"pinned": true` for it. Press `enter` again: the verb is named `Keep`.
- **Sessions here and Go to.** Press `.`: `ledger.row.<new>.menu.1` is named `Sessions here` and `menu.2` `Go to <session>`. Press `2`: the ledger shows Sessions, `ledger.query.field` holds `dir:<new>`, and the only row is the session. Press `]`, then `3` on the worktree's row: the ledger closes and `bridge state '{"of":"window"}'` shows the session on screen.
- **Show a session's worktree.** Press `mod+shift+l`, then `.` on `<session>`'s row: one menu item is named `Show worktree`. Press its digit, counting from 1: the ledger shows Worktrees with `ledger.row.<new>` `selected`.
- **Refresh from the app.** Press `ledger.refresh`: it is named `refresh · asked now`.
- **Unpin and pin from the shell.** Run `./attn worktree keep <new>`: it prints `pinned <new>; the sweep will never reclaim it`, and `ledger.row.<new>.verb` is named `Unpin`. `./attn worktree unkeep <new>` prints `unpinned <new>; the next sweep decides again`, and the verb is named `Keep` again.
- **Delete from the app.** Run `git -C $W/repo worktree add -q -b drive-gone $W/wt-gone main` and `echo wip > $W/wt-gone/wip.txt`, then `./attn worktree refresh` until `./attn worktree list --repo $W/repo` shows `drive-gone` with SWEEP `kept_dirty`. The row `ledger.row.<W>/wt-gone` appears on its own, its meta holding `dirty 1`. Press the row, then `3`, its third verb, `Delete`: the row keeps the daemon's refusal, `ledger.inspector.unsaved` lists `?? wip.txt` under the local-Git cost, and the third verb is `Save changes and delete`. Press `3` again: the row moves to the repository's saved rows as `ledger.row.saved:<W>/wt-gone`, the folder is gone, the branch `drive-gone` stays, and `git -C $W/repo for-each-ref refs/attn/worktrees/` lists one saved checkout. Press its first verb, `Restore`: the live row comes back with `wip.txt` in its folder.
- **The removal log.** Press `ledger.scope.removed`: a `ledger.row.<entry id>.meta` begins `drive-gone  ·  deleted  ·  at your request`, the list holds the sweep's removals of `$W/wt-merged` and `$W/wt-held`, and `ledger.counts` names how many. Press `ledger.scope.active` to go back.
- **What holds a worktree.** A pin overrides every other hold on a worktree, so unpin the worktree first. Run `./attn worktree unkeep <delegated>` and `./attn worktree refresh`, and re-read `./attn worktree list --repo $W/repo` until the `drive-wt` row's SWEEP reads `kept_live_session`. While the delegate runs, `ledger.row.<delegated>.meta` holds `1 live session`. Close the delegate with `wsctl rm-session --id <delegate>` and run `./attn worktree refresh`: the row's WHY reads `an open seed points at it` with SWEEP `kept_open_seed`. A held worktree keeps STATE `not refreshed`: the sweep reads git state deeply only for worktrees nothing holds.
- **Delete from the shell.** Run `echo wip > <delegated>/wip.txt`, then `./attn worktree delete <delegated>`. It exits 1 and the error names unfinished changes. Run `rm <delegated>/wip.txt`, and `./attn worktree delete <delegated>` prints `deleted <delegated>`. The delegate session is gone from `wsctl list`, `./attn worktree log --repo $W/repo` lists the path with ACTION `deleted` and WHY `at your request`, and `./attn seed notes <seed>` ends with `attn deleted the worktree <delegated> (branch drive-wt of <W>/repo): at your request.`, where `<W>` is the folder's path written out.
- **Projects Directory.** In **Settings → Files and locations**, press `settings.setting.projects_directory`, press `mod+a`, type `$W` written out and press `enter`: `settings.saved.projects_directory` shows "Saved" and `./attn settings get projects_directory` prints it. Set `projects_directory` back to its earlier value from the shell. `~/projects` is the default.
- **Restore a saved worktree from the shell.** Run `git -C $W/repo worktree add -q -b drive-saved $W/wt-saved main`, `./attn worktree refresh`, then `./attn worktree delete $W/wt-saved`: it prints ``deleted <W>/wt-saved; its branch stays, and `attn worktree restore <W>/wt-saved` puts it back``. `./attn worktree list --repo $W/repo` ends with a SAVED table whose row names `$W/wt-saved`, `drive-saved`, STATE `saved` and DO `attn worktree restore <W>/wt-saved`. Run `git -C $W/repo worktree add -q $W/elsewhere drive-saved`: `./attn worktree restore $W/wt-saved` exits 1 with `branch drive-saved is checked out at <W>/elsewhere; open that checkout, …`. Run `git -C $W/repo worktree remove $W/elsewhere`, and the restore prints `restored <W>/wt-saved`.
- **Save unfinished changes on delete.** In `$W/wt-saved`, run `echo staged > staged.txt && git add staged.txt` and `echo wip > wip.txt`. `./attn worktree delete $W/wt-saved` exits 1, lists `A   staged.txt` and `??  wip.txt` with their bytes, says they go into the repository's local Git, and ends with `attn worktree delete --save-changes <token> <W>/wt-saved`. Append to `wip.txt` and run that command: it exits 1 with `its unfinished changes are not the ones you approved` and a new token. The new token's command deletes it, `./attn worktree log --repo $W/repo` says `at your request, with its unfinished changes saved to local Git`, and after `./attn worktree restore $W/wt-saved`, `git -C $W/wt-saved status --porcelain` prints `A  staged.txt` and `?? wip.txt` again.
- **Discard a save.** With `$W/wt-saved` restored and clean, run `git -C $W/wt-saved commit -q --allow-empty -m only-saved`, `./attn worktree delete $W/wt-saved`, and `git -C $W/repo branch -f drive-saved drive-saved~1`: only the save reaches that commit. `./attn worktree discard $W/wt-saved` exits 1, lists the commit under `commits no branch, remote or tag reaches`, and ends with `attn worktree discard --confirm <token> <W>/wt-saved`. Run `git -C $W/repo branch kept-drive <that commit>`, then the printed command: it exits 1 with `is not what you approved` and lists no commits. The new token's command prints `discarded what attn saved of <W>/wt-saved; its branch stays`, `git -C $W/repo for-each-ref refs/attn/worktrees/` lists nothing, and `./attn worktree list --repo $W/repo` has no SAVED row for it.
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
- **Linux**: `attn worktree` and the sweep work the same where the daemon runs on Linux. `session.new` is Ctrl+Shift+N and `sessions.open` is Ctrl+Alt+L there.
- **Outposts**: `worktree_sweep_enabled` is a machine setting, so each machine decides for itself. A delegation with `--host` creates its worktree on that outpost, and the outpost checks the folder, refs and worktree path. When resuming a closed outpost session whose worktree was deleted and whose branch is still local there, plain resume ("Reopen") recreates the worktree on that outpost and starts in the same subfolder (if the outpost stops answering, the home times out and retries while keeping mail queued). "Recreate the worktree" (`recreate_worktree_and_reopen`) covers a branch that lost that subfolder, and "Fetch, recreate, reopen" (`fetch_recreate_and_reopen`) covers a branch only on a remote ([ledger.md](ledger.md)). The Worktrees list covers only the home's repositories, so it never shows an outpost worktree, and an outpost session's ledger row has no "Show worktree".
- **Profiles**: worktrees belong to the machine, not to a profile. The list covers every tracked repository, and a live session in any profile keeps the worktree it runs in. A saved worktree is listed to every profile, but its recovery, its changed files and the actions restore, discard and save changes belong to the profiles whose sessions worked in it, or to every profile when no session did.
- **Performance and idle cost**: a pass reads git state for every worktree of every tracked repository. The pass does not inspect a worktree younger than the idle floor deeply.
- **Harnesses**: a plugin can create and remove worktrees in place of git, and one that set a worktree up keeps it on disk unless it handles `worktree.capture` and `worktree.restore`. See [harnesses.md](harnesses.md) for plugins.
- **Keyboard and native input**: in the list, ↑ and ↓ (or j and k) move, Enter runs the first verb (Keep or Unpin), `.` or → opens the other verbs, 1 to 9 pick the nth verb, `/` filters, `y` copies the path, `[` and `]` switch lists, and Escape backs out. In the launcher's Where list, typing names the new worktree, ↑ and ↓ choose a row, Enter starts there, ⌘Enter starts a terminal there, ⌘⌫ deletes the highlighted existing worktree, and Escape, or Backspace in an empty name, goes back to the path.

## Tests

- Wire: `native/crates/attn-app/tests/wire/ledger/worktrees.rs`, `native/crates/attn-app/tests/wire/launcher.rs`, `internal/daemon/launch_worktree_wire_test.go`, `internal/daemon/worktree_*_wire_test.go`, `internal/daemon/worktree_wire_test.go`, `internal/daemon/plugin_worktree_wire_test.go`, `internal/daemon/plugin_worktree_setup_wire_test.go`, `internal/daemon/delegate_checkout_wire_test.go`.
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
- The verbs a row offers depend on its sessions: each live session adds a "Go to <session>" before "Delete". Count the verbs, or read the row's menu, before pressing a digit.
- No step drives the preemption trigger. The trigger needs an automatic removal held part-way while foreground work starts in the same repository, and only the wire tests' pause point holds a removal there.
- Working but wrong: with no tracked repository, `attn worktree list` says ``no worktrees tracked yet; run `attn worktree refresh` if a repository is missing``, but a refresh never tracks a repository.
