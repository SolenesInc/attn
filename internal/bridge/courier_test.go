package bridge_test

import (
	"bytes"
	"context"
	"encoding/json"
	"sync"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bridge/memnet"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/ptybackend"
)

type heldCourier struct {
	screen  courier.Screen
	acks    chan int
	left    chan struct{}
	closed  chan struct{}
	request bridge.CourierRequest
}

func newHeldCourier(request bridge.CourierRequest, screen courier.Screen) *heldCourier {
	return &heldCourier{screen: screen, request: request, acks: make(chan int, 512), left: make(chan struct{}), closed: make(chan struct{})}
}
func (h *heldCourier) Ack(applied int) { h.acks <- applied }
func (h *heldCourier) Leave()          { close(h.left) }
func (h *heldCourier) Close()          { close(h.closed) }

type homeScreen struct {
	messages chan courier.Message
	ended    chan string
	before   func()
}

func newHomeScreen() *homeScreen {
	return &homeScreen{messages: make(chan courier.Message, 512), ended: make(chan string, 1)}
}
func (s *homeScreen) screen() courier.Screen {
	return courier.Screen{Send: func(m courier.Message) {
		if s.before != nil {
			s.before()
		}
		s.messages <- m
	}, End: func(reason string) { s.ended <- reason }, Lost: func(reason string) { s.ended <- reason }}
}

func courierOwner(w *pairWorld, held chan<- *heldCourier) bridge.Handlers {
	return bridge.Handlers{bridge.CourierChannel: func(c *bridge.Conn, incoming bridge.NewChannel) {
		go c.ServeCourier(w.ctx, incoming, func(request bridge.CourierRequest, screen courier.Screen) (bridge.CourierHold, error) {
			hold := newHeldCourier(request, screen)
			held <- hold
			return hold, nil
		})
	}}
}

func TestACourierChannelCarriesLoadsAsTheyAreAndEachWayOut(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			held := make(chan *heldCourier, 3)
			w.cfg.Handlers = courierOwner(w, held)
			w.start()
			client, _ := bridged(t, w, nil)
			open := func(id string) (*bridge.CourierStream, *heldCourier, *homeScreen) {
				screen := newHomeScreen()
				stream, err := client.Courier(w.ctx, bridge.CourierRequest{Session: "chat", Courier: id, Resume: new(int)}, screen.screen())
				if err != nil {
					t.Fatal(err)
				}
				return stream, <-held, screen
			}

			stream, owner, screen := open("ended")
			if owner.request.Courier != "ended" || owner.request.Session != "chat" || owner.request.Resume == nil {
				t.Fatalf("the owner got the request %+v", owner.request)
			}
			closedFirst := make(chan struct{})
			var holdFirst sync.Once
			screen.before = func() {
				holdFirst.Do(func() {
					<-owner.left
					synctest.Wait()
					close(closedFirst)
				})
			}
			loads := []json.RawMessage{json.RawMessage(`[ {"a": "x<y&z"} ]`), json.RawMessage("\x78\x9c\x00deflated")}
			owner.screen.Send(courier.Message{N: 1, Fresh: true, Deflated: loads[0]})
			owner.screen.Send(courier.Message{N: 2, Deflated: loads[1]})
			owner.screen.End("the chat closed")
			<-closedFirst
			synctest.Wait()
			if len(screen.messages) != len(loads) {
				t.Fatalf("%d of the owner's %d messages reached the home", len(screen.messages), len(loads))
			}
			for i, want := range loads {
				got := <-screen.messages
				if got.N != i+1 || got.Fresh != (i == 0) || !bytes.Equal(got.Deflated, want) {
					t.Fatalf("message %d reached the home as n %d fresh %v load %q, want n %d fresh %v load %q", i+1, got.N, got.Fresh, got.Deflated, i+1, i == 0, want)
				}
			}
			select {
			case reason := <-screen.ended:
				if reason != "the chat closed" {
					t.Fatalf("the owner's end reached the home as %q", reason)
				}
			default:
				t.Fatal("the owner's end did not reach the home")
			}
			stream.Ack(2)

			stream, owner, _ = open("closed")
			stream.Ack(7)
			if applied := <-owner.acks; applied != 7 {
				t.Fatalf("the owner got acknowledgement %d, want 7", applied)
			}
			stream.Close()
			synctest.Wait()
			select {
			case <-owner.left:
				t.Fatal("a closed courier was left for its grace time instead")
			case <-owner.closed:
			default:
				t.Fatal("courier_close did not reach the owner")
			}

			stream, owner, screen = open("left")
			stream.Leave()
			synctest.Wait()
			select {
			case <-owner.closed:
				t.Fatal("a courier the home left was closed on the owner")
			case reason := <-screen.ended:
				t.Fatalf("the home's own leave ended its screen with %q", reason)
			case <-owner.left:
			default:
				t.Fatal("the home's leave did not reach the owner")
			}
		})
	})
}

