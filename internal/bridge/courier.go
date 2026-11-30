package bridge

import (
	"bufio"
	"context"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"sync"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/protocol"
	"golang.org/x/crypto/ssh"
)

const CourierChannel = "courier"

type CourierRequest struct {
	Session protocol.SessionID
	Courier string
	Resume  *int
}

// CourierHold is the owner's hold on a courier that a bridge channel carries.
type CourierHold interface {
	Ack(applied int)
	Leave()
	Close()
}

type courierFrameKind byte

const (
	courierMessage courierFrameKind = iota
	courierFreshMessage
	courierEnded
)

type courierFrame struct {
	kind courierFrameKind
	n    int
	body []byte
}

func messageFrame(m courier.Message) courierFrame {
	kind := courierMessage
	if m.Fresh {
		kind = courierFreshMessage
	}
	return courierFrame{kind: kind, n: m.N, body: m.Deflated}
}

type courierReturn struct {
	Credit  int  `json:"credit,omitempty"`
	Applied *int `json:"applied,omitempty"`
	Close   bool `json:"close,omitempty"`
}

// CourierStream is the home's end of a courier that runs on the bridge's peer. It passes the screen's
// acknowledgements to the owner and keeps nothing of what it carries.
type CourierStream struct {
	channel ssh.Channel
	mu      sync.Mutex
	enc     *json.Encoder
	left    bool
}

// Courier opens the courier the peer runs for request, and gives screen its messages in order.
func (c *Conn) Courier(ctx context.Context, request CourierRequest, screen courier.Screen) (*CourierStream, error) {
	payload, err := json.Marshal(request)
	if err != nil {
		return nil, err
	}
	channel, requests, err := c.Open(ctx, CourierChannel, payload)
	if err != nil {
		return nil, err
	}
	go ssh.DiscardRequests(requests)
	s := &CourierStream{channel: channel, enc: json.NewEncoder(channel)}
	go s.deliver(bufio.NewReader(channel), screen, c.peer.Name)
	return s, nil
}

func (s *CourierStream) deliver(reader *bufio.Reader, screen courier.Screen, peer string) {
	defer s.channel.Close()
	for {
		frame, size, err := readCourierFrame(reader)
		if err != nil {
			s.mu.Lock()
			left := s.left
			s.mu.Unlock()
			if !left {
				screen.Lost(fmt.Sprintf("the bridge to %s closed", peer))
			}
			return
		}
		if frame.kind == courierEnded {
			screen.End(string(frame.body))
			return
		}
		screen.Send(courier.Message{N: frame.n, Fresh: frame.kind == courierFreshMessage, Deflated: frame.body})
		s.send(courierReturn{Credit: size})
	}
}

func (s *CourierStream) send(r courierReturn) {
	s.mu.Lock()
	defer s.mu.Unlock()
	_ = s.enc.Encode(r)
}

func (s *CourierStream) Ack(applied int) { s.send(courierReturn{Applied: &applied}) }

// Leave lets the owner keep the courier for its grace time, as when the screen's link goes away.
func (s *CourierStream) Leave() {
	s.mu.Lock()
	s.left = true
	s.mu.Unlock()
	_ = s.channel.Close()
}

// Close ends the courier on the owner now.
func (s *CourierStream) Close() {
	s.send(courierReturn{Close: true})
	s.Leave()
}

