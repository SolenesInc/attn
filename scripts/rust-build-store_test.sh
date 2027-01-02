#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-build-store-test.XXXXXX")" && pwd -P)"
proxy_pid=""
cleanup() {
  if [[ -n "$proxy_pid" ]]; then
    kill "$proxy_pid" 2>/dev/null || true
    wait "$proxy_pid" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT
export XDG_CACHE_HOME="$work/cache with spaces"
store="$XDG_CACHE_HOME/attn/rust-builds"
unset ATTN_BUILD_STORE_LIMIT_GB ATTN_COLOR ATTN_MAKE_UI ATTN_RUST_APP_PROFILE ATTN_RUST_ATTND_PROFILE ATTN_RUST_CLI_PROFILE CARGO_INCREMENTAL CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG CARGO_PROFILE_DEV_DEBUG CARGO_TERM_COLOR CI CLICOLOR CLICOLOR_FORCE KILN KILN_CI_PROXY KILN_HOME KILN_SERVER KILN_PRIORITY NO_COLOR V
PATH="$(IFS=:; rest=""; for d in $PATH; do [[ -n "$d" && ! -x "$d/kiln" ]] && rest="${rest:+$rest:}$d"; done; printf '%s' "$rest")"
export PATH

mkdir -p "$work/bin" "$work/repo/scripts/lib" "$work/repo/cli/attn/src"
cp "$root/scripts/rust-cli.sh" "$root/scripts/rust-zig-linker.sh" "$root/scripts/rust-zig-ar.sh" "$work/repo/scripts/"
cp "$root/scripts/lib/rust-build-store.sh" "$root/scripts/lib/build-ui.sh" "$root/scripts/lib/kiln.sh" "$root/scripts/lib/libghostty-vt.sh" "$root/scripts/lib/sha256.sh" "$root/scripts/lib/lock-fd.sh" "$root/scripts/lib/machine-cargo.sh" "$work/repo/scripts/lib/"
cp "$root/rust-toolchain.toml" "$work/repo/"
printf '[workspace]\nmembers = ["attn"]\nresolver = "2"\n\n[profile.public]\ninherits = "release"\n' > "$work/repo/cli/Cargo.toml"
printf '[package]\nname = "attn"\nversion = "0.0.0"\nedition = "2021"\n' > "$work/repo/cli/attn/Cargo.toml"
printf 'pub fn greeting() -> &'"'"'static str { "%s" }\n' first > "$work/repo/cli/attn/src/lib.rs"
printf 'fn main() { println!("{}", attn::greeting()); }\n' > "$work/repo/cli/attn/src/main.rs"
printf 'outside\n' > "$work/repo/outside.txt"
printf '/cli/target/\n' > "$work/repo/.gitignore"
(cd "$work/repo/cli" && cargo generate-lockfile --offline -q)

real_cargo="$(command -v cargo)"
real_python="$(python3 -c 'import sys; print(sys.executable)')"
zig_bin="$(bash -c "source \"$root/scripts/lib/libghostty-vt.sh\" && vt_zig")"
printf '#!/usr/bin/env bash\necho build >> "%s"\nPATH="${PATH#"%s:"}" exec "%s" "$@"\n' "$work/cargo-runs" "$work/bin" "$real_cargo" > "$work/bin/cargo"
chmod +x "$work/bin/cargo"
export PATH="$work/bin:$PATH"
cargo_runs() { [[ -f "$work/cargo-runs" ]] && wc -l < "$work/cargo-runs" | tr -d ' ' || echo 0; }

git -C "$work/repo" init -q
git -C "$work/repo" add .
git -C "$work/repo" -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false commit -qm fixture
git -C "$work/repo" worktree add -q --detach "$work/second" HEAD

bash "$work/repo/scripts/rust-cli.sh" build --out "$work/out/first/attn" 2> "$work/first.log" || { cat "$work/first.log"; exit 1; }
[[ "$("$work/out/first/attn")" == first ]]
[[ "$(cargo_runs)" == 1 ]]

bash "$work/second/scripts/rust-cli.sh" build --out "$work/out/second/attn"
[[ "$("$work/out/second/attn")" == first ]]
[[ "$(cargo_runs)" == 1 ]] || { echo 'the second worktree rebuilt a CLI the store already held' >&2; exit 1; }
[[ "$(bash "$work/second/scripts/rust-cli.sh" entry)" == "$store/attn/$(bash "$work/repo/scripts/rust-cli.sh" key)" ]]

printf 'pub fn greeting() -> &'"'"'static str { "%s" }\n' second > "$work/second/cli/attn/src/lib.rs"
bash "$work/second/scripts/rust-cli.sh" build --out "$work/out/second/attn" 2> "$work/second.log" || { cat "$work/second.log"; exit 1; }
[[ "$("$work/out/second/attn")" == second ]]
[[ "$(cargo_runs)" == 2 ]]

stored_before="$(find "$store/attn" -mindepth 1 -maxdepth 1 -type d | LC_ALL=C sort)"
printf 'pub fn greeting() -> &'"'"'static str { include_str!("../../../outside.txt") }\n' > "$work/second/cli/attn/src/lib.rs"
if bash "$work/second/scripts/lib/rust-build-store.sh" provide attn 2> "$work/outside.log"; then
  echo 'the store kept a build that read a file outside its input roots' >&2
  exit 1
fi
grep -qF "$work/second/outside.txt" "$work/outside.log" || { cat "$work/outside.log"; exit 1; }
[[ "$(find "$store/attn" -mindepth 1 -maxdepth 1 -type d | LC_ALL=C sort)" == "$stored_before" ]]
[[ "$(cargo_runs)" == 3 ]]

cat > "$work/second/cli/attn/build.rs" <<'RS'
fn main() {
    println!("cargo::rerun-if-changed=../../outside.txt");
    let copy = std::path::Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("copy.txt");
    std::fs::copy("../../outside.txt", copy).unwrap();
}
RS
printf 'pub fn greeting() -> &'"'"'static str { include_str!(concat!(env!("OUT_DIR"), "/copy.txt")) }\n' > "$work/second/cli/attn/src/lib.rs"
if bash "$work/second/scripts/lib/rust-build-store.sh" provide attn 2> "$work/copied.log"; then
  echo 'the store kept a build whose build script copied a file from outside its input roots' >&2
  exit 1
fi
grep -qF "$work/second/outside.txt" "$work/copied.log" || { cat "$work/copied.log"; exit 1; }
[[ "$(find "$store/attn" -mindepth 1 -maxdepth 1 -type d | LC_ALL=C sort)" == "$stored_before" ]]
[[ "$(cargo_runs)" == 4 ]]
rm "$work/second/cli/attn/build.rs"

printf 'pub fn greeting() -> &'"'"'static str { option_env!("ATTN_STORE_PROBE").unwrap_or("unset") }\n' > "$work/second/cli/attn/src/lib.rs"
if ATTN_STORE_PROBE=set bash "$work/second/scripts/lib/rust-build-store.sh" provide attn 2> "$work/env.log"; then
  echo 'the store kept a build that read an undeclared variable' >&2
  exit 1
fi
grep -q '^  ATTN_STORE_PROBE$' "$work/env.log" || { cat "$work/env.log"; exit 1; }
[[ "$(find "$store/attn" -mindepth 1 -maxdepth 1 -type d | LC_ALL=C sort)" == "$stored_before" ]]
unset_probe="$(bash "$work/second/scripts/lib/rust-build-store.sh" provide attn 2>/dev/null)"
[[ "$("$unset_probe")" == unset ]]
[[ "$(cargo_runs)" == 6 ]]

first_entry="$(bash "$work/repo/scripts/rust-cli.sh" entry)"
second_entry="$(dirname "$unset_probe")"
touch -t 202001010000 "$first_entry" "$second_entry"
bash "$work/repo/scripts/rust-cli.sh" build --out "$work/out/first/attn"
[[ "$(cargo_runs)" == 6 ]] || { echo 'a stored CLI rebuilt after its entry aged' >&2; exit 1; }
printf 'pub fn greeting() -> &'"'"'static str { "%s" }\n' third > "$work/second/cli/attn/src/lib.rs"
bash "$work/second/scripts/rust-cli.sh" build --out "$work/out/second/attn" 2>/dev/null
[[ "$(cargo_runs)" == 7 ]]
[[ -d "$first_entry" ]] || { echo 'eviction removed an entry a hit had just used' >&2; exit 1; }
[[ ! -e "$second_entry" ]] || { echo 'an entry untouched for 7 days survived a store write' >&2; exit 1; }

mkdir "$work/without-zig"
for tool in /usr/bin/* /bin/*; do
  case "${tool##*/}" in
    zig | asdf | mise) ;;
    *) ln -sf "$tool" "$work/without-zig/" ;;
  esac
