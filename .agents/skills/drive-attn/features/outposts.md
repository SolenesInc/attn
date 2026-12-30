# Outposts

Outposts let you run shells and agents on another computer, such as a Linux machine in the cloud, while the app shows them in tiles beside your local ones. An outpost runs the same build of attn, and your home connects to the outpost. The work runs on the outpost, while the garden, the attention queue, the settings, and the desktops stay at the home. You can also move the home itself to an outpost.

- **People:**
  - **Settings → Machines** lists the home and its outposts. From this page, you add an outpost by its SSH destination, answer an ssh prompt in a terminal, and read an outpost's last error. You can also update, re-pair, or remove an outpost.
  - While the **Settings → Machines** list has keyboard focus, single keys act on the selected row: `M` for "Make home", `U` for "Update", `D` for "Details", `P` for the projects folder, and `G` for the groups ([machines.md](machines.md)).
  - A band under the title bar offers "Update outposts" when an outpost runs a different build or has no shared terminal host. A second band tracks a home move.
  - `session.new` opens the launcher, which accepts `<machine>:<path>` to start shells and agents on that machine ([agent-launch.md](agent-launch.md)). In a shell on an outpost, `terminal.splitVertical` opens another shell on that same outpost.
  - Pressing "Reopen" on a closed session in the ledger resumes the session on its outpost ([ledger.md](ledger.md)).
  - On another computer, `attn enrollment join` makes that computer an outpost that dials the home. This setup is for a computer that the home cannot reach, such as a laptop. On that computer, `attn enrollment status` shows the connection and `attn enrollment leave` ends it.
  - In a shell, `attn home move` moves the home, `attn home status` follows the move, and `attn home rollback` undoes it.
- **Agents:**
  - An agent names a machine with `--host` on `attn terminal open` and `attn delegate` ([delegation.md](delegation.md)).
  - An agent on an outpost runs `attn` as usual, and the outpost forwards commands that belong to the home.
  - Agents run `attn home paths` and `attn home fix` to repair paths that a home move left behind.
- **Triggers:**
  - The home connects to each outpost on its own and reconnects after the connection breaks.
  - An update of the home also updates every outpost that the home can reach. When the new version cannot be put on one of them, the update stops before the home restarts. "Update without it", or `make install WITHOUT=<outpost>`, updates the rest. An update on a machine that dials its home updates the home and the home's other outposts.
  - The Notebook syncs in both directions while an outpost is connected ([notebook.md](notebook.md)).

The [guide to outposts](../../../../docs/guide/reference/using-outposts.md) and the [guide to moving the home](../../../../docs/guide/reference/remote-home.md) explain each step for the user.

## Differs

- **States:** an outpost is `connecting`, `connected`, `stalled` after 3 seconds of silence, `lost` after 60 seconds of silence or a broken connection, or `refused` when someone must act. A stalled outpost still accepts typing and receives what you typed once the outpost answers again. While an outpost is `connecting`, `lost`, or `refused`, attn sends no typing and does not send that typing later.
- **Messages:** messages to an agent on an unreachable outpost wait at the home ([inbox.md](inbox.md)).
- **Connection retries:** the home waits 2 seconds after the first connection failure and doubles the wait up to 128 seconds. After a refusal, the home waits at least 10 seconds. A machine that dials its home waits at most 30 seconds.
- **Connection direction:** when the home dials an outpost, the home installs and updates attn on that outpost. When a machine dials its home, that machine installs its own attn, and its row in **Settings → Machines** offers neither "Re-pair" nor "Connect in a terminal".
- **Removing an outpost:** when you remove an outpost, attn closes the outpost's terminals in every profile and leaves the files on the outpost. If the home dials the outpost, the home stops the outpost's daemon. If a machine dials its home, its daemon keeps running and that machine becomes a home of its own.
- **Add and Update:** if installing attn fails during add or update, the home does not try the install again until you choose "Update" or "Re-pair". The home never installs a build on a plain reconnect.
- **Names:** `home` always means the home, so no outpost can have that name. Machine names ignore case.
- **Profiles:** outposts belong to the home, so every profile sees the same outposts. Each terminal on an outpost belongs to the profile that started that terminal.
- **Crew:** the chief and crew run only at the home.
- **Harnesses:** each outpost uses its own harness executables and sign-ins. A plugin harness also needs its plugin at the home.
- **Flow:** in attention queue flow, an agent on an unreachable outpost keeps its row, marked offline, and does not count as waiting ([queue-flow.md](queue-flow.md)).
- **Moving the home:** before a move, the target outpost checks that it is signed in to GitHub with `gh` and can reach every other outpost that the home dials. A Linux target also checks that it keeps running after logout. A Linux home needs `--via` to move to an outpost that the home dials. Because only the CLI command accepts `--via`, the app on a Linux home cannot start a move to an outpost that the home dials.

## Traps

