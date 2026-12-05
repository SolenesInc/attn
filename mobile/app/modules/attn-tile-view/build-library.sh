#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
usage: build-library.sh iphonesimulator | iphoneos [ARCH...] | android ABI...

Builds native/crates/attn-tile-mobile, the tile host the phone app's tile view
runs, with the phone profile, and puts the library where this module links it:
  iphonesimulator, iphoneos  build/<platform>/libattn_tile_mobile.a, one slice
                             per ARCH (arm64, x86_64; default: Xcode's ARCHS)
  android ABI...             build/jniLibs/<ABI>/libattn_tile_mobile.so
                             (ABI: arm64-v8a, armeabi-v7a, x86_64, x86)

The iOS pod's script phase and the Android module's Gradle task run it, so each
app build builds the slices it links. Android reads the NDK from
ANDROID_NDK_HOME and the app's minimum API level from ATTN_ANDROID_MIN_SDK,
which the Gradle task sets. CARGO_BUILD_JOBS limits cargo's jobs. It finds
cargo and rustup in ~/.cargo/bin, as Xcode and Android Studio start it without
the shell's PATH.
USAGE
}

here=$(cd "$(dirname "$0")" && pwd)
PATH=$HOME/.cargo/bin:$PATH
native=$(cd "$here/../../../../native" && pwd)
out=$here/build
profile=phone

build() {
  local target=$1 crate_type=$2
  rustup target list --installed | grep -qx "$target" || rustup target add "$target"
  cargo rustc --manifest-path "$native/Cargo.toml" -p attn-tile-mobile --lib --profile "$profile" \
    --target "$target" --crate-type "$crate_type"
}

ios() {
  local platform=$1 arch target slices=()
  shift
  [ $# -gt 0 ] || set -- ${ARCHS:-arm64}
  unset SDKROOT
  export HOST_CC=/usr/bin/cc HOST_CXX=/usr/bin/c++
  : "${IPHONEOS_DEPLOYMENT_TARGET:=16.4}"
  export IPHONEOS_DEPLOYMENT_TARGET
  for arch in "$@"; do
    case $platform/$arch in
      iphoneos/arm64) target=aarch64-apple-ios ;;
      iphonesimulator/arm64) target=aarch64-apple-ios-sim ;;
      iphonesimulator/x86_64) target=x86_64-apple-ios ;;
      *) echo "no Rust target for $platform $arch" >&2; exit 64 ;;
    esac
    build "$target" staticlib
    slices+=("$native/target/$target/$profile/libattn_tile_mobile.a")
  done
  mkdir -p "$out/$platform"
  lipo -create "${slices[@]}" -output "$out/$platform/libattn_tile_mobile.a"
}

android() {
  local ndk=${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME to the NDK the app builds with}
  local api=${ATTN_ANDROID_MIN_SDK:?set ATTN_ANDROID_MIN_SDK to the app minimum API level}
  local host bin abi target clang env upper
  case $(uname -s) in
    Darwin) host=darwin-x86_64 ;;
    Linux) host=linux-x86_64 ;;
    *) echo "no NDK toolchain for $(uname -s)" >&2; exit 1 ;;
  esac
  bin=$ndk/toolchains/llvm/prebuilt/$host/bin
  for abi in "$@"; do
    case $abi in
      arm64-v8a) target=aarch64-linux-android clang=aarch64-linux-android ;;
      armeabi-v7a) target=armv7-linux-androideabi clang=armv7a-linux-androideabi ;;
      x86_64) target=x86_64-linux-android clang=x86_64-linux-android ;;
      x86) target=i686-linux-android clang=i686-linux-android ;;
      *) echo "unknown ABI $abi" >&2; exit 64 ;;
    esac
    env=${target//-/_}
    upper=$(printf '%s' "$env" | tr '[:lower:]' '[:upper:]')
    export "CC_$env=$bin/$clang$api-clang" "CXX_$env=$bin/$clang$api-clang++" "AR_$env=$bin/llvm-ar"
    export "CXXSTDLIB_$env=c++_static" "CARGO_TARGET_${upper}_LINKER=$bin/$clang$api-clang"
    build "$target" cdylib
    mkdir -p "$out/jniLibs/$abi"
    "$bin/llvm-strip" -o "$out/jniLibs/$abi/libattn_tile_mobile.so" "$native/target/$target/$profile/libattn_tile_mobile.so"
  done
}

case ${1:-} in
  iphonesimulator | iphoneos) ios "$@" ;;
  android)
    shift
    [ $# -gt 0 ] || { usage >&2; exit 64; }
    android "$@"
    ;;
  -h | --help) usage ;;
  *) usage >&2; exit 64 ;;
esac
