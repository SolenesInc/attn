package store

import (
	"errors"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

var ErrSessionClosed = errors.New("session is closed")

func sessionClosedIn(q rowQuerier, id protocol.SessionID) bool {
	var closedAt string
	if err := q.QueryRow("SELECT closed_at FROM sessions WHERE id = ?", id).Scan(&closedAt); err != nil {
		return false
	}
	return closedAt != ""
}

type sessionCloseMark struct {
	At     string
	By     who.Actor
	Reason string
}
