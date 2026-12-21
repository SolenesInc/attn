package chat

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/protocol"
)

var modeNames = map[protocol.ChatPermissionMode]string{
	protocol.ChatPermissionModeAcceptEdits: "Accept edits",
	protocol.ChatPermissionModeAuto:        "Auto",
	protocol.ChatPermissionModeYolo:        "YOLO",
}

func (h *Harness) PermissionMode(ctx context.Context, s harness.SessionID, mode protocol.ChatPermissionMode) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	if offered := h.def.PermissionModes(); !slices.Contains(offered, mode) {
		names := make([]string, len(offered))
		for i, m := range offered {
			names[i] = modeNames[m]
		}
		return fmt.Errorf("%s has no %s: pick %s", h.def.Harness.DisplayName, modeNames[mode], strings.Join(names, " or "))
	}
	id, err := pickID("mode")
	if err != nil {
		return err
	}
	who := author(harness.VoiceUser)
	for {
		head, err := c.log.Head(ctx)
		if err != nil {
			return err
		}
		if to := c.leavesFor(head); to != nil {
			return switching(s, *to)
		}
		current := h.def.PermissionMode(head.Desired.PermissionMode)
		if current == mode {
			return nil
		}
		next := c.desiredFrom(head)
		next.PermissionMode = mode
		notice := chatlog.Notice{Event: chatlog.NoticeInfo, Author: &who, Text: fmt.Sprintf("%s switched from %s to %s", who.Name, modeNames[current], modeNames[mode]), At: c.Now()}
		_, err = c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: id, Data: notice}}, Desired: &next, DesiredExpectedGen: &head.DesiredGen})
		if errors.Is(err, chatlog.ErrConflict) {
			continue
		}
		return err
	}
}

func (s *Step) PermissionMode() protocol.ChatPermissionMode {
	return s.chat.h.def.PermissionMode(s.Desired.PermissionMode)
}

// SyncPermissionMode puts the agent in the chat's mode when it is not there, also while it works: ask sends the
// agent's own word for the mode.
func (s *Step) SyncPermissionMode(ask func(agentMode string) error) error {
	agentMode := s.chat.h.def.Modes[s.PermissionMode()]
	if agentMode == s.Applied.AgentMode {
		return nil
	}
	applied := s.Applied
	applied.AgentMode = agentMode
	s.SetApplied(applied)
	return ask(agentMode)
}

func (s *Step) PermissionModeRefused(id string, at int64, reason string) {
	text := fmt.Sprintf("%s did not switch to %s: %s", s.chat.h.def.Harness.DisplayName, modeNames[s.PermissionMode()], reason)
	s.Change(chatlog.Add{ID: "mode/" + id, Data: chatlog.Notice{Event: chatlog.NoticeInfo, Text: text, At: at}})
}

func modeAfterSwitch(picked protocol.ChatPermissionMode, to harness.ID) string {
	def, known := chatdef.Of(to)
	if !known {
		return ""
	}
	uses := def.PermissionMode(picked)
	if picked == "" || uses == picked {
		return ""
	}
	return fmt.Sprintf(". %s has no %s, so this chat uses %s", def.Harness.DisplayName, modeNames[picked], modeNames[uses])
}
