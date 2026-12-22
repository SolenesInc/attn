package streamjson

import (
	"cmp"
	"encoding/json"
	"slices"
	"strconv"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

const subagentTask = "local_agent"

type taskFrame struct {
	TaskID    string `json:"task_id"`
	ToolUseID string `json:"tool_use_id"`
	TaskType  string `json:"task_type"`
	Status    string `json:"status"`
	Summary   string `json:"summary"`
	Reason    string `json:"reason"`
	Usage     *struct {
		DurationMs int64 `json:"duration_ms"`
	} `json:"usage"`
}

var taskEnds = map[string]chatlog.CallStatus{
	"completed": chatlog.CallDone,
	"failed":    chatlog.CallFailed,
	"stopped":   chatlog.CallInterrupted,
}

var taskEndWords = map[string]string{
	"completed": "finished",
	"failed":    "failed",
	"stopped":   "stopped",
}

func (fx *effects) task(m claudesdk.Message) bool {
	var f taskFrame
	switch m.Kind() {
	case "system/task_started", "system/task_progress", "system/task_notification":
		if json.Unmarshal(m.Raw, &f) != nil {
			return true
		}
	default:
		return false
	}
	switch m.Kind() {
	case "system/task_started":
		fx.subagentStarted(f)
	case "system/task_progress":
		fx.subagentProgress(m)
	case "system/task_notification":
		fx.background(f)
		fx.subagentEnded(f)
	}
	return true
}

func (fx *effects) subagentStarted(f taskFrame) {
	if f.TaskType != subagentTask || f.ToolUseID == "" {
		return
	}
	call, known := fx.call(f.ToolUseID)
	if !known {
		return
	}
	call.Task, call.Status, call.Ended = f.TaskID, chatlog.CallRunning, 0
	fx.putCall(f.ToolUseID, call, true)
}

func (fx *effects) subagentProgress(m claudesdk.Message) {
	var f struct {
		ToolUseID string `json:"tool_use_id"`
		Summary   string `json:"summary"`
	}
	if json.Unmarshal(m.Raw, &f) != nil || f.Summary == "" {
		return
	}
	call, known := fx.subagentCall(f.ToolUseID)
	if !known || call.Status != chatlog.CallRunning || call.Title == f.Summary {
		return
	}
	call.Title = f.Summary
	fx.putCall(f.ToolUseID, call, true)
}

func (fx *effects) subagentEnded(f taskFrame) {
	call, known := fx.subagentCall(f.ToolUseID)
	status, ends := taskEnds[f.Status]
	if !known || !ends || call.Status != chatlog.CallRunning {
		return
	}
	call.Status, call.Ended = status, fx.at()
	if f.Usage != nil && f.Usage.DurationMs > 0 {
		call.Ended = call.Started + f.Usage.DurationMs
	}
	if f.Summary != "" {
		call.Output = chat.Bound(f.Summary, false)
	}
	fx.putCall(f.ToolUseID, call, true)
}

func (fx *effects) subagentCall(toolUse string) (chatlog.Call, bool) {
	if toolUse == "" {
		return chatlog.Call{}, false
	}
	call, known := fx.call(toolUse)
	return call, known && call.Task != ""
}

// background notes, before the turn Claude starts by itself, which work it left in the background ended.
func (fx *effects) background(f taskFrame) {
	words, ends := taskEndWords[f.Status]
	if fx.m.turn.Open || !ends || f.Reason != "" {
		return
	}
	what := fx.taskDescription(f)
	if what == "" {
		return
	}
	id := "task/" + fx.m.agent.ID + "/" + strconv.FormatInt(fx.got.End, 10)
	fx.st.Change(chatlog.Add{ID: id, Data: chatlog.Notice{Event: chatlog.NoticeBackground, Text: what + " " + words, At: fx.at()}})
}

var backgroundKinds = map[string]chatlog.BackgroundKind{
	"local_bash": chatlog.BackgroundCommand,
	subagentTask: chatlog.BackgroundAgent,
}

func (fx *effects) inBackground() []chatlog.BackgroundTask {
	if fx.exit != nil {
		return nil
	}
	var running []chatlog.BackgroundTask
	for _, t := range fx.s.Core.Tasks() {
		if t.Ambient {
			continue
		}
		running = append(running, chatlog.BackgroundTask{ID: t.ID, Kind: cmp.Or(backgroundKinds[t.Type], chatlog.BackgroundOther), Description: t.Description, Started: t.StartTime})
	}
	slices.SortStableFunc(running, func(a, b chatlog.BackgroundTask) int { return cmp.Compare(a.Started, b.Started) })
	return running
}

func (fx *effects) taskDescription(f taskFrame) string {
	for _, t := range fx.s.Core.Tasks() {
		if t.ID == f.TaskID && t.Description != "" {
			return t.Description
		}
	}
	if call, known := fx.call(f.ToolUseID); known && f.ToolUseID != "" && call.Subject != "" {
		return call.Subject
	}
	return f.Summary
}

// parentOf is the call entry a subagent's call goes under: the call that started the subagent, or, for a subagent a
// subagent started, the call that started the first.
func (fx *effects) parentOf(toolUse string) string {
	if call, known := fx.call(toolUse); known && call.Parent != "" {
		return call.Parent
	}
	return callID(fx.m.agent.ID, toolUse)
}
