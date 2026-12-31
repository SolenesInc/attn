Pick up finished Linux `native` clippy results from kiln in `.github/workflows/native-clippy.yml` on `push`, reusing the SHA-256-pinned `.github/actions/setup-kiln` action (`SolenesInc/kiln` `v0.3.2`) landed in `b915db998d`.

### What changed

- **`.github/workflows/native-clippy.yml`**: grants `id-token: write` only on the `native` job (keeping top-level `actions: read` / `contents: read`) and passes `kiln-ci-proxy` (gated on `github.event_name == 'push'`) and `kiln-ci-verify-keys` to `./.github/actions/native-clippy`. One-line rollback: remove `kiln-ci-proxy:`.
- **`.github/actions/native-clippy/action.yml`**: adds optional `kiln-ci-proxy` and `kiln-ci-verify-keys` inputs (default `''`), installs `kiln` via `./.github/actions/setup-kiln` only when `kiln-ci-proxy != ''` on Linux X64, and scopes `KILN_CI_PROXY` + `KILN_CI_VERIFY_KEYS` strictly to the `Cargo clippy` step (`kiln` `v0.3.2` strips `ACTIONS_ID_TOKEN_REQUEST_*` on local Cargo fallback).

### Verification

- Live `main` CI push run `53019930666` passed green with Landing 1 picking up `attnd` from kiln (`attnd kiln cache (lynx) · 15s`, `Programs` 100s).
- `scripts/check-release-workflows` passes; `native-clippy.yml` is not called by any release workflow.
- Pre-landing adversarial review (`f461748c`): 0 P0 / 0 P1 findings.
