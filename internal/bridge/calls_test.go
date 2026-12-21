package bridge_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"sync"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/pausepoint"
)

type echo struct {
	From string `json:"from"`
	N    int    `json:"n"`
}

func answering(self string) bridge.Handlers {
	return bridge.Handlers{
		"echo": func(_ *bridge.Conn, incoming bridge.NewChannel) {
			go bridge.Answer(incoming, func(_ context.Context, request []byte) (any, error) {
				var in echo
				if err := json.Unmarshal(request, &in); err != nil {
					return nil, err
				}
				return echo{From: self, N: in.N}, nil
			})
		},
		"refuse": func(_ *bridge.Conn, incoming bridge.NewChannel) {
			go bridge.Answer(incoming, func(_ context.Context, _ []byte) (any, error) { return nil, errors.New("terminal t-1 is not here") })
		},
	}
}

func bridged(t *testing.T, w *pairWorld, home bridge.Handlers) (*bridge.Conn, *bridge.Conn) {
	t.Helper()
	client, _, err := w.dialWith(home)
	if err != nil {
		t.Fatal(err)
	}
	server := <-w.server
	state(t, client, bridge.StateConnected)
	state(t, server, bridge.StateConnected)
	return client, server
}

func TestBridgeConcurrentCalls(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			w.cfg.Handlers = answering("outpost")
			w.start()
			client, _ := bridged(t, w, nil)
			var calls sync.WaitGroup
			failures := make(chan error, 100)
			for n := range 100 {
				calls.Go(func() {
					var got echo
					if err := client.Call(w.ctx, "echo", echo{N: n}, &got); err != nil || got.N != n {
						failures <- fmt.Errorf("call %d: %+v, %v", n, got, err)
					}
				})
			}
			calls.Wait()
			close(failures)
			for err := range failures {
				t.Error(err)
			}
		})
	})
}

func TestBridgeRejectedCallsCarryTheirReason(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			handlers := answering("outpost")
			handlers["replaced"] = func(_ *bridge.Conn, incoming bridge.NewChannel) {
				_ = incoming.Reject(bridge.ConnectionFailed, "bridge session ended")
			}
			handlers["stopping"] = func(_ *bridge.Conn, incoming bridge.NewChannel) {
				_ = incoming.Reject(bridge.ResourceShortage, "daemon is stopping")
			}
			w.cfg.Handlers = handlers
			w.start()
			client, _ := bridged(t, w, nil)
			cases := []struct {
				kind      string
				reason    string
				code      bridge.RejectReason
				transient bool
			}{
				{kind: "refuse", reason: "terminal t-1 is not here", code: 0, transient: false},
				{kind: "missing", reason: `no bridge handler for "missing"`, code: bridge.UnknownChannelType, transient: false},
				{kind: "replaced", reason: "bridge session ended", code: bridge.ConnectionFailed, transient: true},
				{kind: "stopping", reason: "daemon is stopping", code: bridge.ResourceShortage, transient: true},
			}
			for _, tc := range cases {
				err := client.Call(w.ctx, tc.kind, echo{}, nil)
				var rejected *bridge.CallRejected
				if !errors.As(err, &rejected) || rejected.Kind != tc.kind || !strings.Contains(rejected.Reason, tc.reason) || rejected.Code != tc.code || rejected.Transient() != tc.transient {
					t.Fatalf("%s: %v (rejected=%+v)", tc.kind, err, rejected)
				}
			}
			var got echo
			if err := client.Call(w.ctx, "echo", echo{N: 3}, &got); err != nil || got.N != 3 {
				t.Fatalf("bridge unusable after rejections: %+v, %v", got, err)
			}
		})
	})
}

func TestBridgeAnswerContextEndsWithoutRejectedReplyWhenParentCancels(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			parentCtx, cancelParent := context.WithCancel(w.ctx)
			defer cancelParent()
			entered := make(chan struct{})
			w.cfg.Handlers = bridge.Handlers{
				"wait": func(_ *bridge.Conn, incoming bridge.NewChannel) {
					go bridge.AnswerContext(parentCtx, incoming, func(ctx context.Context, _ []byte) (any, error) {
						close(entered)
						<-ctx.Done()
						return nil, ctx.Err()
					})
				},
			}
			w.start()
			client, _ := bridged(t, w, nil)
			called := make(chan error, 1)
			go func() { called <- client.Call(w.ctx, "wait", struct{}{}, nil) }()
			<-entered
			cancelParent()
			err := <-called
			if err == nil {
				t.Fatal("call returned nil after parent context canceled")
			}
			var rejected *bridge.CallRejected
			if errors.As(err, &rejected) {
				t.Fatalf("parent cancellation returned CallRejected (%+v), want transport EOF so callers can retry", rejected)
			}
		})
	})
}