done
stored_before="$(find "$store/attn" -mindepth 1 -maxdepth 1 -type d | LC_ALL=C sort)"
if env -u ZIG PATH="$work/bin:$work/without-zig" bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn --target x86_64-unknown-linux-gnu > "$work/no-zig.out" 2> "$work/no-zig.log"; then
  echo "the store built for glibc 2.28 without zig: $(cat "$work/no-zig.out")" >&2
  exit 1
fi
grep -q 'no zig found' "$work/no-zig.log" || { cat "$work/no-zig.log"; exit 1; }
[[ "$(cargo_runs)" == 7 ]] || { echo 'cargo ran for a glibc 2.28 build although there is no zig' >&2; exit 1; }
[[ "$(find "$store/attn" -mindepth 1 -maxdepth 1 -type d | LC_ALL=C sort)" == "$stored_before" ]]

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) vt_platform=darwin_arm64 ;;
  Linux-x86_64) vt_platform=linux_amd64 ;;
  Linux-aarch64) vt_platform=linux_arm64 ;;
esac
mkdir -p "$work/repo/pty-host/src" "$work/repo/pty-host/dep/src" "$work/repo/third_party/ghostty-vt/$vt_platform/"{lib,include}
printf 'fixture\n' > "$work/repo/ghostty-vt.pin"
printf '[package]\nname = "attn-pty-host"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\nfixture-dep = { path = "dep" }\n\n[features]\nadopt-fault = []\n' > "$work/repo/pty-host/Cargo.toml"
printf '[package]\nname = "fixture-dep"\nversion = "0.0.0"\nedition = "2021"\n' > "$work/repo/pty-host/dep/Cargo.toml"
printf 'pub fn message() -> &'"'"'static str { "fixture" }\n' > "$work/repo/pty-host/dep/src/lib.rs"
cat > "$work/repo/pty-host/src/main.rs" <<'RS'
#[cfg(feature = "adopt-fault")]
compile_error!("this variant does not compile");
fn main() {
    println!("{} {}", fixture_dep::message(), env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT"));
}
RS
(cd "$work/repo/pty-host" && cargo generate-lockfile --offline -q)
printf '%s\n' 'ordinary format-one' 'broken format-two adopt-fault' > "$work/variants"
if bash "$work/repo/scripts/lib/rust-build-store.sh" provide-variants "$work/variants" > "$work/variants.out" 2> "$work/variants.log"; then
  echo "provide-variants succeeded although a variant's build failed: $(cat "$work/variants.out")" >&2
  exit 1
fi
grep -q 'this variant does not compile' "$work/variants.log" || { cat "$work/variants.log"; exit 1; }
[[ "$(find "$store/attn-pty-host-variant" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')" == 1 ]] ||
  { echo 'the store kept an entry for the variant whose build failed' >&2; exit 1; }
[[ ! -e "$store/variant-sets" ]] || { echo 'provide-variants published a variant set although a build failed' >&2; exit 1; }

mkdir -p "$work/repo/rust/attnd/src" "$work/repo/rust/attn-low/src" "$work/repo/rust/attn-testworld/src"
for input in internal/{store,colors/schemes,chatlog/migrations,prompts,catalog/content,modules/builtin,surface,daemon/artifact_page,attnskill,claudemod/mod,harness/internal/{acp/pi,marks,opencode/observer},script} cli/protocol docs/guide; do
  mkdir -p "$work/repo/$input" && printf 'fixture\n' > "$work/repo/$input/input"
done
for input in internal/attnskill/retired_attn_skill_blobs.txt internal/modules/{attn.d.luau,board.md,guide.md,luau.md,programs.md,surface.md} internal/surface/{guide,reference}.md internal/daemon/agent_tools_generated.json internal/script/prelude.js .tool-versions rust/clippy.toml; do
  printf 'fixture\n' > "$work/repo/$input"
done
: > "$work/repo/rust/clippy.toml"
ln -s ../cli "$work/repo/rust/cli"
mkdir -p "$work/repo/rust/.cargo" && : > "$work/repo/rust/.cargo/config.toml"
printf '#!/usr/bin/env bash\necho format\n' > "$work/repo/scripts/snapshot-format.sh"
printf '[workspace]\nmembers = ["attnd", "attn-low", "attn-testworld"]\nresolver = "2"\n\n[profile.public]\ninherits = "release"\n' > "$work/repo/rust/Cargo.toml"
printf '[package]\nname = "attnd"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\nattn-low = { path = "../attn-low" }\n' > "$work/repo/rust/attnd/Cargo.toml"
printf '[package]\nname = "attn-low"\nversion = "0.0.0"\nedition = "2021"\n' > "$work/repo/rust/attn-low/Cargo.toml"
printf 'mod gone;\nfn main() { println!("{} {}", attn_low::low(), gone::WORD); }\n' > "$work/repo/rust/attnd/src/main.rs"
printf 'pub const WORD: &str = "first";\n' > "$work/repo/rust/attnd/src/gone.rs"
printf '[package]\nname = "attn-testworld"\nversion = "0.0.0"\nedition = "2021"\n' > "$work/repo/rust/attn-testworld/Cargo.toml"
printf 'pub fn world() {}\n' > "$work/repo/rust/attn-testworld/src/lib.rs"
printf 'pub fn low() -> &'"'"'static str { "low" }\n' > "$work/repo/rust/attn-low/src/lib.rs"
printf 'fn main() { println!("cargo::rerun-if-env-changed=HOST_CC"); }\n' > "$work/repo/rust/attn-low/build.rs"
(cd "$work/repo/rust" && cargo generate-lockfile --offline -q)
mkdir -p "$work/home/.local/share/mbx/bin" "$work/other-bin"
real_cargo="$(cd "$work/repo" && rustup which cargo)"
printf '#!/usr/bin/env bash\nexport HOST_CC=mbx-c\nexec "%s" "$@"\n' "$real_cargo" > "$work/home/.local/share/mbx/bin/cargo"
printf '#!/usr/bin/env bash\nexport HOST_CC=other-c\nexec "%s" "$@"\n' "$real_cargo" > "$work/other-bin/cargo"
chmod +x "$work/home/.local/share/mbx/bin/cargo" "$work/other-bin/cargo"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" HOME="$work/home"
cp -R "$work/repo" "$work/third"
printf 'fn main() { println!("{} third", attn_low::low()); }\n' > "$work/third/rust/attnd/src/main.rs"
rm "$work/third/rust/attnd/src/gone.rs"

provide_attnd() {
  attnd="$(env -u GITHUB_ACTIONS ATTN_RUST_ATTND_PROFILE="$2" bash "$work/$1/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
}
for profile in release debug public; do
  provide_attnd repo "$profile"
  [[ "$("$attnd")" == 'low first' ]]
  PATH="$work/other-bin:$PATH" provide_attnd third "$profile"
  [[ "$("$attnd")" == 'low third' ]]
done
printf 'fn main() { println!("{} in CI", attn_low::low()); }\n' > "$work/third/rust/attnd/src/main.rs"
attnd="$(GITHUB_ACTIONS=true ATTN_RUST_ATTND_PROFILE=debug bash "$work/third/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$attnd")" == 'low in CI' && -d "$work/third/rust/target/debug" ]] || { echo 'the debug build of attnd in CI did not use the target folder that the Rust cache keeps' >&2; exit 1; }
stored="$(ls "$store/rust-attnd")"
printf 'fn main() { println!("{} in its worktree", attn_low::low()); }\n' > "$work/third/rust/attnd/src/main.rs"
in_worktree() { env -u GITHUB_ACTIONS ATTN_RUST_ATTND_PROFILE=debug bash "$work/$1/scripts/lib/rust-build-store.sh" provide-in-worktree rust-attnd 2> "$work/attnd.log"; }
attnd="$(in_worktree third)" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$attnd")" == 'low in its worktree' && "$attnd" == "$work/third/rust/target/debug/attnd" && "$(ls "$store/rust-attnd")" == "$stored" ]] || { echo 'a build of attnd for its worktree left the worktree or went into the store' >&2; exit 1; }
attnd="$(in_worktree repo)" || { cat "$work/attnd.log"; exit 1; }
[[ "$attnd" == "$store/rust-attnd/"* && ! -s "$work/attnd.log" ]] || { echo 'a worktree built an attnd that the store held' >&2; exit 1; }
printf 'fn main() { println!("{} {}", attn_low::low(), env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT")); }\n#[test]\nfn runs() {}\n' > "$work/third/rust/attnd/src/main.rs"
attnd="$(env -u GITHUB_ACTIONS ATTN_RUST_ATTND_PROFILE=debug bash "$work/third/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$attnd")" == 'low format' ]]
again="$(env -u GITHUB_ACTIONS ATTN_RUST_ATTND_PROFILE=debug bash "$work/third/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$attnd" == "$store/rust-attnd/"* && "$again" == "$attnd" && ! -s "$work/attnd.log" ]] || { echo 'a stored attnd was not reused for the next one who asks' >&2; cat "$work/attnd.log" >&2; exit 1; }
variables="$(env -u GITHUB_ACTIONS ATTN_RUST_ATTND_PROFILE=debug bash "$work/third/scripts/lib/rust-build-store.sh" build-env rust-attnd)"
(
  while IFS= read -r variable; do export "${variable?}"; done <<< "$variables"
  export PATH="$HOME/.local/share/mbx/bin:$PATH" RUSTC_WRAPPER=
  cd "$work/third/rust" && cargo test --no-run -p attn-low -p attnd
) > "$work/tests.log" 2>&1 || { cat "$work/tests.log"; exit 1; }
attnd_as() { env -u GITHUB_ACTIONS ATTN_RUST_ATTND_PROFILE="$1" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd; }
public="$(attnd_as public 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$public" != "$(attnd_as release 2>/dev/null)" && "$public" != "$(attnd_as debug 2>/dev/null)" ]] || { echo 'a public attnd shares its store entry with one of another profile' >&2; exit 1; }
entry_of_attnd() { ATTN_RUST_ATTND_PROFILE=debug bash "$work/repo/scripts/lib/rust-build-store.sh" entry rust-attnd; }
stored="$(entry_of_attnd)"
printf 'pub fn test() {}\n' >> "$work/repo/rust/attn-testworld/src/lib.rs"
[[ "$(entry_of_attnd)" == "$stored" ]] || { echo 'an edit of the tests in attn-testworld asked for another attnd' >&2; exit 1; }
cp "$work/repo/rust/attn-low/src/lib.rs" "$work/low.rs"
printf '// edited\n' >> "$work/repo/rust/attn-low/src/lib.rs"
[[ "$(entry_of_attnd)" != "$stored" ]] || { echo 'an edit of a crate of attnd kept the stored attnd' >&2; exit 1; }
cp "$work/low.rs" "$work/repo/rust/attn-low/src/lib.rs"
if attnd_as publik > "$work/profile.out" 2> "$work/profile.log"; then
  echo "the store took an unknown profile of attnd: $(cat "$work/profile.out")" >&2
  exit 1
