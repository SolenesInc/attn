# Module API fits from the Glance review (s-8fzene)

All of it sits behind `modules_enabled`, off by default.

- **Programs outlive a screen edit.** A start now records a hash of the program's own `[program.<name>]` entry plus every file except `module.toml` and the screens' Luau files. A version that changes only screens, data or commands leaves programs running; a changed entry stops that program alone; any other file stops them all (`changed`).
  - **One-time effect:** starts recorded before this landing used the old whole-folder hash, so every started program reads `changed` once after the upgrade and needs one `attn module start <module>`.
  - A program that loads Luau files its `run` does not name is not restarted when only those files change (the D25 rule as written).
- **`attn module start|stop <module>`** without a program acts on every program; start stays the person's (agents get `person_only`). Both list the programs as `module programs` does.
- **Kept lists:** `row` is optional (`ui.list` over a rowless list errors naming `row`), `kept.desc(value)` orders a position part in reverse, and `list:keys(section, n)` gives keys in item order.
- **Names:** `attn.d.luau` declares `ui`, `task` and the List methods; a tiles test fails when a name a screen can use is undeclared. The guide documents `task.delay`, `scrollY`/`stickBottom` and the popover's own panel.
- **Titles:** a module screen's tile and its palette command carry the module title alone when the module has one screen that opens in a tile, else `<module title>: <screen title>`; `[screen.<name>] title` is new and optional. `module_source` carries the module title and `ModuleScreen` the screen title.