func TestBridgeCallsCarryRequestsLargerThanTheOpenPayload(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			kind := strings.Repeat("k", 64)
			w.cfg.Handlers = bridge.Handlers{kind: func(_ *bridge.Conn, incoming bridge.NewChannel) {
				go bridge.Answer(incoming, func(_ context.Context, request []byte) (any, error) { return len(request), nil })
			}}
			w.start()
			client, _ := bridged(t, w, nil)
			largest := make([]byte, bridge.MaxCallRequest-2)
			for i := range largest {
				largest[i] = 'x'
			}
			var size int
			if err := client.Call(w.ctx, kind, string(largest), &size); err != nil || size != bridge.MaxCallRequest {
				t.Fatalf("request at the limit: %d, %v", size, err)
			}
			large := strings.Repeat("x", bridge.MaxCallRequest*2)
			if err := client.Call(w.ctx, kind, large, &size); err != nil || size != len(large)+2 {
				t.Fatalf("request in channel body: size=%d err=%v", size, err)
			}
		})
	})
}

func TestBridgeHandlersSeeCallsInSendOrder(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			var arrived []int
			release := make(chan struct{})
			w.cfg.Handlers = bridge.Handlers{"write": func(_ *bridge.Conn, incoming bridge.NewChannel) {
				var in echo
				if err := json.Unmarshal(incoming.ExtraData(), &in); err != nil {
					t.Error(err)
				}
				arrived = append(arrived, in.N)
				go bridge.Answer(incoming, func(_ context.Context, _ []byte) (any, error) { <-release; return nil, nil })
			}}
			w.start()
			client, _ := bridged(t, w, nil)
			var calls sync.WaitGroup
			w.network.Cut(true)
			for n := range 20 {
				calls.Go(func() {
					if err := client.Call(w.ctx, "write", echo{N: n}, nil); err != nil {
						t.Error(err)
					}
				})
				synctest.Wait()
			}
			w.network.Cut(false)
			synctest.Wait()
			close(release)
			calls.Wait()
			for i, n := range arrived {
				if i != n {
					t.Fatalf("handlers saw %v, sent 0..19 in order", arrived)
				}
			}
			if len(arrived) != 20 {
				t.Fatalf("handlers saw %v", arrived)
			}
		})
	})
}

func TestBridgeChannelsEndWithTheTransport(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			served := make(chan bridge.Channel, 1)
			w.cfg.Handlers = bridge.Handlers{
				"stream": func(_ *bridge.Conn, incoming bridge.NewChannel) {
					channel, requests, err := incoming.Accept()
					if err != nil {
						t.Error(err)
						return
					}
					go bridge.DiscardRequests(requests)
					served <- channel
				},
				"hang": func(_ *bridge.Conn, incoming bridge.NewChannel) {
					go bridge.Answer(incoming, func(_ context.Context, _ []byte) (any, error) { <-w.ctx.Done(); return nil, nil })
				},
			}
			w.start()
			client, server := bridged(t, w, nil)
			opened, requests, err := client.Open(w.ctx, "stream", nil)
			if err != nil {
				t.Fatal(err)
			}
			go bridge.DiscardRequests(requests)
			remote := <-served
			pending := make(chan error, 1)
			go func() { pending <- client.Call(context.Background(), "hang", echo{}, nil) }()
			synctest.Wait()
			w.network.Cut(true)
			time.Sleep(bridge.LostAfter)
			synctest.Wait()
			<-client.Done()
			<-server.Done()
			for side, channel := range map[string]bridge.Channel{"home": opened, "outpost": remote} {
				if _, err := channel.Read(make([]byte, 1)); err != io.EOF {
					t.Fatalf("%s channel read after the transport ended: %v", side, err)
				}
			}
			if err := <-pending; err == nil {
				t.Fatal("call in flight survived the transport")
			}
			if _, _, err := client.Open(context.Background(), "stream", nil); err == nil {
				t.Fatal("opened a channel on an ended bridge")
			}
		})
	})
}

type heldChannelOpens struct {
	reached chan struct{}
	release chan struct{}
}

func (h *heldChannelOpens) Armed() []string { return []string{pausepoint.BridgeChannelOpening} }
func (h *heldChannelOpens) Hold(name string, _ error) {
	if name == pausepoint.BridgeChannelOpening {
		close(h.reached)
		<-h.release
	}
}

