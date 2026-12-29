#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-build-store-test.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT
export XDG_CACHE_HOME="$work/cache with spaces"
store="$XDG_CACHE_HOME/attn/rust-builds"
unset ATTN_BUILD_STORE ATTN_BUILD_STORE_LIMIT_GB ATTN_RUST_APP_PROFILE ATTN_RUST_ATTND_PROFILE ATTN_RUST_CLI_PROFILE CI KILN KILN_HOME KILN_SERVER KILN_PRIORITY
PATH="$(IFS=:; rest=""; for d in $PATH; do [[ -n "$d" && ! -x "$d/kiln" ]] && rest="${rest:+$rest:}$d"; done; printf '%s' "$rest")"
export PATH

mkdir -p "$work/bin" "$work/repo/scripts/lib" "$work/repo/cli/attn/src"
cp "$root/scripts/rust-cli.sh" "$root/scripts/rust-zig-linker.sh" "$root/scripts/rust-zig-ar.sh" "$root/scripts/rust-mac-cc.sh" "$root/scripts/rust-mac-cxx.sh" "$root/scripts/rust-link-kit.sh" "$work/repo/scripts/"
cp "$root/scripts/lib/rust-build-store.sh" "$root/scripts/lib/kiln.sh" "$root/scripts/lib/libghostty-vt.sh" "$root/scripts/lib/sha256.sh" "$root/scripts/lib/lock-fd.sh" "$root/scripts/lib/machine-cargo.sh" "$root/scripts/lib/rust-build-turn.sh" "$work/repo/scripts/lib/"
cp "$root/rust-toolchain.toml" "$work/repo/"
printf '[workspace]\nmembers = ["attn"]\nresolver = "2"\n\n[profile.public]\ninherits = "release"\n' > "$work/repo/cli/Cargo.toml"
printf '[package]\nname = "attn"\nversion = "0.0.0"\nedition = "2021"\n' > "$work/repo/cli/attn/Cargo.toml"
printf 'pub fn greeting() -> &'"'"'static str { "%s" }\n' first > "$work/repo/cli/attn/src/lib.rs"
printf 'fn main() { println!("{}", attn::greeting()); }\n' > "$work/repo/cli/attn/src/main.rs"
printf 'outside\n' > "$work/repo/outside.txt"
printf '/cli/target/\n' > "$work/repo/.gitignore"
(cd "$work/repo/cli" && cargo generate-lockfile --offline -q)

real_cargo="$(command -v cargo)"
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
for input in internal/{store,colors/schemes,chatlog/migrations,prompts,catalog/content,modules/builtin,surface,daemon/artifact_page,attnskill,claudemod/mod,harness/internal/{acp/pi,marks,opencode/observer},script} cli/protocol docs/guide cmd/attn-notebook-sync; do
  mkdir -p "$work/repo/$input" && printf 'fixture\n' > "$work/repo/$input/input"
done
for input in internal/attnskill/retired_attn_skill_blobs.txt internal/modules/{attn.d.luau,guide.md,luau.md,programs.md,surface.md} internal/surface/{guide,reference}.md internal/daemon/agent_tools_generated.json internal/script/prelude.js go.mod go.sum .tool-versions rust/clippy.toml; do
  printf 'fixture\n' > "$work/repo/$input"
done
: > "$work/repo/rust/clippy.toml"
ln -s ../cli "$work/repo/rust/cli"
mkdir -p "$work/repo/rust/.cargo" && : > "$work/repo/rust/.cargo/config.toml"
printf '#!/usr/bin/env bash\necho format\n' > "$work/repo/scripts/snapshot-format.sh"
printf '#!/usr/bin/env bash\nmkdir -p "$(dirname "$1")"\n[[ -e "$1" ]] || echo sync > "$1"\n' > "$work/repo/scripts/build-notebook-sync.sh"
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
  if grep -q 'Compiling attn-low' "$work/attnd.log"; then
    echo "a worktree built a crate of the $profile attnd again that another worktree had built from the same sources" >&2
    exit 1
  fi
  sed -i.bak "s/^readonly shared_${profile}_limit_gb=.*/readonly shared_${profile}_limit_gb=0/" "$work/repo/scripts/lib/rust-build-store.sh"
  printf 'pub const WORD: &str = "%s again";\n' "$profile" > "$work/repo/rust/attnd/src/gone.rs"
  provide_attnd repo "$profile"
  [[ "$("$attnd")" == "low $profile again" ]] && grep -q 'Compiling attn-low' "$work/attnd.log" || { echo "a folder of $profile builds over its limit was not emptied before the next build" >&2; exit 1; }
  printf 'pub const WORD: &str = "first";\n' > "$work/repo/rust/attnd/src/gone.rs"
  [[ ! -e "$work/repo/rust/target" && ! -e "$work/third/rust/target" ]] || { echo "a $profile build of attnd left a build folder in its worktree" >&2; exit 1; }
