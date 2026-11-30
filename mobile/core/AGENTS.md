# Phone core (`mobile/core/`)

The phone app's platform-free code: the link to the home, Noise, the Home
Gateway types, the queue, asks, the garden and the terminal. The app in
`../app` runs it.

- This package depends on no platform, so it imports no React Native or Expo
  module. A platform primitive comes in as an argument, as `NoiseCrypto`
  brings X25519 and ChaCha20-Poly1305.
- The app serves this package's `effect` and `@noble/*` imports from its own
  copies, as `../app/AGENTS.md` says.
- WebKit on iOS turns a double tap into `dblclick` only when the document has
  a `dblclick` listener, so the terminal listens for it on its document; a
  listener on the terminal's element alone never fires.
- `make generate-types` writes `src/homeGateway/generated.ts` and
  `version.ts`.
- `make check-mobile` installs and checks this package, then `../app`.
