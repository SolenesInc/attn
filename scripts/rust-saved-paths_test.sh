#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-saved-paths-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/rust/attnd/repositories/src"

fail() {
  echo "rust-saved-paths_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

checks() {
  printf 'impl Daemon {\n    async fn look(&self, session: &Session, ran: &Execution) {\n        %s\n    }\n}\n' "$1" \
    >"$work/rust/attnd/repositories/src/look.rs"
  RUST_SAVED_PATHS_ROOT="$work" bash "$root/scripts/rust-saved-paths" >"$work/out" 2>&1
}

accepts() {
  checks "$1" || fail "refused: $1"
}

refuses() {
  if checks "$1"; then fail "accepted: $1"; fi
  grep -qF "rust/attnd/repositories/src/look.rs:3 look $2" "$work/out" || fail "did not name the place of: $1"
}

accepts 'let dir = self.local_directory(session).await; Verdict::local(&dir).await;'
accepts 'let cwd = saved_here(&ran.cwd, "it ran here"); Verdict::local(cwd).await;'
accepts 'let label = session.label.clone(); files::run(move |fs| fs.metadata(&label)).await;'
accepts 'ConversationRef { dir_missing: directory.missing(), ..rest };'

takes='takes a saved path to this machine'
refuses 'Verdict::local(&session.directory).await;' "$takes"
refuses 'let named = session.directory.trim().to_string(); files::run(move |fs| fs.metadata(&named)).await;' "$takes"
refuses 'let (repo, branch) = (ran.repository_root.trim(), ran.branch.trim()); let at = repo.to_string(); outside(move |fs| disk::stat(fs, &at)).await;' "$takes"
refuses 'canonical(&ran.cwd).await;' "$takes"
refuses 'ConversationRef { dir_missing: gone, ..rest };' 'sets dir_missing without a Verdict'
refuses 'if !found.inspection().exists { return; }' 'decides about a folder from a CheckoutInspection'
refuses 'if seen.is_directory { return; }' 'decides about a folder from a CheckoutInspection'

echo "rust-saved-paths_test: ok"