fi
grep -q "is 'publik'; it takes release, public or debug" "$work/profile.log" || { cat "$work/profile.log"; exit 1; }
sed -i.bak 's/^readonly stored_attnds_limit_gb=.*/readonly stored_attnds_limit_gb=0/' "$work/repo/scripts/lib/rust-build-store.sh"
printf 'pub const WORD: &str = "newest";\n' > "$work/repo/rust/attnd/src/gone.rs"
newest="$(attnd_as debug 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$newest")" == 'low newest' && "$(ls "$store/rust-attnd")" == "$(basename "$(dirname "$newest")")" ]] || { echo 'a store of attnds over its limit kept more than the newest one' >&2; exit 1; }
attn_as() { ATTN_RUST_CLI_PROFILE="$1" bash "$work/repo/scripts/lib/rust-build-store.sh" "${@:2}" attn; }
printf 'fn main() { println!("{}", if cfg!(debug_assertions) { "debug" } else { "release" }); }\n' > "$work/repo/cli/attn/src/main.rs"
debug_attn="$(attn_as debug provide 2> "$work/attn.log")" || { cat "$work/attn.log"; exit 1; }
release_attn="$(env -u ATTN_RUST_CLI_PROFILE bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn 2> "$work/attn.log")" || { cat "$work/attn.log"; exit 1; }
public_attn="$(attn_as public provide 2> "$work/attn.log")" || { cat "$work/attn.log"; exit 1; }
[[ "$("$debug_attn")" == debug && "$("$release_attn")" == release && "$("$public_attn")" == release ]] || { echo 'the store gave a debug attn to one who asked for no form, or a release one to a test' >&2; exit 1; }
[[ "$(attn_as debug entry)/attn" == "$debug_attn" && "$(attn_as release entry)/attn" == "$release_attn" && "$(attn_as public entry)/attn" == "$public_attn" ]] || { echo 'the forms of attn share a store entry' >&2; exit 1; }
[[ "$public_attn" != "$release_attn" && "$public_attn" != "$debug_attn" ]] || { echo 'a public attn shares its store entry with one of another profile' >&2; exit 1; }
if attn_as publik provide > "$work/profile.out" 2> "$work/profile.log"; then
  echo "the store took an unknown form of attn: $(cat "$work/profile.out")" >&2
  exit 1
fi
grep -q "is 'publik'; it takes release, public or debug" "$work/profile.log" || { cat "$work/profile.log"; exit 1; }

provide_attn_at() { bash "$1/scripts/lib/rust-build-store.sh" provide attn; }
ln -s "$work/second" "$work/linked"
mkdir "$work/second/cli-beside"
printf 'beside' > "$work/second/cli-beside/word.txt"
printf 'within' > "$work/second/cli/word.txt"
printf 'pub fn greeting() -> &'"'"'static str { include_str!("../../target/../word.txt") }\n' > "$work/second/cli/attn/src/lib.rs"
within="$(provide_attn_at "$work/linked" 2> "$work/attn.log")" || { echo 'the store refused a file within a root, read through a link to the checkout' >&2; cat "$work/attn.log" >&2; exit 1; }
[[ "$("$within")" == within ]]
printf 'pub fn greeting() -> &'"'"'static str { concat!(include_str!("../../target/../word.txt"), include_str!("../../target/../../outside.txt"), include_str!("../../../cli-beside/word.txt")) }\n' > "$work/second/cli/attn/src/lib.rs"
printf '%s\n' 'error: attn read files outside its input roots, so the store refuses to keep this build:' "  $work/second/cli-beside/word.txt" "  $work/second/outside.txt" \
  "Add each file's root to the attn recipe in scripts/lib/rust-build-store.sh, or stop reading it." > "$work/refusal"
for checkout in "$work/second" "$work/linked"; do
  if provide_attn_at "$checkout" > "$work/attn.out" 2> "$work/attn.log"; then
    echo "the store kept a build that read files beside its roots: $(cat "$work/attn.out")" >&2
    exit 1
  fi
  sed -n '/^error: /,$p' "$work/attn.log" | cmp - "$work/refusal" || { cat "$work/attn.log"; exit 1; }
done

say() { printf 'pub fn greeting() -> &'"'"'static str { "%s" }\n' "$1" > "$work/second/cli/attn/src/lib.rs"; }
only_finished_programs() {
  local strays
  strays="$(find "$store" -type f ! -name '*.lock' ! -name attn ! -name attnd ! -name attn-pty-host ! -name attn-app ! -name attn-cef-helper ! -name attn-module-check ! -name section)"
  [[ -z "$strays" ]] || { echo "the store holds an unfinished file $1: $strays" >&2; exit 1; }
}
triple="$(rustc -vV | sed -n 's/^host: //p')"

say 'the newest'
[[ "$(find "$store" -mindepth 2 -maxdepth 2 -type d | wc -l)" -gt 1 ]]
newest="$(ATTN_BUILD_STORE_LIMIT_GB=0 provide_attn_at "$work/second" 2> "$work/attn.log")" || { cat "$work/attn.log"; exit 1; }
[[ "$("$newest")" == 'the newest' && "$(find "$store" -mindepth 2 -maxdepth 2 -type d)" == "$(dirname "$newest")" ]] || { echo 'a store over the limit that its caller set kept more than the newest entry' >&2; exit 1; }
only_finished_programs 'after limit eviction'

# Native app recipes (attn-app, attn-cef-helper, attn-module-check): source/release/debug profiles,
# AppleDouble ._* immunity, and CI=true tolerance.
mkdir -p \
  "$work/repo/native/.cargo" \
  "$work/repo/native/crates/attn-app/src" \
  "$work/repo/native/crates/attn-cef-helper/src" \
  "$work/repo/native/crates/attn-tile/src/bin" \
  "$work/repo/native/crates/attn-ui/src" \
  "$work/repo/native/crates/attn-features/src" \
  "$work/repo/native/crates/rune-luau/src" \
  "$work/repo/native/vendor/luau0-src/src" \
  "$work/repo/rust/attn-livedoc/src" \
  "$work/repo/rust/attn-markdown/src" \
  "$work/repo/rust/attn-processes/src" \
  "$work/repo/rust/attn-stamp/src" \
  "$work/repo/rust/attn-values/src" \
  "$work/repo/internal/chromium" \
  "$work/repo/third_party/ghostty-vt/darwin_arm64/"{lib,include}
