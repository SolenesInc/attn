# Rust builds of a machine run beside each other while there is memory for two more of the largest, and take turns
# with less. A debug attnd from nothing takes 9.5 to 11 GB, the app with its tests 4 (2026-12-27). One rustc of attnd keeps about one core busy for
# minutes: with one build at a time on oma, 24 cores and 45 GB free, a gate waited 576 of its 759 s.
memory_for_two_rust_builds_gb=24

available_memory_gb() {
  if [[ -r /proc/meminfo ]]; then
    awk '$1 == "MemAvailable:" { print int($2 / 1048576) }' /proc/meminfo
  else
    vm_stat | awk '/page size of/ { size = $8 } /^Pages (free|inactive|speculative|purgeable):/ { pages += $NF } END { print int(pages * size / 1073741824) }'
  fi
}

rust_builds_take_turns() { (($(available_memory_gb) < memory_for_two_rust_builds_gb)); }
rust_build_turn_lock() { printf '%s/gate-rust-build.lock' "$(dirname "$(vt_cache_root)")"; }
