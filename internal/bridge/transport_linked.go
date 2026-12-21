package bridge

/*
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
typedef struct { uint8_t *ptr; size_t len; } attn_linked_buf;
typedef struct { size_t len; bool panicked; } attn_linked_filled;
attn_linked_buf attn_bridge_new(const uint8_t *in, size_t len);
attn_linked_buf attn_bridge_free(const uint8_t *in, size_t len);
attn_linked_filled attn_bridge_step(uintptr_t handle, const uint8_t *in, size_t len, uint8_t *out, size_t cap);
*/
import "C"

import (
	"bytes"
	"crypto/x509"
	"errors"
	"fmt"
	"io"
	"net"
	"sync"
	"time"
	"unsafe"

	"github.com/victorarias/attn/internal/linked"
	"golang.org/x/crypto/ssh"
)

const (
	linkedDialing   = 0
	linkedAnswering = 1

	linkedMade = 0

	stepReceived   = 0
	stepAdmit      = 1
	stepOpen       = 2
	stepAccept     = 3
	stepReject     = 4
	stepWrite      = 5
	stepCloseWrite = 6
	stepClose      = 7
	stepRequest    = 8
	stepReply      = 9
	stepConsumed   = 10

	eventEnd        = 0
	eventPeerKey    = 1
	eventOpened     = 2
	eventAccepted   = 3
	eventRejected   = 4
	eventData       = 5
	eventWriteRoom  = 6
	eventEndOfInput = 7
	eventClosed     = 8
	eventRequest    = 9
	eventReply      = 10
	eventFailed     = 11
	eventWire       = 12
	eventNeed       = 13

	stepWantsWire = 1
	moreEvents    = 1
	wirePending   = 2
)

const (
	// A 1 GiB Conn.Bulk run over loopback filled 114 of its 215,976 socket reads.
	linkedReadSize = 64 << 10
	// The largest step answer in that run was 57,437 bytes; a larger event grows it through eventNeed.
	linkedOutput = 64 << 10
	// A close in the middle of a Conn.Bulk run drained in at most 1.0 ms locally and 3.7 ms on attn-linux (200 closes
	// each over loopback), and 8.5 ms through a socket that writes 2 MB/s (30 closes).
	linkedClosingDrain = 10 * time.Second
)

const sshBannerPrefix = "SSH-"

var (
	errLinkedClosed  = errors.New("bridge transport closed")
	errPeerSpeaksSSH = errors.New("peer speaks SSH bridge transport")
)

type transportEnded struct{ cause error }

func (e *transportEnded) Error() string   { return "bridge transport ended: " + e.cause.Error() }
func (e *transportEnded) Unwrap() []error { return []error{io.EOF, e.cause} }

type linkedCommand interface {
	encode(t *linkedTransport, in []byte) []byte
}

type linkedTransport struct {
	raw        net.Conn
	handle     uintptr
	commands   chan linkedCommand
	fromSocket chan []byte
	socketFree chan []byte
	readErr    error
	toSocket   chan []byte
	written    chan error
	closing    chan struct{}
	writerDone chan struct{}
	closeOnce  sync.Once
	done       chan struct{}
	err        error
	peerKey    chan []byte
	incoming   *mailbox[NewChannel]
	pumps      sync.WaitGroup
	stopPumps  chan struct{}
	stopOnce   sync.Once

	window      int
	side        uint64
	channels    map[uint64]*linkedChannel
	opens       uint64
	input       []byte
	output      []byte
	wire        []byte
	writing     bool
	wirePending bool
	draining    bool
	rest        []byte
}

