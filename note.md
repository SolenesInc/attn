Disabling a plugin now always stops the programs of its modules, also when the plugin is disabled at the moment one of them starts.

A plugin can ship a module, and a module can have a program that attn keeps running. When surfaces turn on, or a plugin changes, attn sets the module up in the background: it reads the version to run, then launches its programs. A disable that came between those two steps found nothing to stop. The launch then went on, and the program of a disabled plugin kept running.

```mermaid
sequenceDiagram
    participant S as Module setup
    participant P as Program
    participant D as Plugin disable
    Note over S,D: Before
    S->>S: read the version to run
    D->>P: stop (nothing runs yet)
    S->>P: launch
    Note over P: keeps running
    Note over S,D: Now
    S->>S: read the version to run
    D->>D: wait for the module's turn
    S->>P: launch
    D->>P: stop
```

Every other change of a module already waits for its turn, so that two changes of one module never overlap. Changes of plugins, and turning surfaces off or on, now do the same. Such an action can therefore wait a moment while the module is being set up.

A test failed once on `main` in this gap. It also took "started" in the list of modules as proof that the program ran, but attn shows that word before the launch. The test is now in Rust and waits for the launch. A second test disables the plugin inside the gap.

Turning modules off altogether has the same gap and is not changed here.
