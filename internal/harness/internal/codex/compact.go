package codex

import (
	"context"
	"fmt"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

type codexCompaction struct {
	session  protocol.SessionID
	delivery string
	active   bool
}

func (c codexConversation) Compact(_ context.Context, in harness.Input) harness.Custody {
	if in.PendingApproval {
		return harness.Custody{Outcome: harness.NotMine}
	}
	r, target := c.shared, c.facts
	conversation := target.Conversation
	failed := func(err error) harness.Custody {
		r.host.Events().Compaction(target.Session, harness.Compaction{Input: in.ID, Result: harness.CompactionFailed, Reason: err.Error(), TurnUnknown: true})
		return harness.Custody{Outcome: harness.Taken, At: c.shared.host.Clock().Wall()}
	}
	if conversation == "" {
		return failed(fmt.Errorf("the shared Codex session has no conversation yet"))
	}
	ctx, cancel := context.WithTimeout(context.Background(), codexServerStartLimit)
	defer cancel()
	s, client, err := r.control(ctx, target.Profile)
	if err != nil {
		return failed(err)
	}
	busy := false
	err = r.withResumed(ctx, client, target.Session, conversation, func(call codexCall, status codexThreadStatus) error {
		if status.Type == "active" {
			busy = true
			return nil
		}
		s.armCompaction(conversation, target.Session, in.ID)
		if err := call("thread/compact/start", map[string]any{"threadId": conversation}, nil); err != nil {
			s.disarmCompaction(conversation)
			r.host.Events().Compaction(target.Session, harness.Compaction{Input: in.ID, Result: harness.CompactionFailed, Reason: fmt.Sprintf("thread/compact/start: %v", err)})
		}
		return nil
	})
	switch {
	case err != nil:
		return failed(err)
	case busy:
		return harness.Custody{Reason: fmt.Sprintf("busy: shared Codex conversation %s is running a turn", conversation)}
	}
	return harness.Custody{Outcome: harness.Taken, At: c.shared.host.Clock().Wall()}
}

func (s *codexServer) armCompaction(conversation string, session protocol.SessionID, delivery string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.compacting == nil {
		s.compacting = make(map[string]*codexCompaction)
	}
	s.compacting[conversation] = &codexCompaction{session: session, delivery: delivery}
}

func (s *codexServer) disarmCompaction(conversation string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.compacting, conversation)
}

func (s *codexServer) compactionStepLocked(conversation, status string) *codexCompaction {
	compaction := s.compacting[conversation]
	switch {
	case compaction == nil:
		return nil
	case status == "active":
		compaction.active = true
	case status == "idle" && compaction.active:
		delete(s.compacting, conversation)
		return compaction
	}
	return nil
}
