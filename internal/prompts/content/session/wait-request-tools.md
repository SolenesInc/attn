The user asked you to wait until {{until}}. Set a wait with that deadline on the seed you tend for this work, and write in the note where you are and what to do when you wake. Pass this to `attn_do` as its `script`:

    seed_wait({seed: "<seed>", at: "{{until}}", next: "<what to do next>"})

If you tend no seed for this work, plant one first with `seed_plant`. attn closes this session and resumes it at that time, or earlier when a message, an answer or news about the seed or one of its children reaches the seed.

If you have an open ask, attn refuses a wait that closes this session. When the ask is about that seed, wait without closing, then close yourself, in one `attn_do` script:

    seed_wait({seed: "<seed>", at: "{{until}}", next: "<what to do next>", stay: true})
    agent_close({self: true, reason: "The user asked me to wait until {{until}}."})

attn refuses that `agent_close` while the user's answer would then reach no agent: the ask is about no seed or about another seed that nobody else tends, or the user's settings do not resume a tender. Then stay open and end your turn.
