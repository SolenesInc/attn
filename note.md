# Keep failure notices in a bot's own chat

A bot's own chat hid every plain notice, also those that tell of a refusal or a failure. When an agent refused a new permission mode, the chat showed that the user switched and left out the refusal, so it said the opposite of what happened. The same rule hid attnx's problem with an MCP server, attn's word that it could not keep what an agent wrote, and Claude Code's line that a hook stopped the user's message.

The code that writes a line about the agent's own work now marks it in the chat log, and only a marked line stays out: Claude Code's other lines of its own, and "Asking the model again" from attnx. Every other plain notice shows. The wire and the apps do not change.

Lines about the agent's own work from before this change have no mark, so an old one can show again in a bot's chat.

Checked with the table test of a bot's own chat, which gained a row for a refusal, and with the 19 recorded plays whose log gains the mark; each differs from before only by the mark. No app was started.
