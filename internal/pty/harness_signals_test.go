package pty

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harness"
)

func title(text string) []byte {
	return []byte("\x1b]0;" + text + "\x07")
}

func observeAt(o *harnessSignalObserver, at time.Time, chunks ...[]byte) []Observation {
	var out []Observation
	for _, chunk := range chunks {
		out = append(out, o.Observe(chunk, at)...)
	}
	return out
}

func onlySignal(t *testing.T, got []Observation) Observation {
	t.Helper()
	if len(got) != 1 {
		t.Fatalf("want exactly 1 observation, got %d: %+v", len(got), got)
	}
	return got[0]
}

func TestClaudeTitleHeartbeat(t *testing.T) {
	now := time.Now()
	for _, tc := range []struct {
		name    string
		title   string
		claim   string
		summary string
	}{
		{name: "braille spinner is busy", title: "⠐ Run background sleep command", claim: claimBusy, summary: "Run background sleep command"},
		{name: "another braille frame", title: "⠸ Editing files", claim: claimBusy, summary: "Editing files"},
		{name: "2.1.228 half circle is busy", title: "◐ Run background sleep command", claim: claimBusy, summary: "Run background sleep command"},
		{name: "the other half circle frame", title: "◑ Editing files", claim: claimBusy, summary: "Editing files"},
		{name: "asterisk is not busy", title: "✳ Run background sleep command", claim: claimNotBusy, summary: "Run background sleep command"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			o := newHarnessSignalObserver(harness.TitlesClaude)
			got := onlySignal(t, observeAt(o, now, title(tc.title)))
			if got.Source != SourceHeartbeat || got.Claim != tc.claim {
				t.Fatalf("got %+v, want %s/%s", got, SourceHeartbeat, tc.claim)
			}
			if got.Detail != tc.summary {
				t.Fatalf("detail %q, want %q", got.Detail, tc.summary)
			}
			if !got.At.Equal(now) {
				t.Fatalf("At %s, want %s", got.At, now)
			}
		})
	}
}

func TestClaudeReportsAForeignTitleAsLivenessOnly(t *testing.T) {
	o := newHarnessSignalObserver(harness.TitlesClaude)
	now := time.Now()
	for i, foreign := range []string{"victor@mac: ~", "htop"} {
		got := onlySignal(t, observeAt(o, now.Add(time.Duration(i)*2*time.Second), title(foreign)))
		if got.Claim != claimUnclassified {
			t.Fatalf("title %q claimed %q, want %q", foreign, got.Claim, claimUnclassified)
		}
	}
}
