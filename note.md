A module's program now starts by itself the first time you push or save it.

A module can bring a program of its own, such as one that fetches messages for
its screen. Until now a new program waited until somebody ran
`attn module start`, so a new module could look broken: its screen was there, and
nothing filled it.

Now attn compares the version that ran before with the one that runs next:

| The program | What happens |
|---|---|
| is new in this version | It starts. With a module's first version, that is every program. |
| ran before, and the change concerns it | It starts again on the new files. |
| ran before, and nothing in it changed | It keeps running. |
| was stopped by somebody | It stays stopped. |

This holds for a push, for a save in the module's folder and for an undo. A
stopped program also stays stopped when attn restarts.

Say `feed` had `fetch` stopped and `sync` running. You change both, add
`archive`, and push:

```text
$ attn module push feed
feed: version 3 runs now
started: archive, sync
not running: attn module start feed fetch
```

The line said "started again:" before. It says "started:" now, because it also
lists new programs.

Modules that come with a plugin keep asking first. Their programs wait for
`attn module start` after the plugin is installed, after an update that changes
them, and after `attn module restore` brings the plugin's version back. Once you
push a version of your own of such a module, it follows the rule above.

The guides that agents read lose the step that started a new program.
