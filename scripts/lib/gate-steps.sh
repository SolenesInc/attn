record_step() {
  [ -z "${ATTN_LAND_STEPS:-}" ] || printf '%s %s\n' "$2" "$1" >>"$ATTN_LAND_STEPS"
}

timed_step() {
  local name="$1" started=$SECONDS status=0
  shift
  "$@" || status=$?
  record_step "$name" $((SECONDS - started))
  return "$status"
}
