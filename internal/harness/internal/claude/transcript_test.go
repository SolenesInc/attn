package claude

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harness"
)

func TestAStopIsClassifiedOnlyFromATurnWrittenBeforeTheClassificationBegan(t *testing.T) {
	began := time.Date(2026, 12, 20, 22, 41, 41, 746_000_000, time.UTC)
	stamp := func(offset time.Duration) string { return began.Add(offset).Format(time.RFC3339Nano) }
	earlier := `{"type":"user","timestamp":"` + stamp(-3*time.Second) + `","message":{"role":"user","content":"anything to land?"}}
{"type":"assistant","uuid":"turn-1","timestamp":"` + stamp(-2*time.Second) + `","message":{"role":"assistant","content":[{"type":"text","text":"Should I land this?"}]}}
`
	later := `{"type":"user","timestamp":"` + stamp(100*time.Millisecond) + `","message":{"role":"user","content":"next"}}
{"type":"assistant","uuid":"turn-2","timestamp":"` + stamp(200*time.Millisecond) + `","message":{"role":"assistant","content":[{"type":"text","text":"Released after mute expired."}]}}
`
	flushedLate := `{"type":"user","timestamp":"` + stamp(-100*time.Millisecond) + `","message":{"role":"user","content":"rename it"}}
{"type":"assistant","uuid":"turn-3","timestamp":"` + stamp(50*time.Millisecond) + `","message":{"role":"assistant","content":[{"type":"text","text":"Keep the old import path?"}]}}
`
	longAgo := `{"type":"user","timestamp":"` + stamp(-time.Hour-time.Second) + `","message":{"role":"user","content":"anything to land?"}}
{"type":"assistant","uuid":"turn-0","timestamp":"` + stamp(-time.Hour) + `","message":{"role":"assistant","content":[{"type":"text","text":"Should I land this?"}]}}
`
	unjudgedAfter := func(offset time.Duration) harness.UnjudgedReplies {
		return harness.UnjudgedReplies{After: began.Add(offset), Before: began.Add(-time.Second)}
	}
	for _, c := range []struct {
		name       string
		transcript string
		classified string
		unjudged   harness.UnjudgedReplies
		want       string
		wantErr    error
	}{
		{name: "a reply from long before it began", transcript: longAgo, wantErr: harness.ErrNoNewAssistantTurn},
		{name: "a reply from long before it began that no earlier daemon judged", transcript: longAgo, unjudged: unjudgedAfter(-2 * time.Hour), want: "Should I land this?"},
		{name: "a reply an earlier daemon judged", transcript: earlier, unjudged: unjudgedAfter(-2 * time.Second), wantErr: harness.ErrNoNewAssistantTurn},
		{name: "the turn that ended before it began", transcript: earlier, want: "Should I land this?"},
		{name: "a reply flushed after the stop hook for a turn started before it", transcript: flushedLate, want: "Keep the old import path?"},
		{name: "a turn written after it began, the earlier one already classified", transcript: earlier + later, classified: "turn-1", wantErr: harness.ErrNoNewAssistantTurn},
		{name: "a turn written after it began, the earlier one unclassified", transcript: earlier + later, wantErr: harness.ErrNoNewAssistantTurn},
	} {
		t.Run(c.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "transcript.jsonl")
			if err := os.WriteFile(path, []byte(c.transcript), 0o644); err != nil {
				t.Fatal(err)
			}
			got, err := claudeHarness{}.LastAssistant(t.Context(), path, 500, harness.VerdictAsk{At: began, JudgedTurn: c.classified, Unjudged: c.unjudged})
			if !errors.Is(err, c.wantErr) || got.Text != c.want {
				t.Fatalf("LastAssistant = %q, %v; want %q, %v", got.Text, err, c.want, c.wantErr)
			}
		})
	}
}
