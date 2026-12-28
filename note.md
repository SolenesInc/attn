Eight of the daemon's tests pass on `main` again, and a landing that moves or edits the texts agents read now runs them before the push.

These tests check that an agent was given the right words, such as the rules only a bot reads. To know the right words, each test opens the text's file. An earlier landing sorted those files into folders by who reads them, and the tests still looked in the old places:

```text
codex_hidden_wire_test.go:695: open content/agent-trust.md: file does not exist
```

The tests now open the files where they are. What they check did not change, and neither did any text an agent reads.

The earlier landing passed its gate because the gate picks tests by the paths a landing changes. Its list named none of these eight, so nothing ran them. A new group in the gate's list fills that gap:

```mermaid
flowchart LR
  A["A text in agents/, bots/,<br/>bot-workers/ or everyone/<br/>changes or moves"] --> B[Landing gate]
  B --> C[The tests it already picked]
  B --> D["New: the 8 daemon tests<br/>that open a text by its path"]
```

The eight tests took 38 s in one process. The gate splits them over five, which took 35 s including the build, on a busy machine.
