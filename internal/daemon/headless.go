package daemon

import (
	"context"
	"fmt"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/protocol"
)

type headlessCall struct {
	task    headless.Task
	harness harness.ID
	session protocol.SessionID
	oneShot harness.OneShot
}

func (d *Daemon) headless(task headless.Task, id harness.ID, session protocol.SessionID) (headlessCall, error) {
	if !headless.Enabled() {
		d.logf("headless task refused (%s)", task)
		return headlessCall{}, headless.Refusal(string(task))
	}
	oneShot, err := d.oneShot(id)
	if err != nil {
		return headlessCall{}, err
	}
	return headlessCall{task: task, harness: id, session: session, oneShot: oneShot}, nil
}

func (c headlessCall) Run(ctx context.Context, req harness.OneShotRequest) (harness.OneShotResult, error) {
	return c.oneShot.Run(ctx, req)
}

func (c headlessCall) RunOnSpare(ctx context.Context, spare *readySpare, req harness.OneShotRequest) (harness.OneShotResult, error) {
	return spare.Answer(ctx, req)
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
	if oneShot, ok := harness.As[harness.OneShot](h); ok {
		return oneShot, nil
	}
	return nil, fmt.Errorf("agent %s does not support headless tasks", id)
}