func newLinkedTransport(raw net.Conn, side uint64, setup []byte) (*linkedTransport, error) {
	answer, err := linked.Call(unsafe.Pointer(C.attn_bridge_new), append([]byte{byte(side)}, setup...))
	if err != nil {
		return nil, err
	}
	r := linked.NewReader(answer)
	if r.Uint8() != linkedMade {
		return nil, fmt.Errorf("bridge TLS setup: %s", r.String())
	}
	t := &linkedTransport{
		raw:        raw,
		handle:     uintptr(r.Uint64()),
		window:     r.Uint32(),
		commands:   make(chan linkedCommand),
		stopPumps:  make(chan struct{}),
		fromSocket: make(chan []byte),
		socketFree: make(chan []byte, 2),
		toSocket:   make(chan []byte, 1),
		written:    make(chan error, 1),
		closing:    make(chan struct{}),
		done:       make(chan struct{}),
		writerDone: make(chan struct{}),
		peerKey:    make(chan []byte, 1),
		side:       side,
		channels:   map[uint64]*linkedChannel{},
		input:      []byte{0},
		output:     make([]byte, linkedOutput),
	}
	t.incoming = newMailbox[NewChannel]()
	t.startPump(t.incoming)
	t.socketFree <- make([]byte, linkedReadSize)
	t.socketFree <- make([]byte, linkedReadSize)
	go t.readSocket()
	go t.writeSocket()
	go func() { t.teardown(t.run()) }()
	return t, nil
}

func dialLinked(raw net.Conn, pinned string, checkHostKey func(hostKey string) error) (*linkedTransport, error) {
	order := linked.AppendUint32(nil, 2)
	for _, algorithm := range hostKeyAlgorithms(pinned) {
		order = append(order, linkedKeyKind(algorithm))
	}
	t, err := newLinkedTransport(raw, linkedDialing, order)
	if err != nil {
		return nil, err
	}
	var spki []byte
	select {
	case spki = <-t.peerKey:
	case <-t.done:
		t.Wait()
		return nil, t.err
	}
	hostKey, err := authorizedKeyFromSPKI(spki)
	if err == nil {
		err = checkHostKey(hostKey)
	}
	if err == nil {
		err = t.send(admitCommand{})
	}
	if err != nil {
		_ = t.Close()
		t.Wait()
		return nil, err
	}
	return t, nil
}

func serveLinked(raw net.Conn, keys bridgeHostKeys) (*linkedTransport, error) {
	setup := linked.AppendUint32(nil, len(keys.pkcs8))
	for _, key := range keys.pkcs8 {
		setup = linked.AppendBytes(setup, key)
	}
	return newLinkedTransport(raw, linkedAnswering, setup)
}

func linkedKeyKind(algorithm string) byte {
	if algorithm == ssh.KeyAlgoED25519 {
		return 1
	}
	return 0
}

func authorizedKeyFromSPKI(spki []byte) (string, error) {
	public, err := x509.ParsePKIXPublicKey(spki)
	if err != nil {
		return "", fmt.Errorf("bridge host key: %w", err)
	}
	key, err := ssh.NewPublicKey(public)
	if err != nil {
		return "", fmt.Errorf("bridge host key: %w", err)
	}
	return authorizedKey(key), nil
}

func (t *linkedTransport) send(command linkedCommand) error {
	select {
	case t.commands <- command:
		return nil
	case <-t.done:
		return t.err
	}
}

func (t *linkedTransport) OpenChannel(kind string, payload []byte) (Channel, <-chan *Request, error) {
	channel := t.newChannel(kind, payload)
	if err := t.send(openCommand{channel}); err != nil {
		return nil, nil, err
	}
	select {
	case err := <-channel.opened:
		if err != nil {
			return nil, nil, err
		}
		return channel, channel.requests.out, nil
	case <-t.done:
		return nil, nil, t.err
	}
}

func (t *linkedTransport) openEarly(kind string, payload []byte) (Channel, <-chan *Request, error) {
	channel := t.newChannel(kind, payload)
	if err := t.send(openCommand{channel}); err != nil {
		return nil, nil, err
	}
	return channel, channel.requests.out, nil
}

func (t *linkedTransport) Incoming() <-chan NewChannel { return t.incoming.out }
func (t *linkedTransport) LocalAddr() net.Addr         { return t.raw.LocalAddr() }
func (t *linkedTransport) RemoteAddr() net.Addr        { return t.raw.RemoteAddr() }

