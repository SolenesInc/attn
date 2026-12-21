package daemon

import (
	"errors"
	"syscall"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type sessionCloseInFlight struct {
	teardown *sessionTeardown
}

func (d *Daemon) beginSessionCloseAsUser(sessionID protocol.SessionID, closed store.SessionClose, client *wsClient) (sessionCloseInFlight, error) {
	if err := d.sessionCloseError(sessionID); err != nil {
		d.logf("refusing to close protected session %s: %v", sessionID, err)
		return sessionCloseInFlight{}, err
	}
	return d.beginSessionClose(sessionID, closed, client)
}

func (d *Daemon) beginSessionClose(
	sessionID protocol.SessionID, closed store.SessionClose, client *wsClient,
) (sessionCloseInFlight, error) {
	lease, droppedLaunch := d.acquireSessionCloseLock(sessionID)
	if droppedLaunch {
		return sessionCloseInFlight{}, nil
	}
	teardown, err := d.prepareSessionTeardownLocked(sessionID, lease)
	if err != nil {
		return sessionCloseInFlight{}, err
	}
	return d.commitSessionClose(sessionID, closed, client, teardown)
}

func (d *Daemon) commitSessionClose(
	sessionID protocol.SessionID, closed store.SessionClose, client *wsClient, teardown *sessionTeardown,
) (sessionCloseInFlight, error) {
	if err := d.commitSessionUnregister(sessionID, closed); err != nil {
		d.cancelSessionTeardown(sessionID, teardown)
		return sessionCloseInFlight{}, err
	}
	if client != nil {
		for _, terminal := range teardown.terminals {
			d.detachSession(client, terminal)
		}
	}
	if teardown != nil && teardown.session != nil {
		d.publishFact(FactSessionTerminated, string(teardown.session.ID), nil)
	}
	return sessionCloseInFlight{teardown: teardown}, nil
}

func (d *Daemon) beginSessionCloseOrAbandon(sessionID protocol.SessionID, closed store.SessionClose) (sessionCloseInFlight, error) {
	closing, err := d.beginSessionClose(sessionID, closed, nil)
	if err == nil {
		return closing, nil
	}
	if _, unreachable := errors.AsType[*outpostUnreachableError](err); !unreachable {
		return sessionCloseInFlight{}, err
	}
	_, err = d.closeSessionRecord(sessionID, closed)
	if err == nil {
		_ = d.sessionLifecycles.markClosed(sessionID)
	}
	return sessionCloseInFlight{}, err
}

func (d *Daemon) finishSessionClose(sessionID protocol.SessionID, closing sessionCloseInFlight) <-chan struct{} {
	if closing.teardown != nil {
		return d.terminateSessionAsync(sessionID, syscall.SIGTERM, closing.teardown)
	}
	return nil
}
