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
	if !h.compaction.Open() {
		var trigger chatlog.CompactTrigger
		if h.turn.Open && h.turn.Compact != "" {
			trigger = h.turn.Compact
		} else {
			trigger = chat.CompactTrigger(h.turn.Open, false)
		}
		of := chatlog.Compaction{Trigger: trigger, Before: h.beforeTokens()}
		h.compaction = s.StartCompaction(h.agent.ID, got.End, got.At, chatlog.NoticeCompacting, of)
	}
	switch u.Status {
	case acpconn.CompactionCompleted:
		h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompacted, "")
		h.awaitingSize, h.usage, h.lastUsed = true, nil, 0
		h.compactedInstructions(s)
	case acpconn.CompactionFailed, acpconn.CompactionCancelled:
		h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompactionFailed, u.Error)
	}
}

func (h *handler) finishCompactRun(s *step, end *chatlog.End) {
	if h.compaction.Open() {
		if end.Outcome == chatlog.Answered {
			h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompacted, "")
			h.usage, h.lastUsed = nil, 0
			h.compactedInstructions(s)
			end.Context = nil
		} else {
			h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompactionFailed, compactFailureMessage(end.Message))
		}
	}
	if h.turn.Open && h.turn.CompactInput != "" {
		failed := ""
		switch {
		case h.compaction != nil && h.compaction.Event() == chatlog.NoticeCompactionFailed:
			failed = cmp.Or(h.compaction.Of().Message, "compaction failed")
		case end.Outcome != chatlog.Answered:
			failed = cmp.Or(compactFailureMessage(end.Message), "compaction failed")
		}
		s.Compacted(h.turn.CompactInput, failed)
	}
	if end.Outcome != chatlog.Answered && end.Reason == "" {
		end.Outcome, end.Message = chatlog.Answered, ""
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
	if !h.awaitingSize || h.compaction == nil || h.compaction.Open() {
		return
	}
	of := h.compaction.Of()
	of.After = used
	h.compaction = s.SetCompaction(h.compaction, chatlog.NoticeCompacted, of)
	h.awaitingSize = false
}

func (h *handler) compactedInstructions(s *step) {
	if s.Applied.InstructionsInSession || h.takesInstructionsInSession() {
		return
	}
	applied := s.Applied
	applied.Instructed = false
	s.SetApplied(applied)
}