done
printf 'fn main() { println!("{} in CI", attn_low::low()); }\n' > "$work/third/rust/attnd/src/main.rs"
attnd="$(GITHUB_ACTIONS=true ATTN_RUST_ATTND_PROFILE=debug bash "$work/third/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$attnd")" == 'low in CI' && -d "$work/third/rust/target/debug" ]] || { echo 'the debug build of attnd in CI did not use the target folder that the Rust cache keeps' >&2; exit 1; }
printf 'fn main() { println!("{} in place", attn_low::low()); }\n' > "$work/third/rust/attnd/src/main.rs"
rm -rf "$work/third/rust/target"
attnd="$(ATTN_RUST_ATTND_IN_PLACE=1 ATTN_RUST_ATTND_PROFILE=debug env -u GITHUB_ACTIONS bash "$work/third/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$attnd")" == 'low in place' && -d "$work/third/rust/target/debug" ]] || { echo 'a build of attnd in place used the folder that gates wait for' >&2; exit 1; }
stored="$(ls "$store/rust-attnd")"
printf 'fn main() { println!("{} in its worktree", attn_low::low()); }\n' > "$work/third/rust/attnd/src/main.rs"
in_worktree() { env -u GITHUB_ACTIONS ATTN_RUST_ATTND_PROFILE=debug bash "$work/$1/scripts/lib/rust-build-store.sh" provide-in-worktree rust-attnd 2> "$work/attnd.log"; }
attnd="$(in_worktree third)" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$attnd")" == 'low in its worktree' && "$attnd" == "$work/third/rust/target/debug/attnd" && "$(ls "$store/rust-attnd")" == "$stored" ]] || { echo 'a build of attnd for its worktree left the worktree or went into the store' >&2; exit 1; }
attnd="$(in_worktree repo)" || { cat "$work/attnd.log"; exit 1; }
[[ "$attnd" == "$store/rust-attnd/"* && ! -s "$work/attnd.log" ]] || { echo 'a worktree built an attnd that the store held' >&2; exit 1; }
mkdir "$work/third/rust/attnd/documents"
cat > "$work/third/rust/attnd/build.rs" <<'EOF'
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        let section = std::env::var("ATTN_NOTEBOOK_SYNC_SECTION").unwrap();
        assert!(std::path::Path::new(&section).is_file(), "{section} is no path of the Notebook sync section from rust/attnd");
        println!("cargo::rerun-if-env-changed=ATTN_NOTEBOOK_SYNC_SECTION");
        println!("cargo::rerun-if-changed={section}");
    } else {
        let program = format!("documents/{}", std::env::var("ATTN_NOTEBOOK_SYNC_PROGRAM").unwrap());
        assert!(std::path::Path::new(&program).is_file(), "{program} is no path of the Notebook sync program from rust/attnd/documents");
        println!("cargo::rerun-if-env-changed=ATTN_NOTEBOOK_SYNC_PROGRAM");
        println!("cargo::rerun-if-changed={program}");
    }
}
EOF
printf 'fn main() { println!("{} {}", attn_low::low(), env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT")); }\n#[test]\nfn runs() {}\n' > "$work/third/rust/attnd/src/main.rs"
sed -i.bak 's/^memory_for_two_rust_builds_gb=.*/memory_for_two_rust_builds_gb=0/' "$work/third/scripts/lib/rust-build-turn.sh"
in_place() { env -u GITHUB_ACTIONS ATTN_RUST_ATTND_IN_PLACE=1 ATTN_RUST_ATTND_PROFILE=debug "$@"; }
attnd="$(in_place ATTN_RUST_TESTS_TOO='-p attn-low -p attnd' bash "$work/third/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$("$attnd")" == 'low format' ]]
again="$(in_place bash "$work/third/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/attnd.log")" || { cat "$work/attnd.log"; exit 1; }
[[ "$attnd" == "$store/rust-attnd/"* && "$again" == "$attnd" && ! -s "$work/attnd.log" ]] || { echo 'an attnd built together with tests was not stored for the next one who asks' >&2; cat "$work/attnd.log" >&2; exit 1; }
variables="$(in_place bash "$work/third/scripts/lib/rust-build-store.sh" build-env rust-attnd)"
(
  while IFS= read -r variable; do export "${variable?}"; done <<< "$variables"
  export PATH="$HOME/.local/share/mbx/bin:$PATH" RUSTC_WRAPPER=
  cd "$work/third/rust" && cargo test --no-run -p attn-low -p attnd
) > "$work/tests.log" 2>&1 || { cat "$work/tests.log"; exit 1; }
if grep -q Compiling "$work/tests.log"; then echo 'the tests that a gate builds after attnd compiled again what the store had just built' >&2; cat "$work/tests.log" >&2; exit 1; fi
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

cat > "$work/bin/ssh" <<EOF
#!/usr/bin/env bash
echo ask >> "$work/ssh-asks"
machine="\${*: -2:1}" command="\${*: -1}"
case "\$machine" in
  far) exec bash -c "\$command" ;;
  away) exit 255 ;;
  drops) bash -c "\$command" | head -c 1000; exit 255 ;;
  stalls) bash -c "\$command" | head -c 1000; exec sleep 60 ;;
esac
EOF
chmod +x "$work/bin/ssh"
ssh_asks() { [[ -f "$work/ssh-asks" ]] && wc -l < "$work/ssh-asks" | tr -d ' ' || echo 0; }
far="$work/far store"
mkdir -p "$far/attn" "$work/empty"
say() { printf 'pub fn greeting() -> &'"'"'static str { "%s" }\n' "$1" > "$work/second/cli/attn/src/lib.rs"; }
only_finished_programs() {
  local strays
  strays="$(find "$store" -type f ! -name '*.lock' ! -name attn ! -name attnd ! -name attn-pty-host ! -name attn-app ! -name attn-cef-helper ! -name attn-module-check ! -name section)"
  [[ -z "$strays" ]] || { echo "the store holds an unfinished file $1: $strays" >&2; exit 1; }
}
built_ahead() {
  local program
  say "$1"
  program="$(provide_attn_at "$work/second" 2> "$work/attn.log")" || { cat "$work/attn.log"; exit 1; }
  mv "$(dirname "$program")" "$far/attn/"
}
compiles_after() {
  local case="$1" word="$2" said="$3" asks="$4" program runs asked
  shift 4
  runs="$(cargo_runs)" asked="$(ssh_asks)"
  program="$(env "$@" bash "$work/second/scripts/lib/rust-build-store.sh" provide attn 2> "$work/attn.log")" || { echo "make failed $case" >&2; cat "$work/attn.log" >&2; exit 1; }
  [[ "$("$program")" == "$word" && "$(cargo_runs)" == $((runs + 1)) ]] || { echo "the store did not compile attn $case" >&2; cat "$work/attn.log" >&2; exit 1; }
  [[ "$(ssh_asks)" == $((asked + asks)) ]] || { echo "the store asked the far store $(($(ssh_asks) - asked)) times $case, not $asks" >&2; exit 1; }
  if [[ -n "$said" ]]; then
    grep -qF "rust-build-store: $said" "$work/attn.log" || { echo "the store did not say '$said' $case" >&2; cat "$work/attn.log" >&2; exit 1; }
  elif grep -q '^rust-build-store: ' "$work/attn.log"; then
    echo "the store spoke of a far store $case" >&2; cat "$work/attn.log" >&2; exit 1
  fi
  only_finished_programs "$case"
}
triple="$(rustc -vV | sed -n 's/^host: //p')"
none="has no attn for $triple from this source, so it is compiled here"

