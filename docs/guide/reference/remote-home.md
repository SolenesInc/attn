# Remote home

The home is the machine whose daemon owns your sessions, the Garden, the queue
and the settings. A move gives that role to an outpost that is connected to the
home now, and makes the old home an outpost of the new one.

The machine you move to must already run Attn as an outpost of this home. See
[Using outposts](using-outposts.md) to add one.

## What a move keeps

- Every session and terminal keeps its process and its screen. Your own
  sessions and delegations keep running through the move. Crew members and
  automation runs wrap up before it, as [The home's agents](#the-homes-agents)
  says.
- The Garden, profiles, settings, automations and unsent analytics move to the
  new home.
- The plugins move to the new home, and a plugin you disabled stays disabled.
- The new home keeps its own worktrees, machine settings, such as its projects
  folder `projects_directory`, and unsent analytics. The old home keeps its own
  machine settings too.
- Each machine keeps its daemon id, its agent key and its bridge host key.
- The new home uses its own copy of each Notebook folder, and each profile's
  `notebook.root` points at that copy. A path the home keeps inside a Notebook
  folder points at the same place in the copy: a crew member's home, launch
  folder and context folders, and an automation's folder, repository folders and
  executable. Paths outside the Notebook stay as they are, and no Notebook copy
  is renamed.
- Other outposts connect to the new home without leaving or re-pairing. A
  machine that dials the home, such as a Mac, is refused by the old home with
  the new home's name. Run `attn enrollment join` there with the new home's ssh
  destination. It stays enrolled and keeps its terminals.
- The Cloud Relay link moves, and a paired phone reads from the new home.

## Checks before a move

The home checks the move before it starts and refuses with each cause. Nothing
changes on either machine until every check passes.

| Check | Passes when |
| --- | --- |
| connected | The target is connected to the home now. |
| build | The target runs the home's build. |
| notebook | The target's Notebook is in sync, or the last changes are on their way to it. |
| ssh `<destination>` | The target reaches each ssh outpost of the home with its own ssh. |
| reach back | The new home has a way to reach the old one: the old home dials it, or `--via` gives the old home's ssh destination. |
| gh | `gh auth status` succeeds on the target. |
| linger | On Linux, linger is on for the target's user (`loginctl enable-linger <user>`), so the home keeps running after you log out. |
| systemd | On Linux, the target has a systemd user session. |
| notebook copy | The target holds a copy of every Notebook folder the home's profiles use. |

The checks also list every path the home's records point to on the target, grouped
by what the move does with it:

- **follow**: inside a Notebook folder, so the path points at the same place in
  the target's copy.
- **work as they are**: outside the Notebook, and the target has it.
- **won't work until you fix them**: outside the Notebook, and the target
  doesn't have it. Each one shows its record and field, such as
  **Writer · launch folder**, what breaks while it is missing, and the
  repository the folder is a clone of, when it is one.

A path that won't work doesn't stop the move. You fix it after the move. When
the target is a Mac, the checks say that the home is down while that Mac sleeps.

When attn knows the fix for a failed check, such as `loginctl enable-linger`
for linger or `gh auth login` for gh, the check in the app offers **Open in
terminal**. A shell opens on the target under the check, with the fix typed
and not run, and takes the keyboard: typing and pastes reach it. Press Enter
to run it. The Settings shortcut gives the keyboard back to the checks, and a
click on another control gives it to that control. A click on the shell, or
Tab onto it, takes it again.
When the fix's command finishes cleanly, the checks run again. The shell closes
once its check passes. A move that starts closes every fix shell, also one
under the checks of another machine or on a machine the home cannot reach, so
a moved home never holds one.
**Close terminal** and **Cancel** end the shell, also while it is still
starting. Closing Settings keeps it under its check.

## The home's agents

The checks list the agents that move with the home: each crew member in
session, and each automation run that is working. The move wraps them up
before its first step:

- It asks each crew member in session to write its letter and close, as
  `attn crew close` does, and waits for the handoff.
- It waits for each working automation run to finish. To stop a run, click
  **Stop run** in the app, or run `attn agent close <session> -m "<why>"`. A
  run whose session ends while the move waits is a stopped run. A run that has
  not started yet is cancelled, because it points to the old home's folders, and
  counts as a stopped run too.
- Until the move ends, no automation starts a run and no crew member starts:
  `attn crew start` and `attn automation run` refuse. A scheduled automation
  keeps its place in its schedule. Once the move ends, it runs the tick it
  missed when its `catch_up` is `latest`.

When the move ends, whether the home moved or not, the machine that is then the
home starts the Chief of each profile whose
Chief closed or whose run stopped. The Chief's mail lists the stopped runs, so
it can check whether any needs to run again. Every other crew member stays
closed until you start it.

To cancel a move while it wraps up, click **Cancel move** or run
`attn home rollback`. Crew members that closed stay closed, except the Chief,
which starts again.

A review automation whose last run ran on the old home starts its next run in a
fresh session on the new home.

## Move from the app

1. Open **Settings → Machines** at the home.
2. Choose the machine's row and click **Make home**, or press M.
3. Read the checks and the paths on the target. If a check fails, fix its cause,
   in the shell **Open in terminal** opens when the check offers one, and click
   **Check again**.
4. Click **Move home to** *machine*.

The move first wraps up the home's agents. The row lists each one and how it
stands, with **Open**, which goes to its session, and **Stop run** for a run
that is working. The band says **Moving home to** *machine* and how many agents
the move waits for. **Cancel move** cancels the move.

Then the row lists the move's six steps, and a band over the window counts them:
stop changes, copy, build the database, switch roles, start the home on the
new machine, and reconnect. While the copy runs, both say how much of the home
has gone to the new machine, such as **412.0 MB of 1.4 GB**. Both daemons
restart, and the app on the old home then reaches the new home through its own
daemon. The band then says **Home moved to** *machine*, and how many paths
don't work there yet, with **Fix paths**. See
[Paths that don't work on the home](#paths-that-dont-work-on-the-home).

If the move stops before it commits, the band says **Move to** *machine*
**failed.** with the reason, and the home stays where it was. If the new home
doesn't start, the band says **Move failed:** *machine*'s home didn't start,
and offers **Roll back**. If the old home restarted while the
move committed, the band says **Move to** *machine* **didn't finish**, and
offers **Retry**, which finishes the move, and **Roll back**.

## Move from the CLI

Run the commands on the machine that is the home:

```sh
attn home move --check oma
attn home move oma
attn home move --via victor@laptop oma
```

- The machine is the outpost's name, which ignores case, or its id.
- `--check` only runs the checks.
- On Linux the old home becomes an outpost that the new home reaches over ssh.
  `--via` gives the ssh destination by which the new home reaches it.
- `--json` prints the answer as JSON.

The command prints each step to stderr as it begins, and how much of the home
the copy has sent. On a terminal the copy's line updates in place. The checks
end with the paths in the three groups above, and each path that won't work
shows its record, what breaks and the command that fixes it.

While the move wraps up the home's agents, the command prints each agent and
how it stands, with the command that stops a working run. Run from a crew
member's session, the command returns as soon as the move waits for that
member's letter, so the member can file it with `attn handoff`. The move goes on
after the handoff.

The command exits 1 when a check fails or the move fails.

`attn home paths` lists the paths that don't work on the home's machine, and
`attn home fix` hands them to an agent. See
[Paths that don't work on the home](#paths-that-dont-work-on-the-home).

On any machine, `attn home status` prints that machine's latest move and its
step. `attn home rollback` undoes it, as [When a move stops](#when-a-move-stops)
describes.

## Paths that don't work on the home

Crew members and automations point to folders on the home's machine. After a
move, a path that doesn't exist on the new home stays as it was, and the home
lists it until it works. The projects folder is not one of them: each machine
keeps its own.

In the app, **Settings → Machines** lists these paths under the home's row,
which **Fix paths** on the move's band opens. It lists your profile's crew
members and automations. Each row says what breaks while the path is missing.
**Choose folder…** picks a folder on the home's machine and saves it in the
record, and the row clears. An automation's agent program is a file, so the
row only gives the command that fixes it. The list follows every change to a
crew member or an automation, whoever made it, and switching profiles shows the
other profile's list. **Check again** reads it again after you change a folder
outside attn, such as cloning a repository.

From the CLI, run `attn home paths` on any machine of the home. Inside attn it
lists the same paths as the app, and outside it every profile's, unless you
pass `--profile`. Each path comes with the command that points it at another
folder, and fixing one leaves the record's other missing folders as they are:

```sh
attn crew set writer --cwd <folder>
attn automation set 4 --path location.path=<folder>
```

### Hand the paths to an agent

**Fix with an agent…** under the list hands every path in it to one agent, as
a seed in your profile's Garden. **New agent** starts an agent on the home's
machine with your delegation fallback model (**Settings → Delegation**). A crew
member gets the seed in its mailbox and starts if it is closed. A closed member
whose own home or launch folder is on the list can't start, so the menu greys
it out.

The agent points each record at the folder on the home's machine that holds the
same thing, and clones a repository the machine doesn't have into the projects
folder. It never creates an empty folder to clear a row. When it can't tell
which folder holds the same thing, it asks you. While it works, the list shows
who is on it, the seed, and the one-line status the agent keeps on the seed,
with **Open** to go to the agent.
An ask that mentions a path shows on that path's row with **Answer**. Each row
clears as its path works, and the agent harvests the seed once the list is
empty.

From the CLI:

```sh
attn home fix
attn home fix --crew scout
```

While the seed is open and someone tends it, `attn home fix` points to it instead of
planting another, and `attn home paths` shows it under the list.

## What happens during a move

1. The home stops writing. It refuses every write to its database, and stops
   its jobs and its Cloud Relay link. Then it waits until the target has every
   file of the Notebook, for up to 5 minutes. If files are still missing then,
   the move stops with the reason, and the home stays where it was.
2. The home sends a snapshot of its database and its data files to the target,
   compressed, with the size and SHA-256 hash of each file. The target checks each one.
3. The target prepares the new home: it keeps its own worktrees and machine
   settings, and changes the paths that point into the old home's Notebook to
   its own copies.
4. The home asks the target to commit, then commits itself.
5. Both daemons restart in their new roles, and the old home connects to the new
   home.

Each machine records the move's step in `<data-dir>/home-move/<id>/move.json`,
and applies it the next time its daemon starts.

| Step | Meaning |
| --- | --- |
| checked | Every check passed. Nothing changed. |
| refused | A check failed. Nothing changed. |
| checking | A move runs its checks, before it writes its record. Nothing changed yet. |
| wrapping-up | The move waits for the home's agents. Nothing changed yet. |
| cancelled | The move was cancelled while it wrapped up the home's agents. Nothing changed. |
| staged | The target holds the snapshot. |
| committing | The home asked the target to commit. |
| committed | This machine committed. It applies the move at its next start. |
| applied | This machine started in its new role. |
| done | The old home connected to the new home. The move can no longer be rolled back. |
| aborted | The move stopped before it committed. Both machines are as they were. |
| rolling-back | This machine rolls the move back at its next start. |
| rolled-back | This machine is as it was before the move. |

## The new home on Linux

A move to a Linux machine installs a systemd user unit there and starts it:
`~/.config/systemd/user/attn.service`, or `attn-<instance>.service` for a named
instance. The unit runs `attn daemon` with `ATTN_DATA_DIR`, `ATTN_INSTANCE`,
`PATH` and `SSH_AUTH_SOCK` from your login environment, and restarts the daemon
when it stops. Terminals keep running while it restarts. From then on the home starts only through the unit: `attn daemon
ensure` and a machine that connects to the home ask systemd to start it. A
daemon the unit starts while another daemon of the instance runs waits for that
one to exit, then takes over. With linger on, the home starts at boot, without
the app and without an outpost that dials it, and its automations run. When the
home moves away again, attn disables the unit and removes it once this machine
has connected to the new home; a move that rolls back here removes it too.

## When a move stops

- If a daemon stops before the move commits, both machines stay as they were.
- If a daemon stops while the move commits, run `attn home move` with the same
  machine again, or click **Retry** on the band. It finishes the move.
- If the new home does not start, roll the move back on the old home. The app
  there shows **Can't reach** *machine* with **Roll back**, or run
  `attn home rollback`. The old home restarts as the home, and the other
  machine rolls back its side when the two connect. Until that machine is an
  outpost again, the old home runs no background jobs and no phone link, so two
  machines never run the home at once, and the band says **Rolled back. Waiting
  for** *machine* **to rejoin as an outpost**. If that machine is gone for good,
  click **Stop waiting** on the band, or run `attn home rollback` again, to run
  the home without word from it. If that
  machine did run as the home meanwhile, what it recorded as the home stays in
  its `home-move/<id>/rolled-back` folder.

Once the old home has connected to the new home, the move is done and
`attn home rollback` refuses. On the new home, `attn home rollback` always
refuses. To bring the home back, move it again.

## Move the home back

Run the move on the machine that is the home now, and pass it the old home:

```sh
attn home move laptop
```

In the app on the old home, open **Settings → Machines**, choose the **This
Mac** row and click **Make home**. The button that starts the move then reads
**Move home to this Mac**.
