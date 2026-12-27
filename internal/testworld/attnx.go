package testworld

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"

	"github.com/victorarias/attn/internal/fakeagent"
)

const attnxProviderEnv = "ATTN_ATTNX_TEST_SERVER="

// ServeAttnxProviders answers the free model and usage checks. The keys wrong, offline, regional and balance
// exercise errors and a key without Go. A hook can hold an answer or write one itself and return true.
func (w *World) ServeAttnxProviders(hook func(http.ResponseWriter, *http.Request) bool) {
	w.T.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(out http.ResponseWriter, r *http.Request) {
		if hook != nil && hook(out, r) {
			return
		}
		key := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		if other := r.Header.Get("x-api-key"); other != "" && r.Header.Get("anthropic-version") != "" {
			key = other
		}
		usage := r.URL.Path == "/inference/go/v1/usage"
		switch {
		case key == fakeagent.FakeAttnxRestrictedKey:
			http.Error(out, `{"error":{"message":"Missing scopes: api.model.read"}}`, http.StatusUnauthorized)
		case key == "offline":
			panic(http.ErrAbortHandler)
		case key == "regional":
			http.Error(out, `{"error":{"type":"RegionError"}}`, http.StatusForbidden)
		case key == "" || key == "wrong" && (usage || r.URL.Path == "/v1/models"):
			http.Error(out, `{"type":"error","error":{"type":"AuthError","message":"Unauthorized"}}`, http.StatusUnauthorized)
		case !usage:
			if r.URL.Path != "/v1/models" && r.URL.Path != "/inference/v1/models" {
				http.NotFound(out, r)
				return
			}
			fmt.Fprint(out, `{"data":[]}`)
		case key == "balance":
			http.Error(out, `{"type":"error","error":{"type":"EntitlementError"}}`, http.StatusForbidden)
		default:
			// OpenCode's /inference/go/v1/usage, 2026-12-27. Dates moved beyond the test clock.
			limit := func(used int) any {
				return map[string]any{"status": "ok", "percent": used, "resetsAt": "2099-12-27T04:25:12.000Z"}
			}
			rolling := 1
			if key == "rounded-up" {
				rolling = 100
			}
			_ = json.NewEncoder(out).Encode(map[string]any{"usage": map[string]any{"rolling": limit(rolling), "weekly": limit(14), "monthly": limit(5)}})
		}
	}))
	w.T.Cleanup(server.Close)
	w.Vars = append(w.Vars, attnxProviderEnv+server.URL)
}
