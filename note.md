With `chat_agents_enabled` on, attn now offers **agy**, **OpenCode** and **Pi** as chats over ACP, beside Claude chat and Codex chat. agy and OpenCode get attn's tools. Only agy also takes attn's launch instructions, under `_meta`, because OpenCode has no way to take them. Pi gets neither, since pi-acp passes no MCP server to pi.

A chat's agent now stops after 15 idle minutes only when the agent marks commands it leaves running, which only Claude does. Codex chat, agy, OpenCode and Pi keep their agent while the chat is open, so an idle stop cannot kill a dev server they left running.

agy 1.5.24 starts no work of its own: background commands and schedules run inside the prompt that started them, so the chat reads working until they end or the user stops it. Where each agent differs is in `docs/internal/harnesses/acp.md`.

![agy chat tile: a one-time and a recurring schedule each answered inside the prompt that set them, then a stop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1e9a8089c6bba8647e2d46a3706fbfe3f0e33167d5c50b210a5f73e19c144cac.png)
![agy calling attn's presence tool](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e898d66a3ebca4dbc33d9cb1c3cb5ebdfd71d00f79686a23775bb3dbb81ab54a.png)
