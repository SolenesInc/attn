package ptybackend

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"sync"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptyworker"
)

const (
	defaultRPCTimeout = 5 * time.Second
)

type WorkerBackendConfig struct {
	DataRoot         string
	DaemonInstanceID string
	BinaryPath       string
	Logf             func(format string, args ...interface{})
	OnTerminalBuild  func(id harness.TerminalID)

	OnSharedArtifactRejected func(SharedArtifactRejection) error
}

type workerSession struct {
	SessionID    string
	SocketPath   string
	RegistryPath string
	ControlToken string
	WorkerPID    int
	ChildPID     int
	LifecycleID  string

	mu                  sync.Mutex
	snapshotFormat      string
	snapshotFormatKnown bool
}

type WorkerBackend struct {
	cfg WorkerBackendConfig

	reqSeq atomic.Uint64
}

func (b *WorkerBackend) nextReqID(prefix string) string {
	return fmt.Sprintf("%s-%d", prefix, b.reqSeq.Add(1))
}

func (b *WorkerBackend) connectAuthed(ctx context.Context, session *workerSession) (net.Conn, *json.Encoder, *json.Decoder, error) {
	return b.connectWithIdentity(ctx, session, b.cfg.DaemonInstanceID, session.ControlToken)
}

func (b *WorkerBackend) connectWithIdentity(
	ctx context.Context,
	session *workerSession,
	daemonInstanceID string,
	controlToken string,
) (net.Conn, *json.Encoder, *json.Decoder, error) {
	dialer := &net.Dialer{Timeout: 2 * time.Second}
	conn, err := dialer.DialContext(ctx, "unix", session.SocketPath)
	if err != nil {
		return nil, nil, nil, err
	}
	if err := applyConnDeadline(conn, ctx); err != nil {
		_ = conn.Close()
		return nil, nil, nil, err
	}
	enc := json.NewEncoder(conn)
	dec := json.NewDecoder(conn)
	helloID := b.nextReqID("hello")
	helloParams := ptyworker.HelloParams{
		RPCMajor:         ptyworker.RPCMajor,
		RPCMinor:         ptyworker.RPCMinor,
		DaemonInstanceID: daemonInstanceID,
		ControlToken:     controlToken,
		SessionID:        session.SessionID,
		SnapshotFormat:   buildinfo.SnapshotFormat,
	}
	if err := writeRequest(enc, helloID, ptyworker.MethodHello, helloParams); err != nil {
		_ = conn.Close()
		return nil, nil, nil, err
	}
	for {
		frameType, res, _, err := readFrame(dec)
		if err != nil {
			_ = conn.Close()
			return nil, nil, nil, err
		}
		if frameType != "res" || res.ID != helloID {
			continue
		}
		if !res.OK {
			_ = conn.Close()
			return nil, nil, nil, b.rpcError(session.SessionID, res.Error)
		}
		var hello ptyworker.HelloResult
		if err := json.Unmarshal(res.Result, &hello); err != nil {
			_ = conn.Close()
			return nil, nil, nil, fmt.Errorf("decode hello result: %w", err)
		}
		if !compatibleRPCVersion(hello.RPCMajor) {
			_ = conn.Close()
			return nil, nil, nil, fmt.Errorf(
				"worker rpc version incompatible: got=%d.%d supported=%d.%d..%d.%d",
				hello.RPCMajor, hello.RPCMinor,
				ptyworker.RPCMajor, ptyworker.MinCompatibleRPCMinor,
				ptyworker.RPCMajor, ptyworker.RPCMinor,
			)
		}
		if hello.DaemonInstanceID != daemonInstanceID || hello.SessionID != session.SessionID {
			_ = conn.Close()
			return nil, nil, nil, errors.New("worker identity mismatch")
		}
		session.mu.Lock()
		changed := !session.snapshotFormatKnown || session.snapshotFormat != hello.SnapshotFormat
		session.snapshotFormatKnown = true
		session.snapshotFormat = hello.SnapshotFormat
		session.mu.Unlock()
		if changed && session.SessionID != "" && b.cfg.OnTerminalBuild != nil {
			b.cfg.OnTerminalBuild(harness.TerminalID(session.SessionID))
		}
		break
	}
	_ = conn.SetDeadline(time.Time{})
	return conn, enc, dec, nil
}

