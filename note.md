Three more of attn's largest features can be checked in the real app with one command each: desktops, the sidebar, and harnesses, which are the coding agents that attn runs, such as Claude Code and Codex. Together with the inbox and the command palette, that makes five of the 45 features on attn's product map.

The product map tells an agent every way into a feature and how to try it. These three used to be long instructions that an agent followed by hand. Now each has a short card, for what you cannot learn from `--help` or the screen, and a file of checks that press the real keys and read the real window.

| Feature | Before | Card now | Checks |
| --- | --- | --- | --- |
| Inbox | 22 KB | 8 KB | 9 |
| Palette | 15 KB | 4 KB | 17 |
| Desktops | 40 KB | 8 KB | 49 |
| Sidebar | 19 KB | 5 KB | 13 |
| Harnesses | 52 KB | 14 KB | 49 |

Turning the old steps into checks showed where the old text was wrong. It said that the sidebar starts closed when no agent runs, and it starts open. It said that an environment variable decides which program runs a harness, and the setting wins. It also turned up two faults in attn, which are recorded and not fixed here. "New" does nothing on Home after an empty desktop. After the desktops were sorted or dragged into a new order, a new desktop right after the first one does not open, and the user sees an internal error.

![The Desktops card on the product map page](https://land-feed.caketroll.cloud/m/SolenesInc/attn/746c41c350ef02521f9239a20181ccbfba4e57de02a3cef20d61e7d2a5e4539a.png)

Some steps cannot run by themselves, such as a macOS menu or a sign-in to a real account. The card lists those under "By hand", with what they need.

A card can no longer grow back into a long file: the docs check refuses one over 14 KB. The largest today is harnesses, just under that. When a check fails, attn's window now starts again before the next check, because one failure used to make the next five fail too.

The script that prepares a test copy of attn now also stops a copy that started before its stand-in agents were set up. Without that, such a copy starts real agents on your own sign-in.

The other 40 features keep their long files until the user has judged these five.
