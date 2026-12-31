Every chat on the phone now shows its agent's logo in every state instead of a colored dot. Failed, waiting, approval, working, idle, offline, and closed-mention chats each carry the harness's own mark, styled the same way desktop draws them. Bots keep their monogram picture and small state dot, and individual tool approvals stay a small indicator.

### How logos reach the phone

The phone app carries no hardcoded list of agents or icons, so built-in and plugin harnesses work the same way. Home Gateway API 59 attaches each session's logo content hash to session snapshots and closed-session lookup replies, and adds a `harness_logo` request that fetches a 72×72 monochrome black-alpha PNG by hash.

```mermaid
sequenceDiagram
  participant Phone
  participant Home as attnd (API 59)
  Home->>Phone: sessions (agent_logo: hash)
  Phone->>Phone: check memory, then AttnFiles cache
  alt cache miss
    Phone->>Home: harness_logo (hash)
    Home->>Home: check offered harnesses, render SVG off receive loop
    Home-->>Phone: harness_logo_result (png_base64)
    Phone->>Phone: save PNG on disk, keep data URI in memory
  end
```

On the home, `attnd` rasterizes each offered harness's SVG once through its existing `resvg` renderer with external image loading turned off, off the phone's receive loop so a slow drawing never stalls pings or other commands. Only hashes currently offered by the home's harnesses are served; retired plugin hashes are pruned from the daemon's cache when plugins connect or disconnect.

On the phone, fetched PNGs are saved under the cache directory so cold restarts need zero network requests, and kept in memory as data URIs so seven-day disk pruning cannot invalidate marks while the app stays open. Each paired home tracks the hashes it has already been asked for on the current connection and clears them on reconnect, so a dropped or missing home never blocks another paired home and never loops. Older homes below API 59, uninstalled plugins, and logos still in flight render the generic agent mark at the exact same size so rows never shift when a logo arrives.

### What it looks like

Queue in light and dark mode, showing Bots unchanged at the top, Your turn with a failed Claude chat directly above a waiting Claude chat, a Codex approval chat, a failed Antigravity chat, and working chats below:

![Queue top light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/73ec8afa1cf0fa8bf05e2bae702c7885720385019c83bb0a71a285f8737142d0.png)
![Queue top dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a64d9530a050186bc08a9097ea1a5ae54f8431a193e56242ec84e6f69ca0d769.png)

Scrolled Queue in light and dark mode, showing Working (washed teal circle), Other agents (bare idle logos), and Offline (thin ring around the logo):

![Queue bottom light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/797120fc9f84f4d6c613bbb88acc598695fced92599ba990444d184a96f5e417.png)
![Queue bottom dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5b1f31faf03400124261203ebf3d806a860e6c837e92965b72b25d2955209679.png)

Chat header and inline mentions in light and dark mode, showing live failed, waiting, approval, and working session mentions, a closed Antigravity session with its logo in the thin closed ring, a closed session whose harness is uninstalled falling back to the generic mark, and a bot mention staying a dot:

![Chat header and mentions light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0e9d1c50ea585f746a0cdc1c503e98b1907312d11500501a54c22a60cac930b4.png)
![Chat header and mentions dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c528f24986516a2f566d81460cbc924fde2cb98cf50995c8dfdf99857a041469.png)

Connected to an older API 58 home in light and dark mode, falling back cleanly to the generic mark across every state with zero logo requests:

![Older home API 58 light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/15323ba8196e0cec60272f332203cd043c4ac0d9795e50367580fea3b5c0f455.png)
![Older home API 58 dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e35691a08b09d58417cfb8d576cef00a5797d8a1e6c3d3d18805d51f6d3b9d38.png)