func compatibleRPCVersion(major int) bool {
	return major == ptyworker.RPCMajor
}

func (b *WorkerBackend) rpcError(sessionID string, rpcErr *ptyworker.RPCError) error {
	if rpcErr == nil {
		return errors.New("worker rpc error")
	}
	switch rpcErr.Code {
	case ptyworker.ErrSessionNotFound:
		return fmt.Errorf("%w: %s", pty.ErrSessionNotFound, sessionID)
	case ptyworker.ErrImageNotFound:
		return fmt.Errorf("%w: %s", pty.ErrKittyImageNotFound, rpcErr.Message)
	case ptyworker.ErrInputQueueFull:
		return fmt.Errorf("%w: %s", pty.ErrInputQueueFull, rpcErr.Message)
	case ptyworker.ErrSessionNotRunning:
		return errors.New(rpcErr.Message)
	default:
		return errors.New(rpcErr.Message)
	}
}

func writeRequest(enc *json.Encoder, id, method string, params any) error {
	return writeRequestForSession(enc, id, method, "", params)
}

func writeRequestForSession(enc *json.Encoder, id, method, sessionID string, params any) error {
	payload, err := json.Marshal(params)
	if err != nil {
		return err
	}
	if string(payload) == "null" {
		payload = nil
	}
	return enc.Encode(ptyworker.RequestEnvelope{
		Type:      "req",
		ID:        id,
		Method:    method,
		SessionID: sessionID,
		Params:    payload,
	})
}

func readMatchingResponse(dec *json.Decoder, reqID string) (ptyworker.ResponseEnvelope, error) {
	for {
		frameType, res, _, err := readFrame(dec)
		if err != nil {
			return ptyworker.ResponseEnvelope{}, err
		}
		if frameType == "res" && res.ID == reqID {
			return res, nil
		}
	}
}

type workerFrame struct {
	ptyworker.EventEnvelope
	ID     string              `json:"id"`
	OK     bool                `json:"ok"`
	Result json.RawMessage     `json:"result,omitempty"`
	Error  *ptyworker.RPCError `json:"error,omitempty"`
}

func readFrame(dec *json.Decoder) (string, ptyworker.ResponseEnvelope, ptyworker.EventEnvelope, error) {
	var frame workerFrame
	if err := dec.Decode(&frame); err != nil {
		return "", ptyworker.ResponseEnvelope{}, ptyworker.EventEnvelope{}, err
	}
	switch frame.Type {
	case "res":
		return "res", ptyworker.ResponseEnvelope{
			Type:   frame.Type,
			ID:     frame.ID,
			OK:     frame.OK,
			Result: frame.Result,
			Error:  frame.Error,
		}, ptyworker.EventEnvelope{}, nil
	case "evt":
		return "evt", ptyworker.ResponseEnvelope{}, frame.EventEnvelope, nil
	default:
		return "", ptyworker.ResponseEnvelope{}, ptyworker.EventEnvelope{}, errors.New("unknown frame type")
	}
}

func withDefaultRPCTimeout(ctx context.Context) (context.Context, context.CancelFunc) {
	if _, ok := ctx.Deadline(); ok {
		return ctx, func() {}
	}
	return context.WithTimeout(ctx, defaultRPCTimeout)
}

func applyConnDeadline(conn net.Conn, ctx context.Context) error {
	if deadline, ok := ctx.Deadline(); ok {
		return conn.SetDeadline(deadline)
	}
	return conn.SetDeadline(time.Time{})
}
