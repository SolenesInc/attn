package attnx

import (
	"cmp"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

const (
	compactAsked = "manual"
	compactDone  = "compacted"
	compactNone  = "nothingToCompact"
)

func (fx *effects) compaction(id string, it item) {
	if it.Reason == compactAsked {
		fx.s.Sending = slices.DeleteFunc(fx.s.Sending, func(s sending) bool { return s.Compacts })
	}
	comp := fx.compactionOf(id, it)
	if comp != nil && comp.Event() == chatlog.NoticeCompacted {
		return
	}
	fx.began()
	if comp == nil {
		trigger := chatlog.CompactFull
		if it.Reason == compactAsked {
			trigger = chatlog.CompactRequest
		}
		comp = fx.st.StartCompactionFor(fx.s.Session, id, fx.at(), chatlog.NoticeCompacting, chatlog.Compaction{Trigger: trigger})
	}
	of := comp.Of()
	event := chatlog.NoticeCompactionFailed
	switch it.End {
	case "":
		event, of.Message = chatlog.NoticeCompacting, ""
	case compactDone:
		event, of.Before, of.After, of.Message = chatlog.NoticeCompacted, it.Before, it.After, ""
	default:
		of.Message = it.Why
	}
	if event != comp.Event() {
		comp = fx.st.SetCompaction(comp, event, of)
	}
	fx.m.tail.SetCompaction(comp)
}

func (fx *effects) compactionOf(id string, it item) *chat.Compaction {
	if it.Reason == compactAsked && fx.m.turn.CompactInput != "" {
		return fx.m.tail.Compaction()
	}
	comp, err := fx.m.tail.CompactionFor(fx.m.h.host.Life().Context(), fx.m.c, fx.s.Session, id)
	if err != nil {
		fx.fail(err)
	}
	return comp
}

func (fx *effects) settleCompaction(end *chatlog.End) {
	comp := fx.st.EndCompaction(fx.m.tail.Compaction(), chatlog.NoticeCompactionFailed, end.Why())
	fx.m.tail.SetCompaction(comp)
	asked := fx.m.turn.CompactInput
	if asked == "" {
		return
	}
	failed := ""
	if comp.Event() != chatlog.NoticeCompacted {
		failed = cmp.Or(comp.Of().Message, "compaction failed")
	}
	fx.st.Compacted(asked, failed)
	if end.Outcome == chatlog.Failed {
		end.Outcome, end.StopReason, end.NotStarted, end.Message = chatlog.Answered, "", false, ""
	}
}

func (fx *effects) refuseCompactions(why string) {
	for _, in := range fx.stored {
		if in.Compact != "" {
			fx.st.Compacted(in.ID, why)
		}
	}
}

func (m *mapper) reopenAskedCompaction() {
	comp := m.tail.Compaction()
	if m.turn.Open || !m.compacting || comp.InputID() == "" {
		return
	}
	m.turn.Reopen()
	m.turn.Compact, m.turn.CompactInput = comp.Of().Trigger, comp.InputID()
}
