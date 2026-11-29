attn resumed you because the wait on seed {{seed_id}} "{{seed_title}}" reached its deadline, or something it waits on happened first. The wait ends once you have read what woke you. The user may not be watching, so act on your note without waiting for them.

Your note:
{{note}}

What woke you is below or in your inbox (`attn agent inbox`). Anything the user wrote, such as an answer to your ask, reaches you in a prompt of its own. End this turn in one of these ways:
- Wait again: `attn seed wait {{seed_id}} -m "<what to do next>" --in <duration>`
- Finish: `attn seed harvest {{seed_id}} -m "<what got done>"`
- Ask the user, when only they can decide: `attn ask`, and end your turn with this session open
- Report on the seed and stop: `attn seed note {{seed_id}} -m "<what happened>"`
