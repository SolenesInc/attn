A script that keeps a surface open with `attn surface open -` now uses one name, `run`, for an action and for its answer. A module's program already did. Before, the script read `call` and had to answer with `done`, so the same form needed two spellings depending on what drew it.

A person presses "Save draft" in the script's surface, and the script reads and answers:

```diff
-{"call":"r-1","command":"save","args":{"surface":"panel","id":"draft","values":{"title":"Trip to Rome"}}}
-{"done":"r-1","outcome":"ok"}
+{"run":"r-1","command":"save","args":{"surface":"panel","id":"draft","values":{"title":"Trip to Rome"}}}
+{"run":"r-1","outcome":"ok"}
```

A running script needs those two edits. One that still answers with `done` is told so, and the action keeps waiting for the right answer:

```json
{"refused":{"surface":"panel","reason":"\"done\" no longer answers an action: use \"run\" instead, such as {\"run\": \"<run>\", \"outcome\": \"ok\"}"}}
```

The shared name brings no new promise. A live script's actions are still not saved or sent again: when the script ends before it answers, the action ends as unknown. A surface opened from a file still sends its answers to the agent's inbox.
