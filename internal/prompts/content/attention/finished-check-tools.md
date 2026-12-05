attn supervisor · finished check

attn's supervisor judged that nothing is left for you or the user. Its reason: {{reason}}

If that is right, close yourself: read `skill({reference: "wrap-up"})`, then pass `agent_close({self: true, reason: "<what you settled>"})` to `attn_do` as its `script`. Otherwise do one of these:

- Something is left for the user: call `turn_open()` in a script for `attn_record`, and say what.
- You wait on something: register what wakes you with `seed_wait`, and pass `pull_requests: ["<url>"]` when you wait on a pull request, so its updates still reach you after your session closes.

If you make no model request in the next 5 minutes, attn marks you finished, and the user's settle closes you.
