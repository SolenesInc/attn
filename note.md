Every new enum or string scalar added to the protocol schema now generates a real Rust type automatically, instead of a plain `String` alias.

Before this change, `scripts/generate-rust-protocol.mjs` emitted `pub type X = String` for every enum and most scalars in `main.tsp`. Call sites compared wire values as raw strings, so typos and unhandled cases compiled without error.

Now the generator reads two sorted legacy allowlists (`scripts/rust-protocol-legacy-enums.txt` and `scripts/rust-protocol-legacy-scalars.txt`). Any enum or scalar not in its allowlist generates either an open `wire_enum!` or a transparent `wire_scalar!` newtype. The generator fails if an allowlist has a stale, duplicate, or unsorted entry, so the lists can only shrink as follow-up units migrate the remaining types.

How a schema enum or scalar routes through the Rust protocol generator:

```mermaid
flowchart LR
    TSP["main.tsp enum or scalar"] --> Gen["generate-rust-protocol.mjs"]
    Gen -->|In legacy allowlist| Alias["pub type X = String"]
    Gen -->|New or migrated| Strict["wire_enum! or wire_scalar!"]
    Gen -->|Stale, duplicate, or unsorted row| Fail["check-types fails"]
```

Open enums keep a catch-all `Unrecognized(String)` variant whose default is the empty string, and omit `From<String>`, `From<&str>`, and `PartialEq<&str>` so boundaries parse explicitly (`parse_known` for validation, `from_wire` for lossless wire or SQLite loads). Wire JSON, Go types, and `ProtocolVersion` stay byte-identical.

This landing also migrates a pilot set of six enums (`GitFailure`, `AttachPolicy`, `ProfileErrorCode`, `ApprovalRuleScope`, `SessionReopenAction`, `HarnessInstallation`) and two scalars (`PartyRef`, `ActorRef`) across the CLI, daemon, and native app, leaving only `SessionID` and `TerminalID` in the scalar allowlist.
