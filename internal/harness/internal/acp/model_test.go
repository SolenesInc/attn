package acp

import (
	"context"
	"encoding/json"
	"path/filepath"
	"slices"
	"testing"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type modelTestHost struct {
	harness.Host
	clock *stepclock.Clock
}

func (h modelTestHost) Setting(s *setting.Setting) string {
	if s == setting.ChatAgentsEnabled {
		return "true"
	}
	return ""
}

type modelTestSessions struct{ harness.HostSessions }

func (modelTestSessions) InstructionsVersion(harness.SessionID) int { return 0 }

func (h modelTestHost) Sessions() harness.HostSessions { return modelTestSessions{} }

func (h modelTestHost) ChatTools(harness.SessionID) (harness.AgentTools, bool) {
	return harness.AgentTools{}, false
}

func (h modelTestHost) PluginMCPServers() []harness.MCPServer { return nil }

func (h modelTestHost) Clock() harness.Clock { return h.clock }

func newTestHarness(t *testing.T, id harness.ID, displayName string, log *chatlog.Log) *Harness {
	t.Helper()
	return newHarness(chatdef.Definition{Harness: harness.Harness{ID: id, DisplayName: displayName}}, nil, modelTestHost{clock: stepclock.New()}, chat.Deps{Log: func() (*chatlog.Log, error) { return log, nil }})
}

func TestModelRefusesToCommitWhenAnotherHarnessHoldsTheChat(t *testing.T) {
	for _, withStored := range []bool{false, true} {
		name := "no-stored-inputs"
		if withStored {
			name = "with-stored-inputs"
		}
		t.Run(name, func(t *testing.T) {
			log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { log.Close() })
			ctx := context.Background()
			c := log.Chat("s1")
			if _, held, err := c.Hold(ctx, "c"); err != nil || !held {
				t.Fatalf("c hold = (%v, %v), want held", held, err)
			}
			cDesired := chatlog.Desired{Harness: "c", Model: "c-model"}
			batch := chatlog.Batch{Desired: &cDesired}
			if withStored {
				batch.Inputs = []chatlog.InputChange{chatlog.Take{Input: chatlog.Input{ID: "in-1", Author: chatlog.Author{ID: "u", Name: "u"}, Text: "hi", Turn: harness.Queue}}}
			}
			if _, err := c.Commit(ctx, batch); err != nil {
				t.Fatal(err)
			}

			b := newTestHarness(t, "b", "Harness B", log)
			if _, err := b.Model(ctx, "s1", "b-model", "low"); err == nil {
				t.Fatal("superseded harness Model succeeded, want error")
			}
			head, err := c.Head(ctx)
			if err != nil {
				t.Fatal(err)
			}
			if head.Desired != cDesired {
				t.Fatalf("chat desired after refused Model = %+v, want %+v unchanged", head.Desired, cDesired)
			}
			if withStored {
				stored, err := c.Stored(ctx)
				if err != nil || len(stored) != 1 || stored[0].ID != "in-1" {
					t.Fatalf("stored inputs after refused Model = (%+v, %v), want in-1 untouched", stored, err)
				}
			}
		})
	}
}

