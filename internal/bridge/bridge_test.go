package bridge_test

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bridge/memnet"
	"golang.org/x/crypto/ssh"
)

var home = bridge.Identity{DaemonID: "d-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", Name: "home", Instance: "default", Build: bridge.Build{Version: "test", SourceFingerprint: "unknown", ProtocolVersion: "test"}}
var outpost = bridge.Identity{DaemonID: "d-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", Name: "outpost", Instance: "default", Build: home.Build}

func testKey(t *testing.T) ed25519.PrivateKey {
	t.Helper()
	_, key, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return key
}

func publicKey(t *testing.T, key ed25519.PrivateKey) string {
	t.Helper()
	pub, err := ssh.NewPublicKey(key.Public())
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(string(ssh.MarshalAuthorizedKey(pub)))
}

type pairWorld struct {
	t       *testing.T
	ctx     context.Context
	cancel  context.CancelFunc
	network *memnet.Listener
	server  chan *bridge.Conn
	served  chan error
	workers sync.WaitGroup
	cfg     bridge.ServerConfig
	linked  bool
}

func eachTransport(t *testing.T, test func(t *testing.T, transport string)) {
	for _, transport := range []string{"ssh", "linked"} {
		t.Run(transport, func(t *testing.T) { test(t, transport) })
	}
}

func pair(t *testing.T, transport string) *pairWorld {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	w := &pairWorld{t: t, ctx: ctx, cancel: cancel, network: memnet.Listen(), server: make(chan *bridge.Conn, 1), served: make(chan error, 1), linked: transport == "linked"}
	w.cfg = bridge.ServerConfig{Self: func() bridge.Identity { return outpost }, HostKeyPath: filepath.Join(t.TempDir(), "bridge_host_key")}
	return w
}

func (w *pairWorld) start() {
	w.startOn(w.network)
}

func (w *pairWorld) startOn(listener net.Listener) {
	go func() { w.served <- bridge.Serve(w.ctx, listener, w.cfg, func(c *bridge.Conn) { w.server <- c }) }()
	w.t.Cleanup(func() {
		w.cancel()
		if err := <-w.served; err != nil {
			w.t.Errorf("Serve: %v", err)
		}
		w.workers.Wait()
	})
}

func (w *pairWorld) dial(identity bridge.Identity, pin *bridge.Pin) (*bridge.Conn, *bridge.Pin, error) {
	return w.dialConfig(bridge.DialConfig{Self: identity, Pin: pin})
}

func (w *pairWorld) dialWith(handlers bridge.Handlers) (*bridge.Conn, *bridge.Pin, error) {
	return w.dialConfig(bridge.DialConfig{Self: home, Handlers: handlers})
}

func (w *pairWorld) dialConfig(cfg bridge.DialConfig) (*bridge.Conn, *bridge.Pin, error) {
	var err error
	cfg.Conn, err = w.network.Dial(w.ctx)
	if err != nil {
		return nil, nil, err
	}
	if w.linked {
		bridge.UseLinkedTransport(&cfg)
	}
	return bridge.Dial(w.ctx, cfg)
}

func state(t *testing.T, c *bridge.Conn, want bridge.State) {
	t.Helper()
	if got := <-c.States(); got != want {
		t.Fatalf("state = %q, want %q", got, want)
	}
}

