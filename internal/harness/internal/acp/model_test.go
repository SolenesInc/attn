package acp

import (
	"context"
	"encoding/json"
	"path/filepath"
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

func (modelTestSessions) BotChatShows(harness.SessionID) string             { return "" }
func (modelTestSessions) InstructionsVersion(harness.SessionID, string) int { return 0 }
func (modelTestSessions) BotNotes(_ context.Context, _ harness.SessionID, told harness.BotTold) ([]string, harness.BotTold) {
	return nil, told
}

func (h modelTestHost) Sessions() harness.HostSessions { return modelTestSessions{} }

func (h modelTestHost) ChatTools(harness.SessionID, string) (harness.AgentTools, bool) {
	return harness.AgentTools{}, false
}

func (h modelTestHost) PluginMCPServers() []harness.MCPServer { return nil }

func (h modelTestHost) Clock() harness.Clock { return h.clock }

func (h modelTestHost) Life() harness.Life { return reconcileACPLife{ctx: context.Background()} }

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

func TestACPMergeCallNormalizesMCPAndMultiFrameReadFirstLine(t *testing.T) {
	str := func(s string) *string { return &s }
	num := func(n int) *int { return &n }

	cases := []struct {
		name          string
		frames        []acpconn.ToolCall
		wantServer    string
		wantTitle     string
		wantSubject   string
		wantFirstLine int
		wantText      string
	}{
		{
			name: "mcp title normalized while subject preserved",
			frames: []acpconn.ToolCall{
				{Kind: str(acpconn.ToolOther), Title: str("mcp__attn__seed_show"), Status: str(acpconn.ToolInProgress), RawInput: json.RawMessage(`{"path":"docs/a.md"}`)},
				{Status: str(acpconn.ToolCompleted)},
			},
			wantServer:  "attn",
			wantTitle:   "seed_show",
			wantSubject: "docs/a.md",
		},
		{
			name: "non-mcp other tool leaves server empty",
			frames: []acpconn.ToolCall{
				{Kind: str(acpconn.ToolOther), Title: str("custom_tool"), Status: str(acpconn.ToolCompleted)},
			},
			wantTitle: "custom_tool",
		},
		{
			name: "multi-frame read preserves FirstLine from initial Locations when Content arrives later",
			frames: []acpconn.ToolCall{
				{Kind: str(acpconn.ToolRead), Status: str(acpconn.ToolInProgress), Locations: []acpconn.ToolLocation{{Path: "main.go", Line: num(42)}}},
				{Status: str(acpconn.ToolCompleted), Content: []acpconn.ToolCallContent{{Type: "content", Content: &acpconn.ContentBlock{Type: "text", Text: "func main() {}"}}}},
			},
			wantSubject:   "main.go",
			wantFirstLine: 42,
			wantText:      "func main() {}",
		},
		{
			name: "single-frame read with Locations and Content",
			frames: []acpconn.ToolCall{
				{Kind: str(acpconn.ToolRead), Status: str(acpconn.ToolCompleted), Locations: []acpconn.ToolLocation{{Path: "lib.go", Line: num(15)}}, Content: []acpconn.ToolCallContent{{Type: "content", Content: &acpconn.ContentBlock{Type: "text", Text: "package lib"}}}},
			},
			wantSubject:   "lib.go",
			wantFirstLine: 15,
			wantText:      "package lib",
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			var call chatlog.Call
			for i := range tc.frames {
				mergeCall(&call, &tc.frames[i], int64(1000+i))
			}
			if call.Server != tc.wantServer || call.Title != tc.wantTitle || call.Subject != tc.wantSubject || call.Output.FirstLine != tc.wantFirstLine || call.Output.Text != tc.wantText {
				t.Fatalf("merged = {Server:%q Title:%q Subject:%q FirstLine:%d Text:%q}, want {Server:%q Title:%q Subject:%q FirstLine:%d Text:%q}",
					call.Server, call.Title, call.Subject, call.Output.FirstLine, call.Output.Text,
					tc.wantServer, tc.wantTitle, tc.wantSubject, tc.wantFirstLine, tc.wantText)
			}
		})
	}
}
