`TerminalID` is now a distinct wire scalar newtype across the Rust protocol, CLI, daemon, store, and native app instead of a plain `String` alias. Mixing a terminal identifier with another string (such as a session ID, profile ID, or host name) now fails to compile while wire JSON and SQLite storage stay byte-identical.

The schema generator removes `TerminalID` from `scripts/rust-protocol-legacy-scalars.txt` and emits `wire_scalar!(TerminalID);` in `cli/protocol/src/generated.rs`. Callers construct values explicitly with `TerminalID::new`, borrow `&str` for map lookups or SQL parameters, and read SQLite rows through a `WireScalar` helper (`Row::scalar`) in `attn-store`.

What changes at the type boundary across components:

```mermaid
flowchart LR
  Schema["main.tsp<br/>scalar TerminalID"] --> Gen["attn-protocol<br/>wire_scalar!(TerminalID)"]
  Gen --> CLI["cli/attn<br/>wraps CLI/hook edge"]
  Gen --> Daemon["attnd + adapters + monitor<br/>carries TerminalID across RPC/state"]
  Gen --> Store["attn-store<br/>Row::scalar / .as_str()"]
  Gen --> App["native/attn-app<br/>panes, snapshots, kitty, held shells"]
```

No runtime behavior, UI layout, wire JSON, Go protocol types, or SQLite contents change. `SessionID` remains on the legacy scalar allowlist for the follow-up landing that removes the allowlist.
