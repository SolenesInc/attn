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

type courierFrame struct {
	N     int             `json:"n,omitempty"`
	Fresh bool            `json:"fresh,omitempty"`
	Load  json.RawMessage `json:"load,omitempty"`
	Ended *string         `json:"ended,omitempty"`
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
				screen.End(fmt.Sprintf("the bridge to %s closed", peer))
			}
			return
		}
		if frame.Ended != nil {
			screen.End(*frame.Ended)
			return
		}
		screen.Send(courier.Message{N: frame.N, Fresh: frame.Fresh, Load: frame.Load})
		if !s.send(courierReturn{Credit: size}) {
			return
		}
	}
}

func (s *CourierStream) send(r courierReturn) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.enc.Encode(r) == nil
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
		raw, err := encodeCourierFrame(frame)
		if err != nil {
			return err
		}
		if err := credit.reserve(ctx, flow, len(raw)); err != nil {
			return nil
		}
		if err := credit.write(ctx, flow, raw, channel); err != nil {
			return nil
		}
		if frame.Ended != nil {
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
		Send: func(m courier.Message) { o.push(courierFrame{N: m.N, Fresh: m.Fresh, Load: m.Load}) },
		End:  func(reason string) { o.push(courierFrame{Ended: &reason}) },
	}
}

func (o *courierOutbox) push(frame courierFrame) {
	o.mu.Lock()
	if !o.ended {
		o.frames = append(o.frames, frame)
		o.ended = frame.Ended != nil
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

func encodeCourierFrame(frame courierFrame) ([]byte, error) {
	data, err := json.Marshal(frame)
	if err != nil {
		return nil, err
	}
	raw := make([]byte, 4+len(data))
	binary.BigEndian.PutUint32(raw, uint32(len(data)))
	copy(raw[4:], data)
	return raw, nil
}

func readCourierFrame(reader io.Reader) (courierFrame, int, error) {
	var header [4]byte
	if _, err := io.ReadFull(reader, header[:]); err != nil {
		return courierFrame{}, 0, err
	}
	data := make([]byte, binary.BigEndian.Uint32(header[:]))
	if _, err := io.ReadFull(reader, data); err != nil {
		return courierFrame{}, 0, err
	}
	var frame courierFrame
	err := json.Unmarshal(data, &frame)
	return frame, len(header) + len(data), err
}
