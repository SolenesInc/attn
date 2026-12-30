# Agents can work in a pinned browser tab

When you ask an agent to do something on the page in front of you, it now works on that page even when its tab is pinned. It can click, type, press keys and scroll there. Before, the agent was refused, or, when an unpinned tab sat beside the pinned one, its commands quietly went to that hidden tab.

In this clip the Inbox tab is pinned and on screen, with Notes beside it. An agent types and clicks in Inbox, then opens Report, which takes the other tab and leaves Inbox as it was:

![An agent works in the pinned Inbox tab](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dab1ab90291fcc36ff993b5b82b9ad6fa41c9d78f0b10c480c75d195702967a2.mp4)

The rule is one tab for reading and acting: the tab on screen. While you have an empty new tab open, agents stay on the page you saw before it.

**A pinned page is still kept.** Links from a session or a document, and pages an agent opens, go to another tab, as before. That tab is the unpinned one used last, and the agent's next commands follow the page it opened. An agent also can't take a pinned tab back or forward:

```
$ attn browser back
the browser tab is pinned, so agents cannot take it back or forward. Run `attn browser open <url>`
to open a page in another tab, or ask the user to unpin it.
```

**The trade-off:** a link the agent clicks inside a pinned page does what it does when you click it there. A plain link replaces the page, and one that asks for a new window opens beside it. Reload and page scripts are allowed too, so a script can also move the page.

**Element references now belong to one page.** An agent finds a button and gets a reference to click later. Those were numbered from 1 on every page, so after a tab switch "element 3" could be a different button. Each reference now carries a random mark of its page load, and any other page answers that it is stale.

This works the same on WebKit and Chromium tiles.
