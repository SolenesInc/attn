# A plugin command answers once its sessions take input again

When you update a harness plugin while one of its sessions runs, the session now takes input as soon as the command says it is done. The same holds for replacing, linking and reloading a plugin.

Before, the command answered a moment too early. A new copy of a plugin does two things after it starts: it connects to the daemon, and then, once it has picked up its running sessions, it tells the daemon that it drives them. The command waited only for the first. A prompt sent in between was refused as "unavailable for direct input", although the update had just reported success.

The daemon now looks up which sessions the plugin still runs, and answers only when the plugin has taken all of them back:

```mermaid
sequenceDiagram
    participant C as attn plugin update
    participant D as Daemon
    participant P as New copy of the plugin
    C->>D: update
    D->>P: start
    P->>D: connected
    Note over D: answered here before,<br/>while input was still refused
    P->>P: pick up the running sessions
    P->>D: I drive this harness
    Note over D: sessions take input again
    D->>C: done
```

A new version can connect and still never take its sessions back. That used to count as a success and left those sessions without input. Now the update fails after 60 seconds, the same limit a plugin already has to connect, and Attn starts the previous copy again. The command then says, for example:

```
plugin "sample-harness" connected but did not register harness "sample", which has running sessions, within 1m0s
```

If the new copy loses its connection first, the command fails at once instead of waiting out the minute.

A reload has no previous copy to go back to, so there only the command fails. A plugin with no running session is not waited for, so installing one, or updating one that nobody uses at the moment, takes as long as before.
