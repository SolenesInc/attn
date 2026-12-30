Run `exec $last` for `*_bridge*` commands in `rust/attn-testworld/src/outposts.rs`'s fake `ssh` shim so `dash` (on Ubuntu 24.04) replaces itself in-place with the inner `sh` and `attn _bridge` rather than forking a child that survives `PairedOutpost::drop_link`'s `SIGTERM` to `$BRIDGE_PID`.

- Seed: `s-wndsg3`
- Proof: forced-fork check (`/bin/sh -c "$last; :"`) reproduced the exact Ubuntu CI failure (`still awaiting outposts_updated after 60s`), while `/bin/sh -c "exec $last; :"` passed in 2.94s. After reverting `; :`, `cargo fmt --check`, `cargo clippy --locked -p attn-testworld --all-targets`, `an_agent_on_an_outpost_waits_for_an_event_of_a_home_tile_until_its_limit_or_the_link_drops` (2.95s), and `an_agent_on_an_outpost_creates_installs_reloads_and_forks_a_module` (3.16s) passed.
