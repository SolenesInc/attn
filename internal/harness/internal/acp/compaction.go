package acp

import (
	"cmp"
	"strings"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

const piCompactErrorPrefix = "pi compact failed: "

func clientCapabilities() acpconn.ClientCapabilities {
	return acpconn.ClientCapabilities{Session: &acpconn.ClientSessionCapabilities{Compaction: &struct{}{}}}
}

func (h *handler) beforeTokens() int64 {
	if h.usage != nil && h.usage.Used > 0 {
		return h.usage.Used
	}
	return h.lastUsed
}

func (h *handler) compactionUpdate(s *step, u *acpconn.CompactionUpdate, got received) {
	if h.turn.Open {
		h.turn.ReportedCompaction = true
	}
	comp := h.tail.Compaction()
	if !comp.Open() {
		var trigger chatlog.CompactTrigger
		if h.turn.Open && h.turn.Compact != "" {
			trigger = h.turn.Compact
		} else {
			trigger = chat.CompactTrigger(h.turn.Open, false)
		}
		of := chatlog.Compaction{Trigger: trigger, Before: h.beforeTokens()}
		comp = s.StartCompaction(h.agent.ID, got.End, got.At, chatlog.NoticeCompacting, of)
		h.tail.SetCompaction(comp)
	}
	switch u.Status {
	case acpconn.CompactionCompleted:
		h.tail.SetCompaction(s.EndCompaction(comp, chatlog.NoticeCompacted, ""))
		h.awaitingSize, h.usage, h.lastUsed = true, nil, 0
		h.compactedInstructions(s)
	case acpconn.CompactionFailed, acpconn.CompactionCancelled:
		h.tail.SetCompaction(s.EndCompaction(comp, chatlog.NoticeCompactionFailed, u.Error))
	}
}

func (h *handler) finishCompactRun(s *step, end *chatlog.End) {
	comp := h.tail.Compaction()
	failure := *end
	failure.Message = compactFailureMessage(end.Message)
	if comp.Open() {
		if end.Outcome == chatlog.Answered {
			comp = s.EndCompaction(comp, chatlog.NoticeCompacted, "")
			h.tail.SetCompaction(comp)
			h.usage, h.lastUsed = nil, 0
			h.compactedInstructions(s)
			end.Context = nil
		} else {
			comp = s.EndCompaction(comp, chatlog.NoticeCompactionFailed, failure.Why())
			h.tail.SetCompaction(comp)
		}
	}
	if h.turn.Open && h.turn.CompactInput != "" {
		failed := ""
		switch {
		case comp != nil && comp.Event() == chatlog.NoticeCompactionFailed:
			failed = cmp.Or(comp.Of().Message, "compaction failed")
		case end.Outcome != chatlog.Answered:
			failed = cmp.Or(failure.Why(), "compaction failed")
		}
		s.Compacted(h.turn.CompactInput, failed)
	}
	if end.Outcome != chatlog.Answered && (end.Reason == "" || end.Reason == chatlog.ReasonNotStarted) {
		end.Outcome, end.Reason, end.Message = chatlog.Answered, "", ""
	}
}

func compactFailureMessage(msg string) string {
	if _, after, ok := strings.Cut(msg, piCompactErrorPrefix); ok {
		return strings.TrimSpace(after)
	}
	if rest, ok := strings.CutPrefix(msg, "acp: error "); ok {
		if _, after, ok := strings.Cut(rest, ": "); ok {
			return strings.TrimSpace(after)
		}
	}
	return strings.TrimSpace(msg)
}

func (h *handler) compactedTo(s *step, used int64) {
	comp := h.tail.Compaction()
	if !h.awaitingSize || comp == nil || comp.Open() {
		return
	}
	of := comp.Of()
	of.After = used
	h.tail.SetCompaction(s.SetCompaction(comp, chatlog.NoticeCompacted, of))
	h.awaitingSize = false
}

func (h *handler) compactedInstructions(s *step) {
	applied := s.Applied
	switch {
	case h.reloadsAtCompaction():
		applied.Instructed, applied.InstructionsVersion = true, applied.InstructionsLoaded
	case applied.InstructionsInSession:
		return
	default:
		applied.Instructed = false
	}
	s.SetApplied(applied)
}
