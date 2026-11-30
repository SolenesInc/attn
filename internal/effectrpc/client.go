package effectrpc

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"sync"
	"sync/atomic"
)

const (
	ackMethod       = "@effect/rpc/Ack"
	interruptMethod = "@effect/rpc/Interrupt"
)

// ErrClosed is the end of every call and stream whose connection closed before it answered.
var ErrClosed = errors.New("closed")

type Error struct {
	Server  string
	Method  string
	Tag     string
	Message string
}

func (e *Error) Error() string {
	if e.Tag != "" {
		return fmt.Sprintf("%s %s: %s", e.Server, e.Method, e.Tag)
	}
	return fmt.Sprintf("%s %s: %s", e.Server, e.Method, e.Message)
}

type message struct {
	ID     *uint64         `json:"id,omitempty"`
	Chunk  bool            `json:"chunk,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
	Error  *struct {
		Message string `json:"message"`
		Data    []struct {
			Error struct {
				Tag string `json:"_tag"`
			} `json:"error"`
		} `json:"data"`
	} `json:"error,omitempty"`
}

type request struct {
	JSONRPC string `json:"jsonrpc"`
	ID      uint64 `json:"id,omitempty"`
	Method  string `json:"method"`
	Params  any    `json:"params,omitempty"`
}

type pending struct {
	method string
	chunk  func(items json.RawMessage, ack func())
	done   chan message
}

type Client struct {
	server  string
	conn    net.Conn
	writeMu sync.Mutex
	mu      sync.Mutex
	pending map[uint64]*pending
	next    atomic.Uint64
	done    chan struct{}
}

func Dial(ctx context.Context, socket, server string) (*Client, error) {
	conn, err := (&net.Dialer{}).DialContext(ctx, "unix", socket)
	if err != nil {
		return nil, err
	}
	c := &Client{server: server, conn: conn, pending: make(map[uint64]*pending), done: make(chan struct{})}
	go c.read()
	return c, nil
}

func (c *Client) Done() <-chan struct{} { return c.done }

func (c *Client) Close() { _ = c.conn.Close() }

func (c *Client) Call(ctx context.Context, method string, params, result any) error {
	reply, err := c.send(ctx, method, params, nil)
	if err != nil || result == nil || len(reply) == 0 {
		return err
	}
	return json.Unmarshal(reply, result)
}

func (c *Client) Stream(ctx context.Context, method string, params any, item func(json.RawMessage)) error {
	return c.Watch(ctx, method, params, func(chunk json.RawMessage, ack func()) {
		var items []json.RawMessage
		if json.Unmarshal(chunk, &items) == nil {
			for _, each := range items {
				item(each)
			}
		}
		ack()
	})
}

// Watch hands each chunk of a stream to chunk as its raw array of items. The server sends the next chunk only after
// ack, which chunk may call later and from any goroutine; chunk itself must not block.
func (c *Client) Watch(ctx context.Context, method string, params any, chunk func(items json.RawMessage, ack func())) error {
	_, err := c.send(ctx, method, params, chunk)
	return err
}

func (c *Client) send(ctx context.Context, method string, params any, chunk func(json.RawMessage, func())) (json.RawMessage, error) {
	id := c.next.Add(1)
	p := &pending{method: method, chunk: chunk, done: make(chan message, 1)}
	c.mu.Lock()
	c.pending[id] = p
	c.mu.Unlock()
	defer func() {
		c.mu.Lock()
		delete(c.pending, id)
		c.mu.Unlock()
	}()
	if err := c.write(request{JSONRPC: "2.0", ID: id, Method: method, Params: params}); err != nil {
		return nil, err
	}
	select {
	case m := <-p.done:
		if m.Error != nil {
			failure := &Error{Server: c.server, Method: method, Message: m.Error.Message}
			if len(m.Error.Data) > 0 {
				failure.Tag = m.Error.Data[0].Error.Tag
			}
			return nil, failure
		}
		return m.Result, nil
	case <-c.done:
		return nil, fmt.Errorf("the connection to %s %w", c.server, ErrClosed)
	case <-ctx.Done():
		_ = c.write(request{JSONRPC: "2.0", Method: interruptMethod, Params: map[string]uint64{"requestId": id}})
		return nil, ctx.Err()
	}
}

func (c *Client) write(r request) error {
	line, err := json.Marshal(r)
	if err != nil {
		return err
	}
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_, err = c.conn.Write(append(line, '\n'))
	return err
}

func (c *Client) read() {
	defer close(c.done)
	defer c.conn.Close()
	lines := bufio.NewScanner(c.conn)
	lines.Buffer(make([]byte, 0, 64*1024), 64*1024*1024)
	for lines.Scan() {
		var m message
		if json.Unmarshal(lines.Bytes(), &m) != nil || m.ID == nil {
			continue
		}
		c.mu.Lock()
		p := c.pending[*m.ID]
		c.mu.Unlock()
		if p == nil {
			continue
		}
		if !m.Chunk {
			p.done <- m
			continue
		}
		id := *m.ID
		ack := func() {
			if c.write(request{JSONRPC: "2.0", Method: ackMethod, Params: map[string]uint64{"requestId": id}}) != nil {
				_ = c.conn.Close()
			}
		}
		if p.chunk == nil {
			ack()
			continue
		}
		p.chunk(m.Result, ack)
	}
}
