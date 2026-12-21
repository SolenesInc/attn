package daemon

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type headlessCall struct {
	d       *Daemon
	task    headless.Task
	harness harness.ID
	session protocol.SessionID
	profile string
	oneShot harness.OneShot
}

func (d *Daemon) headless(task headless.Task, id harness.ID, session protocol.SessionID) (headlessCall, error) {
	if session == "" {
		return headlessCall{}, errors.New("headless session call requires a session id")
	}
	return d.newHeadlessCall(task, id, session, d.profileOfSession(session))
}

func (d *Daemon) headlessForProfile(task headless.Task, id harness.ID, profile string) (headlessCall, error) {
	if profile == "" {
		return headlessCall{}, store.ErrProfileRequired
	}
	return d.newHeadlessCall(task, id, "", profile)
}

func (d *Daemon) newHeadlessCall(task headless.Task, id harness.ID, session protocol.SessionID, profile string) (headlessCall, error) {
	if !headless.Enabled() {
		d.logf("headless task refused (%s)", task)
		return headlessCall{}, headless.Refusal(string(task))
	}
	oneShot, err := d.oneShot(id)
	if err != nil {
		return headlessCall{}, err
	}
	return headlessCall{d: d, task: task, harness: id, session: session, profile: profile, oneShot: oneShot}, nil
}

func (d *Daemon) profileOfSession(id protocol.SessionID) string {
	if id == "" {
		return ""
	}
	profile, _ := d.store.SessionProfileID(id)
	return profile
}

func (c headlessCall) Run(ctx context.Context, req harness.OneShotRequest) (harness.OneShotResult, error) {
	result, _, err := c.run(ctx, req)
	return result, err
}

func (c headlessCall) run(ctx context.Context, req harness.OneShotRequest) (harness.OneShotResult, protocol.ModelCall, error) {
	req.Profile = c.profile
	started := c.d.clock.Now()
	result, err := c.oneShot.Run(ctx, req)
	took := c.d.clock.Now().Sub(started)
	call := c.d.modelCall(c.task, c.harness, c.session, started, took, req.Model, result, headlessOutcome(ctx, err))
	c.d.keepModelCall(c.profile, call)
	return result, call, err
}

func headlessOutcome(ctx context.Context, err error) protocol.ModelCallOutcome {
	switch {
	case err == nil:
		return protocol.ModelCallOutcomeAnswered
	case errors.Is(ctx.Err(), context.DeadlineExceeded):
		return protocol.ModelCallOutcomeLimit
	case ctx.Err() != nil:
		return protocol.ModelCallOutcomeStopped
	}
	return protocol.ModelCallOutcomeFailed
}

func (c headlessCall) answer(ctx context.Context, req harness.OneShotRequest) (harness.OneShotResult, error) {
	req.Profile = c.profile
	return c.oneShot.Run(ctx, req)
}

func (c headlessCall) answerOnSpare(ctx context.Context, spare *readySpare, req harness.OneShotRequest) (harness.OneShotResult, error) {
	req.Profile = c.profile
	return spare.Answer(ctx, req)
}

func (d *Daemon) modelCall(task headless.Task, id harness.ID, session protocol.SessionID, at time.Time, took time.Duration, model string, result harness.OneShotResult, outcome protocol.ModelCallOutcome) protocol.ModelCall {
	if result.Model != "" {
		model = result.Model
	}
	usage := result.Usage
	call := protocol.ModelCall{
		At:        store.ModelCallTime(at),
		Task:      string(task),
		Harness:   id,
		Model:     model,
		TookMs:    int(took.Milliseconds()),
		TokensIn:  usage.In,
		TokensOut: usage.Out,
		Outcome:   outcome,
	}
	if session != "" {
		call.SessionID = protocol.Ptr(session)
	}
	if usage.ModelTime > 0 {
		call.ModelMs = protocol.Ptr(int(usage.ModelTime.Milliseconds()))
	}
	call.CostUsd, call.UsdSource = d.modelCallCost(model, usage)
	return call
}

func (d *Daemon) answersOneShot(id harness.ID) bool {
	_, err := d.oneShot(id)
	return err == nil
}

func (d *Daemon) oneShot(id harness.ID) (harness.OneShot, error) {
	h, err := d.harness(id)
	if err != nil {
		return nil, err
	}
	if oneShot, ok := harness.As[harness.OneShot](h.Adapter(harness.Terminal)); ok {
		return oneShot, nil
	}
	return nil, fmt.Errorf("agent %s does not support headless tasks", id)
}
