---
title: The launcher
summary: Pick a repository, a worktree, and a machine in one dialog, and start an agent or a terminal.
order: 4
guide:
  - link: sessions#opening-an-agent
    label: The launcher, the full guide
  - link: sessions#worktrees
    label: Worktrees
  - link: using-outposts#start-on-an-outpost-from-the-launcher
    label: Start on an outpost from the launcher
---

## What it does for you

Each repository appears once, whichever machines hold a clone. Type a repository, `owner/name` to clone one, or a path, and press **Enter** to start.

## How you use it

Cmd+N (Ctrl+Shift+N on Linux) opens the launcher for a new agent. Cmd+T (Ctrl+Shift+T on Linux) opens it with a shell picked.

- Use **↑** and **↓** to move through the list, and press **Enter** to start on the selected row.
- Press **→** or **Tab** on a repository to open its places: **Auto**, each clone under its machine, and **clone here** on a machine without one. Press **→** on a clone for its worktree choices, and **Cmd+D** (**Ctrl+Shift+D** on Linux) to set that machine's default clone.
- When you browse folders starting with `~` or `/` for an agent, **Tab** on a repository folder or a typed repository path opens its worktree choices directly. **Tab** on any other folder or machine row puts its machine path in the field.
- **Cmd+Enter** (**Ctrl+Enter** on Linux) opens a terminal at the selected place instead of starting an agent.
- **Esc** goes back a step, or closes the launcher.

With an [outpost](/features/outposts) added, **Enter** on a repository starts on its pinned machine, or follows your home's routing when it names a machine or a group. Within that group, or across all machines by default, **Enter** picks the least busy reachable machine that offers the harness, cloning the repository there if needed. Press **Cmd+P** (**Ctrl+Shift+P** on Linux) in a repository's places to pin it to a machine.

To target a specific machine, type a machine path as ssh writes it:

```text
ai-sandbox:~/projects/    lists folders on ai-sandbox
ai-sandbox:attn           searches repositories and ai-sandbox's recent folders, and starts on ai-sandbox
```

If the machine is unreachable, or lacks the harness you picked, the launcher refuses the start and shows the reason.