func TestACourierPassesTheBridgesCreditBesideATerminalAndGoesAheadOfBulk(t *testing.T) {
	eachTransport(t, func(t *testing.T, transport string) {
		synctest.Test(t, func(t *testing.T) {
			w := pair(t, transport)
			w.network = memnet.Listen(memnet.Rate(2_800_000))
			held := make(chan *heldCourier, 1)
			echo := newTerminalOutput()
			accepted := make(chan *bridge.BulkStream, 1)
			w.cfg.Handlers = courierOwner(w, held)
			w.cfg.Handlers["bulk"] = func(c *bridge.Conn, incoming bridge.NewChannel) {
				go func() {
					channel, requests, err := incoming.Accept()
					if err == nil {
						accepted <- c.Bulk(w.ctx, channel, requests)
					}
				}()
			}
			w.cfg.Handlers[bridge.AttachChannel] = func(c *bridge.Conn, incoming bridge.NewChannel) {
				go c.ServeAttach(w.ctx, incoming, func(bridge.AttachRequest) (ptybackend.AttachInfo, ptybackend.Stream, error) {
					return ptybackend.AttachInfo{}, echo, nil
				})
			}
			w.cfg.Handlers["input"] = func(_ *bridge.Conn, incoming bridge.NewChannel) {
				go bridge.Answer(incoming, func(context.Context, []byte) (any, error) {
					echo.write(ptybackend.OutputEvent{Kind: ptybackend.OutputEventKindOutput, Data: []byte("echo")})
					return nil, nil
				})
			}
			w.start()
			client, _ := bridged(t, w, nil)
			_, terminal, err := client.Attach(w.ctx, bridge.AttachRequest{Terminal: "echo"})
			if err != nil {
				t.Fatal(err)
			}
			defer terminal.Close()
			screen := newHomeScreen()
			stream, err := client.Courier(w.ctx, bridge.CourierRequest{Courier: "flood"}, screen.screen())
			if err != nil {
				t.Fatal(err)
			}
			defer stream.Close()
			owner := <-held
			load := json.RawMessage(bytes.Repeat([]byte("x"), 8<<10))
			ahead := courier.SendAhead / len(load)
			sent, applied := 0, 0
			var sending sync.WaitGroup
			send := func(count int) {
				sending.Go(func() {
					for range count {
						for sent-applied >= ahead {
							applied = <-owner.acks
						}
						sent++
						owner.screen.Send(courier.Message{N: sent, Deflated: load})
					}
				})
			}
			received := 0
			receive := func(ctx context.Context, count int) bool {
				for range count {
					select {
					case m := <-screen.messages:
						if m.N != received+1 {
							t.Fatalf("the courier sent message %d after %d", m.N, received)
						}
						received = m.N
						stream.Ack(m.N)
					case <-ctx.Done():
						return false
					}
				}
				return true
			}

			ctx, cancel := context.WithTimeout(w.ctx, bridge.StallAfter)
			defer cancel()
			echoed := make(chan time.Duration, 1)
			past := 2 * bridge.BridgeOutputCredit / len(load)
			send(past)
			go func() {
				began := time.Now()
				if err := client.Call(ctx, "input", struct{}{}, nil); err == nil {
					if event := <-terminal.Events(); string(event.Data) == "echo" {
						echoed <- time.Since(began)
					}
				}
			}()
			began := time.Now()
			if !receive(ctx, past) {
				t.Fatalf("the courier stopped at %d KB of %d KB before the heartbeat stall guard; the bridge's credit did not come back", received*len(load)>>10, past*len(load)>>10)
			}
			select {
			case took := <-echoed:
				t.Logf("the courier sent %d KB, twice the bridge's credit, in %v; a terminal beside it echoed in %v", past*len(load)>>10, time.Since(began), took)
			case <-ctx.Done():
				t.Fatal("a terminal beside the courier got no echo before the heartbeat stall guard")
			}
			sending.Wait()

			channel, requests, err := client.Open(w.ctx, "bulk", nil)
			if err != nil {
				t.Fatal(err)
			}
			home, outpost := client.Bulk(w.ctx, channel, requests), <-accepted
			defer home.Close()
			defer outpost.Close()
			var bulkBytes atomic.Int64
			go func() { _, _ = outpost.Write(bytes.Repeat([]byte("bulk-bytes"), 2<<20)) }()
			go func() {
				buf := make([]byte, 32<<10)
				for {
					n, err := home.Read(buf)
					bulkBytes.Add(int64(n))
					if err != nil {
						return
					}
				}
			}()
			time.Sleep(time.Second)
			ctx, cancel = context.WithTimeout(w.ctx, bridge.StallAfter)
			defer cancel()
			const besideBulk = 32
			bulkBefore, besideFrom := bulkBytes.Load(), time.Now()
			send(besideBulk)
			if !receive(ctx, besideBulk) {
				t.Fatalf("beside a bulk flow the courier got %d of %d messages before the heartbeat stall guard", received-past, besideBulk)
			}
			sending.Wait()
			courierBytes, bulkDuring, took := int64(besideBulk*len(load)), bulkBytes.Load()-bulkBefore, time.Since(besideFrom)
			if bulkDuring > courierBytes {
				t.Fatalf("while the courier sent %d KB in %v the bulk flow beside it sent %d KB; a courier goes ahead of bulk, which gets only what the courier leaves", courierBytes>>10, took, bulkDuring>>10)
			}
			t.Logf("beside a bulk flow that had sent %d KB, the courier sent %d KB in %v while bulk sent %d KB", bulkBefore>>10, courierBytes>>10, took, bulkDuring>>10)
		})
	})
}
