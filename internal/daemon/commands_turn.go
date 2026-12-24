package daemon

import (
	"context"
	"errors"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) turnCommands() map[string]command.Handler {
	turn := func(action protocol.AgentTurnAction) command.Handler {
		return command.Typed(func(_ context.Context, c command.Caller, _ struct{}) (any, error) {
			outcome, err := d.agentTurn(c.Session, action)
			if err != nil {
				return nil, err
			}
			return protocol.AgentTurnResult{Outcome: outcome}, nil
		})
	}
	return map[string]command.Handler{
		"turn open":   turn(protocol.AgentTurnActionOpen),
		"turn settle": turn(protocol.AgentTurnActionSettle),
		"turn hide":   command.Typed(d.runTurnHide),
	}
}

func (d *Daemon) runTurnHide(ctx context.Context, c command.Caller, _ struct{}) (any, error) {
	err := chatlog.ErrNotRunning
	if _, ok := d.botOfSession(c.Session); ok {
		err = d.noteOnRun(ctx, c.Session, chatlog.Notice{Event: chatlog.NoticeHidden})
	}
	switch {
	case errors.Is(err, chatlog.ErrPersonWrote):
		return nil, command.Refuse("the_user_wrote", "The user wrote in this turn. Answer them.")
	case errors.Is(err, chatlog.ErrNotRunning):
		return nil, command.Refuse("not_attns_turn", "{attn turn hide} works only in a bot chat, in a turn that a note from attn started. A routine's run stays silent by ending without {attn routine report}.")
	case err != nil:
		return nil, err
	}
	return protocol.AgentTurnResult{Outcome: protocol.AgentTurnOutcomeHidden}, nil
}
