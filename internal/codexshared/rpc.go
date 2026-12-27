package codexshared

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"

	"nhooyr.io/websocket"
)

type Message struct {
	ID     json.RawMessage `json:"id,omitempty"`
	Method string          `json:"method,omitempty"`
	Params json.RawMessage `json:"params,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
	Error  json.RawMessage `json:"error,omitempty"`
}

type RPCError struct {
	Method string
	Reply  json.RawMessage
}

func (e *RPCError) Error() string { return fmt.Sprintf("codex %s: %s", e.Method, e.Reply) }

func Dial(ctx context.Context, path string) (*websocket.Conn, error) {
	if resolved, err := filepath.EvalSymlinks(path); err == nil {
		path = resolved
	} else if socket, found := socketBehindRemovedLink(path); found {
		path = socket
	}
	transport := &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", path)
	}}
	conn, _, err := websocket.Dial(ctx, "http://localhost/rpc", &websocket.DialOptions{HTTPClient: &http.Client{Transport: transport}})
	if err != nil {
		transport.CloseIdleConnections()
		return nil, err
	}
	conn.SetReadLimit(-1)
	return conn, nil
}

type Client struct {
	conn          *websocket.Conn
	mu            sync.Mutex
	pending       map[string]chan Message
	next          atomic.Uint64
	done          chan struct{}
	err           error
	serverVersion string
}

type ClientInfo struct {
	Name    string `json:"name"`
	Version string `json:"version"`
}

func Connect(ctx context.Context, path string, info ClientInfo, observe func(Message)) (*Client, error) {
	conn, err := Dial(ctx, path)
	if err != nil {
		return nil, err
	}
	c := &Client{conn: conn, pending: make(map[string]chan Message), done: make(chan struct{})}
	go c.read(observe)
	raw, err := c.Call(ctx, "initialize", map[string]any{
		"clientInfo":   info,
		"capabilities": map[string]any{"experimentalApi": true},
	})
	if err == nil {
		var reply struct {
			UserAgent string `json:"userAgent"`
		}
		_ = json.Unmarshal(raw, &reply)
		c.serverVersion = UserAgentVersion(reply.UserAgent)
		err = c.write(ctx, Message{Method: "initialized"})
	}
	if err != nil {
		c.Close()
		return nil, err
	}
	return c, nil
}

func UserAgentVersion(userAgent string) string {
	_, rest, ok := strings.Cut(userAgent, "/")
	if !ok {
		return ""
	}
	version, _, _ := strings.Cut(rest, " ")
	return version
}

func (c *Client) read(observe func(Message)) {
	defer close(c.done)
	for {
		_, data, err := c.conn.Read(context.Background())
		if err != nil {
			c.mu.Lock()
			c.err = err
			c.mu.Unlock()
			return
		}
		var m Message
		if err := json.Unmarshal(data, &m); err != nil {
			continue
		}
		if m.Method == "" && len(m.ID) > 0 {
			c.mu.Lock()
			reply := c.pending[string(m.ID)]
			c.mu.Unlock()
			if reply != nil {
				reply <- m
			}
			continue
		}
		if observe != nil {
			observe(m)
		}
	}
}

func (c *Client) Call(ctx context.Context, method string, params any) (json.RawMessage, error) {
	id := strconv.FormatUint(c.next.Add(1), 10)
	raw, err := json.Marshal(params)
	if err != nil {
		return nil, err
	}
	reply := make(chan Message, 1)
	c.mu.Lock()
	c.pending[id] = reply
	c.mu.Unlock()
	defer func() { c.mu.Lock(); delete(c.pending, id); c.mu.Unlock() }()
	if err := c.write(ctx, Message{ID: json.RawMessage(id), Method: method, Params: raw}); err != nil {
		return nil, err
	}
	select {
	case m := <-reply:
		return replyResult(method, m)
	case <-ctx.Done():
		return nil, ctx.Err()
	case <-c.done:
		select {
		case m := <-reply:
			return replyResult(method, m)
		default:
		}
		c.mu.Lock()
		err := c.err
		c.mu.Unlock()
		if err == nil {
			err = errors.New("codex disconnected")
		}
		return nil, err
	}
}

func replyResult(method string, m Message) (json.RawMessage, error) {
	if len(m.Error) > 0 {
		return nil, &RPCError{Method: method, Reply: m.Error}
	}
	return m.Result, nil
}

func (c *Client) Respond(ctx context.Context, id json.RawMessage, result any) error {
	raw, err := json.Marshal(result)
	if err != nil {
		return err
	}
	return c.write(ctx, Message{ID: id, Result: raw})
}

func (c *Client) write(ctx context.Context, m Message) error {
	data, err := json.Marshal(m)
	if err != nil {
		return err
	}
	return c.conn.Write(ctx, websocket.MessageText, data)
}

func (c *Client) Close() { _ = c.conn.CloseNow() }

func (c *Client) Done() <-chan struct{} { return c.done }

func (c *Client) Connected() bool {
	select {
	case <-c.done:
		return false
	default:
		return true
	}
}
