## Crate sharing is off again in the landing gate

The gate's clone for the Rust tests builds attn's crates itself again, as before 68f3516e4c. It could refuse a good landing: the cleanup of mbx deleted files under `~/.cache/mbx/out-dirs` during a build, and the build store then refused attnd.

```mermaid
flowchart LR
  A["gate takes a clone, holds its lock"] --> B{"rust/target has<br/>.takes-shared-crates?"}
  B -- yes --> C["empty rust/target, once"]
  B -- no --> D["keep what the last gate built"]
```

The next gate in each marked clone compiles rust/ from nothing, once.