// ServeCourier runs the owner's end of a courier channel. carry starts or resumes the courier with a screen that
// writes to the channel; the channel's credit is the bridge's, shared fairly with terminals and ahead of bulk flows.
func (c *Conn) ServeCourier(parent context.Context, incoming ssh.NewChannel, carry func(CourierRequest, courier.Screen) (CourierHold, error)) error {
	var request CourierRequest
	if err := json.Unmarshal(incoming.ExtraData(), &request); err != nil {
		_ = incoming.Reject(ssh.Prohibited, err.Error())
		return err
	}
	out := newCourierOutbox()
	hold, err := carry(request, out.screen())
	if err != nil {
		_ = incoming.Reject(ssh.Prohibited, err.Error())
		return err
	}
	channel, requests, err := incoming.Accept()
	if err != nil {
		hold.Leave()
		return err
	}
	defer channel.Close()
	go ssh.DiscardRequests(requests)
	ctx, cancel := context.WithCancel(parent)
	defer cancel()
	stop := context.AfterFunc(ctx, func() { _ = channel.Close() })
	defer stop()
	credit := c.sender()
	flow := &outputFlow{}
	defer credit.closeFlow(flow)
	returnsEnded := make(chan struct{})
	go func() {
		defer close(returnsEnded)
		defer cancel()
		closed := false
		defer func() {
			if !closed {
				hold.Leave()
			}
		}()
		dec := json.NewDecoder(channel)
		for {
			var r courierReturn
			if err := dec.Decode(&r); err != nil {
				return
			}
			switch {
			case r.Close:
				closed = true
				hold.Close()
				return
			case r.Applied != nil:
				hold.Ack(*r.Applied)
			case r.Credit > 0:
				credit.returned(flow, r.Credit)
			}
		}
	}()
	defer func() { cancel(); _ = channel.Close(); <-returnsEnded }()
	for {
		frame, ok := out.next(ctx)
		if !ok {
			return nil
		}
		raw := encodeCourierFrame(frame)
		if err := credit.reserve(ctx, flow, len(raw)); err != nil {
			return nil
		}
		if err := credit.write(ctx, flow, raw, channel); err != nil {
			return nil
		}
		if frame.kind == courierEnded {
			return nil
		}
	}
}

// courierOutbox queues what a courier sends until the channel's credit lets it through. A courier sends ahead only
// within courier.SendAhead of its screen's acknowledgements, so the queue holds at most that and one load past it.
type courierOutbox struct {
	mu     sync.Mutex
	frames []courierFrame
	ended  bool
	wake   chan struct{}
}

func newCourierOutbox() *courierOutbox { return &courierOutbox{wake: make(chan struct{}, 1)} }

func (o *courierOutbox) screen() courier.Screen {
	return courier.Screen{
		Send: func(m courier.Message) { o.push(messageFrame(m)) },
		End:  func(reason string) { o.push(courierFrame{kind: courierEnded, body: []byte(reason)}) },
	}
}

func (o *courierOutbox) push(frame courierFrame) {
	o.mu.Lock()
	if !o.ended {
		o.frames = append(o.frames, frame)
		o.ended = frame.kind == courierEnded
	}
	o.mu.Unlock()
	select {
	case o.wake <- struct{}{}:
	default:
	}
}

func (o *courierOutbox) next(ctx context.Context) (courierFrame, bool) {
	for {
		o.mu.Lock()
		if len(o.frames) > 0 {
			frame := o.frames[0]
			o.frames = o.frames[1:]
			o.mu.Unlock()
			return frame, true
		}
		o.mu.Unlock()
		select {
		case <-o.wake:
		case <-ctx.Done():
			return courierFrame{}, false
		}
	}
}

const courierFrameHeader = 4 + 1 + 8

func encodeCourierFrame(frame courierFrame) []byte {
	raw := make([]byte, courierFrameHeader+len(frame.body))
	binary.BigEndian.PutUint32(raw, uint32(len(raw)-4))
	raw[4] = byte(frame.kind)
	binary.BigEndian.PutUint64(raw[5:], uint64(frame.n))
	copy(raw[courierFrameHeader:], frame.body)
	return raw
}

func readCourierFrame(reader io.Reader) (courierFrame, int, error) {
	var header [courierFrameHeader]byte
	if _, err := io.ReadFull(reader, header[:]); err != nil {
		return courierFrame{}, 0, err
	}
	size := int(binary.BigEndian.Uint32(header[:4])) + 4
	if size < courierFrameHeader {
		return courierFrame{}, 0, fmt.Errorf("courier frame of %d bytes is shorter than its header", size)
	}
	body := make([]byte, size-courierFrameHeader)
	if _, err := io.ReadFull(reader, body); err != nil {
		return courierFrame{}, 0, err
	}
	return courierFrame{kind: courierFrameKind(header[4]), n: int(binary.BigEndian.Uint64(header[5:])), body: body}, size, nil
}