func TestBridgeLiveness(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		for _, recovery := range []bool{false, true} {
			t.Run(fmt.Sprintf("recover=%v", recovery), func(t *testing.T) {
				synctest.Test(t, func(t *testing.T) {
					w := pair(t, transport)
					received := make(chan string, 1)
					w.cfg.Handlers = bridge.Handlers{bridge.InputChannel: func(_ *bridge.Conn, incoming bridge.NewChannel) {
						w.workers.Go(func() {
							bridge.ServeInput(incoming, func(data json.RawMessage, answer func(error)) {
								var key string
								if err := json.Unmarshal(data, &key); err != nil {
									t.Error(err)
								}
								received <- key
								answer(nil)
							})
						})
					}}
					w.start()
					client, pin, err := w.dial(home, nil)
					if err != nil {
						t.Fatal(err)
					}
					server := <-w.server
					if pin.DaemonID != outpost.DaemonID || pin.Fingerprint() == "" {
						t.Fatalf("pin = %+v", pin)
					}
					state(t, client, bridge.StateConnected)
					state(t, server, bridge.StateConnected)
					time.Sleep(20 * time.Second)
					synctest.Wait()
					if client.Peer() != outpost || server.Peer() != home {
						t.Fatal("wrong peer identity")
					}
					w.network.Cut(true)
					time.Sleep(3 * time.Second)
					synctest.Wait()
					state(t, client, bridge.StateStalled)
					state(t, server, bridge.StateStalled)
					if recovery {
						answered := make(chan error, 1)
						client.Send("key during silence", func(err error) { answered <- err })
						time.Sleep(12 * time.Second)
						synctest.Wait()
						select {
						case err := <-answered:
							t.Fatalf("input answered before the route returned: %v", err)
						default:
						}
						w.network.Cut(false)
						time.Sleep(bridge.HeartbeatInterval)
						synctest.Wait()
						state(t, client, bridge.StateConnected)
						state(t, server, bridge.StateConnected)
						if err := <-answered; err != nil {
							t.Fatalf("input after 15s silence: %v", err)
						}
						if key := <-received; key != "key during silence" {
							t.Fatalf("outpost received %q", key)
						}
					} else {
						time.Sleep(56 * time.Second)
						synctest.Wait()
						for _, peer := range []*bridge.Conn{client, server} {
							select {
							case got := <-peer.States():
								t.Fatalf("state changed at 59s: %s", got)
							default:
							}
						}
						time.Sleep(time.Second)
						synctest.Wait()
						state(t, client, bridge.StateLost)
						state(t, server, bridge.StateLost)
						if !strings.Contains(client.Err().Error(), "1m0s") {
							t.Fatal(client.Err())
						}
					}
				})
			})
		}
	})
}

func TestBridgePinsAndBuild(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			w.start()
			client, pin, err := w.dial(home, nil)
			if err != nil {
				t.Fatal(err)
			}
			<-w.server
			_ = client.Close()
			wrongID := *pin
			wrongID.DaemonID = "d-cccccccccccccccccccccccccccccccc"
			wrongKey := *pin
			wrongKey.HostKey = publicKey(t, testKey(t))
			for _, changed := range []*bridge.Pin{&wrongID, &wrongKey} {
				_, _, err := w.dial(home, changed)
				var refusal *bridge.Refusal
				if !errors.As(err, &refusal) || refusal.Reason != "identity" {
					t.Fatalf("pin refusal = %v", err)
				}
			}
			for _, field := range []string{"version", "source", "protocol"} {
				changed := home
				switch field {
				case "version":
					changed.Build.Version = "other"
				case "source":
					changed.Build.SourceFingerprint = "known"
				case "protocol":
					changed.Build.ProtocolVersion = "other"
				}
				_, _, err := w.dial(changed, pin)
				var refusal *bridge.Refusal
				if !errors.As(err, &refusal) || refusal.Reason != "build" || !strings.Contains(err.Error(), home.DaemonID) || !strings.Contains(err.Error(), outpost.DaemonID) {
					t.Fatalf("%s refusal = %v", field, err)
				}
			}
		})
	})
}

func TestBridgeCancellationDuringHandshake(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		for _, phase := range []string{"ssh", "hello", "connected"} {
			t.Run(phase, func(t *testing.T) {
				synctest.Test(t, func(t *testing.T) {
					w := pair(t, transport)
					admitted := make(chan struct{})
					if phase == "hello" {
						w.cfg.Admit = func(bridge.Identity) *bridge.Refusal { close(admitted); <-w.ctx.Done(); return nil }
					}
					w.start()
					if phase == "ssh" {
						w.network.Cut(true)
					}
					finished := make(chan error, 1)
					go func() {
						c, _, err := w.dial(home, nil)
						if c != nil {
							<-c.Done()
						}
						finished <- err
					}()
					switch phase {
					case "hello":
						<-admitted
					case "connected":
						<-w.server
					case "ssh":
						synctest.Wait()
					}
					w.cancel()
					<-finished
				})
			})
		}
	})
}

