Reading or mutating profile-owned data directly on the daemon store is now a compile error across `rust/attnd`. Every caller must either scope to one profile with `for_profile(profile_id)` or opt into cross-profile access with `across_profiles("why")`.

Previously, `scripts/rust-profile-store` checked request handlers with a regex while leaving the 140 profile-scoped methods public on `attn_store::Store`. Non-handler helpers called them freely, and `across_profiles("why")` returned `&Store`. Now those 140 methods are `pub(crate)` on `Store` and exposed publicly on a new `AllProfilesStore<'_>` view returned by `across_profiles("why")`, while global store methods (profiles, machines, global settings, migrations, `machine_id`) remain public on `Store`.

How callers in `rust/attnd` reach profile-owned data before and after this change:

```mermaid
flowchart LR
  subgraph Before
    B1[Handler or helper] -->|allowed by compiler| B2["Store::session(...)"]
    B3[scripts/rust-profile-store] -. regex on handlers only .-> B1
  end
  subgraph After
    A1[Caller in rust/attnd] -->|for_profile| A2[ProfileStore]
    A1 -->|across_profiles with reason| A3["AllProfilesStore"]
    A1 -. compile error E0624 .-> A4["Store (pub(crate) methods)"]
    A2 --> A4
    A3 --> A4
  end
```

`AllProfilesStore<'_>` is `Copy` and its forwarding methods take `self` by value, so short-lived futures bound to locals (`let fut = store.across_profiles("...").session(id); fut.await`) compile without temporary-lifetime errors. Helpers in `rust/attnd` that already had a profile in scope now use `for_profile`, legitimately daemon-wide paths (startup recovery, monitor, whole-home projections) use `across_profiles` with a reason, and `scripts/rust-profile-store` plus its test and `Makefile` hook are deleted.
