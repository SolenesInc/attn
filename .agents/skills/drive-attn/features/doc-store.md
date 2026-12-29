# Document store

The document store keeps JSON documents that agents share. Each document is a JSON object addressed by a namespace, a collection, and an id. Whoever declares a collection names the fields that queries can filter and sort by. An agent can ask the store to apply a change only if nobody else changed the document since the agent read it. An agent can also watch a query, and the store delivers the query's result again after each write.

- **People:** nothing in the app shows the document store. In their own shell, people run the same commands as agents.
- **Agents:** agents run `attn doc define`, `undefine`, `collections`, `put`, `get`, `delete`, `query`, `count`, and `watch`.
  - Only the second half of `attn doc --help` teaches these commands. attn's prompts do not name them, and neither attn's tools nor the plugin API has a function for the document store.
  - `attn doc read`, `edit`, `patch`, `comment`, `reply`, and `threads` belong to another feature and work on document files ([notebook.md](notebook.md)).

## Differs

- **Profiles:** documents do not belong to a profile, so agents and shells in every profile read and write the same collections.
- **Garden and crew:** attn keeps garden seeds and crew members in the same document store, so `attn doc collections` lists `core/garden` and `core/crew`. Every other `attn doc` command refuses those two namespaces because their items belong to a profile. Use `attn seed` and `attn crew` instead.
- **Restart:** collections and documents survive a daemon restart. A watch with `--resume` waits for the daemon for as long as the daemon is away. A watch without `--resume` exits with code 1 when the daemon stops.
- **Slow watchers:** a write never waits for a watch. When several writes land while a watch is still reading, the watch receives them together as one delivery.
- **Cost of a watch:** a watch does nothing between writes, but each write to a collection reruns the query of every open watch on that collection.
- **Outposts:** the home holds the document store, so a command on an outpost goes to the home. An agent on an outpost reads and writes the same documents, but cannot read or write them while the home is unreachable.

## Traps

- Although `attn doc --help` says otherwise, a watch delivers even after a write that does not change the query's result. Such a delivery has an empty `changed` list, so do not count deliveries to count changes.
- In every watch delivery, `documents` holds the whole result, and only `changed` names the documents whose bodies the daemon sent for that delivery.
- Quote a `--where` expression that contains `<` or `>`. Without quotes, the shell reads the signs as redirections: `>=1` writes the output to a file named `=1`, and `<=5` reads the input from a file named `=5`.
- `--limit 0` uses the default limit. It does not return all documents.
- `query --json` and `get --json` do not report the position of the answer. Without `--json`, `query` and `get` print that position on stderr alongside attn's `[attn instance=…]` line, so keep stderr separate from the output that you parse.
- A watch runs until something ends it, so run the watch in the background. Start the watch in a subshell that saves the process id and writes the exit code when the watch ends: `(./attn doc watch … > out 2> err & echo $! > pid; code=0; wait "$!" || code=$?; echo "$code" > exit) &`. To end the watch, remove the collection or stop the process with that id.

## By hand

- **An agent on an outpost:** this check needs a second machine enrolled as an outpost ([outposts.md](outposts.md)). Declare a collection on the home, and have an agent on the outpost run `attn doc put`. `attn doc get` on the home then prints the body that the agent wrote.
