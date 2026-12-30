## Defer `NotSent` and stop disconnected ID lookup loops (Fault 59)

Fixes a stack-overflow crash when the desktop app loses its daemon connection while a resolved seed ID is on screen, and keeps disconnected views at rest instead of spinning idle polls.

```mermaid
flowchart LR
  A["ask_on / ask_here (disconnected)"] --> B["Requests::deferred + wake_at(clock)"]
  B --> C["next poll: requests::drain swaps deferred once"]
  C --> D["callback sees Answer::NotSent"]
  D --> E["terminal::ids skips re-ask"]
  F["screen::ids_drawn"] -->|"Connected only"| G["ask_about_unresolved"]
  H["markdown::ids::open (link click)"] --> G
```

### Changes

- `native/crates/attn-app/src/requests.rs`: defer `Answer::NotSent` callbacks into `Requests::deferred` with `tx.wake_at(tx.clock())` instead of calling them synchronously in `State::ask_on` and `State::ask_here`; drain one swapped batch in `requests::drain` before `inbox`.
- `native/crates/attn-app/src/terminal/ids.rs`: do not recursively re-call `ask_about_unresolved` when an answer is `Answer::NotSent` or `Answer::Dropped`.
- `native/crates/attn-app/src/screen.rs`: gate `ids_drawn` on `Connection::Connected` so view rebuilds that wonder about unresolved seeds stay at rest while disconnected, while explicit link clicks in `markdown::ids::open` still receive `Answer::NotSent` and show `"attn cannot find ..."`.
- `native/crates/attn-testkit/src/{world,tiles}.rs`: bound zero-time `while draws` settle loops with `OWED_FRAMES = 8192` (386–479 frames measured at normal speed and 642 with a quarter of placing time on `module_draw::a_full_page_stays_drawn_while_much_of_it_is_erased_or_moved`; a real spin without the `ids_drawn` gate fails cleanly at frame 8192 in 71.09s instead of hanging).

### Verification

- `cd native && cargo test --locked -p attn-app --test wire disconnected_seed_lookup_does_not_stack_overflow_or_spin_idle_polls`
- `cd native && cargo test --locked -p attn-app --test wire a_plots_shared_check_names_closed_descendants_outside_the_live_push`
- `cd native && cargo test --locked -p attn-app --test wire a_full_page_stays_drawn_while_much_of_it_is_erased_or_moved`
- `make check-native`
- Independent review by Effect guarantees · 7-unit Orchestrator (`s-1t7y9b`, C5 confirmed).
