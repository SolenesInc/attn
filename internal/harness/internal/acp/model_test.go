package acp

import (
	"context"
	"path/filepath"
	"testing"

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
			cModel := chatlog.Model{Harness: "c", ID: "c-model"}
			batch := chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: "model/c", Data: chatlog.Notice{Event: chatlog.NoticeModel, Model: &cModel}}}}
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
			now, err := chat.ModelOf(ctx, c)
			if err != nil {
				t.Fatal(err)
			}
			if now == nil || *now != cModel {
				t.Fatalf("chat model after refused Model = %+v, want %+v unchanged", now, cModel)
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
			bNotice := chatlog.Model{Harness: "b", ID: "b-only-model", Asked: true}
			if _, err := c.Commit(ctx, chatlog.Batch{
				AgentConfig: tc.config,
				Leaving:     &leaving,
				Entries:     []chatlog.Change{chatlog.Add{ID: "model/b", Data: chatlog.Notice{Event: chatlog.NoticeModel, Model: &bNotice}}},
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
			now, err := chat.ModelOf(ctx, c)
			if err != nil {
				t.Fatal(err)
			}
			want := chatlog.Model{Harness: "a", ID: tc.wantModel, Effort: "high", Asked: true}
			if now == nil || *now != want {
				t.Fatalf("chat model after cancel = %+v, want %+v", now, want)
			}
		})
	}
}