func (t *linkedTransport) Close() error {
	t.closeOnce.Do(func() { close(t.closing) })
	return nil
}

func (t *linkedTransport) Wait() {
	<-t.done
	<-t.writerDone
	t.stopOnce.Do(func() { close(t.stopPumps) })
	t.pumps.Wait()
}

func (t *linkedTransport) readSocket() {
	defer close(t.fromSocket)
	checked := t.side != linkedDialing
	for buf := range t.socketFree {
		headLen := 0
		for {
			n, err := t.raw.Read(buf[headLen:])
			if n > 0 {
				total := headLen + n
				if !checked {
					prefixLen := min(total, len(sshBannerPrefix))
					if string(buf[:prefixLen]) == sshBannerPrefix[:prefixLen] {
						if prefixLen == len(sshBannerPrefix) {
							t.readErr = &transportEnded{cause: errPeerSpeaksSSH}
							return
						}
						headLen = total
						if err != nil {
							t.readErr = err
							return
						}
						continue
					}
					checked = true
				}
				select {
				case t.fromSocket <- buf[:total]:
				case <-t.done:
					return
				}
				if err != nil {
					t.readErr = err
					return
				}
				break
			}
			if err != nil {
				t.readErr = err
				return
			}
		}
	}
}

func (t *linkedTransport) writeSocket() {
	defer close(t.writerDone)
	defer t.raw.Close()
	for wire := range t.toSocket {
		_, err := t.raw.Write(wire)
		select {
		case t.written <- err:
		case <-t.done:
		}
	}
}

func (t *linkedTransport) run() error {
	if err := t.step(); err != nil {
		return err
	}
	for {
		commands := t.commands
		if t.writing {
			commands = nil
		}
		select {
		case received, ok := <-t.fromSocket:
			if !ok {
				return t.readErr
			}
			t.input = linked.AppendBytes(append(t.input, stepReceived), received)
			t.socketFree <- received[:cap(received)]
		case command := <-commands:
			t.input = command.encode(t, t.input)
		case <-t.written:
			t.writing = false
		case <-t.closing:
			return errLinkedClosed
		}
		if t.wirePending || len(t.input) > 1 {
			if err := t.step(); err != nil {
				return err
			}
		}
	}
}

func (t *linkedTransport) step() error {
	for {
		t.input[0] = 0
		if !t.writing || t.draining {
			t.input[0] = stepWantsWire
		}
		n, err := linked.Fill(unsafe.Pointer(C.attn_bridge_step), t.handle, t.input, t.output)
		t.input = t.input[:1]
		if err != nil {
			return &transportEnded{cause: err}
		}
		again, err := t.dispatch(linked.NewReader(t.output[:n]))
		if err != nil || !again {
			return err
		}
	}
}

func (t *linkedTransport) sendWire(wire []byte) {
	if t.draining {
		t.rest = append(t.rest, wire...)
		return
	}
	t.wire = append(t.wire[:0], wire...)
	t.writing = true
	t.toSocket <- t.wire
}

func (t *linkedTransport) drain() {
	t.draining = true
	for t.wirePending {
		if err := t.step(); err != nil {
			return
		}
	}
	if len(t.rest) > 0 {
		t.toSocket <- t.rest
	}
}

func (t *linkedTransport) dispatch(r *linked.Reader) (bool, error) {
	var wire []byte
	need := 0
	for r.Len() > 0 {
		tag := r.Uint8()
		switch tag {
		case eventEnd:
			flags := r.Uint8()
			t.wirePending = flags&wirePending != 0
			if wire != nil {
				t.sendWire(wire)
			}
			if need > 0 {
				t.output = make([]byte, need)
				return true, nil
			}
			return flags&moreEvents != 0 || (t.wirePending && (!t.writing || t.draining)), nil
		case eventNeed:
			need = r.Uint32()
		case eventWire:
			wire = r.Bytes()
		case eventFailed:
			return false, &transportEnded{cause: errors.New(r.String())}
		case eventPeerKey:
			t.peerKey <- bytes.Clone(r.Bytes())
		case eventOpened:
			id, kind, header := r.Uint64(), r.String(), bytes.Clone(r.Bytes())
			channel := t.newChannel(kind, header)
			channel.id = id
			t.channels[id] = channel
			t.startPump(channel.requests)
			t.incoming.put(linkedNewChannel{channel})
		default:
			id := r.Uint64()
			channel := t.channels[id]
			if err := t.channelEvent(tag, channel, r); err != nil {
				return false, err
			}
		}
	}
	return false, fmt.Errorf("a bridge transport step answered without its end")
}