built_ahead 'built ahead'
runs="$(cargo_runs)"
program="$(ATTN_BUILD_STORE="far:$far" provide_attn_at "$work/second" 2> "$work/attn.log")" || { cat "$work/attn.log"; exit 1; }
[[ "$program" == "$store/attn/"* && "$("$program")" == 'built ahead' && "$(cargo_runs)" == "$runs" ]] || { echo 'the store compiled an attn that the far store held' >&2; cat "$work/attn.log" >&2; exit 1; }
grep -q "^rust-build-store: attn for $triple was built ahead, fetched from far in [0-9]* s$" "$work/attn.log" || { cat "$work/attn.log"; exit 1; }
only_finished_programs 'after a fetch'

say edited
compiles_after 'for an edited source' edited "far $none" 1 ATTN_BUILD_STORE="far:$far"
say 'no match'
compiles_after 'when the far store is empty' 'no match' "far $none" 1 ATTN_BUILD_STORE="far:$work/empty"
say 'no answer'
compiles_after 'when the far machine is away' 'no answer' 'away did not answer, so attn is compiled here' 1 ATTN_BUILD_STORE="away:$far"
built_ahead 'ends early'
compiles_after 'when the transfer ends early' 'ends early' 'drops did not answer, so attn is compiled here' 1 ATTN_BUILD_STORE="drops:$far"
built_ahead 'too slow'
sed -i.bak 's/^readonly fetch_limit_seconds=.*/readonly fetch_limit_seconds=2/' "$work/second/scripts/lib/rust-build-store.sh"
compiles_after 'when the transfer takes too long' 'too slow' 'stalls did not send attn within 2 s, so it is compiled here' 1 ATTN_BUILD_STORE="stalls:$far"
mv "$work/second/scripts/lib/rust-build-store.sh.bak" "$work/second/scripts/lib/rust-build-store.sh"
say 'no folder'
compiles_after 'when the variable names no folder' 'no folder' "ATTN_BUILD_STORE is 'far' and not <ssh destination>:<folder>, so attn is compiled here" 0 ATTN_BUILD_STORE=far
say debug
compiles_after 'for a debug build' debug '' 0 ATTN_BUILD_STORE="far:$far" ATTN_RUST_CLI_PROFILE=debug
say 'no variable'
compiles_after 'without the variable' 'no variable' '' 0

built_ahead 'the newest'
[[ "$(find "$store" -mindepth 2 -maxdepth 2 -type d | wc -l)" -gt 1 ]]
newest="$(ATTN_BUILD_STORE="far:$far" ATTN_BUILD_STORE_LIMIT_GB=0 provide_attn_at "$work/second" 2> "$work/attn.log")" || { cat "$work/attn.log"; exit 1; }
[[ "$("$newest")" == 'the newest' && "$(find "$store" -mindepth 2 -maxdepth 2 -type d)" == "$(dirname "$newest")" ]] || { echo 'a store over the limit that its caller set kept more than the newest entry' >&2; exit 1; }

# Cross-host key parity: Linux --target aarch64-apple-darwin (link_kit=1) must match Mac native key.
mkdir -p "$work/uname-linux" "$work/uname-mac"
cat > "$work/uname-linux/uname" <<'SH'
#!/usr/bin/env bash
case "${1:-}" in -s) echo Linux ;; -m) echo x86_64 ;; *) echo Linux ;; esac
SH
cat > "$work/uname-mac/uname" <<'SH'
#!/usr/bin/env bash
case "${1:-}" in -s) echo Darwin ;; -m) echo arm64 ;; *) echo Darwin ;; esac
SH
chmod +x "$work/uname-linux/uname" "$work/uname-mac/uname"
linux_mac_key="$(PATH="$work/uname-linux:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" key rust-attnd --target aarch64-apple-darwin)"
mac_native_key="$(PATH="$work/uname-mac:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" key rust-attnd)"
[[ "$linux_mac_key" == "$mac_native_key" ]] || { echo "Linux link-kit key ($linux_mac_key) differs from Mac native key ($mac_native_key)" >&2; exit 1; }

# Native app recipes (attn-app, attn-cef-helper, attn-module-check): source/release/debug profiles,
# key parity across hosts (including AppleDouble ._* immunity), CI=true tolerance, and far-store policy.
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
  "$work/repo/rust/attn-stamp/src" \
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
for crate in attn-livedoc attn-markdown attn-stamp; do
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

# Cross-host key parity for all three app recipes, even when AppleDouble ._* files exist on Linux.
for app_recipe in attn-app attn-cef-helper attn-module-check; do
  mac_app_key="$(PATH="$work/uname-mac:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" key "$app_recipe")"
  printf 'appledouble\n' > "$work/repo/third_party/ghostty-vt/darwin_arm64/lib/._libghostty-vt.a"
  linux_app_key="$(PATH="$work/uname-linux:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" key "$app_recipe" --target aarch64-apple-darwin)"
  rm -f "$work/repo/third_party/ghostty-vt/darwin_arm64/lib/._libghostty-vt.a"
  [[ "$linux_app_key" == "$mac_app_key" ]] || { echo "Linux key ($linux_app_key) != Mac key ($mac_app_key) for $app_recipe" >&2; exit 1; }
done

# Debug app builds never ask the far store; source app builds do.
asked="$(ssh_asks)"
ATTN_BUILD_STORE="far:$far" ATTN_RUST_APP_PROFILE=debug bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-cef-helper >/dev/null 2> "$work/app.log"
[[ "$(ssh_asks)" == "$asked" ]] || { echo 'debug app build asked the far store' >&2; exit 1; }
helper_built="$(bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-cef-helper 2> "$work/app.log")"
mkdir -p "$far/attn-cef-helper"
mv "$(dirname "$helper_built")" "$far/attn-cef-helper/"
runs="$(cargo_runs)" asked="$(ssh_asks)"
helper_fetched="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-cef-helper 2> "$work/app.log")" || { cat "$work/app.log"; exit 1; }
[[ "$("$helper_fetched")" == 'helper opt' && "$(cargo_runs)" == "$runs" && "$(ssh_asks)" == $((asked + 1)) ]] || { echo 'source app build did not fetch from far store' >&2; cat "$work/app.log" >&2; exit 1; }
only_finished_programs 'after fetching source app binary'

