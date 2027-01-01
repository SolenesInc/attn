# Using outposts

An outpost is another computer running Attn, such as
a Linux machine or a cloud VM, connected to your home: the home connects to it
over ssh, or it dials the home. Your home is the Attn
on the Mac where you use the app, until you move the home to an outpost, as
[Remote home](remote-home.md) describes. One home can connect to several
outposts.

Agents and shells on an outpost appear in terminal tiles beside your
local terminals. The tile header shows the outpost's name under the title, and
hides it on a narrow tile unless the outpost is unreachable.
Input, screen updates and terminal commands pass through your home. Agents
run on the outpost. The agents' state, turns, cost and PR links reach the Mac.
Markdown and editor tiles show a file from the machine that holds it. [Machine health](machines.md) shows how loaded each machine is.

## Add an outpost

An outpost is a Linux amd64 or arm64 machine that you can reach with your own
`ssh` command. Use the same destination in Attn, such as `ai-sandbox`,
`user@host`, or `ssh://host:2222`. Your OpenSSH configuration sets the route,
keys and known hosts.

Add installs your home's Linux build, `attn` and the shared terminal host
`attn-pty-host`, in the install folder:

- Default instance: `~/.local/bin`.
- Named instance: `~/.local/share/attn-outpost-instances/<instance>`.

The outpost needs `sh`, `uname`, `cat`, `mkdir`, `mv`, `chmod`, and `busctl`.

The home and the outpost use the same instance
name. A named home starts only its same-named instance on the outpost.

To add an outpost:

1. Run `ssh <destination>` in your terminal and answer any authentication or
   host-key prompts. Attn's background commands never prompt.
2. On the home, open **Settings → Machines**.
3. Under **Add a machine**, enter the **ssh destination** and click **Add**. Name is optional and defaults to the destination. The name `home`
   is reserved, and Attn refuses a name that another machine already has,
   ignoring case.

Attn starts the daemon over ssh and keeps it running when ssh disconnects.
The machine must have logind's `KillUserProcesses` off, or Attn refuses and
tells you which setting. No systemd service or root access is needed.

Adding an outpost finishes when the two daemons pair for the first time. After ssh authentication succeeds, Attn finishes the installation on the next connection attempt. If a home restart interrupts the Add, the Add continues when the home starts again. If the installation fails, the row shows the reason, and Attn waits for you to choose **Update** or **Re-pair** on the outpost's row before it tries another install.

The first connection pairs the daemons. The home remembers the outpost's
identity, and the outpost accepts only that home until you release it. The
outpost proves its identity with a post-quantum ML-DSA-65 key. A machine
paired by an older build moves to that key on its next connection once both
run a build that has it, without re-pairing.

## Join a home from the outpost

A machine that the home can't reach with ssh, such as a laptop behind NAT or
often asleep, can join the home by dialing it.

