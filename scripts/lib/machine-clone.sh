# A clone of its own per machine and purpose. Git writes only the files that differ from the commit it held before, so
# Cargo compiles only those and what depends on them.

# switch_clone <clone> <worktree or remote> <what to fetch>
switch_clone() {
  local clone="$1" from="$2" commit="$3"
  if [ ! -d "$clone" ]; then
    rm -rf "$clone.new"
    git clone -q --shared --no-checkout "$(git rev-parse --show-toplevel)" "$clone.new" &&
      mv "$clone.new" "$clone" || return
  fi
  rm -f "$clone/.git/index.lock"
  git -C "$clone" fetch -q --no-tags "$from" "$commit" &&
    git -C "$clone" checkout -q --force --detach FETCH_HEAD &&
    git -C "$clone" clean -fdq -e /rust/target -e /native/target
}

is_over_gb() { [ "$(du -sk "$2" | cut -f1)" -gt $(($1 * 1048576)) ]; }

# Cargo compiles a crate for its users and for its own tests, so the two newest states of a crate are the ones in use. Where
# more targets share a name, the next change of the third compiles it once from nothing.
delete_superseded_states() {
  (cd "$1" && ls -t | awk '{ crate = $0; sub(/-[^-]*$/, "", crate) } ++seen[crate] > 2' | while IFS= read -r state; do rm -rf "./$state"; done)
}

# Moves a target folder back that mbx took into its store, see machine-cargo.sh. Cargo never deletes what it compiled, so
# over the limit this deletes superseded compiler state, and everything only when that is not enough. A landing that changes
# the profile or a manifest gives each crate above it a new state. 2026-12-27, ai-sandbox: 22 of 64 GB were superseded.
# keep_targets_up_to <GB> <clone>
keep_targets_up_to() {
  local limit_gb="$1" clone="$2" workspace target managed states
  for workspace in rust rust/attnd-linked native cli pty-host; do
    [ -f "$clone/$workspace/Cargo.toml" ] || continue
    target="$clone/$workspace/target"
    if [ -L "$target" ]; then
      managed="$(readlink "$target")"
      rm "$target"
      [ ! -d "$managed" ] || mv "$managed" "$target"
    fi
    mkdir -p "$target"
    is_over_gb "$limit_gb" "$target" || continue
    for states in "$target"/*/incremental "$target"/*/*/incremental; do
      [ ! -d "$states" ] || delete_superseded_states "$states"
    done
    ! is_over_gb "$limit_gb" "$target" || { rm -rf "$target" && mkdir "$target"; }
  done
}
