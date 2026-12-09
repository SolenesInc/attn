Behind `chat_agents_enabled`, a chat agent over ACP (Claude, Codex chat, agy, OpenCode, Pi) now sets up as Sigma's providers do. Settings → Agents and the chat's own setup offer **Download <version>**. Download fetches the version attn measured into `<data dir>/programs/<harness>/`, checked against its pinned digest, or installs it with npm `--ignore-scripts` for Codex chat and Pi. **Sign in** then runs the agent's own login in an attn terminal. attn never holds a vendor token, and a program the machine already has wins over attn's copy.

`harness.Accounts` is now a shared optional part: the ACP harness and `appserver.Accounts` (Sigma and server plugins) implement it, and the daemon's fallback to the app server is gone.

![Download, the agent's own login, then a Haiku chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fc4af45266906c0eaefca8203762718c6fd1eeefe0af59e0eb5876735d57bdb8.gif)