func (t *linkedTransport) channelEvent(tag byte, channel *linkedChannel, r *linked.Reader) error {
	switch tag {
	case eventAccepted:
		if channel != nil {
			channel.opened <- nil
		}
	case eventRejected:
		code, message := RejectReason(r.Uint8()), r.String()
		if channel != nil {
			delete(t.channels, channel.id)
			channel.end(&openRejected{Code: code, Message: message})
		}
	case eventData:
		data := r.Bytes()
		if channel != nil {
			channel.received(data)
		}
	case eventWriteRoom:
		n := r.Uint32()
		if channel != nil {
			channel.roomAdded(n)
		}
	case eventEndOfInput:
		if channel != nil {
			channel.inputEnded()
		}
	case eventClosed:
		if channel != nil {
			delete(t.channels, channel.id)
			channel.end(io.EOF)
		}
	case eventRequest:
		name, wantReply, payload := r.String(), r.Uint8() != 0, bytes.Clone(r.Bytes())
		if channel != nil {
			channel.requests.put(&Request{Type: name, WantReply: wantReply, Payload: payload, reply: func(ok bool) error {
				return t.send(replyCommand{channel, ok})
			}})
		}
	case eventReply:
		ok := r.Uint8() != 0
		if channel != nil && len(channel.replies) > 0 {
			channel.replies[0] <- ok
			channel.replies = channel.replies[1:]
		}
	default:
		return fmt.Errorf("a bridge transport event %d", tag)
	}
	return nil
}

func (t *linkedTransport) teardown(cause error) {
	_ = t.raw.SetWriteDeadline(time.Now().Add(linkedClosingDrain))
	t.err = io.EOF
	var ended *transportEnded
	if errors.As(cause, &ended) {
		t.err = ended
	} else {
		t.drain()
	}
	for _, channel := range t.channels {
		channel.end(t.err)
	}
	t.channels = nil
	close(t.toSocket)
	_, _ = linked.Call(unsafe.Pointer(C.attn_bridge_free), linked.AppendUint64(nil, uint64(t.handle)))
	close(t.done)
	t.incoming.end()
}

type linkedChannel struct {
	t        *linkedTransport
	id       uint64
	kind     string
	header   []byte
	opened   chan error
	requests *mailbox[*Request]
	replies  []chan bool

	mu         sync.Mutex
	changed    sync.Cond
	buf        bytes.Buffer
	unreported int
	room       int
	ended      bool
	closed     bool
	wroteEnd   bool
	gone       error
}

func (t *linkedTransport) newChannel(kind string, header []byte) *linkedChannel {
	c := &linkedChannel{t: t, kind: kind, header: header, opened: make(chan error, 1), room: t.window}
	c.changed.L = &c.mu
	c.requests = newMailbox[*Request]()
	return c
}

func (c *linkedChannel) Read(p []byte) (int, error) {
	c.mu.Lock()
	for c.buf.Len() == 0 && !c.ended && !c.closed && c.gone == nil {
		c.changed.Wait()
	}
	if c.buf.Len() > 0 {
		n, _ := c.buf.Read(p)
		c.unreported += n
		consumed := 0
		if c.unreported >= c.t.window/2 {
			consumed, c.unreported = c.unreported, 0
		}
		c.mu.Unlock()
		if consumed > 0 {
			_ = c.t.send(consumedCommand{c, consumed})
		}
		return n, nil
	}
	gone := c.gone
	c.mu.Unlock()
	if gone != nil && gone != io.EOF {
		return 0, gone
	}
	return 0, io.EOF
}

