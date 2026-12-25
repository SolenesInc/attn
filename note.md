The experimental launcher that lists each repository once now tells you when it could not read your repositories.

Before, a failed read switched you without a word to the older launcher, which lists recent folders. Now an error box stands where the repositories would be. It says why the read failed and how to start anyway. Enter, or the "Try again" button, reads the list again. A typed path still starts an agent, because starting in a folder does not need the list.

Look at the red box and at the Enter hint in the footer:

![The launcher after a failed read](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c80c67c064132f8e307ac7217699eeb61e53f3ac9c93f90d410c6e801f27fefb.png)

Two smaller things changed with it:

- **A late machine no longer moves your choice.** Press → on a repository to choose where it starts. If a slow machine answers while that list is open, the machine you highlighted stays highlighted.
- **The tips fit one machine.** With no other machine connected, the tips leave out the keys that choose between machines.

```mermaid
stateDiagram-v2
    [*] --> Asking: launcher opens
    Asking --> Listed: repositories arrive
    Asking --> Failed: the read fails
    Failed --> Asking: Enter or Try again
    Listed --> Started: Enter on a repository
    Failed --> Started: Enter on a typed path
```

This launcher shows only when the `repository_resolver_enabled` setting is on, and that setting has not changed. The launcher's tests now run with it on, so the older launcher can be removed later without losing their cover.
