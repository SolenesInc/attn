package ptybackend

import (
	"context"
	"net"
	"runtime"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
)

const (
	sharedHostProbeContract = 1
	sharedHostProbePrefix   = "probe-"
)

type SharedArtifactRejection struct {
	ArtifactID string
	Source     string
	Reason     string
	FallbackID string
}

func sharedArtifactEnvironment() ptyhost.ArtifactEnvironment {
	return ptyhost.ArtifactEnvironment{
		OS:             runtime.GOOS,
		Arch:           runtime.GOARCH,
		CoreProtocol:   ptyworker.RPCMajor,
		SnapshotFormat: buildinfo.SnapshotFormat,
		ProbeContract:  sharedHostProbeContract,
	}
}

func (b *WorkerBackend) watchProbeExit(ctx context.Context, probe *workerSession) (<-chan struct{}, net.Conn, error) {
	rpcCtx, cancel := withDefaultRPCTimeout(ctx)
	defer cancel()
	conn, enc, dec, err := b.connectAuthed(rpcCtx, probe)
	if err != nil {
		return nil, nil, err
	}
	if err := b.completeSharedCall(rpcCtx, conn, enc, dec, probe, ptyworker.MethodWatch, map[string]any{}, nil); err != nil {
		_ = conn.Close()
		return nil, nil, err
	}
	exited := make(chan struct{})
	go func() {
		defer close(exited)
		for {
			frameType, _, evt, err := readFrame(dec)
			if err != nil || frameType == "evt" && evt.Event == ptyworker.EventExit {
				return
			}
		}
	}()
	return exited, conn, nil
}