- A new outpost refuses agents until its first Notebook sync finishes. A shell starts sooner. Wait until `wsctl outposts` shows `in_sync` under `notebook`, not only `connected`.
- An outpost gets a new id when it first pairs, and it may get another id after Re-pair. Read the id and the key `settings.machine.<id>` after the outpost has connected.
- The home and the outpost need the same instance name. An outpost for a named instance keeps its data in `~/.attn-<instance>` and its programs in `~/.local/share/attn-outpost-instances/<instance>`, beside the user's own attn on that machine.
- Stopping the daemon on an outpost that the home dials does not take the outpost offline, because the home starts the daemon again within seconds. See [By hand](#by-hand) for how to take an outpost offline.
- Every check but the first turns the computer it runs on into an outpost with a stand-in for `ssh` and a separate home folder under `/tmp`. These checks need Linux, reach no other machine, and restart the instance's daemon before and after each check.
- Unless the home's daemon runs with `ATTN_SCRATCH_TOOL_HOME=1`, an outpost's daemon looks for Claude Code and Codex in the real homes of that machine's user. The instance shell sets `ATTN_SCRATCH_TOOL_HOME=1`, and the home passes that variable along with `ATTN_HEADLESS_TASKS` to the outpost. `outpost.sh` refuses an outpost without `ATTN_SCRATCH_TOOL_HOME=1`.
- `attn enrollment` answers for the machine where it runs. At the home, `attn enrollment` always says `home`.
- Never press "Move home to <machine>" for an outpost on a computer that the user works on. A move to a Linux machine installs a systemd unit for the user on that machine.
- The ledger's "Reopen" means resume.

## By hand

**An outpost for the steps below and in other cards.** On Linux, the outpost that `outposts.drive` creates works for most of those steps. Temporarily add this check at the end of `outposts.drive`, run it in a second shell with `drive outposts --only "hold an outpost"`, and create `/tmp/done` when you finish. Delete the check afterward.

```bash
drive "hold an outpost"
  paired
  mocks
  WITHIN=3600 there /tmp/done
```

`wsctl outposts` shows the outpost's name, with its home folder under `home`. `mocks` runs the mock agent on the outpost, and that mock agent reads its fixture from `work` inside the outpost's home folder.

**An outpost on a second machine.** These steps need a Linux machine that `ssh` can reach without prompts.

1. Add the outpost in **Settings → Machines**, or run `wsctl outposts --add <name> --destination <ssh-destination> --until connected`. Because the home builds attn for Linux first, the home needs Zig and Rust. Wait until the outpost's Notebook reaches `in_sync`.
2. Run `.agents/skills/drive-attn/scripts/outpost.sh <instance> <ssh-destination>`. The script installs the mock agent on the outpost as `claude` and `codex`, and prints the outpost's tool home.
3. To use real Claude Code or agy, pass `--sign-in claude` or `--sign-in agy` to `outpost.sh`. Set `ATTN_TEST_ACCOUNTS` to the command on the outpost that signs in a test account ([Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts)).

**Taking an outpost offline.** On the outpost, rename `~/.local/share/attn-outpost-instances/<instance>/attn` to `attn.away`, and run `ATTN_INSTANCE=<instance> <that folder>/attn.away daemon stop`. The outpost reads `refused`, its tiles say unreachable, and its terminals keep running. When you rename the file back, the home reconnects within about two minutes. The outpost that `outposts.drive` makes on this computer has a home folder of its own, which `wsctl outposts` shows as `home`. There, rename `<home>/../bin/attn`, and run `<home>/../in-box <home>/../bin/attn.away daemon stop`. Without `in-box`, the command stops the instance's own daemon. A machine that dials its home needs no renaming. It reads `lost` as soon as its own daemon stops.

- **Agent tools on an outpost:** this check needs a second machine with Claude Code signed in as described above. Start Claude Code on the outpost and ask the agent to add a note to a seed with the attn tool `attn_do`. At the home, `attn seed notes` shows the note under the agent's name, and `daemon.log` on the outpost has a line with `agent tools` for the call.
- **`ledger-resume` with a real conversation:** this check needs a second machine with Claude Code signed in. Run a turn with Claude Code on the outpost, close the session, and resume that session from the ledger. The conversation continues, and `attn session show` adds the new tokens to the earlier tokens. The checks resume only the mock agent.
- **An outpost on another build:** this check needs a second machine. Install a changed build at the home with `make install`. The output lists the outpost's row, and a shell on the outpost keeps its process ID while the outpost switches to the new build. The checks install only the build that the home runs.
- **A changed host key or a password:** this check needs a second machine where ssh prompts or refuses. "Connect in a terminal" opens a tile that shows what ssh asks or refuses. After a wrong answer, "Resume" on that tile runs ssh again in the same tile. The checks answer only the prompt for an unknown host.
- **The app on a machine that dials its home:** this check needs a second machine with the app installed. The app shows the home's desktops and names the home where the app would name this machine. When the home goes away, the app shows a "Lost" band. If the app starts without the home, the app shows "Can't reach". In both cases, the machine's own terminals keep taking typing.
- **A move of the home:** this check needs a second machine that you can spare, signed in to GitHub, with lingering turned on for its user. Run `attn home move --check` and then `attn home move`, adding `--via` when a Linux home dials the target. The band counts six steps, every terminal keeps its process ID, and `attn home status` on the old home reads `done`. Move the home back the same way from the new home.
- **Skill installs on an outpost:** a named instance installs no skills on its outposts ([delegation.md](delegation.md#traps)). To drive skill installs, take the outpost offline as described above. Before you rename the file back, run `attn.away daemon ensure` on the outpost with `ATTN_INSTANCE`, `ATTN_SCRATCH_TOOL_HOME=1`, `ATTN_AUTOMATION=1`, `ATTN_HARNESS_SKILL_SYNC=1`, and `ATTN_TOOL_HOME=<the outpost's tool home>` exported. The command must print `started`. When the command prints `already_running`, the home was faster and the outpost's daemon lacks these variables.
