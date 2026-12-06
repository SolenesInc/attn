package claude

import (
	"encoding/json"
	"net/http"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	claudeTaskRunning = "running"
	claudeTaskMonitor = "monitor"
)

type claudeModTurnEnd struct {
	Terminal        harness.TerminalID `json:"terminal"`
	TranscriptPath  string             `json:"transcript_path"`
	BackgroundTasks []map[string]any   `json:"background_tasks"`
	SessionCrons    []json.RawMessage  `json:"session_crons"`
}

func (m *claudeMod) serveStop(w http.ResponseWriter, r *http.Request) {
	var end claudeModTurnEnd
	if err := json.NewDecoder(r.Body).Decode(&end); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	if end.Terminal == "" {
		http.Error(w, "terminal is required", http.StatusBadRequest)
		return
	}
	running := end.runningTasks()
	m.host.Logf("claude mod: terminal %s reported its turn's end: running_tasks=%d session_crons=%d", end.Terminal, len(running), len(end.SessionCrons))
	m.host.Sessions().StopHookReported(end.Terminal, end.TranscriptPath, running, len(end.SessionCrons))
	w.WriteHeader(http.StatusNoContent)
}

func (end claudeModTurnEnd) runningTasks() []protocol.BackgroundTask {
	var running []protocol.BackgroundTask
	for _, task := range end.BackgroundTasks {
		field := func(name string) *string {
			text, _ := task[name].(string)
			if text = strings.TrimSpace(text); text == "" {
				return nil
			}
			return &text
		}
		if !strings.EqualFold(protocol.Deref(field("status")), claudeTaskRunning) {
			continue
		}
		kind, wakes := field("type"), protocol.BackgroundTaskWakeExit
		if protocol.Deref(kind) == claudeTaskMonitor {
			wakes = protocol.BackgroundTaskWakeEachEvent
		}
		running = append(running, protocol.BackgroundTask{
			ID: field("id"), Kind: kind, Description: field("description"), Command: field("command"), AgentType: field("agent_type"),
			Name: field("name"), Server: field("server"), Tool: field("tool"), Wakes: &wakes,
		})
	}
	return running
}
