package attention

import (
	"context"
	"time"
)

type Failure string

const (
	FailureHeadlessOff    Failure = "headless_tasks_off"
	FailureHarness        Failure = "harness"
	FailureUnusableAnswer Failure = "unusable_answer"
	FailureUnavailable    Failure = "unavailable"
	FailureRejected       Failure = "rejected"
)

type Supervisor struct {
	Brout    func(context.Context, Facts) (Verdict, error)
	Headless func(context.Context, Facts) (Verdict, error)
}

func (s Supervisor) Judge(ctx context.Context, f Facts) Verdict {
	if v := Rules(f); v.Kind != Unsure {
		return v
	}
	started := time.Now()
	var fallback Verdict
	if s.Brout != nil {
		v, err := s.Brout(ctx, f)
		if err == nil {
			v.Latency = time.Since(started)
			return v
		}
		fallback = Verdict{Fallback: v.Failure, FallbackReason: err.Error()}
	}
	v, err := s.Headless(ctx, f)
	if err != nil {
		v = Verdict{Kind: Quiet, Decider: DeciderNone, Reason: err.Error(), Failure: v.Failure}
	}
	v.Fallback, v.FallbackReason = fallback.Fallback, fallback.FallbackReason
	v.Latency = time.Since(started)
	return v
}
