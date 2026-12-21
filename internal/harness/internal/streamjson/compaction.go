package streamjson

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

const (
	statusCompacting   = "compacting"
	compactSucceeded   = "success"
	compactFailed      = "failed"
	compactTriggerUser = "manual"
)

func unsized(c *chat.Compaction) bool {
	return c != nil && c.Event() == chatlog.NoticeCompacted && c.Of().Before == 0
}

func (fx *effects) trigger() chatlog.CompactTrigger {
	if fx.s.Compact != "" {
		return fx.s.Compact
	}
	return chat.CompactTrigger(fx.m.turn.Open, fx.m.turn.Compact != "")
}

func (fx *effects) compactionStatus(raw json.RawMessage) {
	var s struct {
		Status *string `json:"status"`
		Result string  `json:"compact_result"`
		Error  string  `json:"compact_error"`
	}
	if json.Unmarshal(raw, &s) != nil {
		return
	}
	switch {
	case s.Status != nil && *s.Status == statusCompacting:
		if !fx.m.tail.Compaction().Open() {
			fx.startCompaction(chatlog.NoticeCompacting, chatlog.Compaction{Trigger: fx.trigger()})
		}
	case s.Result == compactSucceeded:
		fx.endCompaction(chatlog.NoticeCompacted, "")
	case s.Result == compactFailed && fx.m.tail.Compaction().Open():
		fx.endCompaction(chatlog.NoticeCompactionFailed, s.Error)
	case s.Result == compactFailed:
		fx.startCompaction(chatlog.NoticeCompactionFailed, chatlog.Compaction{Trigger: fx.trigger(), Message: s.Error})
	}
}

func (fx *effects) compactBoundary(raw json.RawMessage) {
	var b struct {
		Metadata struct {
			Trigger string `json:"trigger"`
			Before  int64  `json:"pre_tokens"`
			After   int64  `json:"post_tokens"`
		} `json:"compact_metadata"`
	}
	_ = json.Unmarshal(raw, &b)
	sized := func(c chatlog.Compaction) chatlog.Compaction {
		c.Before, c.After = b.Metadata.Before, b.Metadata.After
		if b.Metadata.Trigger == compactTriggerUser && (c.Trigger == "" || c.Trigger == chatlog.CompactFull) {
			c.Trigger = chatlog.CompactRequest
		}
		return c
	}
	if c := fx.m.tail.Compaction(); c.Open() || unsized(c) {
		fx.m.tail.SetCompaction(fx.st.SetCompaction(c, chatlog.NoticeCompacted, sized(c.Of())))
		return
	}
	fx.startCompaction(chatlog.NoticeCompacted, sized(chatlog.Compaction{Trigger: fx.trigger()}))
}

func (fx *effects) endCompaction(event chatlog.NoticeEvent, message string) {
	fx.m.tail.SetCompaction(fx.st.EndCompaction(fx.m.tail.Compaction(), event, message))
}

func (fx *effects) closeCompaction() { fx.endCompaction(chatlog.NoticeCompactionFailed, "") }

func (fx *effects) startCompaction(event chatlog.NoticeEvent, of chatlog.Compaction) {
	fx.m.tail.SetCompaction(fx.st.StartCompaction(fx.m.agent.ID, fx.got.End, fx.at(), event, of))
}
