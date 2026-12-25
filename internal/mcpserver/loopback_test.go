package mcpserver_test

import (
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/victorarias/attn/internal/mcpserver"
)

func TestRequireLoopbackPeer(t *testing.T) {
	handler := mcpserver.RequireLoopbackPeer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusNoContent)
	}))

	for _, tc := range []struct {
		remoteAddr string
		wantStatus int
	}{
		{"127.0.0.1:43210", http.StatusNoContent},
		{"[::1]:43210", http.StatusNoContent},
		{"[::ffff:127.0.0.1]:43210", http.StatusNoContent},
		{"192.0.2.10:43210", http.StatusForbidden},
		{"[2001:db8::1]:43210", http.StatusForbidden},
		{"", http.StatusForbidden},
		{"not-an-ip", http.StatusForbidden},
	} {
		req := httptest.NewRequest(http.MethodPost, "http://127.0.0.1/v1/mcp", nil)
		req.RemoteAddr = tc.remoteAddr
		rec := httptest.NewRecorder()
		handler.ServeHTTP(rec, req)
		if rec.Code != tc.wantStatus {
			t.Errorf("RemoteAddr=%q answered %d, want %d", tc.remoteAddr, rec.Code, tc.wantStatus)
		}
	}
}
