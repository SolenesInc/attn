package streamjson

import (
	"encoding/json"
	"strconv"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
)

const (
	compactCommand       = "compact"
	infoInTranscriptOnly = "info"
)

func (fx *effects) initModel(id string, effort *string) {
	want := fx.m.view.model
	if id == "" || fx.s.Switching != nil || want == nil || want.Harness != fx.m.h.def.ID() || want.Asked {
		return
	}
	now, changed := model{ID: want.ID, Effort: want.Effort}, false
	if id != want.ID && configOf(fx.st.Head.AgentConfig).Aliases[want.ID] != id {
		now.ID, changed = id, true
	}
	if effort != nil && *effort != "" && *effort != want.Effort {
		now.Effort, changed = *effort, true
	}
	if changed {
		fx.s.Model, fx.dirty = now, true
		fx.noteModel("")
	}
}

func (fx *effects) notice(m claudesdk.Message) bool {
	switch m.Kind() {
	case "system/compact_boundary":
		fx.note(chatlog.Notice{Event: chatlog.NoticeCompacted, Text: "Claude compacted the context"})
	case "system/informational":
		info, err := m.Informational()
		if err == nil && info.Level != infoInTranscriptOnly && info.ToolUseID.IsZero() && info.Content != "" {
			fx.note(chatlog.Notice{Event: chatlog.NoticeInfo, Text: info.Content})
		}
	case "system/model_refusal_fallback":
		if fallback, ok := m.ModelRefusalFallback(); ok && fallback.Content != "" {
			fx.note(chatlog.Notice{Event: chatlog.NoticeInfo, Text: fallback.Content})
		}
	default:
		return false
	}
	return true
}

func (fx *effects) note(n chatlog.Notice) {
	n.At = fx.at()
	fx.st.Change(chatlog.Add{ID: "n/" + fx.m.agent.ID + "/" + strconv.FormatInt(fx.got.End, 10), Data: n})
}

// compacted is whether a replayed line is the output of /compact, which the compaction notice already shows.
func compacted(raw json.RawMessage) bool {
	var u struct {
		Run struct {
			Command string `json:"command"`
		} `json:"local_command_run"`
	}
	return json.Unmarshal(raw, &u) == nil && u.Run.Command == compactCommand
}
