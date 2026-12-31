Remote terminal recovery and cleanup no longer guess whether a terminal is missing by scanning English error text. When an outpost reports that a terminal is gone across a bridge call, input write, or terminal attach, the bridge carries a typed error code (`session_not_found` or `other`) so the home daemon only revives or shows a saved exit screen for genuine missing-terminal errors.

Previously, the home daemon checked whether a bridge error string contained `"session not found"`. Rewording an error message could break remote terminal revival or exit screens, while an unrelated failure that happened to include that phrase could trigger false recovery.

On call and input replies, the outpost now sends an optional `error_code` field in JSON. On terminal attach, the home opts in with `StructuredErrors: true` in the attach request header. When an outpost sees that flag and cannot open the terminal, it accepts the channel, writes one JSON error line carrying both the message and the error code, and closes the channel. Binary channel rejection codes stay untouched, because older peers map unknown rejection bytes to a transient connection failure.

How an attach failure flows with a current outpost versus an older outpost:

```mermaid
sequenceDiagram
    participant Home as Home daemon
    participant Outpost as Outpost daemon
    Home->>Outpost: attach request (StructuredErrors = true)
    alt current outpost, terminal missing
        Outpost-->>Home: accept channel + JSON Error, ErrorCode = session_not_found
        Home->>Home: match typed code (revive or show exit screen)
    else older outpost ignores StructuredErrors
        Outpost-->>Home: reject Prohibited with error text
        Home->>Home: error_code absent, fall back to text check
    end
```

When the home relays a call between two outposts, it preserves the typed code from the relayed bridge rejection and upgrades an older outpost's text-only missing-terminal error to `session_not_found`. Any non-missing failure sent with `other` disables the text fallback so unrelated errors never trigger terminal recovery.
