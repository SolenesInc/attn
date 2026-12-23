listed_run() {
  local workflow="$1" branch="$2" run
  # A dispatched run was listed about 4s later on 2026-11-06.
  for _ in $(seq 60); do
    run="$(gh run list --workflow "$workflow" --branch "$branch" --limit 1 --json databaseId --jq '.[0].databaseId // empty')"
    [ -z "$run" ] || { echo "$run"; return; }
    sleep 2
  done
}
