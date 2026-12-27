record_step() {
  [ -z "${ATTN_LAND_STEPS:-}" ] || printf '%s %s%s\n' "$2" "$1" "${3:+ (failed)}" >>"$ATTN_LAND_STEPS"
}

timed_step() {
  local name="$1" started=$SECONDS status=0 failed=""
  shift
  "$@" || status=$? failed=yes
  record_step "$name" $((SECONDS - started)) "$failed"
  return "$status"
}