# rust-mac-cc.sh / rust-mac-cxx.sh leave no stray files on --version probes, and rust-mac-cxx.sh
# compiles std::hash<std::string> for aarch64-macos.11.0 without std::__1::__hash_memory.
if [[ -n "$zig_bin" ]]; then
  mkdir -p "$work/probe-cwd"
  (cd "$work/probe-cwd" && ZIG="$zig_bin" ZIG_GLOBAL_CACHE_DIR="$work/zig-cache" bash "$work/repo/scripts/rust-mac-cc.sh" --version >/dev/null)
  (cd "$work/probe-cwd" && ZIG="$zig_bin" ZIG_GLOBAL_CACHE_DIR="$work/zig-cache" bash "$work/repo/scripts/rust-mac-cxx.sh" --version >/dev/null)
  if [[ -n "$(ls -A "$work/probe-cwd")" ]]; then
    echo "rust-mac-cc/cxx --version left stray files in cwd: $(ls -A "$work/probe-cwd")" >&2
    exit 1
  fi
  printf '#include <string>\n#include <functional>\nsize_t h(const std::string& s) { return std::hash<std::string>{}(s); }\n' > "$work/hash.cpp"
  ZIG="$zig_bin" ZIG_GLOBAL_CACHE_DIR="$work/zig-cache" bash "$work/repo/scripts/rust-mac-cxx.sh" -std=c++17 -O2 -g0 -S "$work/hash.cpp" -o "$work/hash.s" 2> "$work/cxx.log" || { cat "$work/cxx.log" >&2; exit 1; }
  if grep -q '__hash_memory' "$work/hash.s"; then
    echo 'rust-mac-cxx.sh emitted std::__1::__hash_memory' >&2
    grep '__hash_memory' "$work/hash.s" >&2
    exit 1
  fi
fi

# Link kit capture, Mac linking with attn-notebook-sync section, response/filelist/exported_symbols_list, and fallback on damaged kits.
if [[ "$triple" == aarch64-apple-darwin ]]; then
  sed -i.bak 's/^readonly stored_attnds_limit_gb=.*/readonly stored_attnds_limit_gb=20/' "$work/repo/scripts/lib/rust-build-store.sh"
  cat > "$work/repo/scripts/build-notebook-sync.sh" <<EOF
#!/usr/bin/env bash
set -euo pipefail
echo sync-build >> "$work/sync-builds"
mkdir -p "\$(dirname "\$1")"
cat "$work/repo/cmd/attn-notebook-sync/input" > "\$1"
EOF
  chmod +x "$work/repo/scripts/build-notebook-sync.sh"
  sync_builds() { [[ -f "$work/sync-builds" ]] && wc -l < "$work/sync-builds" | tr -d ' ' || echo 0; }

  kit_stage="$work/kit-stage"
  cat > "$work/repo/rust/attnd/src/main.rs" <<'RS'
fn main() { println!("{} from link kit", attn_low::low()); }
RS
  rm -f "$work/repo/rust/attnd/src/gone.rs"
  kit_key="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key rust-attnd)"
  rm -rf "$store/rust-attnd/$kit_key" "$store/attn-notebook-sync"
  (
    cd "$work/repo/rust"
    ATTN_LINK_KIT_DIR="$kit_stage" CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="$work/repo/scripts/rust-link-kit.sh" \
      cargo build --locked --release -p attnd --target aarch64-apple-darwin --target-dir "$work/kit-target" >/dev/null 2>&1
  )
  rm -rf "$work/kit-target"
  [[ -f "$kit_stage/args" ]] || { echo 'rust-link-kit.sh wrote no args file' >&2; exit 1; }
  ! grep -qF "$work/" "$kit_stage/args" || { echo 'rust-link-kit.sh kept a host build path in args' >&2; cat "$kit_stage/args" >&2; exit 1; }
  mkdir -p "$far/rust-attnd/$kit_key"
  COPYFILE_DISABLE=1 tar -C "$kit_stage" -czf "$far/rust-attnd/$kit_key/attnd.link-kit.tar.gz" .

  attnd="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
  [[ "$("$attnd")" == 'low from link kit' ]] || { echo "linked attnd printed wrong output: $("$attnd")" >&2; exit 1; }
  ! grep -q 'Compiling ' "$work/kit.log" || { echo 'linking a fetched kit ran cargo' >&2; cat "$work/kit.log" >&2; exit 1; }
  grep -q "^rust-build-store: rust-attnd for $triple was built ahead, fetched from far and linked in [0-9]* s$" "$work/kit.log" || { cat "$work/kit.log"; exit 1; }
  bash "$root/scripts/check-attnd-carries-sync.sh" "$attnd" || { echo 'linked attnd did not carry attn-notebook-sync' >&2; exit 1; }
  [[ "$(sync_builds)" == 1 ]] || { echo "expected 1 notebook-sync build, got $(sync_builds)" >&2; exit 1; }
  only_finished_programs 'after linking a kit'

  # Rust-only change reuses cached attn-notebook-sync section without running build-notebook-sync.sh again.
  cat > "$work/repo/rust/attnd/src/main.rs" <<'RS'
fn main() { println!("{} from link kit two", attn_low::low()); }
RS
  kit_key2="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key rust-attnd)"
  (
    cd "$work/repo/rust"
    ATTN_LINK_KIT_DIR="$kit_stage" CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="$work/repo/scripts/rust-link-kit.sh" \
      cargo build --locked --release -p attnd --target aarch64-apple-darwin --target-dir "$work/kit-target" >/dev/null 2>&1
  )
  rm -rf "$work/kit-target"
  mkdir -p "$far/rust-attnd/$kit_key2"
  COPYFILE_DISABLE=1 tar -C "$kit_stage" -czf "$far/rust-attnd/$kit_key2/attnd.link-kit.tar.gz" .
  attnd2="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
  [[ "$("$attnd2")" == 'low from link kit two' && "$(sync_builds)" == 1 ]] || { echo "notebook-sync rebuilt when only Rust changed: $(sync_builds)" >&2; exit 1; }

  # Changing cmd/attn-notebook-sync changes the key, rebuilds attn-notebook-sync, and embeds the new sha256.
  printf 'updated sync\n' > "$work/repo/cmd/attn-notebook-sync/input"
  updated_sync_sha="$(shasum -a 256 "$work/repo/cmd/attn-notebook-sync/input" | cut -d' ' -f1)"
  kit_key3="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key rust-attnd)"
  [[ "$kit_key3" != "$kit_key2" ]] || { echo 'changing cmd/attn-notebook-sync did not change rust-attnd key' >&2; exit 1; }
  mkdir -p "$far/rust-attnd/$kit_key3"
  cp "$far/rust-attnd/$kit_key2/attnd.link-kit.tar.gz" "$far/rust-attnd/$kit_key3/attnd.link-kit.tar.gz"
  attnd3="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
  [[ "$(sync_builds)" == 2 ]] || { echo "notebook-sync did not rebuild when its input changed: $(sync_builds)" >&2; exit 1; }
  bash "$root/scripts/check-attnd-carries-sync.sh" "$attnd3" || { echo 'relinked attnd did not carry updated attn-notebook-sync' >&2; exit 1; }
  LC_ALL=C grep -aqF "attn-notebook-sync sha256:$updated_sync_sha" "$attnd3" || { echo "relinked attnd did not carry updated sync sha256 $updated_sync_sha" >&2; exit 1; }

  # End-to-end capture and link of response file (@rsp), -filelist, -exported_symbols_list, -L/-l static archive, and stripped -L flags.
  mkdir -p "$work/rsp-src" "$work/rsp-src/lib"
  cat > "$work/rsp-src/main.c" <<'C'
