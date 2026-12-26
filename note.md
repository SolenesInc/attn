`attn module show` now says where each of a module's data values lives.

Before, it called everything that the app keeps "in memory", also the folded groups of the sidebar, which survive a restart. It also ended those lines in an empty list of writers. For the built-in Sessions module:

```text
before                          now
filter: in memory, allow        filter: window
lists: in memory, allow         lists: window
view: in memory, allow          view: machine, saved
```

A value lives in one of three places. `window` belongs to one window and goes when the window closes. `machine` is saved on the computer and shared by its windows. `home` is where programs, agents and other computers reach the value, so only those lines name who may write it:

```text
inbox: home, in memory, allow person
notes: home, saved, allow person, agent
fetched: home, in memory, allow none
```

`allow none` means that only the module's own programs write the value. The output of `--json` is the same as before: it already had the place, and the text left it out.

Victor decided on 26 December that `window` and `machine` will be removed, so that module data lives only at the home. That is a later change, and it takes those two lines out of this text.
