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

# Cargo never deletes what it compiled for old versions.
empty_target_over() {
  local limit_gb="$1" target
  for target in "$2"/{rust,native}/target; do
    [ -d "$target" ] && [ ! -L "$target" ] || continue
    [ "$(du -sk "$target" | cut -f1)" -le $((limit_gb * 1048576)) ] || rm -rf "$target"
  done
}
