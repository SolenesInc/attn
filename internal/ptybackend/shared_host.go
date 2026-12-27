package ptybackend

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptyhost"
)

type hostIncarnation struct {
	socketPath   string
	controlToken string
}

func incarnationOfHost(host ptyhost.HostRegistry) hostIncarnation {
	return hostIncarnation{socketPath: filepath.Clean(host.SocketPath), controlToken: host.ControlToken}
}

func (inc hostIncarnation) endpoint() *workerSession {
	return &workerSession{SocketPath: inc.socketPath, ControlToken: inc.controlToken}
}

func (b *WorkerBackend) callResultOneShot(ctx context.Context, session *workerSession, method string, params, result any) error {
	conn, err := b.openSharedCall(ctx, session, method, params, result)
	if err != nil {
		return err
	}
	_ = conn.Close()
	return nil
}

func (b *WorkerBackend) openSharedCall(ctx context.Context, session *workerSession, method string, params, result any) (net.Conn, error) {
	rpcCtx, cancel := withDefaultRPCTimeout(ctx)
	defer cancel()
	conn, enc, dec, err := b.connectAuthed(rpcCtx, session)
	if err != nil {
		return nil, err
	}
	if err := b.completeSharedCall(rpcCtx, conn, enc, dec, session, method, params, result); err != nil {
		_ = conn.Close()
		return nil, err
	}
	return conn, nil
}

func (b *WorkerBackend) completeSharedCall(ctx context.Context, conn net.Conn, enc *json.Encoder, dec *json.Decoder, session *workerSession, method string, params, result any) error {
	if err := applyConnDeadline(conn, ctx); err != nil {
		return err
	}
	reqID := b.nextReqID(method)
	if err := writeRequest(enc, reqID, method, params); err != nil {
		return err
	}
	res, err := readMatchingResponse(dec, reqID)
	if err != nil {
		return err
	}
	if !res.OK {
		return b.rpcError(session.SessionID, res.Error)
	}
	if result != nil {
		if err := json.Unmarshal(res.Result, result); err != nil {
			return fmt.Errorf("decode shared PTY host %s result: %w", method, err)
		}
	}
	return conn.SetDeadline(time.Time{})
}

func (b *WorkerBackend) commitSharedSession(ctx context.Context, inc hostIncarnation, sessionID string) error {
	params := ptyhost.CommitParams{SessionID: sessionID}
	err := b.callSharedHost(ctx, inc, ptyhost.MethodCommit, params, nil)
	if err == nil || errors.Is(err, pty.ErrSessionNotFound) {
		return err
	}
	confirmCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), defaultRPCTimeout)
	defer cancel()
	return b.callSharedHost(confirmCtx, inc, ptyhost.MethodCommit, params, nil)
}

func (b *WorkerBackend) sharedHostInfo(ctx context.Context, inc hostIncarnation) (ptyhost.HostInfoResult, error) {
	var result ptyhost.HostInfoResult
	err := b.callSharedHost(ctx, inc, ptyhost.MethodHostInfo, map[string]any{}, &result)
	return result, err
}

func (b *WorkerBackend) callSharedHost(ctx context.Context, inc hostIncarnation, method string, params, result any) error {
	return b.callResultOneShot(ctx, inc.endpoint(), method, params, result)
}