#include <stdio.h>
extern const char *from_filelist(void);
extern const char *from_static_lib(void);
int main(void) { printf("%s %s\n", from_filelist(), from_static_lib()); return 0; }
C
  cat > "$work/rsp-src/helper.c" <<'C'
const char *from_filelist(void) { return "via filelist"; }
C
  cat > "$work/rsp-src/libhelper.c" <<'C'
const char *from_static_lib(void) { return "and static lib"; }
C
  cc -arch arm64 -c "$work/rsp-src/main.c" -o "$work/rsp-src/main.o"
  cc -arch arm64 -c "$work/rsp-src/helper.c" -o "$work/rsp-src/helper.o"
  cc -arch arm64 -c "$work/rsp-src/libhelper.c" -o "$work/rsp-src/libhelper.o"
  ar rcs "$work/rsp-src/lib/libkitstatic.a" "$work/rsp-src/libhelper.o"
  printf '_main\n' > "$work/rsp-src/syms.txt"
  printf '%s\n' "$work/rsp-src/helper.o" > "$work/rsp-src/objects.list"
  printf '"%s"\n-L\n/linux/only/dir\n-L%s\n-lkitstatic\n-Wl,-filelist,%s\n-Wl,-exported_symbols_list,%s\n-arch\narm64\n-o\n"%s"\n' \
    "$work/rsp-src/main.o" "$work/rsp-src/lib" "$work/rsp-src/objects.list" "$work/rsp-src/syms.txt" "$work/rsp-src/out-bin" > "$work/rsp-src/rsp"
  ATTN_LINK_KIT_DIR="$work/rsp-kit" bash "$work/repo/scripts/rust-link-kit.sh" "@$work/rsp-src/rsp"
  [[ -x "$work/rsp-src/out-bin" ]] || { echo 'rust-link-kit.sh did not write placeholder executable' >&2; exit 1; }
  rm -rf "$work/rsp-src"
  cat > "$work/repo/rust/attnd/src/main.rs" <<'RS'
fn main() { println!("should not compile when rsp kit links"); }
RS
  rsp_key="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key rust-attnd)"
  mkdir -p "$far/rust-attnd/$rsp_key"
  COPYFILE_DISABLE=1 tar -C "$work/rsp-kit" -czf "$far/rust-attnd/$rsp_key/attnd.link-kit.tar.gz" .
  attnd_rsp="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
  [[ "$("$attnd_rsp")" == 'via filelist and static lib' ]] || { echo "rsp/filelist/static-lib kit produced wrong output: $("$attnd_rsp")" >&2; exit 1; }
  ! grep -q 'Compiling ' "$work/kit.log" || { echo 'linking rsp/filelist kit ran cargo' >&2; cat "$work/kit.log" >&2; exit 1; }

  # Damaged kits (corrupt archive, valid archive missing args, broken link input) fall back to full compile.
  for damage in garbage no-args bad-link; do
    cat > "$work/repo/rust/attnd/src/main.rs" <<RS
fn main() { println!("{} compiled after $damage", attn_low::low()); }
RS
    dmg_key="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key rust-attnd)"
    mkdir -p "$far/rust-attnd/$dmg_key"
    case "$damage" in
      garbage) printf 'not a tar gz at all\n' > "$far/rust-attnd/$dmg_key/attnd.link-kit.tar.gz" ;;
      no-args)
        rm -rf "$work/empty-kit" && mkdir -p "$work/empty-kit"
        printf 'no args file here\n' > "$work/empty-kit/README"
        COPYFILE_DISABLE=1 tar -C "$work/empty-kit" -czf "$far/rust-attnd/$dmg_key/attnd.link-kit.tar.gz" .
        ;;
      bad-link)
        rm -rf "$work/bad-kit" && mkdir -p "$work/bad-kit/in"
        printf 'IN/1-broken.o\n' > "$work/bad-kit/args"
        printf 'not an object file\n' > "$work/bad-kit/in/1-broken.o"
        COPYFILE_DISABLE=1 tar -C "$work/bad-kit" -czf "$far/rust-attnd/$dmg_key/attnd.link-kit.tar.gz" .
        ;;
    esac
    attnd_fb="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kit.log")" || { echo "fallback failed for $damage" >&2; cat "$work/kit.log" >&2; exit 1; }
    [[ "$("$attnd_fb")" == "low compiled after $damage" ]] && grep -q 'Compiling attnd' "$work/kit.log" || { echo "did not fall back to compile after $damage" >&2; cat "$work/kit.log" >&2; exit 1; }
    grep -qF "rust-build-store: linking rust-attnd from far failed, so it is compiled here" "$work/kit.log" || { cat "$work/kit.log"; exit 1; }
    only_finished_programs "after $damage fallback"
  done

  # Link kit fetch & link for source-profile attn-app (no __attn_sync section attached) and damaged fallback.
  cat > "$work/repo/native/crates/attn-app/src/main.rs" <<'RS'
