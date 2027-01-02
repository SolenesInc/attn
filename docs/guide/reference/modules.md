# Modules

Modules change what Attn can do, without rebuilding the app. A module does one of
two things, or both:

- **It expands Attn** with something Attn does not have. For example, a module
  can add a tile that tracks your team's open deployments.
- **It replaces built-in behavior** with yours. For example, a module can group
  the agents on Home the way you work, or open `.csv` files in a table.

Replacing is always your choice, and Attn's own version stays there to go back
to. Attn builds some of its own parts as modules too, so you can start from one
of those instead of from nothing. What modules can add and replace grows with
Attn.

You can write a module yourself, install one that somebody else wrote, or ask an
agent to build or change one for you.

## Home is made of modules

Home is a desktop built from three built-in module tiles: **attn**,
**Sessions**, and **Pull requests**. You can rearrange those tiles, place any
other tile on Home, or fork any of the three built-in modules to change how it
looks and behaves. If you change a built-in module and want Attn's version back
later, you can restore it without losing your history.

To reset Home's layout, run **Put Home back to its default** in the command
palette (Cmd+Shift+K, Ctrl+Alt+K on Linux). Attn moves Home back to the top of
your desktops with its three built-in tiles and keeps any other tiles you placed
after them. See [The Home desktop](desktops.md#the-home-desktop) for more on
navigating and styling Home.

## Get, make, and edit modules

Modules come from four places: the built-in modules that ship with Attn,
plugins, Git repositories, and folders on your computer.

### Built-in modules

Attn ships with these modules out of the box:

- **Home tiles.** **attn** (`about`), **Sessions** (`sessions`), and **Pull
  requests** (`pull-requests`).
- **Video (`video`).** On macOS, plays MP4, MOV, and M4V recordings inside a
  tile or beside an ask. On Linux, recordings open in your system app.
- **Dialogs (`dialogs`).** Draws the questions that modules ask you, and some of
  Attn's own, such as the ones before a desktop closes or a board is deleted.

Built-in modules update with Attn automatically until you install your own
version of one.

### Ask an agent to build or edit one

You do not need to write module code yourself. Ask any agent in Attn to build a
new tile or change an existing module. For example, you can ask an agent to
group your **Sessions** sidebar by project, add a filter to **Pull requests**,
or build a tile for a workflow you repeat. Agents read `attn module guide`, fork
or create the module folder, check the result, and install it for you.

### Install from Git, a folder, or a plugin

Install a module from a Git repository or a local folder with `attn module
install`:

```sh
attn module install https://github.com/example/my-module.git
attn module install https://github.com/example/my-module.git --ref v1.2.0
attn module install ./my-module
```

Each source updates in its own way:

- **Git updates.** Run `attn module update <module>`, or run **Update
  \<Module\>** from the command palette, to fetch and install newer commits.
- **Local folder edits.** When you install from a local folder, Attn copies a
  snapshot of its files. Later edits on disk take effect when you run `attn
  module reload <module>` or **Reload \<Module\>** from the command palette.
- **Plugin modules.** A plugin installed with `attn plugin install` can bundle
  modules alongside or without a harness. See [Declarative
  bundles](writing-harness-plugins.md#declarative-bundles-modules-skills-and-mcp-servers).
  Plugin modules follow plugin updates until you fork and install your own copy.

Attn checks a module before switching to it. If an install, update, or reload
fails validation, the working version stays running and Attn reports each
problem.

### Fork, create, inspect, and open modules

To customize any running module (built-in, plugin, Git, or local) without
touching what is currently running, fork its files into a local folder, edit
that copy, and install it:

```sh
attn module fork sessions --to ./my-sessions
attn module install ./my-sessions
```

After that first install, run `attn module reload sessions` whenever you edit
files in `./my-sessions`. To start a new module from scratch, run `attn module
new <name>`, and pass `--to <folder>` to pick a folder. The starter folder stays
on disk and does not run until you install it with `attn module install`.

To open a module's tile from a terminal, use `attn module open <module>
[<screen>]`. Pass `--subject <path>` for a screen that opens a file or folder,
or `--desktop <desktop>` to open the tile on a specific desktop. To run one of a
module's commands, use `attn module run <module> <command>`.

Use these commands to inspect installed modules:

- `attn module ls` lists every module in your profile, where it came from, and
  which version is running.
- `attn module show <module>` prints a module's screens, commands, programs,
  version history, and any errors or warnings from open windows.

### Running modules from the command palette

Open the command palette with Cmd+Shift+K (Ctrl+Alt+K on Linux) to use your
modules.

- **A module's own commands.** A module can add commands that open its tile,
  save a short entry right from the palette, or run one of its actions. Commands
  from modules you installed show the module's name on the right, and typing
  that name finds every command the module offers.
- **Asking in place.** A command can ask for one line of text or let you pick
  from the module's own list before it runs. When a list command also lets you
  create a new item, that command appears at the bottom of the list and uses
  whatever you typed. Press Esc to go back.
- **Modules that declare no commands.** If a module opens in a tile and declares
  no command that opens it, the palette adds **Open \<Name\>** with **Module**
  on the right.
- **Reload and update.** A module installed from a local folder adds **Reload
  \<Name\>** to re-read your files, and one installed from Git adds **Update
  \<Name\>** to fetch newer commits.
- **Shortcuts.** You can give any module command your own keyboard shortcut in
  **Customize keyboard shortcuts** (Cmd+/ on macOS, Ctrl+Shift+/ on Linux, then
  **Edit shortcuts**).

### Undo, restore, and remove

Every install, update, or reload saves a version, so you can step back at any
time:

- `attn module undo <module>` switches back to the version that ran before. Pass
  `--to <version>` to jump to any version that `attn module show` lists. Undo
  never touches your local folders on disk.
- `attn module restore <module>` returns a built-in or plugin module to its
  shipped copy so it follows Attn or plugin updates again. For a locally forked
  Git module, restore switches back to its newest saved Git version offline, and
  you can then run `attn module update <module>` for newer commits. Your earlier
  versions stay in history if you want to undo back to them.
- `attn module remove <module>` deletes a module you installed, along with its
  saved versions, saved data, and program files. Your local source folder on
  disk stays untouched. You cannot remove a built-in module. Run `attn module
  restore <module>` to reset it instead. To remove a plugin's module, remove its
  plugin with `attn plugin remove`.

## Background programs

A module screen draws what Attn already knows and what the module stores in its
data. When a module needs to fetch outside data, run a check on a schedule, read
files from disk, or act when you click a button, the module declares a helper
program that runs alongside Attn.

Module programs follow three lifecycle rules:

- **Modules you install start by themselves.** When you install, update, or
  reload a module from Git or a folder, Attn starts any new programs
  automatically and restarts them when Attn starts again.
- **Stopped programs stay stopped.** Run `attn module stop <module>
  [<program>]` to stop a program. A stopped program stays stopped across
  updates, reloads, and Attn restarts until you start it again. Start it with
  `attn module start <module> [<program>]`. You can also click **Start** on the
  notice at the top of the module's tile, or press `r` while no text field is
  focused in that tile.
- **Plugin module programs wait for you.** Programs bundled inside a plugin do
  not start automatically when you install the plugin. Start them with `attn
  module start <module> [<program>]` or the tile's **Start** button. If a plugin
  update changes a program, Attn stops that program until you start it again.

Run `attn module programs` (or `attn module programs <module>`) to check each
program's state (`running`, `waiting`, `stopped`, `crashed`, or `changed`),
which machine it runs on, and the path to its stderr log.

## Replace built-in parts

A module can replace a part of Attn only if its author made it for that part.
When you have such a module, Attn offers it as a choice for that part beside its
own version. Attn keeps its own version until you choose, and you can switch back
at any time.

| Part | Where you choose |
|---|---|
| The sidebar in attention queue flow | Command palette: **Show \<Name\> in the sidebar**, or **Show attn's own sidebar** |
| The [shelf](desktops.md#the-row-and-the-shelf), which is the list of tiles in the title bar | Command palette: **Show \<Name\> as the shelf**, or **Show attn's own shelf** |
| The dialogs that modules ask, and some of Attn's own, such as the one before a desktop closes | Command palette: **Show dialogs with \<Name\>**, or **Show attn's own dialogs** |
| What opens a type of file | **Settings → Files and locations**, under **Opening files** |

For example, the built-in **Sessions** module can replace the sidebar, so the
palette offers **Show Sessions in the sidebar**. No built-in module replaces the
shelf, so the palette offers nothing for it until you install one that does.

A module that opens a type of file also opens a file that you drag onto its
tile, or that you open with `attn open <file>` in a terminal.

## Surfaces

Sometimes an agent needs to show you an interactive form, a table, live status,
or a set of items to review one by one for the task in front of you right now,
without installing a permanent module. That is a **surface**.

When an agent opens a surface, Attn draws it in a tile beside the agent's
session. An agent can also link a surface inside an ask so it opens beside the
question, including on the phone app. When you submit a form or finish stepping
through items, Attn sends your answers straight back to the agent.

Unlike a module, a surface lasts only for its task. Closing its tile removes the
surface unless an open ask links to it, and closing the agent's session always
removes it. To inspect or close open surfaces from a terminal, use `attn surface
ls` and `attn surface close <id>`. Agents and scripts can read `attn surface
guide` to build one.

## Tile calls

Agents can also inspect and interact with tiles on your desktops, whether a tile
shows a terminal, a browser, a document, a surface, or a module screen. Using
`attn tile`, an agent can list open tiles, see what actions a tile supports,
take a screenshot to check a layout, run a module command on a specific tile, move
a tile to another desktop, or wait for an event from a module tile, such as when
you select a row or a file.

Run `attn tile --help` in a terminal to see the commands (`ls`, `show`, `call`,
`wait`, `shot`, `press`, `move`, and `close`).

## Details

<details>
<summary>Do modules belong to a profile?</summary>

Yes. Each profile keeps its own installed modules, customizations to built-in
modules, saved data, sidebar, shelf, and dialog choices, file openers, and module
keyboard shortcuts. Changing a module in one profile never changes another. If
you run `attn module` from a terminal outside Attn and have several profiles,
pass `--profile <name|id>`.
</details>

<details>
<summary>What happens to a module's data if I update, restore, or remove it?</summary>

Installing a new version over an existing module, updating from Git, reloading a
local folder, undoing, or restoring keeps the module's saved data and program
files intact. Removing a module with `attn module remove` deletes all saved
versions, saved data, and program files for that module in your profile, even if
you kept a forked or local folder on disk. Attn never deletes your local folder
on disk.
</details>

<details>
<summary>What happens if a module has an error?</summary>

Attn checks a module's configuration and scripts before switching to it on
install, update, or reload, so a broken change leaves your working version
running. If a script hits an error later while drawing real data, Attn shows a
notice above the tile or sidebar (or "Stopped drawing" in a chat card), and
`attn module show <module>` prints the error with its file and line number. Run
`attn module undo <module>` to return to the last working version.
</details>

<details>
<summary>Do module screens work on the phone app?</summary>

Module chat cards and surfaces linked from an ask or chat render on your phone,
and the experimental **Board** opens from the phone's **Notebook** tab. Full
tile, sidebar, shelf, and title-bar module screens run in the desktop app.
</details>

<details>
<summary>How do modules work with outposts?</summary>

Modules are installed on your home machine, and their saved data lives there.
When a module works with a file or folder on an outpost, its helper program runs
directly on that outpost without copying the file, as long as the program's
runtime (such as `python3`) is installed on that outpost. If the outpost goes
offline, the tile shows an unreachable notice until the outpost reconnects.
</details>

<details>
<summary>Where do I learn how to write a module myself?</summary>

Run `attn module guide` in a terminal for the authoring guide, or pass a topic
for details: `luau` for drawing screens, `programs` for background programs and
commands, `types` for Attn's data and actions, `surface` for program-driven
surfaces, and `board` for reading and editing the Board. You can also ask an
agent in Attn to write or change a module for you.
</details>
