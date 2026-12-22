**A chat in a long turn no longer gets a string of inbox notifications for mail it has read.**

After 20 minutes attn stops holding mail for a turn's end and offers the notification to the running turn. A chat cannot take input into a running turn, but it accepted the notification anyway and saved it as its next prompt. attn offered another every 5 minutes, and after the turn each one started a turn of its own.

A chat now refuses, as other harnesses that cannot take it do. When its turn ends, attn notifies it once if something is still unread, and not at all if nothing is.

- The sender of a message to such a chat now reads `queued`, not `notified … at its next step`.
- A Claude chat that has answered and only waits on a subagent used to take the notification at once. It now takes it when the turn ends, at most 10 minutes after its last answer.
- Terminals and explicit `--steer` and `--interrupt` are unchanged.
