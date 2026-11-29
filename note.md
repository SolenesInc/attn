`attn model log` now lists every model call attn makes, not just paired senders' calls. That covers titles, the activity line, the turn classifier, the attention supervisor (TypeSafe included), Codex session instructions, and calls made on an outpost.

Each row has its task and its cost. A cost is reported by the harness or priced by attn, shown with `~` (Codex reports none), or it is unpriced. The run analytics stream gains a `model_call` record, and `attention_verdict` now carries what its calls cost.

The home makes about 270 model calls an hour, so the log now reads the newest 100 by default, and `--since <duration>` returns every call in that window.
