A landing that builds the daemon together with its tests now builds it once. Since 216b29209b it built the daemon twice, which cost 169 to 449 seconds in each such landing.

The gate keeps each finished daemon in a store on the machine, under a key made from the daemon's sources and from the arguments of its build. Before storing, it works out the key again, to be sure that no source changed during the build. Building the tests in the same call added their names to those arguments in between. The second key was then always different, the finished daemon was thrown away, and the Go tests built another one in a second folder.

```mermaid
flowchart LR
  A[Key from sources and arguments] --> B[Build daemon and tests]
  B --> C[Key again]
  C -->|before: always different| D[Not stored, built again for the Go tests]
  C -->|now: same key| E[Stored, the Go tests take it]
```

The names of the tests are now kept apart from the arguments that the key covers. A source that really changes during a build still keeps the result out of the store.
