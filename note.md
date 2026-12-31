`scripts/rust-build-store_test.sh` now passes when the caller exports `CARGO_TERM_COLOR=always`, as GitHub Actions does.

The script scrubs caller environment variables at startup so its plain-pipe cases see uncolored output from the fake `kiln` helper, while its PTY color cases set or clear `CARGO_TERM_COLOR` explicitly. `CARGO_TERM_COLOR` was missing from that startup `unset` list, so forced color from CI leaked into the plain-pipe compile-failure case and broke its plain-text check.
