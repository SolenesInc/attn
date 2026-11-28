attn resumed you because seed {{seed_id}} "{{seed_title}}" was on standby and what it waits on arrived: mail, the close of its last open child, or its unblock. Standby ends once you have read it and any other mail the seed holds. The user may not be watching, so act on your note without waiting for them.

Your standby note:
{{note}}

What woke you is below or in your inbox (`attn agent inbox`). Anything the user wrote, such as an answer to your ask, reaches you in a prompt of its own. End this turn in one of these ways:
- Wait again: `attn seed standby {{seed_id}} -m "<what to do next>"`
- Finish: `attn seed harvest {{seed_id}} -m "<what got done>"`
- Ask the user, when only they can decide: `attn ask`, and end your turn with this session open
- Report on the seed and stop: `attn seed note {{seed_id}} -m "<what happened>"`