: > "$work/repo/native/clippy.toml"
: > "$work/repo/native/.cargo/config.toml"
ln -s ../cli "$work/repo/native/cli"
ln -s ../rust "$work/repo/native/rust"
printf 'api_version=1\n' > "$work/repo/internal/chromium/engine.lock"
printf 'lock\n' > "$work/repo/ghostty-vt-native.lock"
printf 'lock\n' > "$work/repo/ghostty-vt-wasm.lock"
printf 'vt\n' > "$work/repo/third_party/ghostty-vt/darwin_arm64/lib/libghostty-vt.a"
printf 'vt\n' > "$work/repo/third_party/ghostty-vt/darwin_arm64/include/vt.h"
printf 'luau\n' > "$work/repo/native/vendor/luau0-src/src/lib.rs"
for crate in attn-livedoc attn-markdown attn-processes attn-stamp attn-values; do
  printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2021"\n' "$crate" > "$work/repo/rust/$crate/Cargo.toml"
  printf 'pub fn marker() {}\n' > "$work/repo/rust/$crate/src/lib.rs"
done
cat > "$work/repo/native/Cargo.toml" <<'TOML'
[workspace]
members = ["crates/*"]
resolver = "2"

[profile.source]
inherits = "release"
TOML
cat > "$work/repo/native/crates/attn-app/Cargo.toml" <<'TOML'
[package]
name = "attn-app"
version = "0.0.0"
edition = "2021"
TOML
cat > "$work/repo/native/crates/attn-app/build.rs" <<'RS'
fn main() {
    println!("cargo::rerun-if-env-changed=CI");
    assert!(std::env::var_os("CI").is_none(), "CI leaked into cargo_build");
}
RS
cat > "$work/repo/native/crates/attn-app/src/main.rs" <<'RS'
fn main() {
    println!("app {}", if cfg!(debug_assertions) { "debug" } else { "opt" });
}
RS
cat > "$work/repo/native/crates/attn-cef-helper/Cargo.toml" <<'TOML'
[package]
name = "attn-cef-helper"
version = "0.0.0"
edition = "2021"
TOML
cat > "$work/repo/native/crates/attn-cef-helper/src/main.rs" <<'RS'
fn main() {
    println!("helper {}", if cfg!(debug_assertions) { "debug" } else { "opt" });
}
RS
cat > "$work/repo/native/crates/attn-tile/Cargo.toml" <<'TOML'
[package]
name = "attn-tile"
version = "0.0.0"
edition = "2021"
TOML
cat > "$work/repo/native/crates/attn-tile/src/bin/attn-module-check.rs" <<'RS'
fn main() {
    println!("check {}", if cfg!(debug_assertions) { "debug" } else { "opt" });
}
RS
for crate in attn-ui attn-features rune-luau; do
  printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2021"\n' "$crate" > "$work/repo/native/crates/$crate/Cargo.toml"
  printf 'pub fn marker() {}\n' > "$work/repo/native/crates/$crate/src/lib.rs"
done
(cd "$work/repo/native" && cargo generate-lockfile --offline -q)

# Default profile is source (optimized), distinct from debug and release; CI=true is tolerated.
app_source="$(CI=true env -u ATTN_RUST_APP_PROFILE bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-app 2> "$work/app.log")" || { cat "$work/app.log"; exit 1; }
[[ "$("$app_source")" == 'app opt' ]]
app_debug="$(ATTN_RUST_APP_PROFILE=debug bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-app 2> "$work/app.log")" || { cat "$work/app.log"; exit 1; }
[[ "$("$app_debug")" == 'app debug' ]]
app_release="$(ATTN_RUST_APP_PROFILE=release bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-app 2> "$work/app.log")" || { cat "$work/app.log"; exit 1; }
[[ "$("$app_release")" == 'app opt' ]]
[[ "$app_source" != "$app_debug" && "$app_source" != "$app_release" && "$app_debug" != "$app_release" ]] || { echo 'app profiles share a store entry' >&2; exit 1; }
if ATTN_RUST_APP_PROFILE=bogus bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-app > "$work/app.out" 2> "$work/app.log"; then
  echo "the store took an unknown app profile: $(cat "$work/app.out")" >&2
  exit 1
fi
grep -q "is 'bogus'; it takes source, release or debug" "$work/app.log" || { cat "$work/app.log"; exit 1; }

# Vendor edits invalidate attn-app/attn-module-check keys; attn-app edits leave attn-cef-helper/attn-module-check keys stable.
app_key_before="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-app)"
helper_key_before="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-cef-helper)"
check_key_before="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-module-check)"
printf '// app edit\n' >> "$work/repo/native/crates/attn-app/src/main.rs"
[[ "$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-app)" != "$app_key_before" ]] || { echo 'attn-app edit did not change attn-app key' >&2; exit 1; }
[[ "$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-cef-helper)" == "$helper_key_before" ]] || { echo 'attn-app edit invalidated attn-cef-helper key' >&2; exit 1; }
[[ "$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-module-check)" == "$check_key_before" ]] || { echo 'attn-app edit invalidated attn-module-check key' >&2; exit 1; }
printf '// luau edit\n' >> "$work/repo/native/vendor/luau0-src/src/lib.rs"
[[ "$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-module-check)" != "$check_key_before" ]] || { echo 'luau0-src edit did not change attn-module-check key' >&2; exit 1; }
[[ "$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-cef-helper)" == "$helper_key_before" ]] || { echo 'luau0-src edit invalidated attn-cef-helper key' >&2; exit 1; }

check_key_before="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-module-check)"
printf '// values edit\n' >> "$work/repo/rust/attn-values/src/lib.rs"
[[ "$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-module-check)" != "$check_key_before" ]] || { echo 'attn-values edit did not change attn-module-check key' >&2; exit 1; }

# AppleDouble ._* files do not change recipe keys.
app_key_clean="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-app)"
printf 'appledouble\n' > "$work/repo/third_party/ghostty-vt/$vt_platform/lib/._libghostty-vt.a"
app_key_ad="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-app)"
rm -f "$work/repo/third_party/ghostty-vt/$vt_platform/lib/._libghostty-vt.a"
[[ "$app_key_ad" == "$app_key_clean" ]] || { echo "AppleDouble ._* file changed attn-app key" >&2; exit 1; }

# Kiln integration in provide: ready (Kept), compiled (Building), fallback (exit 86 via KILN_CARGO without double-asking),
# compile failure (101 fails fast), KILN=local opt-out, public profile opt-out, Mac sectcreate / Linux notebook-sync cleanup,
# cross-target --target placement, and kiln.toml fetch lock parity.
mkdir -p "$work/kiln-bin" "$work/kiln-home"
printf 'https://kiln-test.invalid\n' > "$work/kiln-home/server"
printf 'test-key\n' > "$work/kiln-home/key"
printf 'image = "ubuntu-24.04"\nroot = ".."\n' > "$work/second/cli/kiln.toml"
printf 'image = "ubuntu-24.04"\nroot = ".."\n' > "$work/repo/cli/kiln.toml"
printf 'image = "ubuntu-24.04"\nroot = ".."\n' > "$work/repo/rust/kiln.toml"
printf 'image = "ubuntu-24.04"\nroot = ".."\n' > "$work/repo/pty-host/kiln.toml"
mkdir -p "$work/repo/third_party/ghostty-vt/linux_amd64/"{lib,include}
cat > "$work/kiln-bin/cargo" <<'SH'
#!/usr/bin/env bash
if [[ "${KILN:-}" == local ]]; then
  rest=""
  IFS=:
  for d in $PATH; do [[ "$d/cargo" -ef "$0" ]] || rest="${rest:+$rest:}$d"; done
  unset IFS
  PATH="$rest" exec cargo "$@"
fi
echo "kiln-wrapper-reentered" >> "${KILN_TEST_LOG}"
exit 99
SH
cat > "$work/kiln-bin/kiln" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
printf 'kiln %s | CWD=%s | KILN=%s | COLOR=%s | DEV_DEBUG=%s | OVERRIDE_DEBUG=%s | INCR=%s\n' "$*" "$(pwd -P)" "${KILN:-}" "${CARGO_TERM_COLOR:-}" "${CARGO_PROFILE_DEV_DEBUG:-}" "${CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG:-}" "${CARGO_INCREMENTAL:-}" >> "$KILN_TEST_LOG"
if [[ -n "${KILN_CI_PROXY:-}" && "${KILN:-}" != local ]]; then
  python3 - "$KILN_CI_PROXY" <<'PY'
