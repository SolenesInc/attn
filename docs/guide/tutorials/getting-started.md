# Getting started

From a fresh install to your first agent.

## Before you install

You need:

- At least one agent CLI installed: Claude Code or Codex. Attn runs them as
  they are, so install and log into the one you use.
- The [GitHub CLI](https://cli.github.com/) (`gh`) 2.81 or newer, if you want
  the PR features.

## Install

### Mac (Apple Silicon)

Use Homebrew or the DMG. We recommend Homebrew.

```bash
brew tap solenesinc/attn https://github.com/SolenesInc/attn
brew install --cask solenesinc/attn/attn
```

Or download the DMG from the
[latest release](https://github.com/SolenesInc/attn/releases/latest), open it
and drag Attn to Applications.

To update:

```bash
brew update && brew upgrade --cask attn
```

The app tells you when a new release is out. When a new version needs to
upgrade the database, Attn first saves a snapshot in `~/.attn/backups/`. Attn
is designed to restart without interrupting you or your agents, so you can
update at any time.

To build from source instead, install the [build tools](#build-tools) and the
Xcode Command Line Tools (`xcode-select --install`), then follow
[Build from source](#build-from-source). On a Mac, `make` installs the app in
`~/Applications`.

### Linux

The Linux app is still in progress, and releases don't package it yet, so build
it from source. It runs on X11, and browser tiles are Mac only. We test on
Ubuntu 24.04.

Install the [build tools](#build-tools) and these packages:

```bash
sudo apt install build-essential pkg-config libfontconfig1-dev \
  libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev mesa-vulkan-drivers \
  libssl-dev desktop-file-utils xdg-utils
```

Then follow [Build from source](#build-from-source). On Linux, `make` installs
the app in `~/.local/share/attn` (`$XDG_DATA_HOME/attn` if you set it). Start
it later with `~/.local/share/attn/bin/attn-app`.

### Build tools

Building from source needs, on either platform:

- [Go](https://go.dev/dl/) 1.27.1 or newer.
- [Rust](https://rustup.rs/) through rustup. The repository pins the Rust
  version, and rustup installs it on the first build.
- [Node.js](https://nodejs.org/) 26 or newer.
- [pnpm](https://pnpm.io/installation) 9 or newer.
- Git and Make.

Three more tools are needed only in some cases:

- [Zig](https://ziglang.org/download/) 0.17, if the build can't download the
  prebuilt terminal library and has to compile it.
- [jq](https://jqlang.org/download/), for `make install` to build your
  outposts' Linux binaries while it builds the app. Without it, Update builds
  them.
- [Bun](https://bun.sh/), to run harness plugins written for Bun. See
  [Writing a harness plugin](../reference/writing-harness-plugins.md).

### Build from source

First install what your platform needs, as [Mac](#mac-apple-silicon) or
[Linux](#linux) lists. Then:

```bash
git clone https://github.com/SolenesInc/attn.git && cd attn
make
```

`make` builds the app and the daemon, installs them, and launches the app.
`make install` skips the launch. To update, pull and run `make` again. Source
builds don't check for releases.

#### Use what another machine built

Compiling is the slow part of `make`. When another of your machines has built
the same source, `make` can copy the finished daemon (`attnd`), command line
(`attn`), terminal host (`attn-pty-host`) and app (`attn-app`,
`attn-cef-helper`, `attn-module-check`) from it over ssh.

```bash
ATTN_BUILD_STORE=studio:.cache/attn/rust-builds make
```

The value is an ssh destination, a colon and the folder where that machine keeps
its builds. That is `~/.cache/attn/rust-builds` on Linux and
`~/Library/Caches/attn/rust-builds` on a Mac. Write the folder without `~/`: a
relative folder starts at the home folder there. ssh must connect without asking
for a password.

`make` asks only for install builds made from exactly your source. A Mac uses
programs built for a Mac, or link kits compiled on Linux that `make` links
locally. When the machine doesn't have a program or doesn't answer, or when
linking fails, `make` compiles it. For each program `make` asks for, it prints
a line that says which happened.

To have **Update attn** and outpost updates use that store too, export
`ATTN_BUILD_STORE` in your login shell's startup file and restart the daemon.

To keep a spare Linux machine's store filled with the newest `main`, run
[`buildahead`](../../../blood/buildahead/README.md). It builds only while the
machine is idle and yields when other work starts.

Attn removes a stored program after seven days without use, and older daemons
sooner when they take much space. On the machine that builds,
`ATTN_BUILD_STORE_LIMIT_GB=20` replaces both rules: it keeps all stored programs
together at about 20 GB and removes the ones unused for longest first.

## The home screen

Welcome to Attn! On first start, and once after each update that brings
something new, Attn opens **What's new**, a short tour of what changed. You can
replay it from the banner on the home screen, or with **What's new** in the
command palette (Cmd+Shift+K, Ctrl+Alt+K on Linux).

Then you see your home screen. Cmd+Shift+H (Ctrl+Alt+H on Linux) brings you
back to it at any time.

![The home screen, with the Chief at the top of the sidebar's Crew section, then your sessions grouped by state and your pull requests](../images/home-screen.png)

This is where you watch all your agents and your open PRs:

- **Sessions** lists every agent, grouped by state. Click one to go to it, or
  click **+ New** to start one.
- **Pull Requests** lists your PRs and the ones waiting for your review, with
  their CI status. This list needs `gh`.

Every profile also has a Chief, a crew member that keeps track of your other
agents, delegates work for you and journals your day in the Notebook. Read
[The Chief](../reference/chief.md) to set it up and see how it onboards you on
its first day.

The gear at the top right opens Settings (Cmd+, or Ctrl+Shift+, on Linux).

The sidebar on the left lists your desktops and the tiles on them. Cmd+B
(Ctrl+Alt+B on Linux) collapses and expands it.

## Start an agent

Cmd+N (Ctrl+Shift+N on Linux) opens the launcher: pick a harness or
**Terminal**, type a project or a path, and press Enter. The agent's tile opens
on the desktop you're on, beside the tile you're looking at, and shows its start
until the agent runs. Cmd+Shift+N (Ctrl+Alt+N on Linux) opens the agent below
that tile instead. Cmd+T (Ctrl+Shift+T on Linux) opens the same launcher with
**Terminal** picked.

## Know who needs you

Attn helps you run many agents in parallel at a low mental cost. It removes
every bit of friction it can, so you spend your energy on the decisions that
matter.

The most basic help is color. You don't need to jump between
agents to find out whether they need you. Scan the colored dots instead of
reading terminals. Attn tracks each agent's state and shows the state as a dot:

| Dot                 | State          | What it means                                                       |
| ------------------- | -------------- | ------------------------------------------------------------------- |
| 🟢 Green            | Working        | Busy. Leave it alone.                                               |
| 🟡 Amber            | Waiting        | It ended its turn asking you something, or it stopped on an error.  |
| 🟡 Yellow           | Needs approval | Blocked on a prompt you must answer, like a tool approval. Go answer it. |
| ⚪ Gray             | Idle           | Finished, with nothing to ask you.                                  |
| ⚪ Gray             | Recoverable    | Stopped, and Attn can bring it back.                                |
| 🟣 Purple           | Unknown        | Attn can't tell what the agent is doing, and the state may be an error. Hover the dot to see why. |
| An emoji            | Launching      | Starting up.                                                        |

The home screen groups your agents by the same states.

The colors work the same in desktop flow, which is the default, and in queue
flow. Queue flow adds one thing. It brings you the next agent that needs you, so
you don't have to decide which agent to go to next. You decide less and get more
done. See [queue](../reference/queue.md).

## Where next

You can now use Attn as a basic orchestrator. The next step is to get a lot more
done by orchestrating dozens of agents at the same time.

- Arrange your work on [desktops](../reference/desktops.md), and find, resume
  and close agents with [sessions](../reference/sessions.md).
- Hand work off to other agents with [delegation](../reference/delegation.md).
- Take on larger work with delegation roles:
  [building with roles](building-with-roles.md).
- Go further with the agent [queue](../reference/queue.md).
