# A home that still runs 0.18.0 updates itself again

When your laptop dials its home and gets a new attn, it brings the home to the same build. That had stopped working for homes on 0.18.0 or older: the laptop only said that the home speaks SSH, and somebody had to update the home by hand. Now the laptop updates such a home by itself again.

To update a home, the laptop must know which build it runs. Until now the home said so over the bridge, the connection between the two machines. Old homes speak SSH inside that connection and the current daemon speaks TLS, so they part before the home says anything. The laptop now asks over the ssh login it already has.

```mermaid
sequenceDiagram
    participant L as Laptop, new build
    participant H as Home, 0.18.0
    L->>H: dials the bridge
    H-->>L: starts to speak SSH
    Note over L: an older build, so refused
    L->>H: over the ssh login: which build are you?
    H-->>L: 0.18.0
    Note over L: the build we last shared, so update it
    L->>H: sends its build and switches the home
    L->>H: dials the bridge again
    H-->>L: speaks TLS, connected
```

The rule for when an update starts is the old one: only when the home still runs the build that the two last had in common. A home that somebody moved to another build is left alone.

A home on a Mac cannot be updated from another machine, as before. The laptop now says so, in `attn enrollment status` and in the app:

```
dial:       home (refused)
last error: the home runs an older build; update attn there; its build could not be read: outpost platform "Darwin arm64" is unsupported; need Linux amd64 or arm64
```

The other direction stays as it is: a machine on 0.18.0 or older that dials a home on the new build sees only a closed connection, and has to be updated itself.

A second, small change comes along. Go's tools no longer look into Cargo's build folders, so a landing's lint cannot fail any more on a file that Cargo removes at that moment.
