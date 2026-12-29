Asks on both desktop and mobile now resolve seed and agent mentions through the same lookup path as terminals, chats, documents, and reviews. Common single words like "what", "settings", or "garden" no longer turn into links when an old harvested seed happens to share that single-word slug.

### Why single words were turning into links

Terminals, chats, markdown tiles, and reviews already required a bare slug to contain at least one hyphen (two or more words) before looking it up. Asks were the one holdout: both the desktop and mobile apps still called a separate daemon command (`ask_seed_mentions`) that scanned every seed in the profile's history and matched any unique slug of any length. Once a profile had a single harvested seed titled "What it is" (`what`) or "Settings" (`settings`), every ask containing that word linked to it.

### How ask mentions resolve now

Both apps now drop `ask_seed_mentions` and reuse their existing mention index, resolving bare seed ids (`s-xxxxxx`), hyphenated slugs (`cache-migration`), session ids, and explicit `[label](attn://seed/...)` links on demand when an ask is on screen. When two seeds share a hyphenated slug, a bare mention resolves to the newest seed while an explicit `attn://seed/<id>` link always points to its exact seed.

The daemon still serves `ask_seed_mentions` only for already-installed older phones, now filtered to hyphenated slugs so installed phones stop mislinking single words immediately.

Before and after routing across desktop, mobile, and already-installed old phones:

```mermaid
flowchart LR
  subgraph Before
    DA1[Desktop ask] -->|ask_seed_mentions| AS1[attnd-asks full-garden scan, any slug]
    MA1[Mobile ask] -->|ask_seed_mentions| AS1
    DT1[Desktop chat / terminal / docs] -->|garden_seeds_lookup| GL1[Shared lookup, hyphenated slugs]
    MC1[Mobile chat] -->|seed_lookup| GL1
  end
  subgraph After
    DA2[Desktop ask] -->|garden_seeds_lookup| GL2[Shared lookup, hyphenated slugs]
    DT2[Desktop chat / terminal / docs] -->|garden_seeds_lookup| GL2
    MA2[Mobile ask] -->|seed_lookup| GL2
    MC2[Mobile chat] -->|seed_lookup| GL2
    OP[Installed old phones, api <= 54] -->|ask_seed_mentions| OPH[old_phones shim, hyphenated slugs only]
  end
```

For example, in an ask reading *"Review `cache-migration` and check settings for [Settings](attn://seed/s-a9cqqw)"* when a profile has harvested seeds `cache-migration` and `settings` (`s-a9cqqw`):
- `cache-migration` resolves through the shared lookup and links with its seed state mark.
- Plain `"settings"` stays plain text.
- `[Settings](attn://seed/s-a9cqqw)` remains an exact link to `s-a9cqqw`.

Unifying desktop asks onto the shared markdown `Ids` lookup also exposed a thread-local cache collision in `rune-kit`'s `TextLinksCache` when two separate `Ids` instances started at revision 0 on the same thread; each `Ids` instance now carries a monotonic identity in its hash key so separate app states never reuse each other's unresolved frame-1 links.

### Tagging and expiring old-phone compatibility code

Compatibility code kept only for older Home Gateway phone releases is now structurally quarantined so it cannot be accidentally copied into new features and fails to build once the compatibility floor moves past it:

- In `home_gateway.tsp`, retired models, enums, and fields carry `#deprecated "old phones only, until api <N>; <replacement>"`.
- The Rust Home Gateway generator emits `#[deprecated(...)]` on those types and fields, so new Rust code referencing them fails `-D warnings` outside the isolated `old_phones` module.
- `scripts/check-home-gateway-compat` validates the annotation format and fails if any `until api <N>` falls below `HOME_GATEWAY_OLDEST_API_VERSION`.
- Old-phone daemon handlers (`ask_seed_mentions` and the retired api 45 chat go-back shims) live under `rust/attnd/phones/src/old_phones/` behind compile-time `UNTIL_API >= OLDEST_API_VERSION` assertions.

### Trade-offs

- A brand-new phone build talking to an older pre-api-41 home resolves bare ids and explicit links in asks (from api 37) and leaves bare slugs plain rather than falling back to `ask_seed_mentions`.
- When two seeds share a hyphenated slug, bare mentions in asks now point to the newest seed rather than staying unlinked, matching terminals, chats, and markdown tiles.