1. Install attn on the machine yourself. The home never installs or updates it.
   The home's `attn` must be in its install folder or on the `PATH` of a
   non-interactive ssh login.
   Each build you install on the machine also updates the home; see
   [Update the home from the machine that dials it](#update-the-home-from-the-machine-that-dials-it).
2. Run `ssh <home-destination>` once and answer any prompts.
3. On the machine, run `attn enrollment join <home-destination>`. It waits for
   the first dial and prints the result. Run it again to dial at once.

The first connection pairs both sides. The home lists the machine under its
short host name, or under the name you pass with `--name`, and shows it as lost
while it isn't dialing. The machine dials while its daemon runs. After a failed dial it waits longer each time, up to 30 seconds,
and it dials at once when it wakes from sleep. `attn enrollment status` on the
machine shows the dial as `dialing`, `bridged` or `refused`, with the last
error. The home refuses a dial while it is itself an outpost of another home,
while it already has the machine as an outpost it dials, after you
removed the machine, and when the machine's name is `home` or one another of
its machines has, ignoring case. A machine on the same computer as the home has
the home's host name, so join it with `--name`.

A machine that is its own home and has open sessions refuses to join, and lists
them. Close them first. While it is enrolled, its own outposts wait. After
`attn enrollment leave`, its sessions, Garden and settings read as they did
before it joined, and it connects to its own outposts again.

The app on that machine connects to its own daemon, which passes it to the
home. The app shows the home's desktops, queue and Garden, and you use the
home's terminals and its other outposts from it. `attn` on the machine still
talks to its own daemon.

That app shows the home's machine where it would show This Mac: on tiles, in the
launcher and in the palette (Cmd+P), and `home:` means it. Links and Cmd-clicked
paths to files on the home open here too: markdown, pictures and text open in
Attn, and Attn first copies a file that opens in another app to this machine.
This machine's copy of the Notebook holds the seed's files, so **Open in default
app** and **Reveal** use that copy, and copy the file from the home while it
hasn't synced. **Open in editor** in a home shell says which machine the folder
is on and opens nothing here. **Move out** on a seed's file, and
**Move into seed** or **Copy into seed** with a file you choose, move the file
between the seed and this machine's disk. **Browse** beside a folder the home
reads, such as the projects folder, the Notebook folder, a plugin's source, an
automation's folder or the editor tile's root, lists the home's folders in place
of this machine's dialog: **Enter** chooses the highlighted folder, **Tab** opens
it, and the first row is the folder typed.

Terminals start on the machine as on any outpost: pick it in the launcher, or
pass `--host` to `attn terminal open` or `attn delegate`. An `attn://spawn`
link opened on the machine starts its agent there. The app reaches the
machine's own terminals through the machine's daemon, not through the home, so
they echo at local speed.

While the machine can't reach the home, its own terminals keep working. If the
app lost the home after showing it, it keeps the desk under a **Lost** band with
the home's name. The machine's terminals still take typing, and you can move
between them; a popped-out one keeps its window. The home's tiles keep their
last screen and say typing is not sent, and the home's popped-out tiles hide. If the app starts
while the home is unreachable, it shows **Can't reach** with the home's name and
the reason. When the machine has terminals of its own in the profile the app
last showed, they show live in one row, and the sidebar says what waits for the
home. Until the home answers you can type in that row, but you can't split,
move or close its tiles. Without such terminals, or on the app's first launch
with this home, the app shows only **Can't reach**. Either way, the app
connects by itself when the home answers, and the home's desktops replace the
row, with each terminal once. Press **R** or click **Retry** to dial at once.

Attn never installs, updates or re-pairs a machine that dials the home, and
can't connect to it in a terminal. Update attn on that machine. Its row offers
no **Re-pair**, and **Update** and **Connect in a terminal** refuse and say so.

## Update the home from the machine that dials it

Installing a new build on the machine that dials the home updates the home and
the home's outposts to that build. `make` and `make install` on the machine do
it, and so does **Update attn** in the app or the command palette on a machine
built from source, after it builds origin's `main` in the machine's checkout.
The update goes in this order:

1. The machine sends the home's Linux `attn` and `attn-pty-host` over ssh,
   with the binaries for each platform the home's outposts run, and asks the
   home to stage the build on its outposts. Every machine still runs the old
   build, and the home and its outposts hold the new one beside it.
2. The home switches its binaries. Its daemon keeps running.
3. The machine installs the build and restarts. At the machine's next dial the
   home restarts on the build and switches its outposts, one attempt each.

Running shells keep their processes. With no daemon running, `make install`
installs the build on the machine alone.

When ssh can't reach the home, the machine installs the build alone and the
home's row says unreachable. The machine then updates the home and its
outposts when the home answers again, the same way. It does so once for each
build you install, and only when the home still runs the build the two last
shared. A home on a build from before this staging updates without its
outposts, which then wait for **Update outposts**.

A machine built from source builds the binaries itself, so it needs the same
Zig and Rust targets as a home built from source. While the home is away, it
builds the platforms the home last reported. When the home later updates an
outpost on a platform it has no build for and the machine that holds the
source is away, the update of that outpost fails, says which machine that is and
installs nothing.

The app shows the run in the banner and **Settings → Updates** from the start
of staging, and the banner also shows the build that **Update attn** starts
with. The run has a row for the home, one for the machine and one for each
outpost, each with its own action. While the home refuses the machine's build,
the app shows both builds and offers the machine's update of the home with its
action, in one band over the desk, or on **Can't reach** when the app has no
desk to show. `attn update status` on the machine prints the same rows.
A failed row gives one reason with its cause:

| Reason | Meaning |
| --- | --- |
| no build | The build could not be made or downloaded. |
| unreachable | ssh could not reach the home. |
| refused | The home rejected the build, for example because its database is newer or its platform is not Linux amd64 or arm64. |
| not back | The home switched to the new build and did not connect again in time. The message goes away by itself once the home connects on that build. |
| interrupted | attn on the machine restarted before the update finished. Once the home answers, the row shows what the home runs, with **Update** when the builds still differ. |
| behind | The home runs a newer build. The row opens the home's release, copies the command that builds its commit, or, for a build from a changed worktree, says to build it there. |

Every reason but not back leaves the home on its old build. A failed update
does not try again, even when the machine reconnects. An outpost the run left
on its build keeps the build it runs and offers **Update outpost**. When the home runs a
build the two never shared, nothing installs. `attn update status` on the
machine answers while the home is unreachable.

## Read and change settings

Home settings, such as model defaults and automatic settlement, apply on every
outpost. Each outpost keeps a read-only copy and reads it locally, including
while the home is unreachable. `attn settings set` on an outpost changes a home
setting at the home. The copy updates when the bridge delivers the change.
`attn settings list` marks the outpost's home settings `set at the home`.
Profile settings, such as a profile's Notebook folder `notebook.root`, live
only at the home. On an outpost, `attn settings get notebook.root` refuses and
points there, and `notebook.root.effective` points to this machine's copy.

Machine settings describe one computer: harness executables, the projects
folder `projects_directory` (`~/projects` unless set), the terminal backend,
worktree sweep, the memory limit of each agent (`agent_memory_limit`), the editor
command, whether the editor runs in a terminal, and the Quick Capture shortcut. A switch that turns an attn feature on or off is
never a machine setting: the home decides it. Changing a machine setting on an
outpost changes only that outpost. On a machine that dials its home, the app
reads and saves the editor command, **Run editor in a terminal**, and the
Quick Capture shortcut on this machine's own daemon. Computed machine values,
such as harness availability and connection status, also describe the computer
where you read them.

In **Settings → Machines**, each machine's **Details** show its projects folder.
Press **P** or click **Change** to edit it while that machine is connected. A
disconnected machine shows the folder it last reported, and the home picks up
changes made on that machine when it next connects.

After `attn enrollment leave`, the machine uses the settings it had before
pairing. You can read home settings while offline, but you can change them only
when the home is reachable.

## Update outposts

When an outpost runs another build, choose its row and **Update**, or press U,
or choose **Update outposts** in the banner. Update also retries a failed first
install when nothing is installed yet. The banner and the row show each step
from the moment you choose Update until the outpost runs the home build or the
update fails with its reason. While an update runs, choosing Update again joins
it instead of starting another. While an update of the home brings an outpost
along, neither the banner nor the row offers **Update** for it.

The home connects over ssh, gets its matching Linux `attn` and
`attn-pty-host`, sends them, verifies them, and reconnects. A home built from
source cross-compiles both, so it needs Zig and Rust with the outpost's Linux
target, such as `rustup target add x86_64-unknown-linux-gnu`. When you choose
Add or Update, the home builds them unless `make install` already did
([Update the outposts with make](#update-the-outposts-with-make)). The first build takes about a minute. Later builds reuse Go's build cache and
rebuild the host, which takes about 30 seconds. If either binary can't be
downloaded or built, the update fails with the reason and installs nothing. A
failed build shows the compiler's error in the banner, and **Details** gives the
file under the home's data directory that holds the build's whole output.
Running shells keep their processes. Each old binary
stays beside the new one as `attn.previous` and `attn-pty-host.previous`. Attn
refuses the installation if the outpost's database needs a newer build.

The outpost then restarts attn, which can take minutes on a busy machine or
with a large database. As long as the outpost answers that attn is still
starting, the update waits for it, for up to 30 minutes. If the outpost does not
answer for 2 minutes, or attn is still starting after 30 minutes, the update
says so and offers to update the outpost again. If the outpost connects on the
home's build later, the message turns into a success by itself.

To see where a terminal runs, type this in it:

```sh
sh -c 'ps -o comm= -p $(ps -o ppid= -p $PPID)'
```

It prints `attn-pty-host`, the shared terminal host where every terminal
runs.

After pairing, a reconnect never installs a build. If the installed build
differs or is missing, the row shows why and offers Update.

An outpost can run the home's build without `attn-pty-host`, for example when
you installed `attn` there yourself. Add installs both binaries on such a machine.
If an outpost is already paired, its row says the shared terminal host is not
installed and offers **Install shared terminal host**, and the banner offers
**Update outposts**. Until then, new terminals on it fail to start, and the
error says to update the outpost from its home. Installing the host restarts the outpost's daemon so the daemon finds it.
Running shells keep their processes.

Keep the data folders, because they hold the pairing identities and work. To return to an older build after a build migrated the database, you may need to restore a backup with `attn db restore`.

### Update the outposts with make

`make` and `make install` on the home update its outposts with it. While
`make` builds the app, it also builds the Linux binaries for each platform an
outpost reported since the home last started. Each build writes its log to
`dist/outpost/<arch>.log`. With `V=1`, `make` prints that path. If a build
fails, `make` prints the path and the end of the log. Then the home takes the
build the way **Update attn** does: it stages
the build on every reachable outpost at once while the home keeps running,
restarts on the new build, and switches each outpost. An outpost that can't be
reached is skipped and keeps its build until you choose **Update**. An outpost
is offline while the home restarts, a few seconds, and while its own attn
restarts, which [can take minutes](#update-outposts). `make` prints each
outpost's row as it changes, the same rows **Settings → Updates** shows, and
ends when the run does.

If staging an outpost fails, the run stops before the home restarts. `make`
fails and tells you which outpost, and the home keeps its build. To update without
that outpost, run `make install WITHOUT=<name>`, with the outpost's name as the app
shows it, and update it later with **Update**. `make install` reopens the app only
when it was running.

`make install` installs the build itself, as it did before, when the home runs
no such update: with no daemon running, when the change touches only the app,
which the outposts don't run, and in the cases `attn update start --help`
lists. With no daemon, it builds no Linux binaries, and the outposts wait for
**Update outposts**.

## Open a shell on an outpost

From an Attn agent at the home, run:

```sh
attn terminal open --host ai-sandbox
attn terminal open --host ai-sandbox --cwd /home/user/project
```

The first command starts in the outpost's home directory. An outpost agent's
`attn terminal open` defaults to its own machine and directory. Use `--host home`
to open a shell at the home. `--cwd` takes a directory on the target machine.
The shell opens at the end of the row, and focus stays
where it was. Read it and type into it with `attn terminal read`, `run`, and `send`,
using the terminal id printed by `open`.

In an outpost shell, Cmd+D opens another shell on the same outpost, in the
original shell's start directory.

A lost connection leaves the shell running. After the connection returns, the screen comes from the outpost again. Shells also survive a restart of either
daemon. If the shell process on the outpost is gone when the daemons
reconnect, the home marks the shell recoverable. **Resume** starts a new shell
in its place.

An `attn` command in an outpost shell or a plain SSH shell reaches the home
through the outpost. [Garden](delegation.md) commands and document
subscriptions use the home's records. Hooks run on the outpost, and the command reads and changes machine settings there. If the home is unreachable, the command fails
immediately and tells you which home. If the bridge is lost during a command, the
error reports that the command may have run.

`attn open notes.md` from an outpost agent, and a markdown file the agent sends,
open a markdown tile that reads and edits the file directly on the outpost,
saving back through the same hash-checked write path as local external markdown
tiles. Edits on the outpost
reach the tile, and its relative images load from the outpost. A link to
another markdown file opens that file from the outpost, and a link to any other
file opens as described below. A file with the same path on the Mac is never
shown. Annotations in these tiles belong to the outpost's file, apart from any Mac
file with the same path.

Markdown files an outpost agent sends or edits show in the palette (Cmd+P),
also those from while the outpost was away, and open on the outpost. Each row
shows its machine, This Mac included. **Tab** lists one machine's files at a
time, This Mac first and then each outpost, its name in the field, and
**Shift+Tab** goes back. **Backspace** in the empty field lists every machine
again. While one machine is listed, a path that starts with `/` or `~` browses
that machine. The outpost checks its files on its own disk, so a file deleted
there leaves the palette. While the outpost can't be reached, its files stay
listed, marked offline, and don't open.

Other files on an outpost open from a link or a Cmd-clicked path too. A picture
opens in Attn's gallery. Text and code open in an editor tile, at the line the
link gives, such as `main.go:42`. The tile's header shows the machine and the
folder, and your edits save to the file on that machine. If the file changed
there since you opened it, Attn doesn't save over it: choose **Reload from
disk** or **Overwrite anyway**. On the Mac, an MP4, MOV, or M4V [recording](desktops.md#recordings) plays in
Attn from the outpost with no copy first. A [module](modules.md) opens a file on
an outpost the same way, running its program there next to the file. Attn copies
any other file to your computer first, read-only: a PDF, a `.webm` video, or a
video on Linux opens in the system app, and a file Attn knows no app for is
shown in its folder. **Open in editor** on an outpost's folder still fails and
tells you which outpost. With an outpost shell in front, the editor tile and the
palette (Cmd+P) start at your notebook root.

Attn keeps a copy at the home of each file that an ask links, and of each file
that an agent links in a chat, up to 256 MiB a file. While the outpost can't be
reached, or after the file is deleted, the link in that ask or chat opens the
copy, read-only, and Attn says when the copy was made. Otherwise the link opens
the file as it is now. A copy leaves 7 days after you last used it, but the
copies of an open ask stay until you answer it. To make room, Attn removes the
copies used longest ago first, and those of open asks last.

## Run agents on an outpost

Install and log in to Claude Code or Codex on the outpost. Each machine uses its own harness executable and credentials, because harness executables are machine settings. See [Read and change settings](#read-and-change-settings).

Attn starts a harness on an outpost when that outpost offers it, and refuses
the start, saying which outpost, when it doesn't. An outpost offers the harnesses
it finds, the same way the home does. A plugin harness also needs its plugin at
the home, because the home builds every launch.

An agent starts on an outpost once the first sync of its profile's Notebook
folder finishes. Attn refuses an earlier start and tells you the folder and the
remaining work. From a home agent,
delegate onto an outpost with:

```sh
attn delegate --seed s-example --role builder --host ai-sandbox \
  --cwd '~/project' --new-worktree --branch feature-x --from main
```

The target machine expands and checks the directory, refs and worktree path, and
creates the worktree. An outpost agent uses `--host home` to delegate at the
home. Attn refuses an unknown or unreachable host before it accepts the
delegation. After a home restart, Attn resumes an accepted delegation on the
same machine and path. If that outpost is offline, the accepted operation waits
until the outpost returns. `attn delegate status <request-id>` shows the host
the operation is waiting for. Removing that outpost fails the waiting operation.

Use `--repo acme/shop` in place of `--cwd`: the outpost finds its clone of the
repository, or clones it into its projects folder.

Without `--host`, a delegation follows the routing on the nearest agent up its
agent chain, or else `delegation.routing`. Because `delegation.routing`
defaults to `here`, delegations stay on their agent's machine until you choose
another routing. A routing can be `here` (the delegating agent's machine),
`auto`, a machine, or a group. `auto` picks the reachable, unstrained machine
with the fewest agents per core that offers the harness, and a group picks the
same way among its machines. `--host` takes the same values and also sets the
routing for the delegate's own delegations. Run
`attn session routing <session> <routing>` to set a routing on one agent and
its chain, or `--clear` to remove it.

The app shows these routing controls once the home has an outpost.

- The Machines tile's **New delegations →** menu at the tile's foot sets
  `delegation.routing`. Press **⌥R** (**Ctrl+Alt+Shift+R** on Linux) in the
  tile's filter to open it. On a machine's card, **Send new agents here**
  chooses that machine.
- **Route `<agent>`'s delegations…** in the command palette sets the routing of
  the agent on screen, as `attn session routing` does. ✓ marks the agent's own
  routing, and **Clear** removes it so the agent follows the chain above it or
  the global choice.
- An agent's header reads `delegates → <routing>` when its routing is neither
  `here` nor the machine the agent runs on and the tile has room. Its
  agent chain shows the routing and says whether it was set on that agent,
  inherited from one above it, or is the global choice.
- **Settings → Machines** puts a machine in groups. Press **G** on its row, or
  click **Change** beside **Groups** in its details, type the groups separated
  by commas, and press **Return**. An empty list clears them. A group's name
  cannot be `here`, `auto`, `home`, or a machine's name.

Unless `--host` gives a machine, routing moves only a delegation that gives a
repository: `--repo`, or `--cwd` with `--new-worktree --from` a remote-tracking
ref such as `origin/main`. Any other delegation stays on the delegating agent's
machine. `--host here` and `--host <machine>` ignore a repository's pin.
Otherwise, a repository pinned to a machine runs there for `--repo`, and for
`--cwd` with `--new-worktree --from` a remote-tracking ref when routing is not
`here`. The delegation's result shows the routing, where it came from, the
machine, and why:

```text
delegation.routing auto: 0 agents on 4 cores. oma has 1 agent on 4 cores. south is strained: memory pressure 31
```

When you start on a repository from the launcher without choosing a machine,
the launcher follows `delegation.routing` if it is set to a machine or a group.
With `here` or `auto`, the launcher picks among all machines. A repository's
pin wins over `delegation.routing`.

When you remove a machine, or remove the last machine from a group, Attn clears
any routing to that machine or group. Attn updates both `delegation.routing` and
individual agents, so you don't need to change any agent yourself. If
`delegation.routing` was set to that machine or group, `delegation.routing` returns
to `here`. Each affected agent then follows the nearest routing up its
agent chain, or else `delegation.routing`. In **Settings → Machines**, Attn
shows what will change and asks you to confirm before it removes the machine or
saves **Groups**.

On the Mac, you can settle, snooze and unsnooze the agent's turn, read the
agent's assistant messages and transcript, and reload the agent's current
conversation. Harness commands such as `/clear`, `/new` and `/resume` keep the
conversation chain and each session's cost. The agent's `attn` commands reach
the home through the outpost's daemon.

A closed session's ledger row shows its outpost. **Reopen** in the Sessions
ledger, or `attn session reopen <id>`, resumes the session's conversation on
that same outpost with its cost continuing. If the session's worktree was
deleted, the ledger can offer to recreate the worktree on that outpost, fetching
the branch first when needed. Attn refuses to resume a session whose outpost is
unreachable or removed, and tells you which host.

A seed whose closed session ran on an outpost offers **Resume** on the seed's
page, and the button shows the outpost.
`attn seed show` prints a `resume` line that shows the outpost. If the session's
directory or conversation is gone, Resume says which and where, and leaves the
seed as it was. While the outpost is unreachable, the seed page dims the button,
which says why when you hover over it or Tab to it, and offers it again when the
outpost returns. **Handover**
asks where the new agent should work and starts it on the home.

The Chief and the rest of the crew run only at the home. Attn refuses to start
or hand off a crew member on an outpost, and the refusal says why.

Outpost conversations have no kept copy at the home. If the harness deleted the conversation, Attn says the conversation is no longer in storage when you resume it. Transcript
reads go to the outpost, so they need its connection.

## Start on an outpost from the launcher

With an outpost added, [the launcher](sessions.md#opening-an-agent) starts
agents and shells on any machine.

Each repository appears once, without a machine name. Folders outside a
repository show no machine either. When two machines have the same path, the
list shows one row and **Enter** starts on the machine where it was used last.
Press **Enter** on a repository to let Attn pick a machine, or press **→** or
**Tab** to pick one yourself. In that list, **Cmd+P** (**Ctrl+Shift+P** on
Linux) pins or unpins the repository to the selected machine. See
[Opening an agent](sessions.md#opening-an-agent) for how Attn picks a machine
and why pinning matters.

A machine path gives a machine and a place on it, as ssh writes it:
`<machine>:<rest>`. A path starting with `~` or `/` without a machine means the
home's machine. A search without a machine covers every machine, while `home:`
targets the home's machine (This Mac, unless the home runs on another machine).

Attn reads machine names by one rule everywhere: in the launcher, in `--host` on
`attn terminal open` and `attn delegate`, and in a bed's repository machine
paths. Names match whole and ignore case, so names with `@` or `:` (such as
`user@host`) work as typed, and an outpost's id works too. The home's machine
answers to its short host name and to `home`, even beside an older outpost named
`home`. If two machines share a name from an earlier Attn, commands refuse that
name with both ids. The launcher lists both and inserts the chosen outpost's id,
or `home:` for the home.

- `ai-sandbox:~/projects/` lists folders on `ai-sandbox`. Any path starting with
  `~` or `/` after the colon browses folders on that machine.
- `ai-sandbox:attn` searches your repositories and `ai-sandbox`'s recent
  folders, and starts on `ai-sandbox`. If `ai-sandbox` has no clone of the
  repository, the row marks it **clone** and **Enter** clones it there first.
  Typing `ai-sandbox:` alone lists `ai-sandbox`'s recent projects.
- Typing the start of a machine's name, such as `ai`, offers that machine.
  **Tab** or **Enter** completes `ai-sandbox:~/`.

While you browse an outpost, a line under the field shows its state: `asking
ai-sandbox for ~/projects/ · 120 ms`, `~/scratch is not on ai-sandbox`,
`ai-sandbox unreachable · folders as of 3m ago`, or `ai-sandbox unreachable · no
folders cached for ~/projects`. When a folder is missing on that machine, the
launcher checks your other reachable machines and adds a row such as
`~/scratch/ is on This Mac`. **Enter** switches the field to that machine.

When the launcher opens, it asks each reachable outpost for its home folder and
the parent folders of its recent projects, keeping those listings until the
launcher closes.

The launcher refuses a start on an unreachable machine, or with a harness that
machine lacks, and shows the reason. A start on a stalled outpost waits. Press
**Esc** to close the launcher and let the start finish in the background.

## Notebook sync

Pairing an outpost starts two-way sync of every Notebook folder the home's
profiles use. A profile uses its `notebook.root`, or `~/attn-notebook` when
that is blank. Profiles on the same folder sync it once.
The outpost keeps a copy of each folder at `~/attn-notebook-<name>-<key>`.
`<name>` is the folder's name at the home, lowercased, and `<key>` is 8 hex
digits derived from the folder's path at the home. A non-default instance puts
its name after `attn-notebook`. An agent on an outpost works in the copy of its
profile's folder, and `attn settings get notebook.root.effective` inside that
agent prints the copy. Files edited, created or deleted on either machine reach
the other. Knowledge notes and seed files stay ordinary files you can read
and edit with native tools. Append journal entries with
`attn journal append --entry '<text>'`, so concurrent appends share the home's
writer and date.

Before a folder's first sync, Attn moves a non-empty outpost copy it has no
index for to `<copy>.before-sync-<date>`. The outpost row shows that saved
folder. The home supplies the initial contents. Later connections resume from
the existing index.

You can change a profile's folder while paired. The new folder syncs into its
own copy. The old copy keeps its files and stops syncing. If you later point the
profile back to the old folder, Attn moves the old copy aside and syncs it fresh,
as on a first sync.

Each folder syncs on its own, so one can't hold another. Attn refuses to set a
profile's folder inside or around another profile's folder, or inside or around
the default folder, even when no profile uses the default folder now, because a
new profile starts there. It refuses whether or not an outpost is paired. The
refusal lists both folders and the profile involved, and the folder stays as it
was.

In **Settings → Machines**, an outpost's **Details** show its Notebook state:
first sync, syncing with the items left, in sync, or the error and its
reason. They show the state of the folder furthest from in sync, with an error first.
The counts add up every folder that syncs, and each error starts with its folder's path at
the home. The item count appears
once the remaining work is known. The details also show a count of conflict copies.
Sync keeps both versions of concurrent edits, as the original and a
`*.sync-conflict-*` copy. For each new conflict copy, attn sends a notification
at the home to every profile that uses the folder. The notification shows the
original and the copy, and other profiles never see it. Compare the files, merge
the content you need, and remove the copy to clear the count. Attn moves a file that a sync deletes or
replaces on the receiving machine to `<data-dir>/notebook-trash/` and keeps it
there for 30 days. The trash holds each replaced version. When the name is
already taken there, the next version gets the time in its name.

The home and an outpost sync only while both run the same build of attn. When you
update one before the other, the files of both machines stay as they are, and what
you change meanwhile syncs once both are updated. Update the machines right after each other when
you leave attn 0.20.0 or older. Until an outpost shows in sync again, a file that you delete
there can come back, and an edit there can become a conflict copy.

From an outpost shell, `attn seed attach <seed> --path <file> --move` or
`--copy` reads that outpost's file and replaces the seed's file of the same
name, if the seed has one.
`attn seed detach <seed> --path <filename> --to <destination>` writes the file
to the destination on that outpost. Each command waits for the matching change
at the home before returning, so a following check report can give the seed file
as evidence. `attn seed check report <seed> <C#> --evidence <file>` from an
outpost shell copies that outpost's file onto the seed before it records the
report. The copy replaces a file on the seed only when an earlier report on that
check copied that file there and the seed's file is still that copy. A report
whose copy would change any other file is refused. If the sync fails, the error
says what is left to sync. After you fix the failure, retry the same command.
`attn seed show <seed>` prints the seed's folder on the machine you called
from.

The machine-local `.attn` folder, atomic-write and seed-transfer temporary files,
and `.DS_Store` do not sync. Other dotfiles remain content. Attn writes its
marker under `.attn` and adds no `.stfolder` or `.stignore`. If the marker or root
is removed later, sync stops with an error instead of spreading deletions.

The sync engine runs at the home while a paired outpost remains.
On an outpost it runs while enrolled, including while disconnected. Removing an
outpost drops that device from the home. `attn enrollment leave` stops the
outpost's engine and drops the outpost's index, and keeps the files of each
copy. At the next pairing, Attn treats each copy as a first sync again. On the
outpost, `attn settings list --all` includes `notebook_sync_state` and
`notebook_sync_last_error`.

## Show the host in your prompt

Outpost shells have `ATTN_HOST` set to the outpost's name. In home shells, `ATTN_HOST` is
unset. Add `$ATTN_HOST` to your prompt, or use this Starship configuration:

```toml
[hostname]
ssh_only = false
detect_env_vars = ["SSH_CONNECTION", "ATTN_HOST"]
```

The hostname then appears over SSH and inside an outpost shell. It stays
hidden in a local shell. `ssh_only = true` does not detect `ATTN_HOST`.

## Work while an outpost is offline

A terminal is offline when its outpost's connection is lost or refused. Each
offline terminal stays in place. In the sidebar, its state dot becomes
hollow and crossed, and its row has a faint red tint.
A strip over the terminal shows "<name> unreachable · typing is not sent" without
changing the terminal's size. Attn does not send typing or resizes, and refuses
immediately to close, split, kill or reload a live terminal, saying which outpost.
A stopped, recoverable agent still allows record-only close, rename and
priority changes.

Offline agents keep their queue rows, marked, below the agents you can reach, but Next, automatic advance and Cmd+J skip them. The waiting counts leave them out and count them apart, as in "2 waiting · 1 unreachable". Attn hides the actions Settle, snooze, unsnooze,
cancel countdown and submit annotation. A running auto-settle countdown shows
frozen, and the assistant window shows the unreachable outpost. Rename and
priority remain available.

Messages and rings to an offline agent queue durably at the home. The sender
gets a receipt that shows the outpost. When the outpost reconnects, delivery resumes
at a safe prompt, with the usual protection for a recently typed draft.

While the home is connecting to an outpost, each tile shows
"Connecting to <name> · typing is not sent". The tiles show this message after the home
starts, when you add or re-pair an outpost, and while an outpost answers that
attn is still starting. The
terminal's sidebar, queue, and Home rows keep their usual appearance.

A stalled outpost's tiles show "<name> not responding". The connection stays open and still sends typing, without waiting for earlier keys to be answered. If the connection ends before a key's answer arrives, Attn cannot tell whether that key ran, and the tile does not flash for it. Attn may have handed that key to the bridge, so the key can still reach the outpost when the outpost comes back. Look at the shell before you retype.

A tile flashes red for a key only when Attn refuses the key before handing it to
the bridge, or the outpost answers with an error. The tile shows how many keys
may not have been sent, and clears that message when a key you type is sent
again. Attn never retries a key.

While a terminal is offline, an open tile keeps its last screen. If you switch desktops or restart the app, the tile instead shows an empty terminal with a note that the screen is on the outpost. When the connection returns, the tile attaches and shows the current screen.

## Connection states

| State | Meaning |
| --- | --- |
| connecting | The home is connecting to the outpost, or the outpost answers that attn is still starting. |
| connected | Each side receives the other's messages. |
| stalled | Nothing heard for 3 seconds, usually a brief network problem. It returns to connected on its own. |
| lost | Nothing heard for 60 seconds, or no connection. The side that dials keeps trying. A machine that dials the home shows lost until it dials. |
| refused | Attn won't connect until you act. The error says why. |

The last error stays on the outpost's row until it connects again. On the
outpost, `attn settings list --all` shows its side: `outpost_state`,
`outpost_home` and `outpost_last_error`.

## When an outpost is refused

| Refused because | What to do |
| --- | --- |
| the home and the outpost use different instance names | Start an outpost with the same instance name as the home. |
| the home and the outpost run different builds | Choose **Update** on the outpost's row or **Update outposts** in the banner. |
| the outpost changed host key or daemon id | Someone reinstalled the outpost or replaced its data folder. If you expect that change, choose **Re-pair**. |
| the outpost is paired to another home | This home installs nothing there, even when the outpost's build differs. Run `attn enrollment leave` on the outpost. This home pairs on its next try. |
| ssh needs a host-key answer, passphrase, password, 2FA, or security-key touch | Choose **Connect in a terminal** and answer ssh there. When it succeeds, the outpost connects automatically. Close the terminal with Cmd+W. |
| ssh says the machine's host key changed | Choose **Connect in a terminal** to read ssh's refusal. Check the machine's identity and follow ssh's message to fix your known hosts before trying again. |
| it is the same outpost as another row | You added it twice under two destinations. Remove one. |

The row shows ssh's error verbatim. **Connect in a terminal** opens a focused
terminal beside your active tile on the home. Background connection attempts
pause while you answer. The terminal stays open so you can read the result.
If ssh failed, **Resume** on that terminal runs ssh again in the same tile.
Once the outpost connects, nothing is left to answer, and **Resume**
reports that.

## Remove an outpost

**Remove** closes the outpost's terminals across all profiles. Over ssh, Remove
releases the outpost's enrollment to this home, stops the outpost's daemon for
the home's instance, then exits that outpost's ssh master and removes the row.
An outpost enrolled to another home keeps its enrollment and its running daemon. The same holds for an outpost for which this home's Add was refused. Remove keeps the
binaries, their `.previous` copies, the data folder, and the Notebook folder on
the outpost.

With terminals, the row offers **Remove and close N terminals** or **Cancel**.
If any routing points to the outpost or a group that ends with it, Attn clears that
routing itself, including on individual agents. The row says so and asks you to
confirm, with **Remove anyway** or **Cancel** when there are no terminals.
Otherwise, with no terminals, Attn removes the outpost immediately. While the
outpost isn't connected, **Remove and forget N terminals** closes only their
tiles at the home, and the row says what keeps running there. If ssh cannot
reach the outpost, set the matching `ATTN_INSTANCE` there and run
`enrollment leave`, then `daemon stop`, with the outpost's binary.

For a machine that joined by dialing, **Remove** closes its terminals and its
bridge and removes the row, without running ssh to it. While the machine isn't
connected, its daemon and the shells this home started there keep running. At
its next dial, which may be when it wakes, the home refuses it, and it leaves
the home, stops those shells and becomes its own home again. To end that
sooner, run `attn enrollment leave` on the machine. Run there first, `leave`
stops the dialing, and the row stays at the home as lost until you remove it.