func TestBridgeBuildRefusalRetainsTheAdmittedConnection(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			var admissions []bridge.Identity
			w.cfg.Admit = func(peer bridge.Identity) *bridge.Refusal { admissions = append(admissions, peer); return nil }
			w.start()
			first, _, err := w.dial(home, nil)
			if err != nil {
				t.Fatal(err)
			}
			server := <-w.server
			changed := home
			changed.Build.Version = "other"
			_, _, err = w.dial(changed, nil)
			var refusal *bridge.Refusal
			if !errors.As(err, &refusal) || refusal.Reason != "build" || refusal.Peer == nil {
				t.Fatalf("build refusal: %v", err)
			}
			synctest.Wait()
			if len(admissions) != 2 || admissions[1] != changed {
				t.Fatalf("home not checked before build refusal: %+v", admissions)
			}
			select {
			case <-server.Done():
				t.Fatal("build refusal closed admitted bridge")
			default:
			}
			_ = first.Close()
		})
	})
}

type failingAnswerListener struct {
	net.Listener
	fail *atomic.Bool
}

func (l failingAnswerListener) Accept() (net.Conn, error) {
	conn, err := l.Listener.Accept()
	if err != nil {
		return nil, err
	}
	return failingAnswerConn{Conn: conn, fail: l.fail}, nil
}

type failingAnswerConn struct {
	net.Conn
	fail *atomic.Bool
}

func (c failingAnswerConn) Write(p []byte) (int, error) {
	if c.fail.Load() {
		return 0, net.ErrClosed
	}
	return c.Conn.Write(p)
}

func (c failingAnswerConn) SetDeadline(t time.Time) error {
	if c.fail.Load() {
		return net.ErrClosed
	}
	return c.Conn.SetDeadline(t)
}

func TestBridgeBeforeAnswerRegistersBeforeDialReturnsAndRollsBackOnFailure(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			var registered atomic.Pointer[bridge.Conn]
			var calls atomic.Int32
			var reject atomic.Bool
			var failAnswer atomic.Bool
			var armFailAnswer atomic.Bool
			rolledBack := make(chan error, 1)
			w.cfg.BeforeAnswer = func(c *bridge.Conn) (func(error), error) {
				calls.Add(1)
				if reject.Load() {
					return nil, net.ErrClosed
				}
				registered.Store(c)
				if armFailAnswer.Swap(false) {
					failAnswer.Store(true)
				}
				return func(err error) { rolledBack <- err }, nil
			}
			w.startOn(failingAnswerListener{Listener: w.network, fail: &failAnswer})

			client, _, err := w.dial(home, nil)
			if err != nil {
				t.Fatal(err)
			}
			got := registered.Load()
			if got == nil {
				t.Fatal("Dial returned before BeforeAnswer registered the connection")
			}
			if server := <-w.server; server != got {
				t.Fatalf("BeforeAnswer conn %p != onConn %p", got, server)
			}
			_ = client.Close()
			<-got.Done()

			changed := home
			changed.Build.Version = "other"
			if _, _, err := w.dial(changed, nil); err == nil {
				t.Fatal("expected build refusal")
			}
			if calls.Load() != 1 {
				t.Fatalf("BeforeAnswer ran %d times across an accepted and a refused dial, want 1", calls.Load())
			}

			reject.Store(true)
			if _, _, err := w.dial(home, nil); err == nil {
				t.Fatal("Dial succeeded when BeforeAnswer returned an error")
			}
			reject.Store(false)

			registered.Store(nil)
			armFailAnswer.Store(true)
			if _, _, err := w.dial(home, nil); err == nil {
				t.Fatal("Dial succeeded after the wire broke before answer")
			}
			failAnswer.Store(false)
			aborted := registered.Load()
			if aborted == nil {
				t.Fatal("BeforeAnswer did not run before failure")
			}
			if err := <-rolledBack; err == nil {
				t.Fatal("rollback received nil error after write failure")
			}
			if aborted.Context().Err() == nil {
				t.Fatal("aborted connection context was not canceled")
			}
			<-aborted.Done()
		})
	})
}

func dialPipe(t *testing.T, w *pairWorld) net.Conn {
	t.Helper()
	conn, err := w.network.Dial(w.ctx)
	if err != nil {
		t.Fatal(err)
	}
	return conn
}
