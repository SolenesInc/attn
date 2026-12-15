Review fixes for the admitted-directory change.

- Startup revival, reload, show, crew switch and delegated recovery admit the recorded directory without inspecting it; the machine's WithReady checks it as before. Startup revival of 5 sessions: 5 git processes before the admission change, 25 with it, 5 now.
- Reopen and continuation admit with a stat locally, and with the tripwire-bounded routed inspection on an outpost.
- A chat reloaded after its directory was removed works again: it passes before the admission change, fails with it, and passes now. Adapter terminals start inside WithReady.
- The lint catches SpawnOptions{CWD: x} literals, and the two unchecked constructors are allowed only where no check ran before.
- TestASharedCodexLaunchWhoseTerminalCannotStartLetsItsAppServerStop now removes the directory while the app-server boots. The admission change had made a missing directory refuse before the server started, which broke the test.
