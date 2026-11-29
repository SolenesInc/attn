package testworld

import (
	"io"
	"maps"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/config"
)

// Keychain is a fake of the machine's keychain, which a world's daemon uses in place of its own. It starts present
// and accepting writes. Its items are named service/user, as go-keyring names them.
type Keychain struct {
	URL     string
	mu      sync.Mutex
	absent  bool
	refusal string
	items   map[string]string
}

// UseKeychain gives the world's daemon a fake keychain. A world without one finds no keychain.
func (w *World) UseKeychain() *Keychain {
	w.T.Helper()
	k := newKeychain(w.T)
	w.Vars = append(w.Vars, config.TestKeychainEnv+"="+k.URL)
	return k
}

func newKeychain(t testing.TB) *Keychain {
	k := &Keychain{items: map[string]string{}}
	server := httptest.NewServer(http.HandlerFunc(k.serve))
	k.URL = server.URL
	t.Cleanup(server.Close)
	return k
}

// Remove makes the machine have no keychain; Restore gives it back, accepting writes again.
func (k *Keychain) Remove()  { k.set(func() { k.absent = true }) }
func (k *Keychain) Restore() { k.set(func() { k.absent, k.refusal = false, "" }) }

// Refuse has the keychain refuse each write and delete with message, as a locked or full keychain would.
func (k *Keychain) Refuse(message string) { k.set(func() { k.refusal = message }) }

func (k *Keychain) set(change func()) {
	k.mu.Lock()
	defer k.mu.Unlock()
	change()
}

// Items are the keychain's items, by service/user.
func (k *Keychain) Items() map[string]string {
	k.mu.Lock()
	defer k.mu.Unlock()
	return maps.Clone(k.items)
}

func (k *Keychain) serve(w http.ResponseWriter, r *http.Request) {
	k.mu.Lock()
	absent, refusal := k.absent, k.refusal
	k.mu.Unlock()
	if r.URL.Path == "/" {
		if absent {
			http.NotFound(w, r)
		}
		return
	}
	name := r.URL.Query().Get("service") + "/" + r.URL.Query().Get("user")
	if refusal != "" && r.Method != http.MethodGet {
		http.Error(w, refusal, http.StatusForbidden)
		return
	}
	k.mu.Lock()
	defer k.mu.Unlock()
	switch r.Method {
	case http.MethodPut:
		value, _ := io.ReadAll(r.Body)
		k.items[name] = string(value)
	case http.MethodGet:
		value, ok := k.items[name]
		if !ok {
			http.NotFound(w, r)
			return
		}
		_, _ = io.WriteString(w, value)
	case http.MethodDelete:
		if _, ok := k.items[name]; !ok {
			http.NotFound(w, r)
			return
		}
		delete(k.items, name)
	}
}
