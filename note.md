# A changed module program saves its state before its new version starts

A module can have a program: a process that attn keeps running, such as one that fetches messages for a screen. When someone pushes a new version of the module, saves a file in its folder or undoes a change, attn restarts the program on the new files.

attn now waits until the old process has ended before it starts the new one. Before, it started the new one at once. Both could run for up to 3 seconds in the same folder, and whatever the old one saved last was dropped without a word.

```mermaid
sequenceDiagram
    participant Agent
    participant attn
    participant Old as Old process
    participant New as New process
    Agent->>attn: push version 2
    attn->>Old: close stdin
    attn-->>Agent: version 2 runs
    Old->>attn: put its last value
    attn->>attn: save the value
    Old->>attn: exit
    attn->>New: start on the files of version 2
```

The push itself does not wait, and neither do the screens or the module's other programs. A program that ignores its closed stdin is killed after 3 seconds, as before, and the new one starts then. Meanwhile `attn module programs` lists the program as `starting`.

A change that comes during the wait counts too. When the old process ends, attn looks again at what should run, so a program that was stopped meanwhile stays stopped.

One narrow case stays as it was. When a stop comes in the few milliseconds in which attn launches a timed or on-call program, that process can still overlap with the next one.
