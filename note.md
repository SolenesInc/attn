The app no longer gets the same list of outposts twice in a row. Nothing on the screen changes.

The daemon sends its apps the whole list of outposts each time something about one of them changes. A change is stored first and announced a moment later. When another list was being built in that moment, it already showed the change, and the change then sent a list of its own with exactly the same content.

```mermaid
sequenceDiagram
    participant N as Notebook step
    participant D as Daemon, list sender
    participant A as App
    Note over D: builds a list for an earlier change
    N->>D: stores its error, asks for a list
    D->>A: list 1, already shows the error
    Note over D,A: before: list 2, the same content
    Note over D,A: now: list 2 is not sent
```

The repeat was harmless for people, but one test counts these lists, to prove that an unreachable outpost does not flood the app while attn redials it. The repeat made that test fail now and then and stopped a landing. Two earlier repairs made the test wait for the step that asks for the list. That step can finish while its list is still waiting to be sent, so the failure came back.

The daemon now remembers, for each connected app, a hash of the last list it sent, and skips a list that is the same. A new first screen clears that memory, so an app never stays on an old list. Each time an outpost changes state the list carries a new time, so an outpost that is lost and comes back is always reported.

With the failing order forced, the test failed 20 of 20 times before and passes 20 of 20 now.
