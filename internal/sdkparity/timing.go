package sdkparity

import (
	"fmt"
	"math"
	"slices"
	"testing"
)

// TimingSlack is how far, in milliseconds, a lifecycle delay in a timing scenario may sit from the recorded run's:
// a window in docs/internal/sdk-contract/lifecycle.md reaches at most one and a half spreads from any reference run,
// 92.9 ms for the widest (lifecycle/close-at-start, stdin end to SIGTERM, spread 61.9 ms).
const TimingSlack = 100.0

// CompareTiming holds a timing scenario's run to the recording's lifecycle: the same lifecycle events, each its
// delay after the event before it within TimingSlack of the recorded delay.
func CompareTiming(t testing.TB, want, got Recording) {
	t.Helper()
	wantNames, wantDelays, _ := LifecycleDelays(want.Wire)
	gotNames, gotDelays, _ := LifecycleDelays(got.Wire)
	if !slices.Equal(wantNames, gotNames) {
		t.Errorf("%s: lifecycle %v, the reference %v", want.Meta.Scenario, gotNames, wantNames)
		return
	}
	for i, name := range wantNames {
		if math.Abs(gotDelays[i]-wantDelays[i]) > TimingSlack {
			t.Errorf("%s: %s %.3f ms later, the reference %.3f ms", want.Meta.Scenario, name, gotDelays[i], wantDelays[i])
		}
	}
}

// Repeat is a signal sent again while the first was pending: the kernel and Go's runtime merge a pending signal, so a
// process sees one or two.
type Repeat struct {
	Name string
	Gap  float64
}

// LifecycleDelays names each lifecycle event (stdin end, a signal, death, exit) by what comes before it in the same
// process and gives its delay after that event in milliseconds. A signal right after the same signal is a Repeat, not
// a step.
func LifecycleDelays(wire []WireEvent) ([]string, []float64, []Repeat) {
	var names []string
	var delays []float64
	var repeats []Repeat
	last := map[int]WireEvent{}
	for _, e := range wire {
		prev, seen := last[e.Proc]
		if seen && e.Dir == DirSignal && prev.Dir == DirSignal && prev.Signal == e.Signal {
			repeats = append(repeats, Repeat{Name: fmt.Sprintf("proc %d: %s", e.Proc, eventName(e)), Gap: e.T - prev.T})
			continue
		}
		last[e.Proc] = e
		if !seen || e.Dir == DirIn || e.Dir == DirOut {
			continue
		}
		names = append(names, fmt.Sprintf("proc %d: %s after %s", e.Proc, eventName(e), eventName(prev)))
		delays = append(delays, e.T-prev.T)
	}
	return names, delays, repeats
}

func eventName(e WireEvent) string {
	switch {
	case e.Dir == DirIn || e.Dir == DirOut:
		if e.Line == nil {
			return e.Dir + " raw line"
		}
		return e.Dir + " " + FrameKind(e.Line)
	case e.Signal != "":
		return e.Dir + " " + e.Signal
	case e.Code != nil:
		return fmt.Sprintf("%s %d", e.Dir, *e.Code)
	}
	return e.Dir
}