func TestBridgeCallEndsWithTheTransportWhileItsChannelOpenHasNotReturned(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			w.cfg.Handlers = answering("outpost")
			w.start()
			client, server := bridged(t, w, nil)
			opening := &heldChannelOpens{reached: make(chan struct{}), release: make(chan struct{})}
			restore, err := pausepoint.InProcess(opening)
			if err != nil {
				t.Fatal(err)
			}
			defer restore()
			defer close(opening.release)
			pending := make(chan error, 1)
			go func() { pending <- client.Call(context.Background(), "echo", echo{}, nil) }()
			<-opening.reached
			w.network.Cut(true)
			time.Sleep(bridge.LostAfter)
			synctest.Wait()
			<-client.Done()
			<-server.Done()
			if err := <-pending; err == nil {
				t.Fatal("a call whose channel open had not returned survived the transport")
			}
		})
	})
}

func TestBridgeIdleChannelKeepsHeartbeats(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			w.cfg.Handlers = bridge.Handlers{"stream": func(_ *bridge.Conn, incoming bridge.NewChannel) {
				channel, requests, err := incoming.Accept()
				if err != nil {
					t.Error(err)
					return
				}
				go bridge.DiscardRequests(requests)
				go func() { <-w.ctx.Done(); _ = channel.Close() }()
			}}
			w.start()
			client, server := bridged(t, w, nil)
			channel, requests, err := client.Open(w.ctx, "stream", nil)
			if err != nil {
				t.Fatal(err)
			}
			go bridge.DiscardRequests(requests)
			defer channel.Close()
			time.Sleep(time.Minute)
			synctest.Wait()
			for side, c := range map[string]*bridge.Conn{"home": client, "outpost": server} {
				select {
				case got := <-c.States():
					t.Fatalf("%s state changed to %q with an idle channel open", side, got)
				default:
				}
			}
		})
	})
}

func TestBridgeCallCancellationEndsItsHandler(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			entered, ended := make(chan struct{}), make(chan struct{})
			w.cfg.Handlers = bridge.Handlers{"wait": func(_ *bridge.Conn, incoming bridge.NewChannel) {
				go bridge.Answer(incoming, func(ctx context.Context, _ []byte) (any, error) {
					close(entered)
					<-ctx.Done()
					close(ended)
					return nil, ctx.Err()
				})
			}}
			w.start()
			client, _ := bridged(t, w, nil)
			ctx, cancel := context.WithCancel(w.ctx)
			result := make(chan error, 1)
			go func() { result <- client.Call(ctx, "wait", struct{}{}, nil) }()
			<-entered
			cancel()
			if err := <-result; !errors.Is(err, context.Canceled) {
				t.Fatalf("canceled call: %v", err)
			}
			<-ended
		})
	})
}

func TestABridgeThatEndsBeforeItsHandlersAreRecordedRunsNoHandler(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			w.start()
			ran := make(chan struct{}, 1)
			never := make(chan struct{})
			client, _, err := w.dialConfig(bridge.DialConfig{Self: home, HandlersAfter: never, Handlers: bridge.Handlers{"echo": func(_ *bridge.Conn, incoming bridge.NewChannel) {
				ran <- struct{}{}
				_ = incoming.Reject(bridge.Prohibited, "ran")
			}}})
			if err != nil {
				t.Fatal(err)
			}
			server := <-w.server
			called := make(chan error, 1)
			go func() { called <- server.Call(w.ctx, "echo", echo{N: 1}, nil) }()
			synctest.Wait()
			_ = client.Close()
			if err := <-called; err == nil {
				t.Fatal("a call before the handlers were recorded succeeded")
			}
			select {
			case <-ran:
				t.Fatal("a handler ran on a bridge that ended before its handlers were recorded")
			default:
			}
		})
	})
}

func TestCallsInFlightWhenTheBridgeClosesEndWithoutAPanic(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		for range 50 {
			func() {
				w := pair(t, transport)
				w.cfg.Handlers = answering("outpost")
				w.start()
				client, _, err := w.dialWith(nil)
				if err != nil {
					t.Fatal(err)
				}
				<-w.server
				var callers sync.WaitGroup
				for range 8 {
					callers.Go(func() {
						for range 50 {
							var reply echo
							if client.Call(w.ctx, "echo", echo{N: 1}, &reply) != nil {
								return
							}
						}
					})
				}
				_ = client.Close()
				callers.Wait()
				<-client.Done()
			}()
		}
	})
}
