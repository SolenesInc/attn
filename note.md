**Cmd+K finds every browser tab, and a pinned tab shows what is unread.**

- **Cmd+K** used to find only the tab a browser was showing. It now finds every tab of the current profile by its name, page title or address, and Enter goes to its desktop and shows it. A renamed tab has its page title beside it.
- **A pinned tab** shows a number, or a dot, when its page's title says something is unread: in the tab strip and in the sidebar. The browser's row shows a dot while its tabs are folded.
- **Settings > Phones** loses a wording for a connected link without an address, which the daemon never sends.

Trade-offs: attn reads only the page title, so there is no polling, timer or page script. A tab that has not loaded since a restart shows what its last stored title said until it is opened. Telegram flashes its title instead of holding a count, so its mark stays until the tab is opened. The Slack, Gmail and Telegram title forms come from public source code and were not checked on real accounts.

![Cmd+K finds a hidden, renamed tab by its page title](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a7a58390a200c07ae82085e3df821e37d03fc3bd2cfd7176a1b0d1b45145dc76.png)
![Counts on pinned tabs in the strip and the sidebar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/62d761346c6ed233fa231accdcb2cea8b9e4cbc66344567d311e0b7e193da51f.png)
![The folded browser row shows a dot](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c0858123a9db90449a25c9912a1db2c1edb92cf3f7070bfd180adb24343fd9a5.png)
