package bridge_test

import (
	"encoding/pem"
	"errors"
	"os"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"golang.org/x/crypto/ssh"
)

func TestABridgeRefusedByItsPinOpensNoChannel(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			served := make(chan error, 1)
			w.cfg.OnError = func(err error) { served <- err }
			w.start()
			_, _, err := w.dial(home, &bridge.Pin{HostKey: publicKey(t, testKey(t)), DaemonID: outpost.DaemonID})
			var refusal *bridge.Refusal
			if !errors.As(err, &refusal) || refusal.Reason != "identity" {
				t.Fatalf("dial with a changed key = %v, want an identity refusal", err)
			}
			if err := <-served; strings.Contains(err.Error(), "hello") {
				t.Fatalf("the answering side read a channel from a dialer that refused its key: %v", err)
			}
			select {
			case <-w.server:
				t.Fatal("the answering side admitted a bridge whose dialer refused its key")
			default:
			}
		})
	})
}

func TestARustPanicEndsItsBridgeAndNoOther(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		w := pair(t, "linked")
		w.cfg.Handlers = answering("outpost")
		w.start()
		broken, _ := bridged(t, w, nil)
		kept, keptServer := bridged(t, w, nil)
		if err := bridge.GarbleLinkedTransport(broken); err != nil {
			t.Fatal(err)
		}
		<-broken.Done()
		if err := broken.Err(); err == nil || !strings.Contains(err.Error(), "Rust panicked") {
			t.Fatalf("the garbled bridge ended with %v, want the panic", err)
		}
		time.Sleep(2 * bridge.StallAfter)
		synctest.Wait()
		for _, c := range []*bridge.Conn{kept, keptServer} {
			select {
			case got := <-c.States():
				t.Fatalf("the other bridge moved to %s", got)
			default:
			}
		}
		var reply echo
		if err := kept.Call(w.ctx, "echo", echo{N: 7}, &reply); err != nil || reply.N != 7 {
			t.Fatalf("call on the other bridge = %+v, %v", reply, err)
		}
		_ = kept.Close()
	})
}

func TestAHomePinnedToEd25519ReachesItsPeerAndTakesItsMLDSAKey(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			old := testKey(t)
			block, err := ssh.MarshalPrivateKey(old, "attn bridge")
			if err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(w.cfg.HostKeyPath, pem.EncodeToMemory(block), 0o600); err != nil {
				t.Fatal(err)
			}
			mldsa, err := bridge.PublicHostKey(w.cfg.HostKeyPath)
			if err != nil {
				t.Fatal(err)
			}
			w.start()
			client, pin, err := w.dial(home, &bridge.Pin{HostKey: publicKey(t, old), DaemonID: outpost.DaemonID})
			if err != nil {
				t.Fatal(err)
			}
			<-w.server
			if pin.HostKey != mldsa {
				t.Fatalf("re-pinned to %s, want the ML-DSA key %s", pin.HostKey, mldsa)
			}
			_ = client.Close()
		})
	})
}