fn main() { println!("app from link kit"); }
RS
  app_kit_key="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-app)"
  rm -rf "$store/attn-app/$app_kit_key"
  (
    cd "$work/repo/native"
    ATTN_LINK_KIT_DIR="$kit_stage" CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="$work/repo/scripts/rust-link-kit.sh" \
      cargo build --locked --profile source -p attn-app --target aarch64-apple-darwin --target-dir "$work/app-kit-target" >/dev/null 2>&1
  )
  rm -rf "$work/app-kit-target"
  mkdir -p "$far/attn-app/$app_kit_key"
  COPYFILE_DISABLE=1 tar -C "$kit_stage" -czf "$far/attn-app/$app_kit_key/attn-app.link-kit.tar.gz" .
  runs="$(cargo_runs)"
  linked_app="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-app 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
  [[ "$("$linked_app")" == 'app from link kit' && "$(cargo_runs)" == "$runs" ]] || { echo 'linked source attn-app failed or ran cargo' >&2; cat "$work/kit.log" >&2; exit 1; }
  ! otool -l "$linked_app" | grep -q '__attn_sync' || { echo 'linked attn-app unexpectedly carried __attn_sync' >&2; exit 1; }
  grep -q "^rust-build-store: attn-app for $triple was built ahead, fetched from far and linked in [0-9]* s$" "$work/kit.log" || { cat "$work/kit.log"; exit 1; }
  only_finished_programs 'after linking source attn-app kit'

  cat > "$work/repo/native/crates/attn-app/src/main.rs" <<'RS'
fn main() { println!("app compiled after bad kit"); }
RS
  app_dmg_key="$(bash "$work/repo/scripts/lib/rust-build-store.sh" key attn-app)"
  mkdir -p "$far/attn-app/$app_dmg_key"
  printf 'not a tar gz\n' > "$far/attn-app/$app_dmg_key/attn-app.link-kit.tar.gz"
  app_fb="$(ATTN_BUILD_STORE="far:$far" bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-app 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
  [[ "$("$app_fb")" == 'app compiled after bad kit' ]] && grep -qF 'rust-build-store: linking attn-app from far failed, so it is compiled here' "$work/kit.log" || { cat "$work/kit.log"; exit 1; }
  only_finished_programs 'after damaged attn-app kit fallback'
else
  # On Linux, check rust-link-kit.sh produces a self-contained kit with no host paths or -L flags,
  # and clear_stale_link_kit_output forces a fresh link kit even under Cargo's build/<pkg>/<hash>/out layout.
  mkdir -p "$work/kit-args-src/lib1" "$work/kit-args-src/lib2"
  printf 'obj1' > "$work/kit-args-src/a.o"
  printf 'obj2' > "$work/kit-args-src/b.o"
  printf 'archive1' > "$work/kit-args-src/lib1/libkitstatic.a"
  printf 'archive2' > "$work/kit-args-src/lib2/libkitsep.a"
  printf '_main\n' > "$work/kit-args-src/syms.txt"
  printf '%s\n' "$work/kit-args-src/b.o" > "$work/kit-args-src/objects.list"
  printf '"%s"\n-L\n/linux/only/dir\n-L%s\n-lkitstatic\n-L\n%s\n-l\nkitsep\n-lSystem\n-Wl,-filelist,%s\n-Wl,-exported_symbols_list,%s\n-o\n"%s"\n' \
    "$work/kit-args-src/a.o" "$work/kit-args-src/lib1" "$work/kit-args-src/lib2" "$work/kit-args-src/objects.list" "$work/kit-args-src/syms.txt" "$work/kit-args-src/out-bin" > "$work/kit-args-src/rsp"
  ATTN_LINK_KIT_DIR="$work/kit-args-out" bash "$work/repo/scripts/rust-link-kit.sh" "@$work/kit-args-src/rsp"
  [[ -x "$work/kit-args-src/out-bin" ]] || { echo 'rust-link-kit.sh did not write placeholder executable' >&2; exit 1; }
  ! grep -qE "/linux/only/dir|$work/|^-L" "$work/kit-args-out/args" || { echo 'rust-link-kit.sh leaked host paths or -L flags' >&2; cat "$work/kit-args-out/args" >&2; exit 1; }
  grep -qxE 'IN/[0-9]+-libkitstatic\.a' "$work/kit-args-out/args" || { echo 'rust-link-kit.sh did not resolve -lkitstatic to IN/' >&2; cat "$work/kit-args-out/args" >&2; exit 1; }
  grep -qxE 'IN/[0-9]+-libkitsep\.a' "$work/kit-args-out/args" || { echo 'rust-link-kit.sh did not resolve -l kitsep to IN/' >&2; cat "$work/kit-args-out/args" >&2; exit 1; }
  grep -qxF -- '-lSystem' "$work/kit-args-out/args" || { echo 'rust-link-kit.sh dropped system -lSystem flag' >&2; cat "$work/kit-args-out/args" >&2; exit 1; }
  [[ -n "$(find "$work/kit-args-out/in" -name '*-libkitstatic.a')" && -n "$(find "$work/kit-args-out/in" -name '*-libkitsep.a')" ]] || { echo 'rust-link-kit.sh did not copy resolved static archives into in/' >&2; ls -la "$work/kit-args-out/in" >&2; exit 1; }

  # Rebuild link kit cleanly when store entry was evicted while native/target stays warm.
  if rustup target list --installed 2>/dev/null | grep -qx aarch64-apple-darwin && [[ -n "$zig_bin" ]]; then
    kit1="$(ZIG="$zig_bin" bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-cef-helper --target aarch64-apple-darwin 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
    [[ -f "$kit1" ]]
    rm -rf "$(dirname "$kit1")"
    kit2="$(ZIG="$zig_bin" bash "$work/repo/scripts/lib/rust-build-store.sh" provide attn-cef-helper --target aarch64-apple-darwin 2> "$work/kit.log")" || { cat "$work/kit.log"; exit 1; }
    [[ -f "$kit2" && "$kit2" == "$kit1" ]]
  fi
fi

# Kiln integration in provide: ready (Kept), compiled (Building), fallback (exit 86 via KILN_CARGO without double-asking),
# compile failure (101 fails fast), KILN=local opt-out, public profile opt-out, Mac sectcreate / Linux notebook-sync cleanup,
# cross-target --target placement, and kiln.toml fetch lock parity.
mkdir -p "$work/kiln-bin" "$work/kiln-home"
printf 'https://kiln-test.invalid\n' > "$work/kiln-home/server"
printf 'test-key\n' > "$work/kiln-home/key"
printf 'image = "ubuntu-24.04"\nroot = ".."\n' > "$work/second/cli/kiln.toml"
printf 'image = "ubuntu-24.04"\nroot = ".."\n' > "$work/repo/rust/kiln.toml"
printf 'image = "ubuntu-24.04"\nroot = "../.."\n' > "$work/repo/rust/attnd/kiln.toml"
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
printf 'kiln %s | CWD=%s | KILN=%s | COLOR=%s | SECT=%s | SYNC=%s\n' "$*" "$(pwd -P)" "${KILN:-}" "${CARGO_TERM_COLOR:-}" "${KILN_MAC_LINK_SECTCREATE:-}" "${ATTN_NOTEBOOK_SYNC_PROGRAM:-}" >> "$KILN_TEST_LOG"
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
    echo "error[E0425]: cannot find value" >&2
    exit 101
    ;;
  ready)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '\033[1;32m        Kept\033[0m result of the same build on \033[1mlynx\033[0m\n' >&2
    else
      printf '        Kept result of the same build on lynx\n' >&2
    fi
    ;;
  compiled)
    if [[ "${CARGO_TERM_COLOR:-}" == always ]]; then
      printf '\033[1;32m    Building\033[0m on \033[1moma\033[0m\n' >&2
    else
      printf '    Building on oma\n' >&2
    fi
    ;;
