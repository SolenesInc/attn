package claude

import (
	"encoding/json"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestClaudeModTurnEndReportsRunningTasksAndSessionCrons(t *testing.T) {
	exit := protocol.Ptr(protocol.BackgroundTaskWakeExit)
	eachEvent := protocol.Ptr(protocol.BackgroundTaskWakeEachEvent)
	text := protocol.Ptr[string]
	for _, c := range []struct {
		name    string
		payload string
		running []protocol.BackgroundTask
		crons   int
	}{
		{
			name:    "a running workflow",
			payload: `{"hook_event_name":"Stop","stop_hook_active":false,"background_tasks":[{"id":"wv9p74ip7","type":"workflow","status":"running","name":"hello-parallel"}],"session_crons":[]}`,
			running: []protocol.BackgroundTask{{ID: text("wv9p74ip7"), Kind: text("workflow"), Name: text("hello-parallel"), Wakes: exit}},
		},
		{
			name:    "running tasks that report only their type",
			payload: `{"background_tasks":[{"type":"workflow","status":"running"},{"type":"shell","status":"running"}]}`,
			running: []protocol.BackgroundTask{{Kind: text("workflow"), Wakes: exit}, {Kind: text("shell"), Wakes: exit}},
		},
		{
			name:    "no tasks and no crons",
			payload: `{"hook_event_name":"Stop","stop_hook_active":false,"background_tasks":[],"session_crons":[]}`,
		},
		{
			name:    "neither field reported",
			payload: `{"hook_event_name":"Stop","stop_hook_active":false}`,
		},
		{
			name:    "a completed task is left out and status ignores case",
			payload: `{"background_tasks":[{"type":"workflow","status":"completed"},{"type":"shell","status":"Running"}]}`,
			running: []protocol.BackgroundTask{{Kind: text("shell"), Wakes: exit}},
		},
		{
			name:    "a running task that reports nothing else",
			payload: `{"background_tasks":[{"status":"running"}]}`,
			running: []protocol.BackgroundTask{{Wakes: exit}},
		},
		{
			name:    "a recurring and a one-shot cron",
			payload: `{"session_crons":[{"id":"43f0809f","schedule":"*/30 * * * *","recurring":true,"prompt":"echo recurring-probe"},{"id":"2b1dec68","schedule":"15 9 20 6 *","recurring":false,"prompt":"echo oneshot-probe"}]}`,
			crons:   2,
		},
		{
			name:    "a shell, a subagent and a monitor",
			payload: `{"background_tasks":[{"id":"bzd8fe67e","type":"shell","status":"running","description":"Sleep for 90 seconds in background","command":"sleep 90"},{"id":"a2c193c118d82726c","type":"subagent","status":"running","description":"Run sleep 75 then report completion","agent_type":"general-purpose"},{"id":"m1","type":"monitor","status":"running","server":"ci","tool":"watch"}],"session_crons":[]}`,
			running: []protocol.BackgroundTask{
				{ID: text("bzd8fe67e"), Kind: text("shell"), Description: text("Sleep for 90 seconds in background"), Command: text("sleep 90"), Wakes: exit},
				{ID: text("a2c193c118d82726c"), Kind: text("subagent"), Description: text("Run sleep 75 then report completion"), AgentType: text("general-purpose"), Wakes: exit},
				{ID: text("m1"), Kind: text("monitor"), Server: text("ci"), Tool: text("watch"), Wakes: eachEvent},
			},
		},
	} {
		t.Run(c.name, func(t *testing.T) {
			var end claudeModTurnEnd
			if err := json.Unmarshal([]byte(c.payload), &end); err != nil {
				t.Fatal(err)
			}
			got, err := json.Marshal(end.runningTasks())
			if err != nil {
				t.Fatal(err)
			}
			want, err := json.Marshal(c.running)
			if err != nil {
				t.Fatal(err)
			}
			if string(got) != string(want) {
				t.Errorf("runningTasks = %s, want %s", got, want)
			}
			if len(end.SessionCrons) != c.crons {
				t.Errorf("session crons = %d, want %d", len(end.SessionCrons), c.crons)
			}
		})
	}
}
