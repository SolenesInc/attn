# Phone core (`mobile/core/`)

The phone app's platform-free code: the link to the home, Noise, phone keys,
push signing, the Home Gateway types, the attention queue, asks, the garden,
and the terminal. The app in `../app` runs it.

- This package depends on no platform, so its type check refuses DOM globals
  and imports of React Native or Expo. A platform primitive comes in as an
  argument, as `NoiseCrypto` brings X25519 and ChaCha20-Poly1305.
- The app serves this package's `effect` and `@noble/*` imports from its own
  copies, as `../app/AGENTS.md` says.
- `make generate-types` writes `src/homeGateway/generated.ts` and
  `src/homeGateway/version.ts`.
- `make check-mobile` installs and checks this package, then `../app`.
