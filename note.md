Pick up finished Linux debug `attnd` builds from kiln in `ci.yml`'s `Programs` job on `push`, cutting `Build attnd` from 113–170s to 16–21s (8.1× faster mean) across 3 paired test-branch commits while keeping public releases compiled strictly on GitHub.

### What changed

- **`.github/actions/setup-kiln`**: downloads SHA-256-pinned `SolenesInc/kiln` `v0.3.2` (`kiln-linux-x86_64.tar.gz`), extracts only `bin/kiln` and `bin/cargo`, and prepends them to `PATH`.
- **`scripts/lib/kiln.sh` & `scripts/lib/rust-build-store.sh`**: `kiln_is_configured()` accepts `KILN_CI_PROXY` when `KILN != local` (preserving `KILN=local` first), and `cargo_build()` strips `ACTIONS_ID_TOKEN_REQUEST_URL` and `ACTIONS_ID_TOKEN_REQUEST_TOKEN` before local fallback so `build.rs` never sees GitHub OIDC credentials.
- **`.github/actions/share-built-attnd` & `.github/workflows/{ci,ci-linux,release}.yml`**: factors reusable Linux CI jobs into `ci-linux.yml` (`KILN: local`, zero `id-token: write`) for `release.yml` and `ci.yml`; grants `id-token: write` only to `ci.yml`'s `Programs` job and scopes `KILN_CI_PROXY` + `KILN_CI_VERIFY_KEYS` strictly to the `Build attnd` step on `push`. One-line rollback: remove `kiln-ci-proxy:` in `ci.yml`.
- **`scripts/check-release-workflows`**: recursively checks workflows called by release/publish workflows to forbid `id-token: write`, `KILN_CI_PROXY`, and `kiln-ci-proxy`.

### Proof (seed `s-r7trsa`)

- **C61 test branch (`tmp/kiln-ci-pickup-test`, deleted):** 3/3 kiln hits with verified Ed25519 signatures and 0 fallbacks (`Build attnd` 17s / 16s / 21s vs 170s / 113s / 155s local on the exact same 3 commits; `Programs` 85s / 101s / 123s vs 233s / 171s / 231s); 4th run with `kiln-ci-proxy` scaled to `web=0` (HTTP 503) fell back cleanly in 3.2s and passed green (`15m 12s`).
- **C62 release/public isolation:** `scripts/check-release-workflows_test.sh`, `scripts/rust-build-store_test.sh`, and live `release.sh --dry-run` + `make build-linux-amd64 CHANNEL=release` with `kiln 0.3.2` on `PATH` and `KILN_CI_PROXY` set all made **0 requests** to the door.
