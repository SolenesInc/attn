package daemon

import (
	"context"
	"errors"
	"io/fs"
	"os/exec"
	"time"

	"github.com/victorarias/attn/internal/bus"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
)

type gitOperationPayload struct {
	Operation *protocol.GitOperation `json:"operation,omitempty"`
	Profiles  []string               `json:"profiles,omitempty"`
}

func (d *Daemon) beginGitOperationFor(kind protocol.GitOperationKind, path string, profiles ...string) func(error) {
	startedAt := d.clock.Wall()
	operation := protocol.GitOperation{
		ID:        uuid.NewString(),
		Kind:      kind,
		Status:    protocol.GitOperationStatusRunning,
		Path:      protocol.Ptr(path),
		StartedAt: startedAt.Format(time.RFC3339),
	}

	d.publishFact(FactGitOperationStarted, operation.ID, gitOperationPayload{
		Operation: &operation,
		Profiles:  profiles,
	})

	return func(err error) {
		finishedAt := d.clock.Wall()
		operation.Status = protocol.GitOperationStatusSucceeded
		if err != nil {
			failure, exitCode := gitFailureOf(err)
			operation.Status = protocol.GitOperationStatusFailed
			operation.Error = protocol.Ptr(err.Error())
			operation.Failure = protocol.Ptr(failure)
			operation.ExitCode = exitCode
		}
		operation.FinishedAt = protocol.Ptr(finishedAt.Format(time.RFC3339))
		operation.DurationMs = protocol.Ptr(int(finishedAt.Sub(startedAt).Milliseconds()))

		d.publishFact(FactGitOperationFinished, operation.ID, gitOperationPayload{
			Operation: &operation,
			Profiles:  profiles,
		})
	}
}

func gitFailureOf(err error) (protocol.GitFailure, *int) {
	var saturated *ErrGitQueueSaturated
	var path *fs.PathError
	var deleteErr *deleteWorktreeError
	var exited *exec.ExitError
	switch {
	case errors.Is(err, context.Canceled), errors.Is(err, errAutomaticWorktreeCleanupPreempted), errors.Is(err, ErrGitExecutorClosed):
		return protocol.GitFailureCancelled, nil
	case errors.As(err, &saturated):
		return protocol.GitFailureQueueFull, nil
	case errors.As(err, &path) && path.Op == "chdir" && errors.Is(path, fs.ErrNotExist):
		return protocol.GitFailureMissingDirectory, nil
	case errors.Is(err, exec.ErrNotFound):
		return protocol.GitFailureGitUnavailable, nil
	case errors.Is(err, context.DeadlineExceeded):
		return protocol.GitFailureTimeout, nil
	case errors.Is(err, errIntegrationRefUnresolved):
		return protocol.GitFailureIntegrationRefUnresolved, nil
	case errors.Is(err, errWorktreeStashCounts):
		return protocol.GitFailureStashUnreadable, nil
	}
	if errors.As(err, &deleteErr) {
		switch deleteErr.kind {
		case deleteWorktreeFailureDirtyWorktree:
			return protocol.GitFailureDirtyWorktree, nil
		case deleteWorktreeFailureNotFound:
			return protocol.GitFailureWorktreeNotFound, nil
		case deleteWorktreeFailureProviderError:
			return protocol.GitFailureProviderError, nil
		}
	}
	if errors.As(err, &exited) {
		return protocol.GitFailureExited, protocol.Ptr(exited.ExitCode())
	}
	return protocol.GitFailureUnclassified, nil
}

func (d *Daemon) gitOperationProfiles(kind protocol.GitOperationKind, path string) []string {
	if kind == protocol.GitOperationKindRefreshRepository {
		return d.repoOwnerProfiles(path)
	}
	return d.worktreeOwnerProfiles(path)
}

func (d *Daemon) projectGitOperation(ev bus.Event) {
	var envelope gitOperationPayload
	var operation protocol.GitOperation
	var profiles []string
	if err := ev.Decode(&envelope); err == nil && envelope.Operation != nil {
		operation = *envelope.Operation
		profiles = envelope.Profiles
	} else {
		var ok bool
		operation, ok = decodeFact[protocol.GitOperation](d, ev)
		if !ok {
			return
		}
	}
	if len(profiles) == 0 {
		profiles = d.gitOperationProfiles(operation.Kind, protocol.Deref(operation.Path))
	}
	event := protocol.EventGitOperationStarted
	if ev.Name == FactGitOperationFinished {
		event = protocol.EventGitOperationFinished
	}
	d.projectWorktreeMessage(profiles, &protocol.WebSocketEvent{
		Event:     event,
		Operation: &operation,
	})
}
