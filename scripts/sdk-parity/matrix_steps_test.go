package main

import (
	"context"
	"errors"
	"maps"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestSlowScenariosRunBesideTheRestOfTheMatrixAndAreReportedAfterIt(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		takes := map[string]time.Duration{"slow/ten-minutes": 10 * time.Minute, "slow/one-minute": time.Minute}
		check := func(_ context.Context, name string) *finding {
			time.Sleep(max(takes[name], time.Second))
			found := &finding{scenario: name, reference: &sdkparity.Recording{}}
			found.say("%s", name)
			if name == "slow/one-minute" {
				found.fail("%s differs", name)
			}
			return found
		}
		references := map[string]sdkparity.Recording{}
		step := func(names ...string) *matrixStep { return newMatrixStep("a step", names, check, references) }
		var out strings.Builder
		report := &matrixReport{w: &out}
		started := time.Now()
		err := report.runBeside(t.Context(), []*matrixStep{step("slow/ten-minutes", "slow/one-minute")},
			[]*matrixStep{step("pinned/a", "pinned/b"), step("player/a")}, []*matrixStep{step("other/a", "other/b", "other/c")})
		if err != nil {
			t.Fatal(err)
		}
		if took := time.Since(started); took != 10*time.Minute {
			t.Errorf("the matrix took %s, want the 10m0s of its slowest scenario", took)
		}
		want := []string{"pinned/a", "pinned/b", "player/a", "other/a", "other/b", "other/c", "slow/one-minute", "FAILED: slow/one-minute differs", "slow/ten-minutes"}
		if got := scenarioLines(out.String()); !slices.Equal(got, want) {
			t.Errorf("the report holds %q, want %q", got, want)
		}
		if want := []string{"slow/one-minute differs"}; !slices.Equal(report.failures, want) {
			t.Errorf("the matrix failed on %q, want %q", report.failures, want)
		}
		if len(references) != 8 {
			t.Errorf("the drift step can reuse the reference runs of %v, want all 8", slices.Sorted(maps.Keys(references)))
		}
	})
}

func TestAnInterruptedMatrixStartsNoScenarioThatWaitedAndEndsTheStartedOnes(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		ctx, cancel := context.WithCancelCause(t.Context())
		var mu sync.Mutex
		var startedRuns []string
		running := 0
		check := func(ctx context.Context, name string) *finding {
			mu.Lock()
			startedRuns = append(startedRuns, name)
			running++
			mu.Unlock()
			takes := time.Second
			if strings.HasPrefix(name, "slow/") {
				takes = 10 * time.Minute
			}
			select {
			case <-time.After(takes):
			case <-ctx.Done():
				time.Sleep(time.Second)
			}
			mu.Lock()
			running--
			mu.Unlock()
			found := &finding{scenario: name}
			found.say("%s", name)
			return found
		}
		step := func(names ...string) *matrixStep { return newMatrixStep("a step", names, check, nil) }
		time.AfterFunc(1500*time.Millisecond, func() { cancel(interrupted{signal: syscall.SIGTERM}) })
		var out strings.Builder
		err := (&matrixReport{w: &out}).runBeside(ctx, []*matrixStep{step("slow/a", "slow/b")},
			[]*matrixStep{step("pinned/a", "pinned/b", "pinned/c"), step("player/a")}, []*matrixStep{step("other/a", "other/b", "other/c")})
		if !errors.As(err, new(interrupted)) {
			t.Errorf("the matrix ended with %v, want it interrupted", err)
		}
		if running != 0 {
			t.Errorf("the matrix returned while %d runs were still ending", running)
		}
		slices.Sort(startedRuns)
		if want := []string{"other/a", "other/b", "pinned/a", "pinned/b", "slow/a", "slow/b"}; !slices.Equal(startedRuns, want) {
			t.Errorf("the matrix started %q, want %q", startedRuns, want)
		}
		if got, want := scenarioLines(out.String()), []string{"pinned/a", "other/a"}; !slices.Equal(got, want) {
			t.Errorf("the report holds %q, want what ended before the signal, %q", got, want)
		}
	})
}

func scenarioLines(report string) []string {
	return slices.DeleteFunc(strings.Split(strings.TrimSpace(report), "\n"), func(line string) bool { return strings.HasPrefix(line, "== ") })
}
