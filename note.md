The landing of the agent adapters (38b289abac) left main's checks red, on Linux and on the Mac. This repairs them. Only tests change.

The recorded Codex scenarios contained a hash of the hook commands, and those commands name attn's own path. They passed on the machine that recorded them, inside an attn session, and in the landing gate, which ran in the same session. They failed anywhere else. The scenarios no longer compare that hash. The table of launches still does, for a fixed path.

One more test compared a temporary folder's path, which the Mac spells in two ways.

Both languages' tests now pass with every variable of an attn session removed. A Mac run of this code is queued.
