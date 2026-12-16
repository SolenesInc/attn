#!/usr/bin/env bash
# Spike: CPU and memory of an app process and every process under it, over an idle window.
#   scripts/cef-measure.sh <root pid> [seconds]
# Prints one line per process: role, CPU seconds used in the window, average CPU %, and
# physical footprint (footprint's phys_footprint).
set -o pipefail
root="${1:?root pid}"
secs="${2:-60}"

tree() {
  local all
  all="$(ps -axo pid=,ppid=)"
  local frontier="$root" found="$root"
  while [ -n "$frontier" ]; do
    local next=""
    for p in $frontier; do
      next="$next $(printf '%s\n' "$all" | awk -v p="$p" '$2==p {print $1}')"
    done
    frontier="$(echo $next)"
    found="$found $frontier"
  done
  echo $found
}

cpu_seconds() {
  ps -o time= -p "$1" 2>/dev/null | awk -F'[:.]' '{ if (NF==3) print $1*60+$2+$3/100; else print $1*3600+$2*60+$3+$4/100 }'
}

role() {
  local cmd
  cmd="$(ps -o command= -p "$1" 2>/dev/null)"
  local type
  type="$(printf '%s' "$cmd" | grep -o -- '--type=[a-z-]*' | head -1 | cut -d= -f2)"
  local sub
  sub="$(printf '%s' "$cmd" | grep -o -- '--utility-sub-type=[A-Za-z.]*' | head -1 | cut -d= -f2)"
  if [ -n "$sub" ]; then type="$type:${sub##*.}"; fi
  if [ -z "$type" ]; then type="$(basename "$(printf '%s' "$cmd" | awk '{print $1}')")"; fi
  printf '%s' "$type"
}

pids="$(tree)"
declare -a before
i=0
for p in $pids; do before[$i]="$(cpu_seconds "$p")"; i=$((i+1)); done
sleep "$secs"
i=0
total_cpu=0
total_mem=0
printf '%-28s %8s %8s %10s\n' role cpu_s cpu_pct footprint_mb
for p in $pids; do
  after="$(cpu_seconds "$p" || true)"
  [ -n "$after" ] || { i=$((i+1)); continue; }
  used="$(awk -v a="$after" -v b="${before[$i]:-0}" 'BEGIN{printf "%.2f", a-b}')"
  pct="$(awk -v u="$used" -v s="$secs" 'BEGIN{printf "%.2f", 100*u/s}')"
  mem="$(footprint -p "$p" 2>/dev/null | awk '/phys_footprint:/ {v=$2; u=$3; if (u ~ /GB/) v*=1024; if (u ~ /KB/) v/=1024; printf "%.1f", v; exit}')"
  printf '%-28s %8s %8s %10s\n' "$(role "$p")" "$used" "$pct" "${mem:-?}"
  total_cpu="$(awk -v a="$total_cpu" -v b="$used" 'BEGIN{print a+b}')"
  total_mem="$(awk -v a="$total_mem" -v b="${mem:-0}" 'BEGIN{print a+b}')"
  i=$((i+1))
done
printf '%-28s %8.2f %8.2f %10.1f\n' TOTAL "$total_cpu" "$(awk -v u="$total_cpu" -v s="$secs" 'BEGIN{print 100*u/s}')" "$total_mem"