import sys, urllib.request
req = urllib.request.Request(sys.argv[1].rstrip("/") + "/v1/find", data=b"{}", method="POST")
with urllib.request.urlopen(req, timeout=5) as resp:
    resp.read()
PY
fi
[[ "$1" == cargo ]] || exit 2
shift
target_dir="" profile="debug" cross="" bin_name=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  case "${args[$i]}" in
    --target-dir) target_dir="${args[$((i + 1))]}" ;;
    --release) profile="release" ;;
    --profile) profile="${args[$((i + 1))]}" ;;
    --target) cross="${args[$((i + 1))]}" ;;
    -p) bin_name="${args[$((i + 1))]}" ;;
  esac
done
case "${KILN_TEST_MODE:-ready}" in
  fallback)
    echo "kiln: builds on this machine, because the kiln server did not answer" >&2
    exec "$KILN_CARGO" "$@"
    ;;
  compile-fail)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '\033[1;32m    Building\033[0m on \033[1moma\033[0m\n' >&2
      printf '\033[1;31merror[E0425]\033[0m: cannot find value\n' >&2
    else
      printf '    Building on oma\n' >&2
      echo "error[E0425]: cannot find value" >&2
    fi
    exit 101
    ;;
  interrupt)
    printf '    Building on oma\n' >&2
    exit 130
    ;;
  ready)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '\033[1;32m        Kept\033[0m result of the same build on \033[1mlynx\033[0m\n' >&2
    else
      printf '        Kept result of the same build on lynx\n' >&2
    fi
    ;;
  ready-diag)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '\033[1;32m        Kept\033[0m result of the same build on \033[1mlynx\033[0m\n' >&2
      printf '\033[1;33mwarning\033[0m: unused variable `x`\n' >&2
    else
      printf '        Kept result of the same build on lynx\n' >&2
      printf 'warning: unused variable `x`\n' >&2
    fi
    printf 'kiln: server runs newer version 0.2.0\n' >&2
    ;;
  compiled)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '\033[1;32m    Building\033[0m on \033[1moma\033[0m\n' >&2
    else
      printf '    Building on oma\n' >&2
    fi
    ;;
  worker-switch)
    printf '    Building on lynx\n' >&2
    printf '    Building on oma\n' >&2
    ;;
  new-cache)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '        \033[1m\033[92mKiln\033[0m Using cached build from lynx\n' >&2
    else
      printf '        Kiln Using cached build from lynx\n' >&2
    fi
    ;;
  new-build)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '        \033[1m\033[92mKiln\033[0m Building on oma\n' >&2
    else
      printf '        Kiln Building on oma\n' >&2
    fi
    ;;
  new-no-indent)
    printf 'Kiln Building on forge\n' >&2
    ;;
  new-switch)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '        \033[1m\033[92mKiln\033[0m Building on lynx\n' >&2
      printf '        \033[1m\033[92mKiln\033[0m Leaving lynx. Reassigning.\n' >&2
      printf '        \033[1m\033[92mKiln\033[0m Waiting for a worker.\n' >&2
      printf '        \033[1m\033[92mKiln\033[0m Using cached build from oma\n' >&2
      printf '\033[1;33mwarning\033[0m: unused variable `x`\n' >&2
      printf '        \033[1m\033[92mKiln\033[0m Server 0.2.0 is newer. Run kiln update.\n' >&2
    else
      printf '        Kiln Building on lynx\n' >&2
      printf '        Kiln Leaving lynx. Reassigning.\n' >&2
      printf '        Kiln Waiting for a worker.\n' >&2
      printf '        Kiln Using cached build from oma\n' >&2
      printf 'warning: unused variable `x`\n' >&2
      printf '        Kiln Server 0.2.0 is newer. Run kiln update.\n' >&2
    fi
    ;;
  new-nonroute)
    printf '        Kiln Building on oma extra\n' >&2
    printf '        Building on lynx extra\n' >&2
    printf '        Kiln Using cached build from \n' >&2
    printf '        Kiln Building on  oma\n' >&2
    ;;
  new-fallback)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '        \033[1m\033[92mKiln\033[0m Building locally. No workers are online.\n' >&2
    else
      printf '        Kiln Building locally. No workers are online.\n' >&2
    fi
    exec "$KILN_CARGO" "$@"
    ;;
  new-compile-fail)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '        \033[1m\033[92mKiln\033[0m Building on oma\n' >&2
      printf '\033[1;31merror[E0425]\033[0m: cannot find value\n' >&2
    else
      printf '        Kiln Building on oma\n' >&2
      echo "error[E0425]: cannot find value" >&2
    fi
    exit 101
    ;;
  no-route)
    ;;
esac
out_dir="$target_dir/$profile"
[[ -z "$cross" ]] || out_dir="$target_dir/$cross/$profile"
mkdir -p "$out_dir"
name="${bin_name:-attn}"
[[ "$name" != attnd ]] || name=attnd
[[ "$(basename "$(pwd -P)")" != pty-host ]] || name=attn-pty-host
cat > "$out_dir/$name" <<BIN
#!/usr/bin/env bash
echo "from-kiln:${KILN_TEST_MODE:-ready}:${cross:-host}"
BIN
chmod +x "$out_dir/$name"
SH
chmod +x "$work/kiln-bin/kiln" "$work/kiln-bin/cargo"
export KILN_TEST_LOG="$work/kiln-calls.log"
kiln_calls() { [[ -f "$KILN_TEST_LOG" ]] && wc -l < "$KILN_TEST_LOG" | tr -d ' ' || echo 0; }

say 'kiln ready'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
bin_ready="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_ready")" == 'from-kiln:ready:host' && "$(cargo_runs)" == "$runs" && "$(kiln_calls)" == 1 ]] || { echo 'provide did not use ready kiln result' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }
grep -qE '^  attn               kiln cache \(lynx\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Kept result of the same build on' "$work/kiln.log" || { echo 'kiln routing line was duplicated in stderr' >&2; cat "$work/kiln.log" >&2; exit 1; }
only_finished_programs 'after kiln ready'

# Local store hits stay silent without ATTN_MAKE_UI=1 and print dim `cached` with ATTN_MAKE_UI=1 (both provide and provide-in-worktree).
bin_hit_silent="$(KILN_HOME="$work/kiln-home" PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$bin_hit_silent" == "$bin_ready" && ! -s "$work/kiln.log" ]] || { echo 'local store hit without ATTN_MAKE_UI emitted stderr' >&2; cat "$work/kiln.log" >&2; exit 1; }
bin_hit_ui="$(ATTN_MAKE_UI=1 KILN_HOME="$work/kiln-home" PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$bin_hit_ui" == "$bin_ready" ]] || { echo "stdout polluted under ATTN_MAKE_UI=1: $bin_hit_ui" >&2; exit 1; }
grep -qxF '  attn               cached' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
bin_wt_hit_ui="$(ATTN_MAKE_UI=1 KILN_HOME="$work/kiln-home" PATH="$work/kiln-bin:$PATH" bash "$work/second/scripts/lib/rust-build-store.sh" provide-in-worktree attn 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$bin_wt_hit_ui" == "$bin_ready" ]] || { echo "provide-in-worktree stdout polluted under ATTN_MAKE_UI=1: $bin_wt_hit_ui" >&2; exit 1; }
grep -qxF '  attn               cached' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }

say 'kiln compiled'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
bin_compiled="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=compiled PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_compiled")" == 'from-kiln:compiled:host' && "$(cargo_runs)" == "$runs" && "$(kiln_calls)" == 1 ]] || { echo 'provide did not use compiled kiln result' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }
grep -qE '^  attn               kiln build \(oma\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Building on oma' "$work/kiln.log" || { echo 'kiln Building line was duplicated in stderr' >&2; cat "$work/kiln.log" >&2; exit 1; }
only_finished_programs 'after kiln compiled'

say 'kiln worker switch'
: > "$KILN_TEST_LOG"
bin_switched="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=worker-switch PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_switched")" == 'from-kiln:worker-switch:host' ]]
grep -qE '^  attn               kiln build \(oma\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Building on' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }

say 'kiln no route'
: > "$KILN_TEST_LOG"
bin_noroute="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=no-route PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_noroute")" == 'from-kiln:no-route:host' ]]
grep -qE '^  attn               kiln · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }

say 'kiln fallback'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
bin_fb="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=fallback PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_fb")" == 'kiln fallback' && "$(cargo_runs)" == $((runs + 1)) && "$(kiln_calls)" == 1 ]] || { echo 'provide did not fall back locally once when kiln was unreachable' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }
grep -qF 'kiln: builds on this machine, because the kiln server did not answer' "$work/kiln.log" || { echo 'fallback reason was suppressed' >&2; cat "$work/kiln.log" >&2; exit 1; }
grep -qF '  attn               compiling locally…' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qE '^  attn               built locally · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qE 'kiln (cache|build)' "$work/kiln.log" || { echo 'kiln_try_provide did not yield to provide fallback path' >&2; cat "$work/kiln.log" >&2; exit 1; }
! grep -q 'kiln-wrapper-reentered' "$KILN_TEST_LOG" || { echo 'local fallback re-entered kiln cargo wrapper' >&2; exit 1; }
only_finished_programs 'after kiln fallback'

say 'kiln compile fail'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
rc=0
KILN_HOME="$work/kiln-home" KILN_TEST_MODE=compile-fail PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" > "$work/kiln.out" 2> "$work/kiln.log" || rc=$?
[[ "$rc" -eq 101 ]] || { echo "provide returned $rc on kiln compile error, want 101" >&2; cat "$work/kiln.log" >&2; exit 1; }
[[ ! -s "$work/kiln.out" ]] || { echo "stdout was non-empty on compile failure: $(cat "$work/kiln.out")" >&2; exit 1; }
grep -qF 'error[E0425]: cannot find value' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qxF '  attn               failed (exit 101)' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
[[ "$(cargo_runs)" == "$runs" ]] || { echo 'provide recompiled locally after kiln returned compile error 101' >&2; exit 1; }

say 'kiln interrupt'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
rc=0
KILN_HOME="$work/kiln-home" KILN_TEST_MODE=interrupt PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" > "$work/kiln.out" 2> "$work/kiln.log" || rc=$?
[[ "$rc" -eq 130 ]] || { echo "provide returned $rc on kiln interrupt, want 130" >&2; cat "$work/kiln.log" >&2; exit 1; }
grep -qxF '  attn               failed (exit 130)' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
[[ "$(cargo_runs)" == "$runs" ]] || { echo 'provide recompiled locally after kiln returned interrupt 130' >&2; exit 1; }

say 'kiln opt out'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
bin_local="$(KILN=local KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_local")" == 'kiln opt out' && "$(cargo_runs)" == $((runs + 1)) && "$(kiln_calls)" == 0 ]] || { echo 'KILN=local did not bypass kiln' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }

# Cross-target Linux outpost build passes --target and KILN=remote to kiln.
say 'kiln cross linux'
: > "$KILN_TEST_LOG"
bin_cross="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" bash "$work/second/scripts/lib/rust-build-store.sh" provide attn --target x86_64-unknown-linux-gnu 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_cross")" == 'from-kiln:ready:x86_64-unknown-linux-gnu' ]] || { echo "unexpected cross binary output: $("$bin_cross")" >&2; exit 1; }
grep -q 'KILN=remote' "$KILN_TEST_LOG" && grep -q -- '--target x86_64-unknown-linux-gnu' "$KILN_TEST_LOG" || { cat "$KILN_TEST_LOG"; exit 1; }

# rust-attnd with kiln: debug profile sets debug=none and strips CARGO_INCREMENTAL for kiln while keeping it on local fallback; public profile skips kiln.
printf 'fn main() { println!("kiln attnd"); }\n' > "$work/repo/rust/attnd/src/main.rs"
: > "$KILN_TEST_LOG"
attnd_kiln="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
grep -qE '^  attnd              kiln cache \(lynx\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -q 'DEV_DEBUG= | OVERRIDE_DEBUG= |' "$KILN_TEST_LOG" || { echo 'release rust-attnd unexpectedly set dev debug env vars' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
[[ "$("$attnd_kiln")" == 'from-kiln:ready:host' ]] || { echo "unexpected attnd output: $("$attnd_kiln")" >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
: > "$KILN_TEST_LOG"
attnd_debug_kiln="$(CARGO_INCREMENTAL=1 ATTN_RUST_ATTND_PROFILE=debug KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
grep -q 'DEV_DEBUG=none | OVERRIDE_DEBUG=none | INCR=$' "$KILN_TEST_LOG" || { echo 'debug rust-attnd did not pass debug=none or leaked CARGO_INCREMENTAL to kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
[[ "$("$attnd_debug_kiln")" == 'from-kiln:ready:host' ]] || { echo "unexpected debug attnd output: $("$attnd_debug_kiln")" >&2; exit 1; }
printf 'fn main() { println!("kiln debug fallback"); }\n' > "$work/repo/rust/attnd/src/main.rs"
cat > "$work/home/.local/share/mbx/bin/cargo" <<SH
#!/usr/bin/env bash
printf 'DEV_DEBUG=%s OVERRIDE_DEBUG=%s INCR=%s\n' "\${CARGO_PROFILE_DEV_DEBUG:-}" "\${CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG:-}" "\${CARGO_INCREMENTAL:-}" >> "$work/local-attnd-env.log"
exec "$real_cargo" "\$@"
SH
chmod +x "$work/home/.local/share/mbx/bin/cargo"
: > "$KILN_TEST_LOG"
: > "$work/local-attnd-env.log"
attnd_debug_fb="$(CARGO_INCREMENTAL=1 ATTN_RUST_ATTND_PROFILE=debug KILN_HOME="$work/kiln-home" KILN_TEST_MODE=fallback PATH="$work/kiln-bin:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$attnd_debug_fb")" == 'kiln debug fallback' ]] || { echo "unexpected debug fallback output: $("$attnd_debug_fb")" >&2; exit 1; }
grep -q 'DEV_DEBUG=none | OVERRIDE_DEBUG=none | INCR=$' "$KILN_TEST_LOG" || { echo 'debug fallback leaked CARGO_INCREMENTAL to kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
grep -q '^DEV_DEBUG=none OVERRIDE_DEBUG=none INCR=1$' "$work/local-attnd-env.log" || { echo 'debug local fallback did not keep CARGO_INCREMENTAL=1 and debug=none' >&2; cat "$work/local-attnd-env.log" >&2; exit 1; }
: > "$KILN_TEST_LOG"
attnd_linux_cross="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd --target x86_64-unknown-linux-gnu 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$attnd_linux_cross")" == 'from-kiln:ready:x86_64-unknown-linux-gnu' ]] || { echo "unexpected Linux cross attnd output: $("$attnd_linux_cross")" >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
: > "$KILN_TEST_LOG"
printf 'fn main() { println!("kiln public"); }\n' > "$work/repo/rust/attnd/src/main.rs"
KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" ATTN_RUST_ATTND_PROFILE=public bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd >/dev/null 2> "$work/kiln.log"
[[ "$(kiln_calls)" == 0 ]] || { echo 'public profile attnd unexpectedly asked kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }

# Release/public kiln proxy isolation: with KILN_CI_PROXY pointing at a local HTTP listener,
# a release-profile attn-pty-host build hits the proxy when KILN is unset (positive control),
# while KILN=local (release workflows / CHANNEL=release) and public profile make zero proxy requests.
proxy_ready="$work/proxy.ready"
proxy_log="$work/proxy.requests"
: > "$proxy_log"
mkfifo "$proxy_ready"
"$real_python" - "$proxy_ready" "$proxy_log" <<'PY' &
from http.server import BaseHTTPRequestHandler, HTTPServer
import sys

ready_path, log_path = sys.argv[1], sys.argv[2]

class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        if length:
            self.rfile.read(length)
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(f"POST {self.path}\n")
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"ok\n")

    def log_message(self, format, *args):
        pass

server = HTTPServer(("127.0.0.1", 0), Handler)
with open(ready_path, "w", encoding="utf-8") as f:
    f.write(f"{server.server_address[1]}\n")
    f.flush()
server.serve_forever()
PY
proxy_pid=$!
read -r proxy_port < "$proxy_ready"
proxy_url="http://127.0.0.1:$proxy_port"
proxy_requests() { wc -l < "$proxy_log" | tr -d ' '; }

printf 'key=%s\n' "$(bash -c "source \"$work/repo/scripts/lib/libghostty-vt.sh\" && vt_key")" > "$work/repo/ghostty-vt-native.lock"
: > "$proxy_log"
pty_pos_args=(provide attn-pty-host)
[[ "$(uname -s)-$(uname -m)" != Linux-aarch64 ]] || pty_pos_args+=(--target x86_64-unknown-linux-gnu)
pty_proxy="$(KILN_HOME="$work/kiln-home" KILN_CI_PROXY="$proxy_url" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/repo/scripts/lib/rust-build-store.sh" "${pty_pos_args[@]}" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$pty_proxy")" == from-kiln:ready:* && "$(proxy_requests)" -ge 1 ]] || { echo "positive control did not hit KILN_CI_PROXY ($(proxy_requests) requests)" >&2; cat "$work/kiln.log" >&2; exit 1; }

