package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestAnAgentCannotChangeTheOnboardingOfAnotherProfile(t *testing.T) {
	p := newTwoProfileTools(t)
	cli := p.w.Client()
	before, err := cli.WithGardenProfile(p.side.ID, "").Onboarding(protocol.OnboardingActionShow)
	if err != nil {
		t.Fatal(err)
	}
	var onboarded protocol.OnboardingResult
	if err := cli.WithGardenProfile(p.side.ID, "").RunCommand("onboarding done", protocol.SessionID(p.here), struct{}{}, &onboarded); err == nil {
		t.Errorf("onboarding done naming the side profile from a session of the other answered %+v", onboarded)
	}
	p.mine.mustCall(t, "onboarding_done", map[string]any{})
	after, err := cli.WithGardenProfile(p.side.ID, "").Onboarding(protocol.OnboardingActionShow)
	if err != nil || protocol.Deref(after.Pending) != protocol.Deref(before.Pending) {
		t.Errorf("the side profile's onboarding went from %v to %+v, %v; want it untouched", protocol.Deref(before.Pending), after, err)
	}
}
