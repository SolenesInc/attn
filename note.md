When the Notebook's sync engine crashes while a home is moving to another machine, the move now ends with the reason and attn keeps running. Before, the same crash could take the whole daemon down, and `attn home move` printed only `receive response: EOF`.

attn runs the sync engine inside the daemon, and catches a crash of the engine so that it ends the engine alone. During a move, the daemon asks the engine to hand over each Notebook folder. If the engine stops before a folder is handed over, the daemon asks it one more question, how many items were left, so that it can say why the move failed. That last question was the only one asked without the catch. If the engine was already broken at that moment, the question crashed too, and nothing stopped it from ending the daemon.

The question now goes through the same catch as the others, so the person who started the move reads:

```
outpost does not have all of the Notebook: …/data/notebook: it panicked: the clock of the Notebook engine is broken
```

It happened only when the engine stopped in a narrow window of the move, which is why the test for it failed on `main` once and passed before.
