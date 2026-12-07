Repairs main CI after 0de21bdd9.

- **ptybackend**: the shared-host tests now run in parallel, so two of them can no longer set a package-level idle timeout that the other tests read (a data race under `-race`). The timeout is now an unexported field of `WorkerBackendConfig`, set per backend. Production never set it.
- **state explain** now computes its fact ages (`in_state_for`, `since_model_request`) from the daemon's clock, the same clock the attention checkpoints use, instead of the wall clock. Two reads on a stepped test clock now agree.
