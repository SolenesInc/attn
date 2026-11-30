package main_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/testworld"
)

func printedLines(stdout string) []string {
	if stdout == "" {
		return nil
	}
	return strings.Split(strings.TrimSuffix(stdout, "\n"), "\n")
}

func TestDebugReadersPrintTheLogsTheyAreAskedFor(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	logPath := filepath.Join(s.Dir, "daemon.log")

	missing := s.Attn("debug", "daemon-log")
	if missing.Code != 1 || !strings.Contains(missing.Stderr, "no such file: "+logPath) {
		t.Errorf("debug daemon-log over a missing log exited %d: %s", missing.Code, missing.Stderr)
	}

	stamp := func(ago time.Duration, text string) string {
		return "[" + time.Now().Add(-ago).Format("2006-01-02 15:04:05") + "] INFO: " + text
	}
	orphan := "  continuation of an entry rotated away"
	old := stamp(2*time.Hour, "old entry")
	oldTail := "  continuation of the old entry"
	recent := stamp(30*time.Minute, "recent entry")
	recentTail := "  continuation of the recent entry"
	long := stamp(time.Minute, strings.Repeat("x", 200*1024))
	last := stamp(time.Minute, "last entry without a newline")
	all := []string{orphan, old, oldTail, recent, recentTail, long, last}
	if err := os.WriteFile(logPath, []byte(strings.Join(all, "\n")), 0o600); err != nil {
		t.Fatal(err)
	}

	for _, tc := range []struct {
		name string
		args []string
		want []string
	}{
		{"everything by default", nil, all},
		{"everything with no tail limit", []string{"--tail", "0"}, all},
		{"everything with a negative tail", []string{"--tail", "-1"}, all},
		{"the last lines", []string{"--tail", "2"}, []string{long, last}},
		{"entries since a cutoff with their continuations", []string{"--since", "1h"}, []string{recent, recentTail, long, last}},
		{"no continuation without an entry before it", []string{"--since", "3h"}, all[1:]},
		{"lines matching a regexp", []string{"--grep", "rec.nt"}, []string{recent, recentTail}},
		{"filters combined", []string{"--since", "1h", "--grep", "entry", "--tail", "1"}, []string{last}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r := s.Attn(append([]string{"debug", "daemon-log"}, tc.args...)...)
			if r.Code != 0 {
				t.Fatalf("exited %d: %s", r.Code, r.Stderr)
			}
			if got := printedLines(r.Stdout); !slices.Equal(got, tc.want) {
				t.Errorf("printed %d lines, want %d:\n%.400s", len(got), len(tc.want), r.Stdout)
			}
		})
	}

	for _, tc := range []struct {
		name   string
		args   []string
		stderr string
	}{
		{"an invalid regexp", []string{"--grep", "("}, "invalid --grep pattern"},
		{"an invalid duration", []string{"--since", "soon"}, `invalid --since duration "soon"`},
		{"a stray argument", []string{"everything"}, "unexpected arguments"},
	} {
		t.Run("refuses "+tc.name, func(t *testing.T) {
			r := s.Attn(append([]string{"debug", "daemon-log"}, tc.args...)...)
			if r.Code != 2 || !strings.Contains(r.Stderr, tc.stderr) || r.Stdout != "" {
				t.Errorf("exited %d with stdout %q and stderr %q, want 2 and %q", r.Code, r.Stdout, r.Stderr, tc.stderr)
			}
		})
	}

	t.Run("input exports only complete input records", func(t *testing.T) {
		if runtime.GOOS != "linux" {
			t.Skip("the frontend debug directory sits under the real home outside Linux, where XDG_DATA_HOME does not move it")
		}
		dataHome := filepath.Join(s.Dir, "xdg")
		env := []string{"XDG_DATA_HOME=" + dataHome}

		missing := s.Run(testworld.Invocation{Args: []string{"debug", "input"}, Env: env})
		_, diagnostics, found := strings.Cut(strings.TrimSpace(missing.Stderr), "no such file: ")
		if missing.Code != 1 || !found || !strings.HasPrefix(diagnostics, dataHome+string(filepath.Separator)) || filepath.Base(diagnostics) != "terminal-diagnostics.jsonl" {
			t.Fatalf("debug input over a missing log exited %d: %s", missing.Code, missing.Stderr)
		}

		input := `{"kind":"input","runtimeId":"one","counts":{"keydown:composing":2}}`
		records := []string{
			`{"kind":"paint","context":{"kind":"input"},"text":"private terminal output"}`,
			input,
			`{"kind":"input","truncated":`,
			`not json`,
		}
		if err := os.MkdirAll(filepath.Dir(diagnostics), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(diagnostics, []byte(strings.Join(records, "\n")+"\n"), 0o600); err != nil {
			t.Fatal(err)
		}
		r := s.Run(testworld.Invocation{Args: []string{"debug", "input", "--tail", "0"}, Env: env})
		if got := printedLines(r.Stdout); r.Code != 0 || !slices.Equal(got, []string{input}) {
			t.Errorf("debug input exited %d and exported %q, want only the complete input record", r.Code, got)
		}
	})
}

