Release, nightly-release, and publish workflows now download fresh toolchains without restoring from GitHub Actions cache and always compile locally with `KILN: local`.

Normal CI jobs can write any Actions cache key, and restored toolchains or build caches are not verified against upstream checksums. Running a signed release build beside an untrusted cache entry let a compromised CI job reach signing credentials or shipped binaries. In addition, release builds of `attn-pty-host` and the macOS app use Cargo's `release` profile rather than `public`, so the build store's `public`-only check did not block remote pickup on its own.

How CI and release workflows are separated now:

```mermaid
flowchart LR
  CI[CI and nightly test jobs] -->|keep caching| Cache[(Actions cache)]
  Rel[Release, nightly release, mobile and image publish jobs] -->|cache: false, no cache restores| Fresh[Fresh toolchain download]
  Rel -->|KILN: local| Local[Local compilation only]
```

The shared toolchain setup action accepts a `cache` input that defaults to `'true'`, so push and pull-request CI keep caching while every release and publish workflow opts out (`cache: 'false'`). Signed mobile distribution workflows drop Rust build caching, `setup-go` and `setup-blood` disable their built-in caches in release jobs, and `Makefile` forces `KILN=local` whenever `CHANNEL=release`.

A landing check runs whenever `.github/` changes and refuses any release or publish workflow that omits `KILN: local`, sets `KILN_CI_PROXY`, or enables an Actions cache restore.