# KILN_CI_PROXY configures kiln without $KILN_HOME/{server,key}, while KILN=local and public profile make zero requests,
# and local fallback strips GitHub OIDC token env vars before invoking cargo_build.
mkdir -p "$work/empty-kiln-home"
printf 'fn main() { println!("ci-proxy-only-hit"); }\n' > "$work/repo/rust/attnd/src/main.rs"
: > "$proxy_log"
attnd_ci_proxy="$(ATTN_RUST_ATTND_PROFILE=debug KILN_HOME="$work/empty-kiln-home" KILN_CI_PROXY="$proxy_url" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$attnd_ci_proxy")" == 'from-kiln:ready:host' && "$(proxy_requests)" -ge 1 ]] || { echo "KILN_CI_PROXY without KILN_HOME/{server,key} did not hit proxy ($(proxy_requests) requests)" >&2; cat "$work/kiln.log" >&2; exit 1; }

printf 'fn main() { println!("ci-proxy-fallback-oidc"); }\n' > "$work/repo/rust/attnd/src/main.rs"
cat > "$work/home/.local/share/mbx/bin/cargo" <<SH
#!/usr/bin/env bash
printf 'OIDC_URL=%s OIDC_TOKEN=%s\n' "\${ACTIONS_ID_TOKEN_REQUEST_URL:-}" "\${ACTIONS_ID_TOKEN_REQUEST_TOKEN:-}" >> "$work/local-oidc-env.log"
exec "$real_cargo" "\$@"
SH
chmod +x "$work/home/.local/share/mbx/bin/cargo"
: > "$work/local-oidc-env.log"
attnd_oidc_fb="$(ACTIONS_ID_TOKEN_REQUEST_URL="https://oidc.invalid" ACTIONS_ID_TOKEN_REQUEST_TOKEN="secret-tok" ATTN_RUST_ATTND_PROFILE=debug KILN_HOME="$work/empty-kiln-home" KILN_CI_PROXY="$proxy_url" KILN_TEST_MODE=fallback PATH="$work/kiln-bin:$PATH" \
  bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$attnd_oidc_fb")" == 'ci-proxy-fallback-oidc' ]] || { echo "OIDC fallback built wrong binary: $("$attnd_oidc_fb")" >&2; exit 1; }
grep -qxF 'OIDC_URL= OIDC_TOKEN=' "$work/local-oidc-env.log" || { echo 'local cargo_build fallback leaked GitHub OIDC env vars' >&2; cat "$work/local-oidc-env.log" >&2; exit 1; }

printf 'fn main() { println!("public-attnd-no-proxy"); }\n' > "$work/repo/rust/attnd/src/main.rs"
: > "$proxy_log"
attnd_public_ci="$(ATTN_RUST_ATTND_PROFILE=public KILN_HOME="$work/empty-kiln-home" KILN_CI_PROXY="$proxy_url" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$attnd_public_ci")" == 'public-attnd-no-proxy' && "$(proxy_requests)" -eq 0 ]] || { echo "public profile rust-attnd hit KILN_CI_PROXY ($(proxy_requests) requests)" >&2; cat "$work/kiln.log" "$proxy_log" >&2; exit 1; }

printf 'pub fn message() -> &'"'"'static str { "local-release" }\n' > "$work/repo/pty-host/dep/src/lib.rs"
: > "$proxy_log"
pty_local="$(KILN=local KILN_HOME="$work/empty-kiln-home" KILN_CI_PROXY="$proxy_url" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-pty-host 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$pty_local")" == 'local-release format' && "$(proxy_requests)" -eq 0 ]] || { echo "KILN=local release attn-pty-host hit KILN_CI_PROXY ($(proxy_requests) requests)" >&2; cat "$work/kiln.log" "$proxy_log" >&2; exit 1; }

printf 'fn main() { println!("public-no-proxy"); }\n' > "$work/repo/cli/attn/src/main.rs"
: > "$proxy_log"
cli_public="$(ATTN_RUST_CLI_PROFILE=public KILN_HOME="$work/kiln-home" KILN_CI_PROXY="$proxy_url" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$cli_public")" == 'public-no-proxy' && "$(proxy_requests)" -eq 0 ]] || { echo "public profile attn hit KILN_CI_PROXY ($(proxy_requests) requests)" >&2; cat "$work/kiln.log" "$proxy_log" >&2; exit 1; }

[[ "$(env -u KILN make -f "$root/Makefile" --no-print-directory CHANNEL=release -s --eval='print-kiln:; @printf "%s" "$$KILN"' print-kiln)" == local ]] || { echo 'Makefile CHANNEL=release did not export KILN=local' >&2; exit 1; }
[[ -z "$(env -u KILN make -f "$root/Makefile" --no-print-directory CHANNEL=source -s --eval='print-kiln:; @printf "%s" "$$KILN"' print-kiln)" ]] || { echo 'Makefile CHANNEL=source unexpectedly forced KILN' >&2; exit 1; }

kill "$proxy_pid" 2>/dev/null || true
wait "$proxy_pid" 2>/dev/null || true
proxy_pid=""

# Terminal color preservation through kiln: PTY stderr sets CARGO_TERM_COLOR=always for kiln
# (preserving ANSI output and parsing worker names from colored lines), while non-TTY and
# explicit opt-outs (CARGO_TERM_COLOR=never, NO_COLOR=1, TERM=dumb) stay colorless.
run_with_pty_stderr() {
  local out_file="$1" err_file="$2"
  shift 2
  "$real_python" - "$out_file" "$err_file" "$@" <<'PY'
import errno, os, pty, select, subprocess, sys
out_path, err_path, *cmd = sys.argv[1:]
master, slave = pty.openpty()
with open(out_path, "wb") as out_f:
    proc = subprocess.Popen(cmd, stdout=out_f, stderr=slave)
os.close(slave)
chunks = []
while True:
    r, _, _ = select.select([master], [], [], 0.05)
    if master in r:
        try:
            data = os.read(master, 4096)
        except OSError as e:
            if e.errno == errno.EIO:
                break
            raise
        if not data:
            break
        chunks.append(data)
    elif proc.poll() is not None:
        while select.select([master], [], [], 0)[0]:
            try:
                data = os.read(master, 4096)
            except OSError as e:
                if e.errno == errno.EIO:
                    break
                raise
            if not data:
                break
            chunks.append(data)
        break
os.close(master)
rc = proc.wait()
with open(err_path, "wb") as err_f:
    err_f.write(b"".join(chunks))
sys.exit(rc)
PY
}

