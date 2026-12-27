package harnesshost

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
)

const Flag = "--harness-host"

const (
	rpcMajor = 1
	rpcMinor = 1

	// The PTY host's defaultRPCTimeout, spawnReadyTimeout and sharedHostReadyPollInterval.
	callTimeout = 5 * time.Second
)

var (
	ErrGone = errors.New("harness host is gone")
)

func Root(dataRoot, daemonInstanceID string) string {
	return filepath.Join(dataRoot, "harness-hosts", daemonInstanceID)
}

func hostsDir(root string) string { return filepath.Join(root, "hosts") }

func socketDir(root string) string { return filepath.Join(root, "sock") }

type Config struct {
	DataRoot         string
	DaemonInstanceID string
	Artifact         ptyhost.Artifact
}

type Hosts struct {
	cfg Config

	mu   sync.Mutex
	open map[string]*Host
}

func New(cfg Config) *Hosts {
	return &Hosts{cfg: cfg, open: map[string]*Host{}}
}

func (hs *Hosts) Find(incarnation string) (*Host, error) {
	hs.mu.Lock()
	defer hs.mu.Unlock()
	if host := hs.open[incarnation]; host != nil {
		return host, nil
	}
	if incarnation == "" || filepath.Base(incarnation) != incarnation {
		return nil, fmt.Errorf("invalid harness host incarnation %q", incarnation)
	}
	entry, err := ptyhost.ReadHostRegistry(filepath.Join(hostsDir(hs.root()), incarnation+".json"))
	if errors.Is(err, os.ErrNotExist) {
		return &Host{cfg: hs.cfg, incarnation: incarnation, watchers: map[string]map[*Watch]struct{}{}}, nil
	}
	if err != nil {
		return nil, err
	}
	return hs.adoptLocked(incarnation, entry)
}

func (hs *Hosts) Close() {
	hs.mu.Lock()
	open := hs.open
	hs.open = map[string]*Host{}
	hs.mu.Unlock()
	for _, host := range open {
		host.close()
	}
}

func (hs *Hosts) root() string { return Root(hs.cfg.DataRoot, hs.cfg.DaemonInstanceID) }

func (hs *Hosts) adoptLocked(incarnation string, entry ptyhost.HostRegistry) (*Host, error) {
	if host := hs.open[incarnation]; host != nil {
		return host, nil
	}
	if entry.DaemonInstanceID != hs.cfg.DaemonInstanceID {
		return nil, errors.New("harness host registry names another daemon")
	}
	if err := ptyhost.ValidateSocketPathIn(socketDir(hs.root()), entry.SocketPath); err != nil {
		return nil, err
	}
	host := &Host{cfg: hs.cfg, incarnation: incarnation, entry: entry, watchers: map[string]map[*Watch]struct{}{}}
	hs.open[incarnation] = host
	return host, nil
}

type Host struct {
	cfg         Config
	incarnation string
	entry       ptyhost.HostRegistry

	watchMu  sync.Mutex
	stream   *rpcConn
	watchers map[string]map[*Watch]struct{}
}

func (h *Host) Alive() bool { return procreap.ProcessAlive(h.entry.HostPID) }

type Info struct {
	HostPID int `json:"host_pid"`
}

func (h *Host) Info(ctx context.Context) (Info, error) {
	var info Info
	err := h.call(ctx, "host_info", struct{}{}, &info)
	if err == nil && info.HostPID != h.entry.HostPID {
		return info, errors.New("harness host PID does not match its registry")
	}
	return info, err
}

type Finish struct{ Grace, Kill time.Duration }

func (h *Host) Shutdown(ctx context.Context) error {
	return h.call(ctx, "shutdown", struct{}{}, nil)
}

func (h *Host) call(ctx context.Context, method string, params, result any) error {
	conn, err := h.dial(ctx)
	if err != nil {
		return err
	}
	defer conn.close()
	err = conn.call(ctx, method, params, result)
	var refused *rpcError
	if err != nil && !errors.As(err, &refused) && !h.Alive() {
		return ErrGone
	}
	return err
}

func (h *Host) dial(ctx context.Context) (*rpcConn, error) {
	var dialer net.Dialer
	dialCtx, cancel := context.WithTimeout(ctx, callTimeout)
	defer cancel()
	conn, err := dialer.DialContext(dialCtx, "unix", h.entry.SocketPath)
	if err != nil {
		if !h.Alive() {
			return nil, ErrGone
		}
		return nil, err
	}
	rc := &rpcConn{conn: conn, enc: json.NewEncoder(conn), dec: json.NewDecoder(conn)}
	if err := rc.call(ctx, ptyworker.MethodHello, ptyworker.HelloParams{
		RPCMajor:         rpcMajor,
		RPCMinor:         rpcMinor,
		DaemonInstanceID: h.cfg.DaemonInstanceID,
		ControlToken:     h.entry.ControlToken,
	}, nil); err != nil {
		rc.close()
		return nil, err
	}
	return rc, nil
}

func (h *Host) close() {
	h.watchMu.Lock()
	stream := h.stream
	h.watchMu.Unlock()
	if stream != nil {
		stream.close()
	}
}

type Watch struct {
	Wake <-chan struct{}
	Lost <-chan struct{}
}

type rpcConn struct {
	conn net.Conn
	enc  *json.Encoder
	dec  *json.Decoder
	next int
	once sync.Once
}

type rpcError struct{ ptyworker.RPCError }

func (e *rpcError) Error() string { return "harness host: " + e.Code + ": " + e.Message }

func (c *rpcConn) call(ctx context.Context, method string, params, result any) error {
	deadline, ok := ctx.Deadline()
	if !ok {
		deadline = time.Now().Add(callTimeout)
	}
	if err := c.conn.SetDeadline(deadline); err != nil {
		return err
	}
	defer c.conn.SetDeadline(time.Time{})
	raw, err := json.Marshal(params)
	if err != nil {
		return err
	}
	c.next++
	id := method + "-" + strconv.Itoa(c.next)
	if err := c.enc.Encode(ptyworker.RequestEnvelope{Type: "req", ID: id, Method: method, Params: raw}); err != nil {
		return err
	}
	for {
		var res ptyworker.ResponseEnvelope
		if err := c.dec.Decode(&res); err != nil {
			return err
		}
		if res.Type != "res" || res.ID != id {
			continue
		}
		if !res.OK {
			if res.Error == nil {
				return &rpcError{ptyworker.RPCError{Code: "unknown", Message: method + " refused"}}
			}
			return &rpcError{*res.Error}
		}
		if result == nil {
			return nil
		}
		return json.Unmarshal(res.Result, result)
	}
}

func (c *rpcConn) close() { c.once.Do(func() { _ = c.conn.Close() }) }
