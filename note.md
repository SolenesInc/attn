An agent can now keep using its browser tile while you visit other desktops, switch profile or hide attn. Before, the page unloaded once two other desktops had shown or the profile changed, and forms, uploads and logins in progress were lost.

- **What stays loaded:** any browser page an agent has sent a command to. You need to open its desktop at most once, and not at all when its profile is the one showing.
- **Limits:** 8 such pages beyond the current and previous desktops and popped-out tiles, and 8 hours without use. The page unused longest goes first, and its agent is told why once.
- **Trade-off:** while you can't see an agent's page, including when another window covers attn, a dialog the page opens waits for the agent. If the agent hasn't answered it, it is cancelled when the page shows again.
- **Hidden pages keep working:** Chromium used to cut a page's timers to one tick a minute after 5 minutes hidden, and attn now turns that off. WebKit ticks a 1-second timer every 2 seconds while hidden.

The clip shows an agent filling one form while three other desktops with browser tiles show in turn, on Chromium.

![clip](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7329a2c9186cf9e7346856a5c01cb7c60eb90d057eb61d825179c4eec0b0a530.mp4)