func (c *linkedChannel) writable() bool {
	return !c.closed && !c.wroteEnd && c.gone == nil
}

func (c *linkedChannel) Write(p []byte) (int, error) {
	written := 0
	for len(p) > 0 {
		c.mu.Lock()
		for c.room == 0 && c.writable() {
			c.changed.Wait()
		}
		if !c.writable() {
			c.mu.Unlock()
			return written, io.EOF
		}
		n := min(c.room, len(p))
		c.room -= n
		c.mu.Unlock()
		if err := c.t.send(writeCommand{c, bytes.Clone(p[:n])}); err != nil {
			return written, err
		}
		p = p[n:]
		written += n
	}
	return written, nil
}

func (c *linkedChannel) CloseWrite() error {
	c.mu.Lock()
	if !c.writable() {
		c.mu.Unlock()
		return nil
	}
	c.wroteEnd = true
	c.changed.Broadcast()
	c.mu.Unlock()
	return c.t.send(closeWriteCommand{c})
}

func (c *linkedChannel) Close() error {
	c.mu.Lock()
	if c.closed {
		c.mu.Unlock()
		return nil
	}
	c.closed = true
	c.changed.Broadcast()
	c.mu.Unlock()
	_ = c.t.send(closeCommand{c})
	return nil
}

func (c *linkedChannel) SendRequest(name string, wantReply bool, payload []byte) (bool, error) {
	var reply chan bool
	if wantReply {
		reply = make(chan bool, 1)
	}
	if err := c.t.send(requestCommand{c, name, payload, reply}); err != nil {
		return false, err
	}
	if !wantReply {
		return false, nil
	}
	select {
	case ok, answered := <-reply:
		if !answered {
			return false, io.EOF
		}
		return ok, nil
	case <-c.t.done:
		return false, c.t.err
	}
}

func (c *linkedChannel) received(data []byte) {
	c.mu.Lock()
	c.buf.Write(data)
	c.changed.Broadcast()
	c.mu.Unlock()
}

func (c *linkedChannel) roomAdded(n int) {
	c.mu.Lock()
	c.room += n
	c.changed.Broadcast()
	c.mu.Unlock()
}

func (c *linkedChannel) inputEnded() {
	c.mu.Lock()
	c.ended = true
	c.changed.Broadcast()
	c.mu.Unlock()
}

func (c *linkedChannel) end(err error) {
	c.mu.Lock()
	if c.gone == nil {
		c.gone = err
	}
	c.changed.Broadcast()
	c.mu.Unlock()
	select {
	case c.opened <- err:
	default:
	}
	for _, reply := range c.replies {
		close(reply)
	}
	c.replies = nil
	c.requests.end()
}

type linkedNewChannel struct{ channel *linkedChannel }

func (n linkedNewChannel) ChannelType() string { return n.channel.kind }
func (n linkedNewChannel) ExtraData() []byte   { return n.channel.header }

func (n linkedNewChannel) Accept() (Channel, <-chan *Request, error) {
	_ = n.channel.t.send(acceptCommand(n))
	return n.channel, n.channel.requests.out, nil
}

func (n linkedNewChannel) Reject(reason RejectReason, message string) error {
	n.channel.mu.Lock()
	n.channel.closed = true
	n.channel.mu.Unlock()
	return n.channel.t.send(rejectCommand{n.channel, reason, message})
}

func (t *linkedTransport) owns(c *linkedChannel) bool {
	return t.channels[c.id] == c
}

type admitCommand struct{}

func (admitCommand) encode(_ *linkedTransport, in []byte) []byte {
	return append(in, stepAdmit)
}

type openCommand struct{ channel *linkedChannel }

