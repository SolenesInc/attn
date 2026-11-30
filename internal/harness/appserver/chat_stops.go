package appserver

import (
	"sync"

	"github.com/victorarias/attn/internal/protocol"
)

// chatStops is what the person's stop of a chat holds: whether attn's input to the session waits for the person's next
// words, and the rings attn gave the session's conversation that a stop may still withdraw, until a run ends otherwise.
type chatStops struct {
	mu      sync.Mutex
	stopped map[protocol.SessionID]bool
	rings   map[protocol.SessionID]map[string]protocol.InboxRingRecord
}

type withdrawnRing struct {
	id   string
	ring protocol.InboxRingRecord
}

func (s *chatStops) stop(session protocol.SessionID) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.stopped == nil {
		s.stopped = map[protocol.SessionID]bool{}
	}
	s.stopped[session] = true
}

func (s *chatStops) resume(session protocol.SessionID) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.stopped, session)
}

func (s *chatStops) waits(session protocol.SessionID) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.stopped[session]
}

func (s *chatStops) gave(session protocol.SessionID, id string, ring *protocol.InboxRingRecord) {
	if ring == nil {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.rings == nil {
		s.rings = map[protocol.SessionID]map[string]protocol.InboxRingRecord{}
	}
	if s.rings[session] == nil {
		s.rings[session] = map[string]protocol.InboxRingRecord{}
	}
	s.rings[session][id] = *ring
}

func (s *chatStops) moved(session protocol.SessionID, from, to string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if ring, ok := s.rings[session][from]; ok {
		delete(s.rings[session], from)
		s.rings[session][to] = ring
	}
}

func (s *chatStops) withdrew(session protocol.SessionID, interrupted serverInterrupted) []withdrawnRing {
	s.mu.Lock()
	defer s.mu.Unlock()
	var back []withdrawnRing
	for _, withdrawn := range interrupted.Withdrawn {
		if ring, ok := s.rings[session][withdrawn.RequestID]; ok {
			delete(s.rings[session], withdrawn.RequestID)
			back = append(back, withdrawnRing{id: withdrawn.RequestID, ring: ring})
		}
	}
	return back
}

func (s *chatStops) spent(session protocol.SessionID) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.rings, session)
}

func (s *chatStops) forget(session protocol.SessionID) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.rings, session)
	delete(s.stopped, session)
}
