A dropped, cancelled, or panicked task can no longer stall the daemon's event bus. Previously, holding back uncommitted monitor facts returned a plain integer token that callers had to hand back to the bus manually; if a caller returned early, was cancelled, or panicked before releasing it, every later event stayed hidden from listeners and durable consumers until the daemon restarted.

Now acquiring a hold returns an owned guard (`BusHold`) that cannot be copied or cloned and shares the bus's active-holds map (`Bus::holds`). Normal callers still call `.release()` to remove the hold and check whether it was active before announcing, which disarms `Drop`. If a guard is dropped without calling `.release()`, its `Drop` removes the hold so later announcements proceed instead of stalling.

How a hold's lifecycle changed from manual token release to an RAII guard:

```mermaid
flowchart LR
    subgraph Before["Before: manual HoldToken(u64)"]
        B1["Bus::hold(seq)"] --> B2["HoldToken (Copy)"]
        B2 -- "normal path" --> B3["Bus::release(token)"]
        B2 -- "early return / cancel / panic" --> B4["Token leaked; Bus::announce stalled until restart"]
    end
    subgraph After["After: RAII BusHold"]
        A1["Bus::hold(seq)"] --> A2["BusHold (non-Copy, #[must_use])"]
        A2 -- "normal path" --> A3["hold.release() -> bool (disarms Drop)"]
        A2 -- "early return / cancel / panic" --> A4["Drop removes token; Bus::announce unblocked"]
    end
```

The session monitor index stores `BusHold` alongside committed facts and still checks the boolean returned by `.release()` before calling `announce_committed`, so stopping the bus clears active holds cleanly and avoids redundant announcements.
