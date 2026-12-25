#!/usr/bin/env bash
# Builds the Go and the Rust attnd and compares them on every case. Arguments go to the comparer.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attnd-compare.XXXXXX")"
trap 'rm -rf "$work"' EXIT

bash scripts/build-libghostty-vt.sh >&2
bash scripts/build-attnd-linked.sh >&2
CGO_CFLAGS="$(cat go-cgo-cflags)" go build -ldflags=-w -o "$work/attnd-go" ./cmd/attnd
cargo build --manifest-path rust/Cargo.toml --locked -p attnd
go run ./scripts/attnd-compare -go "$work/attnd-go" -rust rust/target/debug/attnd "$@"
