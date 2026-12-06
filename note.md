# Delegating a pinned repository by its full name no longer waits on the caller's machine

`attn delegate --repo forge/owner/name` with no `--host` follows that repository's pin and checks only the machine it goes to. An agent on an outpost whose clone scan stalled could not delegate a repository pinned elsewhere. Behind `repository_resolver_enabled`.
