#!/usr/bin/env bash
# measure.sh <probe> <workdir> <phase: idle|build|starve> [starve args]
# Records one vitals line a second to <workdir>/<phase>.tsv while the phase runs.
set -u
probe=$1; work=$2; phase=$3; shift 3
mkdir -p "$work"
folders="$HOME/projects,$work"
case "$phase" in
idle)
  "$probe" -mode watch -every 1s -folders "$folders" > "$work/idle.tsv" & w=$!
  sleep 60; kill $w ;;
build)
  rm -rf "$work/t-native" "$work/t-pty" "$work/gocache" "$work/build.status" "$work/bd"
  export CARGO_BUILD_BUILD_DIR="$work/bd"
  "$probe" -mode watch -every 1s -folders "$folders" > "$work/build.tsv" & w=$!
  start=$(date +%s)
  ( cd "$work/src/native" && CARGO_TARGET_DIR="$work/t-native" cargo build --release --workspace --locked ) > "$work/build-native.log" 2>&1; echo "native exit $?" >> "$work/build.status"
  ( cd "$work/src" && CARGO_TARGET_DIR="$work/t-pty" cargo build --manifest-path pty-host/Cargo.toml --release --locked ) > "$work/build-pty.log" 2>&1; echo "pty-host exit $?" >> "$work/build.status"
  ( cd "$work/src" && CGO_CFLAGS="$(cat go-cgo-cflags)" GOCACHE="$work/gocache" go build -o "$work/attnd" ./cmd/attnd ) > "$work/build-go.log" 2>&1; echo "go exit $?" >> "$work/build.status"
  echo "seconds $(( $(date +%s) - start ))" >> "$work/build.status"
  kill $w ;;
prep)
  ( cd "$work/src" && ./scripts/build-libghostty-vt.sh ) > "$work/prep.log" 2>&1; echo "prep exit $?" ;;
starvebuild)
  "$probe" -mode starve -folders "$folders" "$@" > "$work/starvebuild-hog.tsv" 2>&1 & hog=$!
  sleep 40
  rm -rf "$work/t-starved" "$work/bd-starved"
  export CARGO_BUILD_BUILD_DIR="$work/bd-starved"
  "$probe" -mode watch -every 1s -folders "$folders" > "$work/starvebuild.tsv" & w=$!
  ( cd "$work/src/native" && CARGO_TARGET_DIR="$work/t-starved" cargo build --release --workspace --locked ) > "$work/starvebuild-native.log" 2>&1; echo "starved native exit $?" >> "$work/build.status"
  kill $w $hog 2>/dev/null ;;
starve)
  "$probe" -mode starve -folders "$folders" "$@" > "$work/starve.tsv" 2>&1 ;;
esac
echo done
