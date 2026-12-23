package chat

import (
	"cmp"
	"context"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
)

type PumpOptions struct {
	Ready            bool
	ActiveTurn       bool
	CanSendWhileOpen bool
	Steers           bool
	// Steer hands the running turn a prompt, which carries the inputs of parts.
	Steer        func(prompt chatlog.Input, parts []chatlog.Input) error
	Unanswered   []string
	StopOnSwitch bool
	CancelHolds  func()
	SendCancel   func() (bool, error)
	Reconcile    func(drift Drift, hasInput, isCommand bool) (ReconcilePlan, error)
	Send         func(prompt chatlog.Input, plan ReconcilePlan, preface string) error
	BeforeBegin  func(prompt chatlog.Input, at int64)
	OnInputEntry func(entry chatlog.Entry)
	AfterSend    func(prompt chatlog.Input)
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

// Together is the prompt that next goes to the agent in, with all else that attn has waiting when in is attn's. The
// prompt goes by in's id, and parts are the inputs it carries.
func Together(stored []chatlog.Input, in chatlog.Input) (prompt chatlog.Input, parts []chatlog.Input) {
	prompt, parts = in, []chatlog.Input{in}
	if in.From == nil {
		return prompt, parts
	}
	texts := []string{in.Text}
	for _, other := range stored {
		if other.ID != in.ID && other.From != nil {
			parts, texts = append(parts, other), append(texts, other.Text)
		}
	}
	prompt.Text = strings.Join(texts, "\n\n")
	return prompt, parts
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
	isCommand, err := st.chat.namesCommand(ctx, in.Text)
	if err != nil {
		return err
	}
	plan, err := st.Reconcile(hasInput, isCompact, func(drift Drift) (ReconcilePlan, error) {
		return opts.Reconcile(drift, hasInput, isCompact || isCommand)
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
	prompt, parts := Together(*stored, in)
	if opts.ActiveTurn {
		return opts.Steer(prompt, parts)
	}
	var preface []string
	owed := st.Head.Owed
	if !isCompact && st.Head.Owed != nil {
		told, err := CatchUp(ctx, st.chat.Log(), *st.Head.Owed, st.chat.Tools().HasAttn())
		if err != nil {
			return err
		}
		if told != "" {
			preface = append(preface, told)
		}
		st.SetCaughtUp()
	}
	botInstructions, err := st.chat.log.BotInstructionsSent(ctx, owed)
	if err != nil {
		return err
	}
	if !isCompact && !isCommand && (plan.Action == InjectPrompt || st.Applied.InstructionsVersion == st.Desired.InstructionsVersion) {
		if note, version := st.chat.h.host.Sessions().BotInstructionsNote(st.chat.ID(), cmp.Or(prompt.BotInstructions, botInstructions)); version != nil {
			botInstructions = version
			if note != "" {
				preface = append(preface, note)
			}
		}
	}
	if err := opts.Send(prompt, plan, strings.Join(preface, "\n\n")); err != nil {
		return err
	}
	now := st.Now()
	if opts.BeforeBegin != nil {
		opts.BeforeBegin(prompt, now)
	}
	for _, part := range parts {
		if added, ok := t.Take(st, stored, part, prompt.ID, botInstructions, now); ok && opts.OnInputEntry != nil {
			opts.OnInputEntry(added)
		}
	}
	if opts.AfterSend != nil {
		opts.AfterSend(prompt)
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
		if err := opts.Steer(in, []chatlog.Input{in}); err != nil {
			return err
		}
	}
	return nil
}

// Take marks that the agent has in, which the prompt that goes by the id prompt carried, with its bot's instructions at botInstructions.
func (t *Turn) Take(st *Step, stored *[]chatlog.Input, in chatlog.Input, prompt string, botInstructions *int, at int64) (chatlog.Entry, bool) {
	sent := chatlog.Move{ID: in.ID, To: chatlog.InputSent, BotInstructions: botInstructions}
	if prompt != in.ID {
		sent.Prompt = prompt
	}
	st.Input(sent)
	*stored = RemoveInput(*stored, in.ID)
	added, ok := t.Begin(st, in, at)
	if in.Compact == "" && st.chat != nil {
		st.chat.h.host.Events().Prompt(harness.FromSession(st.chat.ID()), st.chat.h.host.Clock().Wall(), harness.Prompt{Text: in.Text, Live: true, Titles: in.From == nil})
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
