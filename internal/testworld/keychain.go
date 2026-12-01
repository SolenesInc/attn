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
	URL        string
	mu         sync.Mutex
	absent     bool
	refusal    string
	readFails  string
	readsHang  bool
	released   chan struct{}
	reads      int
	items      map[string]string
	testEnding chan struct{}
}

// UseKeychain gives the world's daemon a fake keychain. A world without one finds no keychain.
func (w *World) UseKeychain() *Keychain {
	w.T.Helper()
	k := StartKeychain(w.T)
	w.Vars = append(w.Vars, config.TestKeychainEnv+"="+k.URL)
	return k
}

// StartKeychain starts a fake keychain that an in-process daemon finds once the test sets config.TestKeychainEnv to
// its URL. A read that never answers returns when the test ends, so start it after the daemon, whose stop waits for
// that read.
func StartKeychain(t testing.TB) *Keychain {
	k := &Keychain{items: map[string]string{}, testEnding: make(chan struct{})}
	server := httptest.NewServer(http.HandlerFunc(k.serve))
	k.URL = server.URL
	t.Cleanup(server.Close)
	t.Cleanup(func() { close(k.testEnding) })
	return k
}

// Remove makes the machine have no keychain; Restore gives it back, accepting reads and writes again.
func (k *Keychain) Remove()  { k.set(func() { k.absent = true }) }
func (k *Keychain) Restore() { k.set(func() { k.absent, k.refusal, k.readFails = false, "", "" }) }

// Refuse has the keychain refuse each write and delete with message, as a locked or full keychain would.
func (k *Keychain) Refuse(message string) { k.set(func() { k.refusal = message }) }

// FailReads has the keychain refuse each read with message, as a locked keyring or a denied prompt does.
func (k *Keychain) FailReads(message string) { k.set(func() { k.readFails = message }) }

// NeverAnswerReads has each read wait until the test ends, as a keychain waiting on an unlock prompt nobody answers
// does. Writes and deletes still answer.
func (k *Keychain) NeverAnswerReads() {
	k.set(func() { k.readsHang, k.released = true, make(chan struct{}) })
}

// AnswerReads lets every read that waits answer, and the reads after it.
func (k *Keychain) AnswerReads() {
	k.set(func() {
		if k.readsHang {
			k.readsHang = false
			close(k.released)
		}
	})
}

// Put stores an item as another program, such as an older build of attn, could have.
func (k *Keychain) Put(service, user, value string) {
	k.set(func() { k.items[service+"/"+user] = value })
}

// Reads counts the item reads the keychain has received.
func (k *Keychain) Reads() int {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.reads
}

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
	absent, refusal, readFails, readsHang, released := k.absent, k.refusal, k.readFails, k.readsHang, k.released
	if r.URL.Path != "/" && r.Method == http.MethodGet {
		k.reads++
	}
	k.mu.Unlock()
	if r.URL.Path != "/" && r.Method == http.MethodGet && readsHang {
		select {
		case <-k.testEnding:
		case <-released:
		}
	}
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
	if readFails != "" && r.Method == http.MethodGet {
		http.Error(w, readFails, http.StatusForbidden)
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
