# Phone core (`mobile-next/core/`)

The phone app's platform-free code: the link to the home, Noise, the Home
Gateway types, the queue, asks, the garden and the terminal. The Capacitor app
in `mobile/` runs it, and the Effect UI native app growing in `mobile-next/`
will run the same copy.

- This package depends on no platform, so its type check refuses an import of
  Capacitor, Foldkit or React Native. A platform primitive comes in as an
  argument, as `NoiseCrypto` brings X25519 and ChaCha20-Poly1305.
- `mobile/` links this package, and its Vite config dedupes `effect` and
  `@noble/*` so its bundle holds one copy of each (a second `effect` added
  110 kB). Keep those versions the same in both `package.json` files.
- WebKit on iOS turns a double tap into `dblclick` only when the document has
  a `dblclick` listener, so the terminal listens for it on its document; a
  listener on the terminal's element alone never fires.
- `make generate-types` writes `src/homeGateway/generated.ts` and
  `version.ts`.
- `make check-mobile` installs and checks this package, then `mobile/`.
