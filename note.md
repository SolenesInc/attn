# A module says which commands the palette offers, and what each one asks

The author of a module can now describe a command in `module.toml` well enough for the command palette to offer it like one of attn's own: a title, a description, search words, an icon, and one question to ask first. The palette itself does not show the new parts yet. That comes in the next landing, so nothing looks different in the app today.

## What a command can do now

Until now every command of a module needed a program that attn starts. A command can now name one of three things that carry it out:

```mermaid
flowchart LR
  C["command in module.toml"] --> P["program: a running program answers"]
  C --> S["screen: the app opens a screen and tells it the command"]
  C --> D["data: attn saves the answer as a new item"]
```

A small notes module needs no program at all:

```toml
api = 3

[data.notes]
saved = true

[command.add]
title = "Add a quick note"
icon  = "pencil"
data  = "notes"
ask   = "Write a note"
args  = { text = "string" }
```

An agent can run the same command from the CLI. Each run has an id, and the item is kept under it, so a run that is repeated after a lost connection adds no second note:

```console
$ attn module run quick-notes add '{"text":"Buy milk"}' --run r1
add of quick-notes: ok
$ attn module run quick-notes add '{"text":"Buy milk"}' --run r1
add of quick-notes: ok
$ attn module data get quick-notes '["notes"]'
{ "r1": { "at": "2026-12-31T20:39:27Z", "text": "Buy milk" } }
```

## Where it says no

- Only the app can open a screen, so the CLI refuses such a command and names the one that works: `Run attn module open quick-notes notes to open that screen in a tile`.
- When the module already keeps a list or a text under that name, attn refuses to save instead of replacing it: `data "notes" holds a value that is not a map of items`.
- A mistake in `module.toml` is refused with its file and line, such as `module.toml:22: command.open: args.note uses "data.notes", but [data.notes] has no list`.

Modules that use none of this load as before. A module that does says `api = 3`. A phone app from before this landing does not know API 3, so there it shows a card's text in place of the module's own drawing, as it already does for any module newer than the phone.
