package streamjson

import (
	"cmp"
	"encoding/json"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
)

type wireSlashCommand struct {
	Name            string `json:"name"`
	Description     string `json:"description"`
	MenuDescription string `json:"menuDescription"`
	ArgumentHint    string `json:"argumentHint"`
}

const (
	compactCommand       = "compact"
	infoInTranscriptOnly = "info"
)

func (fx *effects) initModel(id string, effort *string) {
	if id == "" || fx.s.Switching != nil {
		return
	}
	applied := fx.st.Applied
	cfg := configOf(fx.st.Head.AgentConfig)
	converged := applied.DesiredGen == fx.st.Head.DesiredGen
	if applied.Model == "" {
		applied.Model = id
		if effort != nil && *effort != "" && applied.Effort == "" {
			applied.Effort = *effort
		}
		fx.s.Model, fx.dirty = model{ID: applied.Model, Effort: applied.Effort}, true
		fx.st.SetApplied(applied)
		if converged && fx.st.Desired.Model == "" {
			fx.settleModel(applied.Model, cmp.Or(fx.st.Desired.Effort, applied.Effort), "")
		}
		return
	}
	changed := false
	if id != applied.Model && cfg.Aliases[applied.Model] != id {
		applied.Model, changed = id, true
	}
	if effort != nil && *effort != "" && *effort != applied.Effort {
		applied.Effort, changed = *effort, true
	}
	if !changed {
		return
	}
	fx.s.Model, fx.dirty = model{ID: applied.Model, Effort: applied.Effort}, true
	fx.st.SetApplied(applied)
	if converged {
		fx.settleModel(applied.Model, applied.Effort, "")
	}
}

func (fx *effects) notice(m claudesdk.Message) bool {
	switch m.Kind() {
	case "system/status":
		fx.compactionStatus(m.Raw)
	case "system/compact_boundary":
		fx.compactBoundary(m.Raw)
	case "system/commands_changed":
		var changed struct {
			Commands []wireSlashCommand `json:"commands"`
		}
		if json.Unmarshal(m.Raw, &changed) == nil {
			fx.setCommands(changed.Commands)
		}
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

func (fx *effects) setCommands(raw []wireSlashCommand) {
	cmds := make([]chatlog.SlashCommand, 0, len(raw))
	for _, c := range raw {
		name := strings.TrimPrefix(strings.TrimSpace(c.Name), "/")
		if name == "" || strings.HasPrefix(name, "__") {
			continue
		}
		desc := strings.TrimSpace(c.MenuDescription)
		if desc == "" {
			desc = strings.TrimSpace(c.Description)
		}
		cmds = append(cmds, chatlog.SlashCommand{
			Name:        name,
			Description: desc,
			Hint:        strings.TrimSpace(c.ArgumentHint),
		})
	}
	if slices.Equal(fx.m.view.commands, cmds) {
		return
	}
	id := "cmds/" + fx.m.agent.ID + "/" + strconv.FormatInt(fx.got.End, 10)
	if fx.got.End == 0 {
		id = "cmds/" + fx.m.agent.ID + "/init/" + strconv.FormatInt(fx.st.Head.Position, 10)
	}
	fx.st.Change(chatlog.Add{ID: id, Data: chatlog.Notice{
		Event:    chatlog.NoticeCommands,
		Commands: &chatlog.SlashCommands{Harness: string(fx.m.h.def.ID()), Items: cmds},
		At:       fx.at(),
	}})
	fx.m.view.commands = cmds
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
