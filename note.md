A test that failed now and then on `main` now waits for the right message. Nothing in attn itself changes.

Each profile picks its own sidebar and shelf screen. When one profile's pick changes, attn tells every open app, and each app hears its own profile's value. The test has two apps on two profiles, and it waited only for the app that made the pick:

```mermaid
sequenceDiagram
    participant T as test
    participant D as attn
    participant A as app on profile 1
    participant B as app on profile 2
    T->>A: pick a screen
    A->>D: set it for profile 1
    D-->>A: your screen is the pick
    T->>B: pick another screen
    D-->>B: your screen is empty (late, from the first pick)
    B->>D: set it for profile 2
    Note over T: read "empty" as the answer to the second pick
    D-->>B: your screen is the second pick
```

The late message was correct when attn sent it, and the app got the right value right after it. The test now waits until both apps have heard the first pick before it makes the second. Run alone, it failed 22 of 81 times before and 0 of 60 after.