func (c openCommand) encode(t *linkedTransport, in []byte) []byte {
	c.channel.id = t.opens<<1 | t.side
	t.opens++
	t.channels[c.channel.id] = c.channel
	t.startPump(c.channel.requests)
	in = linked.AppendUint64(append(in, stepOpen), c.channel.id)
	return linked.AppendBytes(linked.AppendString(in, c.channel.kind), c.channel.header)
}

type acceptCommand struct{ channel *linkedChannel }

func (c acceptCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		return in
	}
	return linked.AppendUint64(append(in, stepAccept), c.channel.id)
}

type rejectCommand struct {
	channel *linkedChannel
	reason  RejectReason
	message string
}

func (c rejectCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		return in
	}
	delete(t.channels, c.channel.id)
	c.channel.end(io.EOF)
	in = linked.AppendUint64(append(in, stepReject), c.channel.id)
	return linked.AppendString(append(in, byte(c.reason)), c.message)
}

type writeCommand struct {
	channel *linkedChannel
	data    []byte
}

func (c writeCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		return in
	}
	return linked.AppendBytes(linked.AppendUint64(append(in, stepWrite), c.channel.id), c.data)
}

type closeWriteCommand struct{ channel *linkedChannel }

func (c closeWriteCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		return in
	}
	return linked.AppendUint64(append(in, stepCloseWrite), c.channel.id)
}

type closeCommand struct{ channel *linkedChannel }

func (c closeCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		return in
	}
	delete(t.channels, c.channel.id)
	c.channel.end(io.EOF)
	return linked.AppendUint64(append(in, stepClose), c.channel.id)
}

type requestCommand struct {
	channel *linkedChannel
	name    string
	payload []byte
	reply   chan bool
}

func (c requestCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		if c.reply != nil {
			close(c.reply)
		}
		return in
	}
	wantReply := byte(0)
	if c.reply != nil {
		wantReply = 1
		c.channel.replies = append(c.channel.replies, c.reply)
	}
	in = linked.AppendString(linked.AppendUint64(append(in, stepRequest), c.channel.id), c.name)
	return linked.AppendBytes(append(in, wantReply), c.payload)
}

type replyCommand struct {
	channel *linkedChannel
	ok      bool
}

func (c replyCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		return in
	}
	ok := byte(0)
	if c.ok {
		ok = 1
	}
	return append(linked.AppendUint64(append(in, stepReply), c.channel.id), ok)
}

type consumedCommand struct {
	channel *linkedChannel
	n       int
}

func (c consumedCommand) encode(t *linkedTransport, in []byte) []byte {
	if !t.owns(c.channel) {
		return in
	}
	return linked.AppendUint32(linked.AppendUint64(append(in, stepConsumed), c.channel.id), c.n)
}

type mailbox[T any] struct {
	mu    sync.Mutex
	items []T
	ended bool
	wake  chan struct{}
	out   chan T
}

func newMailbox[T any]() *mailbox[T] {
	return &mailbox[T]{wake: make(chan struct{}, 1), out: make(chan T)}
}

func (t *linkedTransport) startPump(m interface{ pump(<-chan struct{}) }) {
	t.pumps.Go(func() { m.pump(t.stopPumps) })
}

func (m *mailbox[T]) put(item T) {
	m.mu.Lock()
	m.items = append(m.items, item)
	m.mu.Unlock()
	m.signal()
}

func (m *mailbox[T]) end() {
	m.mu.Lock()
	m.ended = true
	m.mu.Unlock()
	m.signal()
}

func (m *mailbox[T]) signal() {
	select {
	case m.wake <- struct{}{}:
	default:
	}
}

func (m *mailbox[T]) pump(stop <-chan struct{}) {
	defer close(m.out)
	for {
		m.mu.Lock()
		items, ended := m.items, m.ended
		m.items = nil
		m.mu.Unlock()
		for _, item := range items {
			select {
			case m.out <- item:
			case <-stop:
				return
			}
		}
		if ended && len(items) == 0 {
			return
		}
		if len(items) == 0 {
			select {
			case <-m.wake:
			case <-stop:
				return
			}
		}
	}
}
