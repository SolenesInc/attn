package testworld

import (
	"io"
	"maps"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
)

// Keychain is a fake of the machine's keychain, which a world's daemon uses in place of its own. It starts present
// and accepting writes. Its items are named service/user, as go-keyring names them.
type Keychain struct {
	URL            string
	mu             sync.Mutex
	absent         bool
	refusal        string
	readFails      string
	readsHang      bool
	released       chan struct{}
	writesHang     bool
	writesReleased chan struct{}
	writeArrived   chan struct{}
	deleteArrived  chan struct{}
	reads          int
	readSeen       chan struct{}
	items          map[string]string
	testEnding     chan struct{}
}

// UseKeychain gives the world's daemon a fake keychain. A world without one finds no keychain.
func (w *World) UseKeychain() *Keychain {
	w.T.Helper()
	k := StartKeychain(w.T)
	w.Vars = append(w.Vars, config.TestKeychainEnv+"="+k.URL)
	return k
}

// StartKeychain starts a fake keychain that an in-process daemon finds once the test sets config.TestKeychainEnv to
// its URL. A read that never answers returns when the test ends.
func StartKeychain(t testing.TB) *Keychain {
	k := &Keychain{items: map[string]string{}, readSeen: make(chan struct{}), testEnding: make(chan struct{})}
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

// NeverAnswerWrites has each write wait until AnswerWrites or test end, as a locked keychain waiting on an unlock
// prompt does, and returns a channel closed once the first hanging write arrives.
func (k *Keychain) NeverAnswerWrites() <-chan struct{} {
	arrived := make(chan struct{})
	k.set(func() {
		k.writesHang = true
		k.writesReleased = make(chan struct{})
		k.writeArrived = arrived
	})
	return arrived
}

// AnswerWrites lets every waiting write proceed, and the writes after it.
func (k *Keychain) AnswerWrites() {
	k.set(func() {
		if k.writesHang {
			k.writesHang = false
			close(k.writesReleased)
		}
	})
}

// NextDelete returns a channel closed once the next delete request finishes.
func (k *Keychain) NextDelete() <-chan struct{} {
	done := make(chan struct{})
	k.set(func() { k.deleteArrived = done })
	return done
}

// Reads counts the item reads the keychain has received.
func (k *Keychain) Reads() int {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.reads
}

// AwaitReads waits until the keychain has received at least n item reads.
func (k *Keychain) AwaitReads(t testing.TB, n int) {
	t.Helper()
	deadline := time.NewTimer(fakeagent.HangGuard)
	defer deadline.Stop()
	for {
		k.mu.Lock()
		got, seen := k.reads, k.readSeen
		k.mu.Unlock()
		if got >= n {
			return
		}
		select {
		case <-seen:
		case <-deadline.C:
			t.Fatalf("keychain received %d reads after %s, want at least %d", got, fakeagent.HangGuard, n)
		}
	}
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
	absent, refusal, readFails, readsHang, released, writesHang, writesReleased := k.absent, k.refusal, k.readFails, k.readsHang, k.released, k.writesHang, k.writesReleased
	var arrived chan struct{}
	if r.URL.Path != "/" && r.Method == http.MethodPut && writesHang && k.writeArrived != nil {
		arrived, k.writeArrived = k.writeArrived, nil
	}
	if r.URL.Path != "/" && r.Method == http.MethodGet {
		k.reads++
		close(k.readSeen)
		k.readSeen = make(chan struct{})
	}
	k.mu.Unlock()
	if arrived != nil {
		close(arrived)
	}
	if r.URL.Path != "/" && r.Method == http.MethodGet && readsHang {
		select {
		case <-k.testEnding:
		case <-released:
		}
	}
	if r.URL.Path != "/" && r.Method == http.MethodPut && writesHang {
		select {
		case <-k.testEnding:
		case <-writesReleased:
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
		if k.deleteArrived != nil {
			close(k.deleteArrived)
			k.deleteArrived = nil
		}
	}
}
