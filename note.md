**Update attn** now works in the app on a source-built Mac whose home is a Linux machine (oma after a move). Before, the home refused with "attn cannot update itself here". It runs the build the Mac pushed and has no checkout of its own, so it can't build.

When a source home can't plan its own update, it now hands `start_update` to a machine that dials it, as `update_from_source`. It picks the machine relaying the user's app, else a reachable one. A home that can plan its own update still updates itself. The Mac builds origin's `main`, then stages, switches and installs as `make install` there does. `attn update request` at such a home is accepted, and the agents that asked hear when the update finishes. Trade-off: the app picks between the Mac's own run and the home's run by `created_at`, which compares the two machines' clocks. The home's fleet run starts after the build, minutes later, so ordinary clock skew doesn't change the pick.

```mermaid
sequenceDiagram
  participant App as App on the Mac
  participant Mac as Mac daemon
  participant Home as oma (home)
  App->>Mac: start_update (relayed /ws)
  Mac->>Home: start_update
  Home->>Mac: update_from_source (bridge)
  Mac->>Mac: build origin/main
  Mac->>Home: stage home + stage_fleet
  Mac->>Mac: install, restart
  Mac->>Home: next dial: home restarts, switches outposts
```
