package cloudlink

import (
	"context"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"nhooyr.io/websocket"
)

func apnsAlertPayload(ciphertext string) string {
	return `{"aps":{"alert":{"title":"attn","body":"An agent is waiting"},"mutable-content":1,"sound":"default"},"attn":"` + ciphertext + `"}`
}

func apnsSilentPayload(ciphertext string) string {
	return `{"aps":{"content-available":1},"attn":"` + ciphertext + `"}`
}

func TestMaxPushPlaintextBytesFitsAPNsAndFCMExactly(t *testing.T) {
	key := NewPushKey()
	sealed, err := key.Seal(make([]byte, MaxPushPlaintextBytes))
	if err != nil {
		t.Fatalf("sealing at budget: %v", err)
	}
	encoded := base64.RawURLEncoding.EncodeToString(sealed)
	if got := len(apnsAlertPayload(encoded)); got > 4096 {
		t.Fatalf("APNs payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", got)
	}
	if got := len(apnsSilentPayload(encoded)); got > 4096 {
		t.Fatalf("APNs silent payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", got)
	}
	if got := len("attn") + len(encoded); got > 4096 {
		t.Fatalf("FCM data payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", got)
	}

	over, err := key.Seal(make([]byte, MaxPushPlaintextBytes+1))
	if err != nil {
		t.Fatalf("sealing over budget: %v", err)
	}
	if got := len(apnsAlertPayload(base64.RawURLEncoding.EncodeToString(over))); got <= 4096 {
		t.Fatalf("APNs payload at MaxPushPlaintextBytes+1 = %d bytes, want > 4096 so MaxPushPlaintextBytes stays tight", got)
	}
}

type stubHome struct{}

func (stubHome) Pairings() ([]Pairing, error)                { return nil, nil }
func (stubHome) AddPairing(Pairing) error                    { return nil }
func (stubHome) PushKey(_ Phone, f PushKey) (PushKey, error) { return f, nil }
func (stubHome) Serve(Phone, Stream, PushKey)                {}
func (stubHome) Changed()                                    {}
func (stubHome) Logf(string, ...any)                         {}

func TestPushSilentRequiresRelayCapability(t *testing.T) {
	const (
		versionOmitted = iota
		versionPushSilent
		versionError
	)
	var versionMode atomic.Int32
	var connMu sync.Mutex
	var activeConn *websocket.Conn
	rawPushes := make(chan []byte, 8)

	mux := http.NewServeMux()
	mux.HandleFunc("/v1/version", func(w http.ResponseWriter, r *http.Request) {
		switch versionMode.Load() {
		case versionOmitted:
			json.NewEncoder(w).Encode(map[string]any{"commit": "old", "envelope_version": 1})
		case versionPushSilent:
			json.NewEncoder(w).Encode(map[string]any{"commit": "new", "envelope_version": 1, "push_silent": true})
		default:
			w.WriteHeader(http.StatusInternalServerError)
		}
	})
	mux.HandleFunc("/v1/homes", func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]string{"home_id": "home1234567890123456789012"})
	})
	mux.HandleFunc("/v1/homes/{id}/home", func(w http.ResponseWriter, r *http.Request) {
		conn, err := websocket.Accept(w, r, nil)
		if err != nil {
			return
		}
		connMu.Lock()
		activeConn = conn
		connMu.Unlock()
		defer conn.CloseNow()
		ctx := r.Context()
		_ = conn.Write(ctx, websocket.MessageBinary, encodeFrame(frameChallenge, 0, make([]byte, 32)))
		if _, _, err := conn.Read(ctx); err != nil {
			return
		}
		_ = conn.Write(ctx, websocket.MessageBinary, encodeFrame(frameReady, 0, nil))
		for {
			kind, data, err := conn.Read(ctx)
			if err != nil {
				return
			}
			if kind != websocket.MessageBinary {
				continue
			}
			f, err := decodeFrame(data)
			if err != nil {
				return
			}
			switch f.kind {
			case frameAllowlist:
				_ = conn.Write(ctx, websocket.MessageBinary, encodeFrame(frameAllowlist, 0, nil))
			case framePush:
				rawPushes <- append([]byte(nil), f.payload...)
			}
		}
	})
	srv := httptest.NewServer(mux)
	defer srv.Close()

	id, err := LoadIdentity(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	link := New(Config{CloudURL: srv.URL, HomeName: "Mac", Identity: id, Home: stubHome{}})
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	awaitConnect := func(ch <-chan struct{}) {
		t.Helper()
		select {
		case <-ch:
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("no link connect within fakeagent.HangGuard=%s", fakeagent.HangGuard)
		}
	}
	dropConn := func() {
		connMu.Lock()
		c := activeConn
		connMu.Unlock()
		if c != nil {
			c.CloseNow()
		}
	}

	first := link.NextConnect()
	go link.Run(ctx)
	awaitConnect(first)

	key := NewPushKey()
	pub, _, _ := ed25519.GenerateKey(nil)
	pairing := Pairing{PhoneID: "phone-1", ProfileID: "prof-1", PhoneSignPub: pub, PushKey: &key}

	if connected, silent := link.PushCapabilities(); !connected || silent {
		t.Fatalf("old relay capabilities = (%v, %v), want (true, false)", connected, silent)
	}
	if err := link.PushSilent(pairing, []byte(`{"type":"clear"}`), "c1"); !errors.Is(err, ErrSilentPushUnsupported) {
		t.Fatalf("PushSilent against old relay = %v, want ErrSilentPushUnsupported", err)
	}
	if err := link.Push(pairing, []byte(`{"type":"note"}`), "n1"); err != nil {
		t.Fatalf("Push against old relay: %v", err)
	}
	var sentNote map[string]any
	if err := json.Unmarshal(<-rawPushes, &sentNote); err != nil {
		t.Fatal(err)
	}
	if _, hasSilent := sentNote["silent"]; hasSilent || sentNote["collapse_id"] != "n1" {
		t.Fatalf("normal push frame = %v, want collapse_id=n1 without silent field", sentNote)
	}

	versionMode.Store(versionPushSilent)
	upgraded := link.NextConnect()
	dropConn()
	awaitConnect(upgraded)

	if connected, silent := link.PushCapabilities(); !connected || !silent {
		t.Fatalf("upgraded relay capabilities = (%v, %v), want (true, true)", connected, silent)
	}
	if err := link.PushSilent(pairing, []byte(`{"type":"clear"}`), "c2"); err != nil {
		t.Fatalf("PushSilent against upgraded relay: %v", err)
	}
	var sentClear map[string]any
	if err := json.Unmarshal(<-rawPushes, &sentClear); err != nil {
		t.Fatal(err)
	}
	if sentClear["silent"] != true || sentClear["collapse_id"] != "c2" {
		t.Fatalf("silent push frame = %v, want silent=true collapse_id=c2", sentClear)
	}

	versionMode.Store(versionError)
	degraded := link.NextConnect()
	dropConn()
	awaitConnect(degraded)

	if connected, silent := link.PushCapabilities(); !connected || silent {
		t.Fatalf("500 /v1/version capabilities = (%v, %v), want (true, false)", connected, silent)
	}
	if err := link.PushSilent(pairing, []byte(`{"type":"clear"}`), "c3"); !errors.Is(err, ErrSilentPushUnsupported) {
		t.Fatalf("PushSilent after /v1/version 500 = %v, want ErrSilentPushUnsupported", err)
	}
}
