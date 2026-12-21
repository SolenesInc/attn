package streamjson

import (
	"encoding/json"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

var toolKinds = map[string]chatlog.ToolKind{
	"Bash":          chatlog.ToolExecute,
	"Read":          chatlog.ToolRead,
	"Edit":          chatlog.ToolEdit,
	"MultiEdit":     chatlog.ToolEdit,
	"Write":         chatlog.ToolEdit,
	"NotebookEdit":  chatlog.ToolEdit,
	"Grep":          chatlog.ToolSearch,
	"Glob":          chatlog.ToolSearch,
	"LS":            chatlog.ToolSearch,
	"WebSearch":     chatlog.ToolSearch,
	"WebFetch":      chatlog.ToolFetch,
	"Agent":         chatlog.ToolAgent,
	"Task":          chatlog.ToolAgent,
	"TodoWrite":     chatlog.ToolPlan,
	"EnterPlanMode": chatlog.ToolPlan,
	"ExitPlanMode":  chatlog.ToolPlan,
}

func toolKind(name string) chatlog.ToolKind {
	if kind, ok := toolKinds[name]; ok {
		return kind
	}
	return chatlog.ToolOther
}

func parseMCPName(name string) (server, tool string, ok bool) {
	rest, found := strings.CutPrefix(name, "mcp__")
	if !found {
		return "", "", false
	}
	server, tool, found = strings.Cut(rest, "__")
	if !found || server == "" || tool == "" {
		return "", "", false
	}
	return server, tool, true
}

func newCall(name string, started int64, parent string) chatlog.Call {
	call := chatlog.Call{Tool: toolKind(name), Name: name, Status: chatlog.CallRunning, Started: started, Parent: parent}
	if server, tool, ok := parseMCPName(name); ok {
		call.Server, call.Title = server, tool
	}
	return call
}

func callID(agent, toolUse string) string { return "c/" + agent + "/" + toolUse }

func (fx *effects) callStarted(id, name string) {
	if id == "" {
		return
	}
	if _, known := fx.call(id); !known {
		fx.putCall(id, newCall(name, fx.at(), ""), false)
	}
}

func (fx *effects) callInput(id, name string, input json.RawMessage, parent string) {
	if id == "" {
		return
	}
	call, known := fx.call(id)
	if !known {
		call = newCall(name, fx.at(), parent)
	}
	if len(input) > 0 && string(input) != "{}" {
		call.Input = input
		call.Subject = chat.Subject(input)
		call.Diff = diffOf(name, input)
	}
	fx.putCall(id, call, known)
}

func diffOf(name string, input json.RawMessage) *chatlog.Diff {
	var in struct {
		Old     string `json:"old_string"`
		New     string `json:"new_string"`
		Content string `json:"content"`
	}
	if json.Unmarshal(input, &in) != nil {
		return nil
	}
	switch name {
	case "Edit":
		return chat.Diff(in.Old, in.New)
	case "Write":
		return chat.Diff("", in.Content)
	}
	return nil
}

type toolResult struct {
	Type      string          `json:"type"`
	ToolUseID string          `json:"tool_use_id"`
	Content   json.RawMessage `json:"content"`
	IsError   bool            `json:"is_error"`
}

func (fx *effects) toolResults(u claudesdk.User) {
	var m struct {
		Content json.RawMessage `json:"content"`
	}
	var results []toolResult
	if json.Unmarshal(u.Message, &m) != nil || json.Unmarshal(m.Content, &results) != nil {
		return
	}
	for _, r := range results {
		if r.Type != "tool_result" {
			continue
		}
		call, known := fx.call(r.ToolUseID)
		if !known || call.Task != "" {
			continue
		}
		running := call.Status == chatlog.CallRunning
		call.Status, call.Ended = chatlog.CallDone, fx.at()
		if r.IsError {
			call.Status = chatlog.CallFailed
		}
		text := resultText(r.Content)
		firstLine := 0
		if call.Tool == chatlog.ToolRead && !r.IsError {
			text, firstLine = stripClaudeReadLines(text)
		}
		call.Output = chat.Bound(text, call.Tool == chatlog.ToolExecute)
		call.Output.FirstLine = firstLine
		fx.putCall(r.ToolUseID, call, true)
		if running && call.Status == chatlog.CallDone {
			fx.m.c.ReportTool(call)
		}
	}
}

func stripClaudeReadLines(raw string) (string, int) {
	lines := strings.Split(strings.ReplaceAll(raw, "\r\n", "\n"), "\n")
	if len(lines) == 0 {
		return raw, 0
	}
	trailingEmpty := len(lines) > 1 && lines[len(lines)-1] == ""
	check := lines
	if trailingEmpty {
		check = lines[:len(lines)-1]
	}
	if len(check) == 0 {
		return raw, 0
	}
	stripped := make([]string, 0, len(lines))
	first, expected := 0, 0
	for _, line := range check {
		trimmed := strings.TrimLeft(line, " ")
		digits := 0
		for digits < len(trimmed) && trimmed[digits] >= '0' && trimmed[digits] <= '9' {
			digits++
		}
		if digits == 0 {
			return raw, 0
		}
		n, err := strconv.Atoi(trimmed[:digits])
		if err != nil || n <= 0 {
			return raw, 0
		}
		rest := trimmed[digits:]
		var code string
		switch {
		case strings.HasPrefix(rest, "→"):
			code = strings.TrimPrefix(rest, "→")
		case strings.HasPrefix(rest, "\t"):
			code = strings.TrimPrefix(rest, "\t")
		default:
			return raw, 0
		}
		if first == 0 {
			first, expected = n, n+1
		} else {
			if n != expected {
				return raw, 0
			}
			expected++
		}
		stripped = append(stripped, code)
	}
	if trailingEmpty {
		stripped = append(stripped, "")
	}
	return strings.Join(stripped, "\n"), first
}

func resultText(content json.RawMessage) string {
	var text string
	if json.Unmarshal(content, &text) == nil {
		return text
	}
	var blocks []block
	if json.Unmarshal(content, &blocks) != nil {
		return ""
	}
	var b strings.Builder
	for _, block := range blocks {
		if block.Type == "text" {
			b.WriteString(block.Text)
		}
	}
	return b.String()
}

func (fx *effects) call(toolUse string) (chatlog.Call, bool) {
	id := callID(fx.m.agent.ID, toolUse)
	if call, ok := fx.m.view.calls[id]; ok {
		return call, true
	}
	e, found, err := fx.m.c.Log().Entry(fx.m.h.host.Life().Context(), id)
	if err != nil {
		fx.fail(err)
		return chatlog.Call{}, false
	}
	call, ok := e.Data.(chatlog.Call)
	if found && ok {
		fx.m.view.calls[id] = call
	}
	return call, found && ok
}

func (fx *effects) putCall(toolUse string, call chatlog.Call, known bool) {
	id := callID(fx.m.agent.ID, toolUse)
	if known {
		fx.st.Change(chatlog.Set{ID: id, Data: call})
	} else {
		fx.st.Change(chatlog.Add{ID: id, Data: call})
	}
	fx.m.view.calls[id] = call
}

func (m *mapper) unreturned() []string {
	var ids []string
	for id, call := range m.view.calls {
		if call.Status == chatlog.CallRunning && strings.HasPrefix(id, callID(m.agent.ID, "")) {
			ids = append(ids, id)
		}
	}
	slices.Sort(ids)
	return ids
}

func (m *mapper) observeCall(e chatlog.Entry) {
	if call, ok := e.Data.(chatlog.Call); ok && strings.HasPrefix(e.ID, "c/") {
		m.view.calls[e.ID] = call
	}
}

func (m *mapper) forgetReturned() {
	for id, call := range m.view.calls {
		if call.Status != chatlog.CallRunning {
			delete(m.view.calls, id)
		}
	}
}
