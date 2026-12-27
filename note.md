# Changing how chats run no longer rebuilds the whole daemon

One changed line in the code that runs chats now compiles 3 of the daemon's crates instead of 24. Nothing changes for people who use attn.

The daemon is split into features, such as phones, sessions and the garden. All of them build on three shared crates: state, base and api. Two of the shared crates used the chats crate, each for a single type, so every change to chats compiled every feature again. Chats change about ten times a day.

Now only the sessions feature uses the chats crate. It is the one place that starts chats.

Before:

```mermaid
flowchart LR
  chats[attn-chats] --> shared[state, base, api] --> features[every feature] --> attnd
```

After:

```mermaid
flowchart LR
  chats[attn-chats] --> sessions --> attnd
  shared[state, base, api] --> features[every feature] --> attnd
```

The arrows point to what compiles again after a change. The same edit was made three times before and three times after, on a desktop that also had other work, so the seconds are rough:

| After one changed line in the chats crate | Before | After |
|---|---|---|
| Crates compiled | 24 | 3 |
| Build of the daemon | 20.3, 20.3, 20.4 s | 13.6, 26.3, 6.6 s |
| Clippy | 9.5, 17.0, 9.5 s | 3.7, 5.4, 3.5 s |

The base crate also listed the crate of the `attn` command, and used nothing from it. That line is gone, so a change in the command no longer rebuilds every feature either.

The check of the daemon's crates now refuses a shared crate that uses the chats crate.
