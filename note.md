While attn replaced a profile's shared Codex app-server, it could tell the app for a moment that no restart was owed. The state was read twice, and a restart that began between the two reads answered no to both questions. It now comes from one read.

This is also why `TestSharedCodexRestartsOnceQuietWhenPersistedConfigHashDrifts` failed on main in 1 to 2 percent of runs. A new test holds an app's first screen between the read and the answer, and fails every time without the fix.

One visible difference: a restart owed for a config change still shows as pending while attn's connection to the app-server is down. Before, it showed as none.
