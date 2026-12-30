attn keeps a product map: one page per feature that tells an agent every way into the feature, how it differs by platform or setting, and its traps. Browser, modules, phones, bots and outposts now have the new form too, a short card to read and a file of checks that run. That makes 44 of 45 features. Worktrees is the last one.

Their 180 checks reach outside one app on one computer, so they bring the outside with them:

```mermaid
flowchart LR
  drive["drive"] --> home["Throwaway attn<br/>with a pretend agent"]
  home <--> phone["The real phone app<br/>in an Android emulator"]
  home <--> outpost["A second attn on the same computer,<br/>reached through a stand-in for ssh"]
  home <--> pages["Web pages in a stand-in app<br/>with a hidden Chromium"]
  home <--> modules["Modules that<br/>the checks write"]
```

- **Phones:** the checks type and tap in the phone app itself, such as answering a question of an agent with one tap. Without an emulator, the checks that need no app still run against the phone's side of attn.
- **Outposts:** a check adds an outpost, cuts the connection, and proves that a shell there keeps running and that nothing typed meanwhile arrives late. The computer plays both machines, so no second machine is needed.

```
$ drive outposts
outposts
  ✓ An outpost added in Settings pairs with this home, and a Notebook file reaches the outpost and comes back changed
  ✓ A tile for an unreachable outpost shows that the outpost is unreachable and sends no typing, and its shell keeps running once the outpost returns
  …
```

The old pages were compared with the cards, and what had been lost on the way is back.

The checks also cover what landed in the last days: a bot's memory saves a fact only with words that the user wrote, and a module can ask for a newer module API than attn has, which attn refuses while it keeps the version that runs.

Four other cards told an agent to take an outpost offline by stopping its daemon. That does not work, because the home starts it again within seconds. They now point at the steps that do.

What still needs a person or a second machine is on each card under "By hand", such as a real sign-in, a real ssh password, and moving the home. The checks ran on Linux, where attn's browser tile shows no pages. There a stand-in app loads them, which proves attn's browser commands but not the pages that the Mac app draws. Those are under "By hand" too.
