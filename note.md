The daemon's crate check now catches a feature that depends on another feature under a different name. A comment that mentions another feature no longer trips the check.

Suppose the workspace calls `attnd-asks` by the name `answers`. The agents feature inherits `answers` for an optional Linux build. The feature's file never spells out `attnd-asks`. Cargo knows which package that name means even on a Mac with the option turned off.

Here is what the check reports for those declarations.

```text
$ scripts/check-attnd-crates
check-attnd-crates: rust/attnd/agents declares attnd-asks. It may declare only: macros state base api
```

Features call each other through the interfaces in `attnd-api`. The check also sees through aliases for `attn-chats` in shared crates, where a dependency on it would make every feature compile again after a chat change. It checks direct declarations, including test and build dependencies.
