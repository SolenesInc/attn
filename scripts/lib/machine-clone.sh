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

# Moves a target folder back that mbx took into its store, see machine-cargo.sh. Cargo never deletes what it compiled, so
# over the limit this deletes the compiler state that no build used for a day, and everything only when that is not enough.
# keep_targets_up_to <GB> <clone>
keep_targets_up_to() {
  local limit_gb="$1" clone="$2" workspace target managed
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
    find "$target" -mindepth 3 -maxdepth 3 -path '*/incremental/*' -mtime +0 -exec rm -rf {} +
    ! is_over_gb "$limit_gb" "$target" || { rm -rf "$target" && mkdir "$target"; }
  done
}
