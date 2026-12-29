When attn updates your other machines, a slow one is now shown as still updating. Before, your home gave each machine 60 seconds to come back on the new build. One that spent 71 seconds copying its database was called lost, and nothing took that back when it connected moments later.

A machine that is starting attn now says so. When the home dials it, it answers "still starting" within 5 seconds, and the home goes on waiting:

```mermaid
sequenceDiagram
    participant H as Home
    participant M as ai-sandbox
    H->>M: install the build, restart attn
    loop until attn has started
        H->>M: dial
        M-->>H: still starting (after 5 s)
        Note over H: waits 2 more minutes from here
    end
    H->>M: dial
    M-->>H: connected on the new build
    Note over H: the update is a success
```

That answer is what tells slow from broken. A machine that says nothing for 2 minutes is reported as not back, with a button to update it again. One that says "still starting" for 30 minutes counts as hung. The slowest healthy start we measured took 190 seconds.

If the machine connects on the right build after the update gave up on it, the message turns into a success by itself.

While an update brings a machine along, neither the banner nor the machine's row in Settings asks you to update it. Messages name versions, such as 0.18.0, instead of source and protocol hashes. The hashes are still in the log and in the machine's details.

While ai-sandbox is still starting, only the progress banner shows:

![Only the progress banner](https://land-feed.caketroll.cloud/m/SolenesInc/attn/84bd89c201e73d263d320235990082cd15dc97e6d4957b70cd0ca2084cae43be.png)

When it doesn't answer for 2 minutes, one sentence says so, next to a button that updates it again:

![The machine did not come back](https://land-feed.caketroll.cloud/m/SolenesInc/attn/05a02325e928824ef946d96c3e6380e5d69943700feaf5fc2f28518335324b9b.png)
