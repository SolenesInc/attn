#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-profile-store-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/rust/attn-store/src" "$work/rust/attnd/src"
cat >"$work/rust/attn-store/src/profile_store.rs" <<'RS'
impl ProfileStore {
    pub async fn session(&self, id: &str) -> Option<Session> {
        None
    }
}
RS

fail() {
  echo "rust-profile-store_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

checks() {
  cat >"$work/rust/attnd/src/handler.rs"
  RUST_PROFILE_STORE_ROOT="$work" bash "$root/scripts/rust-profile-store" >"$work/out" 2>&1
}

checks <<'RS' || fail "refused a handler that keeps to the caller's profile"
impl Daemon {
    async fn show(self: Arc<Self>, from: From<Self>, m: Show) {
        let own = self.store.for_profile(&from.profile).session(&m.id).await;
        let any = self.store.across_profiles("why").session(&m.id).await;
        let host = self.store.machine_id();
    }

    async fn sweep(&self, id: &str) {
        self.store.session(id).await;
    }
}
RS

refuses() {
  checks <<RS && fail "accepted $2"
impl Daemon {
    async fn show(
        self: Arc<Self>,
        $1,
        m: Show,
    ) -> Response {
        $2
    }
}
RS
  grep -qF 'rust/attnd/src/handler.rs:7 show handles a request' "$work/out" || fail "did not name the place of $2"
}

for caller in 'from: From<Self>' 'from: SocketCaller' 'caller: &Caller' 'client: &Arc<WsClient>'; do
  refuses "$caller" 'self.store.session(&m.id).await;'
done
refuses 'from: SocketCaller' 'let store = &self.store;'
refuses 'from: SocketCaller' 'let store = self.store.clone();'

echo "rust-profile-store_test: ok"