esac
out_dir="$target_dir/$profile"
[[ -z "$cross" ]] || out_dir="$target_dir/$cross/$profile"
mkdir -p "$out_dir"
name="${bin_name:-attn}"
[[ "$name" != attnd ]] || name=attnd
cat > "$out_dir/$name" <<BIN
#!/usr/bin/env bash
echo "from-kiln:${KILN_TEST_MODE:-ready}:${cross:-host}:${KILN_MAC_LINK_SECTCREATE:+sect}:${ATTN_NOTEBOOK_SYNC_PROGRAM:+sync}"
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
[[ "$("$bin_ready")" == 'from-kiln:ready:host::' && "$(cargo_runs)" == "$runs" && "$(kiln_calls)" == 1 ]] || { echo 'provide did not use ready kiln result' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }
grep -q "^rust-build-store: attn for $triple was ready on kiln (lynx) in [0-9]* s$" "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
only_finished_programs 'after kiln ready'

say 'kiln compiled'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
bin_compiled="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=compiled PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_compiled")" == 'from-kiln:compiled:host::' && "$(cargo_runs)" == "$runs" && "$(kiln_calls)" == 1 ]] || { echo 'provide did not use compiled kiln result' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }
grep -q "^rust-build-store: attn for $triple was compiled on kiln (oma) in [0-9]* s$" "$work/kiln.log" || { cat "$work/kiln.log"; exit 1; }
only_finished_programs 'after kiln compiled'

say 'kiln fallback'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
bin_fb="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=fallback PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_fb")" == 'kiln fallback' && "$(cargo_runs)" == $((runs + 1)) && "$(kiln_calls)" == 1 ]] || { echo 'provide did not fall back locally once when kiln was unreachable' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q '^rust-build-store: ' "$work/kiln.log" || { echo 'kiln_try_provide did not yield to provide fallback path' >&2; cat "$work/kiln.log" >&2; exit 1; }
! grep -q 'kiln-wrapper-reentered' "$KILN_TEST_LOG" || { echo 'local fallback re-entered kiln cargo wrapper' >&2; exit 1; }
only_finished_programs 'after kiln fallback'

mkdir -p "$far/attn"
mv "$(dirname "$bin_fb")" "$far/attn/"
runs="$(cargo_runs)" asked="$(ssh_asks)"
: > "$KILN_TEST_LOG"
bin_fb_far="$(ATTN_BUILD_STORE="far:$far" KILN_HOME="$work/kiln-home" KILN_TEST_MODE=fallback PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_fb_far")" == 'kiln fallback' && "$(cargo_runs)" == "$runs" && "$(ssh_asks)" == $((asked + 1)) && "$(kiln_calls)" == 1 ]] || { echo 'kiln fallback did not continue to ATTN_BUILD_STORE far store' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }
grep -q '^rust-build-store: attn for .* was built ahead, fetched from far ' "$work/kiln.log" || { cat "$work/kiln.log" >&2; exit 1; }
only_finished_programs 'after kiln fallback to far store'

say 'kiln compile fail'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
if KILN_HOME="$work/kiln-home" KILN_TEST_MODE=compile-fail PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" > "$work/kiln.out" 2> "$work/kiln.log"; then
  echo 'provide succeeded after kiln compile error' >&2
  exit 1
fi
[[ "$(cargo_runs)" == "$runs" ]] || { echo 'provide recompiled locally after kiln returned compile error 101' >&2; exit 1; }

say 'kiln opt out'
runs="$(cargo_runs)"
: > "$KILN_TEST_LOG"
bin_local="$(KILN=local KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" provide_attn_at "$work/second" 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_local")" == 'kiln opt out' && "$(cargo_runs)" == $((runs + 1)) && "$(kiln_calls)" == 0 ]] || { echo 'KILN=local did not bypass kiln' >&2; cat "$work/kiln.log" "$KILN_TEST_LOG" >&2; exit 1; }

# Cross-target Linux outpost build passes --target and KILN=remote to kiln.
say 'kiln cross linux'
: > "$KILN_TEST_LOG"
bin_cross="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" bash "$work/second/scripts/lib/rust-build-store.sh" provide attn --target x86_64-unknown-linux-gnu 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$bin_cross")" == 'from-kiln:ready:x86_64-unknown-linux-gnu::' ]] || { echo "unexpected cross binary output: $("$bin_cross")" >&2; exit 1; }
grep -q 'KILN=remote' "$KILN_TEST_LOG" && grep -q -- '--target x86_64-unknown-linux-gnu' "$KILN_TEST_LOG" || { cat "$KILN_TEST_LOG"; exit 1; }