func TestModelCancellingAPendingSwitchWithEmptyModelDoesNotCopyTheOtherHarnessesModel(t *testing.T) {
	for _, tc := range []struct {
		name      string
		config    string
		wantModel string
	}{
		{"falls back to current agent config model", `[{"id":"model","category":"model","currentValue":"opus"}]`, "opus"},
		{"empty when agent config has no model", "", ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { log.Close() })
			ctx := context.Background()
			c := log.Chat("s1")
			if _, held, err := c.Hold(ctx, "a"); err != nil || !held {
				t.Fatalf("a hold = (%v, %v), want held", held, err)
			}
			leaving := harness.Choice{Harness: "b", Model: "b-only-model"}
			bDesired := chatlog.Desired{Harness: "b", Model: "b-only-model"}
			if _, err := c.Commit(ctx, chatlog.Batch{
				AgentConfig: tc.config,
				Leaving:     &leaving,
				Desired:     &bDesired,
			}); err != nil {
				t.Fatal(err)
			}

			a := newTestHarness(t, "a", "Harness A", log)
			chosen, err := a.Model(ctx, "s1", "", "high")
			if err != nil {
				t.Fatalf("cancel switch on a: %v", err)
			}
			if chosen != tc.wantModel {
				t.Fatalf("chosen model = %q, want %q", chosen, tc.wantModel)
			}
			head, err := c.Head(ctx)
			if err != nil {
				t.Fatal(err)
			}
			if head.LeavingFor != nil {
				t.Fatalf("head.LeavingFor = %+v, want nil after cancel", head.LeavingFor)
			}
			want := chatlog.Desired{Harness: "a", Model: tc.wantModel, Effort: "high"}
			if head.Desired != want {
				t.Fatalf("chat desired after cancel = %+v, want %+v", head.Desired, want)
			}
		})
	}
}

func TestACPCallNormalizationAndHarnessScopedCommands(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	ctx := context.Background()
	c := log.Chat("s-acp-cmds")
	if _, held, err := c.Hold(ctx, "opencode"); err != nil || !held {
		t.Fatalf("hold = (%v, %v)", held, err)
	}
	want := []chatlog.SlashCommand{
		{Name: "compact", Description: "Summarize context", Hint: "<focus>"},
		{Name: "plan", Description: "Enter plan mode"},
	}
	if _, err := c.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{
		chatlog.Add{ID: "model/1", Data: chatlog.Notice{Event: chatlog.NoticeModel, Model: &chatlog.Model{Harness: "opencode", ID: "m1"}, At: 900}},
		chatlog.Add{ID: "cmds/1", Data: chatlog.Notice{Event: chatlog.NoticeCommands, Commands: &chatlog.SlashCommands{Harness: "opencode", Items: want}, At: 1000}},
	}}); err != nil {
		t.Fatal(err)
	}
	got, err := chat.CommandsOf(ctx, c, "opencode")
	if err != nil || !slices.Equal(got, want) {
		t.Fatalf("CommandsOf(opencode) = (%+v, %v), want %+v", got, err, want)
	}
	if other, err := chat.CommandsOf(ctx, c, "codex"); err != nil || len(other) != 0 {
		t.Fatalf("CommandsOf(codex) = (%+v, %v), want empty", other, err)
	}

	otherKind, mcpTitle, done := acpconn.ToolOther, "mcp__attn__seed_show", acpconn.ToolCompleted
	var mcpCall chatlog.Call
	mergeCall(&mcpCall, &acpconn.ToolCall{
		Kind:     &otherKind,
		Title:    &mcpTitle,
		Status:   &done,
		RawInput: json.RawMessage(`{"path":"docs/a.md"}`),
	}, 3000)
	if mcpCall.Server != "attn" || mcpCall.Title != "seed_show" || mcpCall.Subject != "docs/a.md" {
		t.Fatalf("acp mcp call = %+v, want Server=attn Title=seed_show Subject=docs/a.md", mcpCall)
	}

	readKind, lineNo := acpconn.ToolRead, 15
	var readCall chatlog.Call
	mergeCall(&readCall, &acpconn.ToolCall{
		Kind:      &readKind,
		Status:    &done,
		Locations: []acpconn.ToolLocation{{Path: "main.go", Line: &lineNo}},
		Content:   []acpconn.ToolCallContent{{Type: "content", Content: &acpconn.ContentBlock{Type: "text", Text: "func main() {}"}}},
	}, 3100)
	if readCall.Output.FirstLine != 15 || readCall.Output.Text != "func main() {}" {
		t.Fatalf("acp read call = %+v, want FirstLine=15 Text='func main() {}'", readCall.Output)
	}
}
