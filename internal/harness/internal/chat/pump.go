package chat

import (
	"context"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
)

type PumpOptions struct {
	Ready            bool
	ActiveTurn       bool
	CanSendWhileOpen bool
	Steers           bool
	Steer            func(in chatlog.Input) error
	Unanswered       []string
	StopOnSwitch     bool
	CancelHolds      func()
	SendCancel       func() (bool, error)
	Reconcile        func(drift Drift, hasInput, isCompact bool) (ReconcilePlan, error)
	Send             func(in chatlog.Input, plan ReconcilePlan, catchUp string) error
	BeforeBegin      func(in chatlog.Input, at int64)
	OnUserEntry      func(entry chatlog.Entry)
	AfterSend        func(in chatlog.Input)
}

func (o PumpOptions) unanswered(in chatlog.Input) bool { return slices.Contains(o.Unanswered, in.ID) }

func NextInput(stored []chatlog.Input) (chatlog.Input, bool) {
	if len(stored) == 0 {
		return chatlog.Input{}, false
	}
	if interrupt := FirstInterrupt(stored); interrupt != nil {
		return *interrupt, true
	}
	return stored[0], true
}

func RemoveInput(stored []chatlog.Input, id string) []chatlog.Input {
	return slices.DeleteFunc(slices.Clone(stored), func(item chatlog.Input) bool { return item.ID == id })
}

func (t *Turn) Pump(ctx context.Context, st *Step, stored *[]chatlog.Input, opts PumpOptions) error {
	if opts.ActiveTurn {
		cancelled, err := t.Cancel(st, *stored, opts.CancelHolds, opts.SendCancel)
		if err != nil {
			return err
		}
		if cancelled || t.Stopped {
			return nil
		}
		if !opts.CanSendWhileOpen || slices.ContainsFunc(*stored, opts.unanswered) {
			return t.steer(st, *stored, opts)
		}
	}
	if slices.ContainsFunc(*stored, opts.unanswered) {
		return nil
	}
	if opts.StopOnSwitch && st.Switching() {
		if !st.Ending() {
			st.Stop()
		}
		return nil
	}
	if !opts.Ready || st.Ending() {
		return nil
	}
	in, hasInput := NextInput(*stored)
	isCompact := hasInput && in.Compact != ""
	plan, err := st.Reconcile(hasInput, isCompact, func(drift Drift) (ReconcilePlan, error) {
		return opts.Reconcile(drift, hasInput, isCompact)
	})
	if err != nil {
		return err
	}
	if plan.Action == Converging || plan.Action == RestartWhenIdle || !hasInput {
		return nil
	}
	if t.Open && isCompact {
		return nil
	}
	if opts.ActiveTurn {
		return opts.Steer(in)
	}
	catchUp := ""
	if !isCompact && st.Head.Owed != nil {
		told, err := CatchUp(ctx, st.chat.Log(), *st.Head.Owed, st.chat.Tools().HasAttn())
		if err != nil {
			return err
		}
		catchUp = told
		st.SetCaughtUp()
	}
	if err := opts.Send(in, plan, catchUp); err != nil {
		return err
	}
	now := st.Now()
	if opts.BeforeBegin != nil {
		opts.BeforeBegin(in, now)
	}
	if added, ok := t.Take(st, stored, in, now); ok && opts.OnUserEntry != nil {
		opts.OnUserEntry(added)
	}
	if opts.AfterSend != nil {
		opts.AfterSend(in)
	}
	return nil
}

func (t *Turn) steer(st *Step, stored []chatlog.Input, opts PumpOptions) error {
	if !opts.Ready || !opts.Steers || st.Ending() || st.Switching() {
		return nil
	}
	for _, in := range stored {
		if in.Turn != harness.Steer || opts.unanswered(in) {
			continue
		}
		if err := opts.Steer(in); err != nil {
			return err
		}
	}
	return nil
}

func (t *Turn) Take(st *Step, stored *[]chatlog.Input, in chatlog.Input, at int64) (chatlog.Entry, bool) {
	st.Input(chatlog.Move{ID: in.ID, To: chatlog.InputSent})
	*stored = RemoveInput(*stored, in.ID)
	added, ok := t.Begin(st, in, at)
	if in.Compact == "" && st.chat != nil {
		st.chat.h.host.Events().Prompt(harness.FromSession(st.chat.ID()), st.chat.h.host.Clock().Now(), harness.Prompt{Text: in.Text, Live: true, Titles: true})
	}
	return added, ok
}

func (t *Turn) ReportActivity(st *Step, running, exited, quietCompact bool, stored []chatlog.Input) {
	idleCompact := t.Compact == chatlog.CompactIdle || quietCompact || OnlyIdleCompact(stored)
	working := (running && t.Compact != chatlog.CompactIdle) || ((!exited || st.Ending()) && HasWork(stored))
	turned := t.TakeTurned()
	if working || turned || !idleCompact {
		st.Report(Activity{Working: working, Turned: turned})
	}
}
