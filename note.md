The user, after C48's sign-outs: "lets remove the 'remove' button for agy, and if we store state about 'attn installed agy on this host', lets remove that kind of tracking. We do not need to track that. We support installing but not uninstalling."

attn stores nothing about who installed a program; the only trace was Sigma's `canRemove`, which attn passed on as `can_remove`, and the `chat_remove` command that called Sigma's `install/remove`. Both go:

- Protocol: `ChatRemoveMessage` and `ChatProvider.can_remove` removed (generated types regenerated).
- Daemon: the `chat_remove` handler, command metadata and the app-server client's `ChatRemove`; appserver no longer reads `canRemove`.
- App: the Remove button on Settings → Agents rows, `Accounts::can_remove` and `accounts::remove`.
- Fake server and test world: `install/remove`, `CanRemove`, `RemoveChatProvider`. The install wire test keeps its install half; the outpost stack test keeps its other commands.
- Docs: using-sigma, writing-harness-plugins (the accounts binding no longer lists `install/remove` or `canRemove`), the drive-attn feature map.

Sigma's own `install/remove` and `canRemove` go in a Sigma landing next; attn ignores both meanwhile. Tests: chat sign-in and Settings wire tests (410), TestAMissingProviderInstallsAndWaitsToSignIn, TestACancelledOrFailedInstallLeavesTheProviderNotInstalled, TestEveryChatAccountCommandForAnOutpostRunsOnTheOutpostsServer.
