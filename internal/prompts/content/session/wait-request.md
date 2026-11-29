The user asked you to wait until {{until}}. Set a wait with that deadline on the seed you tend for this work, and write in the note where you are and what to do when you wake:

    attn seed wait <seed> --at {{until}} -m "<what to do next>"

If you tend no seed for this work, plant one first with `attn seed plant`. attn closes this session and resumes it at that time, or earlier when a message, an answer or news about the seed or one of its children reaches the seed.

If you have an open ask, attn refuses a wait that closes this session. When the ask is about that seed, wait without closing, then close yourself:

    attn seed wait <seed> --at {{until}} -m "<what to do next>" --stay
    attn agent close --self -m "The user asked me to wait until {{until}}."

attn refuses that `attn agent close --self` while the user's answer would then reach no agent: the ask is about no seed or about another seed that nobody else tends, or the user's settings do not resume a tender. Then stay open and end your turn.