func TestDebugAttentionPrintsEveryLogEntryKind(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	at := time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC)
	stamp := at.Local().Format(time.DateTime)
	verdictAt := at
	entries := []attention.LogEntry{
		{Kind: attention.LogVerdict, At: at, Session: "s1", Checkpoint: attention.CheckpointStop, Verdict: attention.Open, Decider: "headless/haiku", Label: attention.LabelUnreadReport, Reason: "fix landed", LatencyMs: 420},
		{Kind: attention.LogSurfaced, At: at, Session: "s1", VerdictAt: &verdictAt, Verdict: attention.Open, Decider: "rule:kept_waiting", Label: attention.LabelStuckWait, Reason: "kept waiting"},
		{Kind: attention.LogMarked, At: at, Session: "s1", VerdictAt: &verdictAt, Verdict: attention.Finished, Decider: "headless/haiku", Label: attention.LabelFinished, Reason: "all done"},
		{Kind: attention.LogUnmarked, At: at, Session: "s1"},
		{Kind: attention.LogFinishedEnded, At: at, Session: "s1"},
		{Kind: attention.LogNotice, At: at, Session: "s1", To: "s1", Checkpoint: attention.CheckpointElapsed20m},
		{Kind: attention.LogWaitEnded, At: at, Session: "s1"},
		{Kind: attention.LogNoticeDeadline, At: at, Session: "s1", To: "caller"},
		{Kind: attention.LogFollowUp, At: at, Session: "s1", VerdictAt: &verdictAt, FollowUp: "settled"},
	}
	var raw []string
	for _, entry := range entries {
		line, err := json.Marshal(entry)
		if err != nil {
			t.Fatal(err)
		}
		raw = append(raw, string(line))
	}
	if err := os.WriteFile(filepath.Join(s.Dir, attention.DecisionLogFile), []byte(strings.Join(raw, "\n")+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}

	r := s.Attn("debug", "attention", "--tail", "0")
	if r.Code != 0 {
		t.Fatalf("debug attention exited %d: %s", r.Code, r.Stderr)
	}
	want := []string{
		stamp + " s1 stop open (unread report) by headless/haiku: fix landed (420 ms)",
		stamp + " s1 surfaced open (stuck wait) by rule:kept_waiting: kept waiting",
		stamp + " s1 marked finished by headless/haiku: all done",
		stamp + " s1 finished mark cleared",
		stamp + " s1 finished check ended",
		stamp + " s1 elapsed_20m notice to s1",
		stamp + " s1 supervised wait ended",
		stamp + " s1 answer window of the notice to caller ran out",
		stamp + " s1 follow-up settled (verdict at " + stamp + ")",
	}
	if got := printedLines(r.Stdout); !slices.Equal(got, want) {
		t.Errorf("debug attention printed:\n%s\nwant:\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
	}
}
