package acp

import (
	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

func clientCapabilities() acpconn.ClientCapabilities {
	return acpconn.ClientCapabilities{Session: &acpconn.ClientSessionCapabilities{Compaction: &struct{}{}}}
}

func (h *handler) compactionUpdate(s *step, u *acpconn.CompactionUpdate, got received) {
	if !h.compaction.Open() {
		of := chatlog.Compaction{Trigger: chat.CompactTrigger(h.run != nil, h.run != nil && h.run.compact)}
		if h.usage != nil {
			of.Before = h.usage.Used
		}
		h.compaction = s.StartCompaction(h.agent.ID, got.End, got.At, chatlog.NoticeCompacting, of)
	}
	switch u.Status {
	case acpconn.CompactionCompleted:
		h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompacted, "")
		h.awaitingSize, h.given, h.usage = true, chat.NoInstructions, nil
	case acpconn.CompactionFailed, acpconn.CompactionCancelled:
		h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompactionFailed, u.Error)
	}
}

func (h *handler) compactedTo(s *step, used int64) {
	if !h.awaitingSize {
		return
	}
	of := h.compaction.Of()
	of.After = used
	h.compaction = s.SetCompaction(h.compaction, chatlog.NoticeCompacted, of)
	h.awaitingSize = false
}
