package bridge

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"sync"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	HeartbeatInterval    = 500 * time.Millisecond
	StallAfter           = 3 * time.Second
	LostAfter            = 60 * time.Second
	AnswerWithin         = 10 * time.Second
	RefusedRetryInterval = 10 * time.Second
	ReconnectInterval    = 2 * time.Second
)

const (
	HeartbeatTimer stepclock.Name = "bridge-heartbeat"
	StallTimer     stepclock.Name = "bridge-stall"
	LostTimer      stepclock.Name = "bridge-lost"
	AnswerTimer    stepclock.Name = "bridge-answer"
	RetryTimer     stepclock.Name = "bridge-retry"
)

// AnswerDeadline ends every read and write on a connection whose peer has not answered within AnswerWithin.
type AnswerDeadline struct {
	conn  net.Conn
	timer stepclock.Timer
}

func StartAnswerDeadline(conn net.Conn) AnswerDeadline {
	return AnswerDeadline{conn: conn, timer: stepclock.AfterFunc(AnswerTimer, AnswerWithin, func() { _ = conn.SetDeadline(time.Unix(1, 0)) })}
}

func (d AnswerDeadline) Restart() { d.timer.Reset(AnswerWithin) }

func (d AnswerDeadline) Stop() { d.timer.Stop() }

func (d AnswerDeadline) Met() error {
	if !d.timer.Stop() {
		return os.ErrDeadlineExceeded
	}
	return d.conn.SetDeadline(time.Time{})
}

var errNoFrames = fmt.Errorf("no frame for %s", LostAfter)

type heartbeat struct {
	Beat uint64 `json:"beat,omitempty"`
	Echo bool   `json:"echo,omitempty"`
}

type State string

const (
	StateConnecting State = "connecting"
	StateConnected  State = "connected"
	StateStalled    State = "stalled"
	StateLost       State = "lost"
	StateRefused    State = "refused"
)

type Conn struct {
	ctx          context.Context
	outputOnce   sync.Once
	output       *outputCredit
	inputOnce    sync.Once
	input        *inputSender
	heartbeatGap atomic.Int64
	peer         Identity
	transport    transport
	states       chan State
	done         chan struct{}
	cancel       context.CancelFunc
	err          error
}

func (c *Conn) MaxHeartbeatGap() time.Duration { return time.Duration(c.heartbeatGap.Load()) }

func (c *Conn) Context() context.Context { return c.ctx }
func (c *Conn) Peer() Identity           { return c.peer }
func (c *Conn) States() <-chan State     { return c.states }
func (c *Conn) Done() <-chan struct{}    { return c.done }
func (c *Conn) Err() error               { <-c.done; return c.err }
func (c *Conn) Close() error             { c.cancel(); <-c.done; return nil }

func newConn(ctx context.Context, transport transport, handlers Handlers, handlersAfter <-chan struct{}, channel Channel, decoder *json.Decoder, peer Identity) *Conn {
	c := newConnPending(ctx, transport, peer)
	c.start(handlers, handlersAfter, channel, decoder)
	return c
}

func newConnPending(ctx context.Context, transport transport, peer Identity) *Conn {
	ctx, cancel := context.WithCancel(ctx)
	return &Conn{ctx: ctx, peer: peer, transport: transport, states: make(chan State, 1), done: make(chan struct{}), cancel: cancel}
}

func (c *Conn) start(handlers Handlers, handlersAfter <-chan struct{}, channel Channel, decoder *json.Decoder) {
	go func() {
		defer close(c.done)
		c.run(c.ctx, c.transport, handlers, handlersAfter, channel, decoder)
	}()
}

func (c *Conn) abort(err error) {
	c.err = err
	c.cancel()
	close(c.states)
	close(c.done)
}

func (c *Conn) publish(state State) {
	select {
	case <-c.states:
	default:
	}
	c.states <- state
}

func (c *Conn) run(ctx context.Context, transport transport, handlers Handlers, handlersAfter <-chan struct{}, channel Channel, decoder *json.Decoder) {
	defer close(c.states)
	defer c.cancel()
	life := make(chan struct{})
	failed := make(chan error, 1)
	var workers sync.WaitGroup
	workers.Go(func() { c.dispatch(transport.Incoming(), handlers, handlersAfter) })
	echoes := make(chan struct{}, 1)
	workers.Go(func() {
		for {
			var frame heartbeat
			if err := decoder.Decode(&frame); err != nil {
				select {
				case failed <- err:
				default:
				}
				return
			}
			if frame.Beat != 0 {
				select {
				case echoes <- struct{}{}:
				default:
				}
			}
			select {
			case life <- struct{}{}:
			case <-ctx.Done():
				return
			}
		}
	})
	workers.Go(func() {
		clock := stepclock.Process()
		beat := clock.NewTimer(HeartbeatTimer, HeartbeatInterval)
		defer beat.Stop()
		encoder := json.NewEncoder(channel)
		var seq uint64
		var answeredAt time.Time
		for {
			var frame heartbeat
			select {
			case <-ctx.Done():
				return
			case <-beat.C():
				beat.Reset(HeartbeatInterval)
				if clock.Now().Sub(answeredAt) <= HeartbeatInterval {
					continue
				}
				seq++
				frame.Beat = seq
			case <-echoes:
				frame.Echo = true
				answeredAt = clock.Now()
			}
			if err := encoder.Encode(frame); err != nil {
				select {
				case failed <- err:
				default:
				}
				return
			}
		}
	})
	stall := stepclock.NewTimer(StallTimer, StallAfter)
	lost := stepclock.NewTimer(LostTimer, LostAfter)
	defer stall.Stop()
	defer lost.Stop()
	c.publish(StateConnected)
	stalled := false
	lastHeartbeat := time.Now()
running:
	for {
		select {
		case <-ctx.Done():
			c.err = ctx.Err()
			break running
		case err := <-failed:
			c.err = fmt.Errorf("bridge to %s lost: %w", c.peer.DaemonID, err)
			break running
		case <-life:
			gap := time.Since(lastHeartbeat)
			lastHeartbeat = time.Now()
			if gap > time.Duration(c.heartbeatGap.Load()) {
				c.heartbeatGap.Store(int64(gap))
			}
			stall.Reset(StallAfter)
			lost.Reset(LostAfter)
			if stalled {
				stalled = false
				c.publish(StateConnected)
			}
		case <-stall.C():
			stalled = true
			c.publish(StateStalled)
		case <-lost.C():
			c.err = fmt.Errorf("bridge to %s lost: %w", c.peer.DaemonID, errNoFrames)
			break running
		}
	}
	pausepoint.At(pausepoint.BridgeConnectionClosed)
	c.cancel()
	_ = transport.Close()
	workers.Wait()
	transport.Wait()
	c.publish(StateLost)
}