say 'kiln pty unset'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
[[ "$(cat "$work/kiln-color.out")" == "$store/attn/"*/attn ]] || { echo "PTY stdout polluted: $(cat "$work/kiln-color.out")" >&2; exit 1; }
grep -q 'COLOR=always |' "$KILN_TEST_LOG" || { echo 'PTY stderr with unset CARGO_TERM_COLOR did not pass CARGO_TERM_COLOR=always to kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
grep -qF $'\r\033[K  attn               \033[36mfetching from lynx…\033[0m' "$work/kiln-color.err" || { echo 'PTY stderr did not emit active live fetching line' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;32mkiln cache\033[0m \033[2m(lynx) · ' "$work/kiln-color.err" || { echo 'rust-build-store did not emit colored kiln cache row from ANSI-colored Kept output' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Kept' "$work/kiln-color.err" || { echo 'PTY stderr duplicated kiln Kept routing line' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }

say 'kiln pty diag passthrough'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready-diag PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -qF $'\033[1;33mwarning\033[0m: unused variable `x`' "$work/kiln-color.err" || { echo 'PTY stderr did not preserve ANSI-colored warning verbatim' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF 'kiln: server runs newer version 0.2.0' "$work/kiln-color.err" || { echo 'PTY stderr did not pass version notice verbatim' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Kept' "$work/kiln-color.err" || { echo 'PTY stderr duplicated kiln Kept routing line alongside diagnostics' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;32mkiln cache\033[0m \033[2m(lynx) · ' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }

say 'kiln pty auto'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u NO_COLOR CARGO_TERM_COLOR=auto TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=compiled PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR=always |' "$KILN_TEST_LOG" || { echo 'PTY stderr with CARGO_TERM_COLOR=auto did not pass CARGO_TERM_COLOR=always to kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
grep -qF $'\r\033[K  attn               \033[36mbuilding on oma…\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;32mkiln build\033[0m \033[2m(oma) · ' "$work/kiln-color.err" || { echo 'rust-build-store did not emit colored kiln build row from ANSI-colored Building output' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Building on oma' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }

say 'kiln non-tty'
: > "$KILN_TEST_LOG"
env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready-diag PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn > "$work/kiln-color.out" 2> "$work/kiln-color.err" || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR= |' "$KILN_TEST_LOG" || { echo 'non-TTY stderr unexpectedly forced CARGO_TERM_COLOR' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'non-TTY stderr unexpectedly emitted ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }
grep -qF 'warning: unused variable `x`' "$work/kiln-color.err" || { cat "$work/kiln-color.err"; exit 1; }

say 'kiln pty never'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u NO_COLOR CARGO_TERM_COLOR=never TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready-diag PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR=never |' "$KILN_TEST_LOG" || { echo 'CARGO_TERM_COLOR=never was overridden on PTY stderr' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
grep -qF 'warning: unused variable `x`' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF $'\033[1;33mwarning' "$work/kiln-color.err" || { echo 'CARGO_TERM_COLOR=never emitted colored Cargo warning' >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }

say 'kiln pty no-color'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR NO_COLOR=1 TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR= |' "$KILN_TEST_LOG" || { echo 'NO_COLOR=1 did not prevent CARGO_TERM_COLOR=always' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'NO_COLOR=1 emitted ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }
grep -qE '^  attn               kiln cache \(lynx\) · [0-9]+s' "$work/kiln-color.err" || { cat "$work/kiln-color.err"; exit 1; }

say 'kiln pty dumb'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=dumb KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR= |' "$KILN_TEST_LOG" || { echo 'TERM=dumb did not prevent CARGO_TERM_COLOR=always' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'TERM=dumb emitted ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }

# ATTN_MAKE_UI=1 emits dim `cached` with ANSI color on a PTY while keeping stdout strictly the binary path.
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u NO_COLOR ATTN_MAKE_UI=1 TERM=xterm-256color KILN_HOME="$work/kiln-home" PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
[[ "$(cat "$work/kiln-color.out")" == "$store/attn/"*/attn ]] || { cat "$work/kiln-color.out"; exit 1; }
grep -qF $'  attn               \033[2mcached\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }

# New kiln route grammar (plain pipes, PTY ANSI, cache, build, reassignment, non-route passthrough, fallback, compile fail, opt-outs).
say 'kiln new cache pipe'
: > "$KILN_TEST_LOG"
bin_new_cache="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-cache PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_new_cache")" == 'from-kiln:new-cache:host' ]]
grep -qE '^  attn               kiln cache \(lynx\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Kiln Using cached build from' "$work/kiln.log" || { echo 'new kiln cache route line was duplicated in stderr' >&2; cat "$work/kiln.log" >&2; exit 1; }

say 'kiln new build pipe'
: > "$KILN_TEST_LOG"
bin_new_build="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-build PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_new_build")" == 'from-kiln:new-build:host' ]]
grep -qE '^  attn               kiln build \(oma\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Kiln Building on oma' "$work/kiln.log" || { echo 'new kiln build route line was duplicated in stderr' >&2; cat "$work/kiln.log" >&2; exit 1; }

say 'kiln new no indent'
: > "$KILN_TEST_LOG"
bin_new_noindent="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-no-indent PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_new_noindent")" == 'from-kiln:new-no-indent:host' ]]
grep -qE '^  attn               kiln build \(forge\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Kiln Building on forge' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }

say 'kiln new switch pipe'
: > "$KILN_TEST_LOG"
bin_new_switch="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-switch PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_new_switch")" == 'from-kiln:new-switch:host' ]]
grep -qE '^  attn               kiln cache \(oma\) · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF '        Kiln Waiting for a worker.' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF '        Kiln Leaving lynx. Reassigning.' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF 'warning: unused variable `x`' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF '        Kiln Server 0.2.0 is newer. Run kiln update.' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Kiln Building on lynx' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
! grep -qF 'Kiln Using cached build from oma' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }

say 'kiln new nonroute'
: > "$KILN_TEST_LOG"
bin_new_nonroute="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-nonroute PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_new_nonroute")" == 'from-kiln:new-nonroute:host' ]]
grep -qE '^  attn               kiln · [0-9]+s$' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF '        Kiln Building on oma extra' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF '        Building on lynx extra' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF '        Kiln Using cached build from ' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
grep -qF '        Kiln Building on  oma' "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }

say 'kiln new pty cache'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-cache PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
[[ "$(cat "$work/kiln-color.out")" == "$store/attn/"*/attn ]] || { cat "$work/kiln-color.out"; exit 1; }
grep -q 'COLOR=always |' "$KILN_TEST_LOG" || { cat "$KILN_TEST_LOG"; exit 1; }
grep -qF $'\r\033[K  attn               \033[36mfetching from lynx…\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;32mkiln cache\033[0m \033[2m(lynx) · ' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Using cached build from' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }

say 'kiln new pty build'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u NO_COLOR CARGO_TERM_COLOR=auto TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-build PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR=always |' "$KILN_TEST_LOG" || { cat "$KILN_TEST_LOG"; exit 1; }
grep -qF $'\r\033[K  attn               \033[36mbuilding on oma…\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;32mkiln build\033[0m \033[2m(oma) · ' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Building on oma' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }

say 'kiln new pty switch'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-switch PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -qF $'\r\033[K  attn               \033[36mbuilding on lynx…\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'        \033[1m\033[92mKiln\033[0m Leaving lynx. Reassigning.' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'        \033[1m\033[92mKiln\033[0m Waiting for a worker.' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'\033[1;33mwarning\033[0m: unused variable `x`' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'        \033[1m\033[92mKiln\033[0m Server 0.2.0 is newer. Run kiln update.' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;32mkiln cache\033[0m \033[2m(oma) · ' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Building on lynx' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Using cached build from oma' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }

say 'kiln new pty fallback'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-fallback PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
bin_new_fb="$(cat "$work/kiln-color.out")"
[[ "$("$bin_new_fb")" == 'kiln new pty fallback' && "$(cargo_runs)" == $((runs + 1)) && "$(kiln_calls)" == 1 ]] || { cat "$work/kiln-color.err" "$KILN_TEST_LOG" >&2; exit 1; }
grep -qF $'        \033[1m\033[92mKiln\033[0m Building locally. No workers are online.' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[36mcompiling locally…\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;32mbuilt locally\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qE 'kiln (cache|build)' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -q 'kiln-wrapper-reentered' "$KILN_TEST_LOG" || { cat "$KILN_TEST_LOG" >&2; exit 1; }
only_finished_programs 'after kiln new pty fallback'

say 'kiln new pty compile fail'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
rc=0
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=new-compile-fail PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || rc=$?
[[ "$rc" -eq 101 && ! -s "$work/kiln-color.out" && "$(cargo_runs)" == "$runs" ]] || { echo "rc=$rc runs=$(cargo_runs) want=$runs" >&2; cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'\r\033[K  attn               \033[36mbuilding on oma…\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'\033[1;31merror[E0425]\033[0m: cannot find value' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
grep -qF $'  attn               \033[1;31mfailed\033[0m \033[2m(exit 101)\033[0m' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }
! grep -qF 'Building on oma' "$work/kiln-color.err" || { cat -v "$work/kiln-color.err" >&2; exit 1; }

# Verify native/kiln.toml and pty-host/kiln.toml [[fetch]] entries match ghostty-vt-native.lock (url, sha256, target together per block).
lock_key="$(sed -n 's/^key=//p' "$root/ghostty-vt-native.lock")"
for plat_pair in "darwin_arm64:aarch64-apple-darwin" "linux_amd64:x86_64-unknown-linux-gnu"; do
  plat="${plat_pair%%:*}"
  want_target="${plat_pair##*:}"
  lock_sha="$(sed -n "s/^sha256_${plat}=//p" "$root/ghostty-vt-native.lock")"
  for ktoml in "$root/native/kiln.toml" "$root/pty-host/kiln.toml"; do
    awk -v url_tail="libghostty-vt-${lock_key}-${plat}.tar.gz\"" -v want_sha="$lock_sha" -v want_target="$want_target" '
      /^\[\[fetch\]\]$/ { in_fetch = 1; url = ""; sha = ""; target = ""; next }
      in_fetch && /^url = / { url = $0 }
      in_fetch && /^sha256 = / { gsub(/^sha256 = "|"/, ""); sha = $0 }
      in_fetch && /^target = / { gsub(/^target = "|"/, ""); target = $0 }
      in_fetch && /^$/ {
        if (index(url, url_tail) > 0 && sha == want_sha && target == want_target) found = 1
        in_fetch = 0
      }
      END {
        if (in_fetch && index(url, url_tail) > 0 && sha == want_sha && target == want_target) found = 1
        exit(found ? 0 : 1)
      }
    ' "$ktoml" || { echo "$ktoml [[fetch]] block out of sync with ghostty-vt-native.lock ($plat / $want_target)" >&2; exit 1; }
  done
done

echo 'rust build store: OK'