# rust-attnd with kiln: Mac uses KILN_MAC_LINK_SECTCREATE from rust/; Linux uses rust/attnd/kiln.toml + ATTN_NOTEBOOK_SYNC_PROGRAM and cleans up .kiln-notebook-sync; public profile skips kiln.
printf 'fn main() { println!("kiln attnd"); }\n' > "$work/repo/rust/attnd/src/main.rs"
: > "$KILN_TEST_LOG"
attnd_kiln="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
if [[ "$triple" == *-apple-darwin ]]; then
  [[ "$("$attnd_kiln")" == 'from-kiln:ready:host:sect:' ]] || { echo "Mac rust-attnd did not pass KILN_MAC_LINK_SECTCREATE: $("$attnd_kiln")" >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
  grep -q 'SECT=attnd:__DATA:__attn_sync:/' "$KILN_TEST_LOG" || { cat "$KILN_TEST_LOG"; exit 1; }
  grep -q "CWD=$(cd "$work/repo/rust" && pwd -P) |" "$KILN_TEST_LOG" || { echo 'Mac rust-attnd did not run from rust/' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
else
  [[ "$("$attnd_kiln")" == 'from-kiln:ready:host::sync' ]] || { echo "Linux rust-attnd did not pass ATTN_NOTEBOOK_SYNC_PROGRAM: $("$attnd_kiln")" >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
  grep -q "CWD=$(cd "$work/repo/rust/attnd" && pwd -P) |" "$KILN_TEST_LOG" || { echo 'Linux rust-attnd did not run from rust/attnd/' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
  [[ ! -e "$work/repo/rust/.kiln-notebook-sync" ]] || { echo 'rust/.kiln-notebook-sync was left behind after kiln build' >&2; exit 1; }
fi
: > "$KILN_TEST_LOG"
attnd_linux_cross="$(KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd --target x86_64-unknown-linux-gnu 2> "$work/kiln.log")" || { cat "$work/kiln.log"; exit 1; }
[[ "$("$attnd_linux_cross")" == 'from-kiln:ready:x86_64-unknown-linux-gnu::sync' ]] || { echo "Linux cross rust-attnd did not pass ATTN_NOTEBOOK_SYNC_PROGRAM: $("$attnd_linux_cross")" >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
grep -q "CWD=$(cd "$work/repo/rust/attnd" && pwd -P) |" "$KILN_TEST_LOG" || { echo 'Linux cross rust-attnd did not run from rust/attnd/' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
[[ ! -e "$work/repo/rust/.kiln-notebook-sync" ]] || { echo 'rust/.kiln-notebook-sync was left behind after Linux cross kiln build' >&2; exit 1; }
: > "$KILN_TEST_LOG"
printf 'fn main() { println!("kiln public"); }\n' > "$work/repo/rust/attnd/src/main.rs"
KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" ATTN_RUST_ATTND_PROFILE=public bash "$work/repo/scripts/lib/rust-build-store.sh" provide rust-attnd >/dev/null 2> "$work/kiln.log"
[[ "$(kiln_calls)" == 0 ]] || { echo 'public profile attnd unexpectedly asked kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }

# Terminal color preservation through kiln: PTY stderr sets CARGO_TERM_COLOR=always for kiln
# (preserving ANSI output and parsing worker names from colored lines), while non-TTY and
# explicit opt-outs (CARGO_TERM_COLOR=never, NO_COLOR=1, TERM=dumb) stay colorless.
run_with_pty_stderr() {
  local out_file="$1" err_file="$2"
  shift 2
  python3 - "$out_file" "$err_file" "$@" <<'PY'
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
grep -q 'COLOR=always |' "$KILN_TEST_LOG" || { echo 'PTY stderr with unset CARGO_TERM_COLOR did not pass CARGO_TERM_COLOR=always to kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'PTY stderr did not preserve ANSI escape codes from kiln' >&2; cat "$work/kiln-color.err" >&2; exit 1; }
grep -q "rust-build-store: attn for $triple was ready on kiln (lynx) in [0-9]* s" "$work/kiln-color.err" || { echo 'rust-build-store did not parse worker from ANSI-colored Kept output' >&2; cat "$work/kiln-color.err" >&2; exit 1; }

say 'kiln pty auto'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u NO_COLOR CARGO_TERM_COLOR=auto TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=compiled PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR=always |' "$KILN_TEST_LOG" || { echo 'PTY stderr with CARGO_TERM_COLOR=auto did not pass CARGO_TERM_COLOR=always to kiln' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'PTY stderr with CARGO_TERM_COLOR=auto did not preserve ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }
grep -q "rust-build-store: attn for $triple was compiled on kiln (oma) in [0-9]* s" "$work/kiln-color.err" || { echo 'rust-build-store did not parse worker from ANSI-colored Building output' >&2; cat "$work/kiln-color.err" >&2; exit 1; }

say 'kiln non-tty'
: > "$KILN_TEST_LOG"
env -u CARGO_TERM_COLOR -u NO_COLOR TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn > "$work/kiln-color.out" 2> "$work/kiln-color.err" || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR= |' "$KILN_TEST_LOG" || { echo 'non-TTY stderr unexpectedly forced CARGO_TERM_COLOR' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'non-TTY stderr unexpectedly emitted ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }

say 'kiln pty never'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u NO_COLOR CARGO_TERM_COLOR=never TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR=never |' "$KILN_TEST_LOG" || { echo 'CARGO_TERM_COLOR=never was overridden on PTY stderr' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'CARGO_TERM_COLOR=never emitted ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }

say 'kiln pty no-color'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR NO_COLOR=1 TERM=xterm-256color KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR= |' "$KILN_TEST_LOG" || { echo 'NO_COLOR=1 did not prevent CARGO_TERM_COLOR=always' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'NO_COLOR=1 emitted ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }

say 'kiln pty dumb'
: > "$KILN_TEST_LOG"
run_with_pty_stderr "$work/kiln-color.out" "$work/kiln-color.err" \
  env -u CARGO_TERM_COLOR -u NO_COLOR TERM=dumb KILN_HOME="$work/kiln-home" KILN_TEST_MODE=ready PATH="$work/kiln-bin:$PATH" \
  bash "$work/second/scripts/lib/rust-build-store.sh" provide attn || { cat "$work/kiln-color.err"; exit 1; }
grep -q 'COLOR= |' "$KILN_TEST_LOG" || { echo 'TERM=dumb did not prevent CARGO_TERM_COLOR=always' >&2; cat "$KILN_TEST_LOG" >&2; exit 1; }
! grep -q $'\033\\[' "$work/kiln-color.err" || { echo 'TERM=dumb emitted ANSI escape codes' >&2; cat "$work/kiln-color.err" >&2; exit 1; }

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

# Verify rust/kiln.toml excludes rust/.kiln-notebook-sync and rust/attnd/kiln.toml shares identical inputs.
! grep -qF '.kiln-notebook-sync' "$root/rust/kiln.toml" || { echo 'rust/kiln.toml must not list .kiln-notebook-sync' >&2; exit 1; }
diff -u <(sed -n '/^inputs = \[/,/^\]/p' "$root/rust/kiln.toml") <(sed -n '/^inputs = \[/,/^\]/p' "$root/rust/attnd/kiln.toml") || { echo 'rust/attnd/kiln.toml inputs drifted from rust/kiln.toml' >&2; exit 1; }

echo 'rust build store: OK'
