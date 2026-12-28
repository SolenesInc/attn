# Each line holds a step's seconds, the second of the clock when it started, and its name.
record_step() {
  [ -z "${ATTN_LAND_STEPS:-}" ] || printf '%s %s %s%s\n' "$2" $(($(date +%s) - $2)) "$1" "${3:+ (failed)}" >>"$ATTN_LAND_STEPS"
}

timed_step() {
  local name="$1" started=$SECONDS status=0 failed=""
  shift
  "$@" || status=$? failed=yes
  record_step "$name" $((SECONDS - started)) "$failed"
  return "$status"
}

note_gate_clone() { [ -z "${ATTN_LAND_STEPS:-}" ] || echo "$1" >>"$ATTN_LAND_STEPS.clones"; }

# usage: write_land_record <gate|recheck> <started at> <running|exit status>
# One file for each gate in attn-land-steps, written when it starts and again when it ends. runlog in shell-config reads it.
# Without the second writing, the process id tells a gate that still runs from one that was killed.
write_land_record() {
  local kind="$1" started="$2" verdict="$3" records file clones=""
  case "$verdict" in 0) verdict=passed ;; 130) verdict=stopped ;; running) ;; *) verdict=failed ;; esac
  records="$(git rev-parse --git-common-dir)/attn-land-steps"
  file="$records/${started//:/}-$$.json"
  mkdir -p "$records" || return
  if [ -f "$ATTN_LAND_STEPS.clones" ]; then clones="$(sort -u "$ATTN_LAND_STEPS.clones" | sed 's/.*/"&"/' | paste -sd, -)"; fi
  awk -v kind="$kind" -v pid=$$ -v folder="$PWD" -v clones="$clones" -v commit="$(git rev-parse HEAD)" -v machine="$(hostname)" -v started="$started" -v verdict="$verdict" -v seconds="$SECONDS" -v gate_start=$(($(date +%s) - SECONDS)) '
    { name = $0; sub(/^[0-9]+ [0-9]+ /, "", name); failed = sub(/ \(failed\)$/, "", name) ? ", \"failed\": true" : ""
      steps = steps (NR > 1 ? ", " : "") "{\"name\": \"" name "\", \"start\": " $2 - gate_start ", \"seconds\": " $1 failed "}" }
    END { printf "{\"kind\": \"%s\", \"commit\": \"%s\", \"machine\": \"%s\", \"pid\": %d, \"folder\": \"%s\", \"clones\": [%s], \"startedAt\": \"%s\", \"verdict\": \"%s\", \"gate\": {\"seconds\": %d, \"steps\": [%s]}}\n", kind, commit, machine, pid, folder, clones, started, verdict, seconds, steps }
  ' "$ATTN_LAND_STEPS" >"$file.part" && mv "$file.part" "$file"
}
