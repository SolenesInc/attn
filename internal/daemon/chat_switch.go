package daemon

import (
	"context"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// chatLeft carries out a switch the chat's harness parked its session for: the home makes the picked harness the
// chat's, its monitor learns that harness, and the harness takes the chat. Each step is safe to repeat, and the harness
// that left reports Left again until one has taken the chat.
func (d *Daemon) chatLeft(session protocol.SessionID, to harness.Choice) {
	d.life.Go("chatLeft", func() {
		pausepoint.At(pausepoint.ChatSwitchLeft)
		err := d.switchChat(d.life.Context(), session, to)
		if err != nil {
			d.logf("chat %s: switch to %s: %v", session, to.Harness, err)
		}
		pausepoint.Done(pausepoint.ChatSwitchDone, err)
	})
}

func (d *Daemon) beginChatSwitch(ctx context.Context, session protocol.SessionID) (func(), bool) {
	c := &d.chatAgents
	for {
		if ctx.Err() != nil {
			return nil, false
		}
		c.switchMu.Lock()
		wait := c.switching[session]
		if wait == nil {
			done := make(chan struct{})
			if c.switching == nil {
				c.switching = map[protocol.SessionID]chan struct{}{}
			}
			c.switching[session] = done
			c.switchMu.Unlock()
			return func() {
				c.switchMu.Lock()
				delete(c.switching, session)
				c.switchMu.Unlock()
				close(done)
			}, true
		}
		c.switchMu.Unlock()
		select {
		case <-wait:
		case <-ctx.Done():
			return nil, false
		}
	}
}

func (d *Daemon) chatLeavingFor(ctx context.Context, session protocol.SessionID, to harness.Choice) (bool, error) {
	log, err := d.chatLog()
	if err != nil {
		return false, err
	}
	head, err := log.Chat(string(session)).Head(ctx)
	if err != nil {
		return false, err
	}
	return head.LeavingFor != nil && *head.LeavingFor == to, nil
}

func (d *Daemon) switchChat(ctx context.Context, session protocol.SessionID, to harness.Choice) error {
	end, ok := d.beginChatSwitch(ctx, session)
	if !ok {
		return ctx.Err()
	}
	defer end()
	leaving, err := d.chatLeavingFor(ctx, session, to)
	if err != nil || !leaving {
		return err
	}
	save := protocol.SessionAgentSaveMessage{Cmd: protocol.CmdSessionAgentSave, SessionID: session, Agent: string(to.Harness), Model: optional(to.Model), Effort: optional(to.Effort)}
	saved, err := Call[protocol.SessionAgentSaveResult](ctx, d.router(), save)
	if err != nil {
		return err
	}
	if len(saved.Copy) > 0 {
		home := d.homeBridge()
		if home == nil {
			return errors.New("the home saved the switch, and this machine no longer reaches it to apply the session's copy")
		}
		if err := d.applyOutpostCopy(ctx, home.Peer().HomeID, saved.Copy); err != nil {
			return err
		}
	}
	d.relearnMonitorAdapter(session)
	leaving, err = d.chatLeavingFor(ctx, session, to)
	if err != nil || !leaving {
		return err
	}
	if d.agentOf(session) != string(to.Harness) {
		return nil
	}
	chat, err := d.chatOf(session)
	if err != nil {
		return err
	}
	_, err = chat.Model(ctx, session, to.Model, to.Effort)
	return err
}

// saveSessionAgent makes the picked harness the chat's at the home and replaces the chat's stored launch with the
// pick, so a reload, a restart or a reopen runs what the session names. It answers a chat's outpost with the
// session's copy.
func (d *Daemon) saveSessionAgent(ctx context.Context, msg protocol.SessionAgentSaveMessage) (protocol.SessionAgentSaveResult, error) {
	origin, remote := OriginOf(ctx)
	if remote && d.sessionHost(msg.SessionID) != origin.Host {
		return protocol.SessionAgentSaveResult{}, fmt.Errorf("session %s does not run on %s", msg.SessionID, origin.Name)
	}
	if _, err := d.adapter(msg.Agent, harness.Chat); err != nil {
		return protocol.SessionAgentSaveResult{}, err
	}
	to := store.ChatHarness{Agent: msg.Agent, Model: protocol.Deref(msg.Model), Effort: protocol.Deref(msg.Effort), AgentTools: d.carriesAgentTools(msg.Agent, harness.Chat)}
	if !remote {
		leaving, err := d.chatLeavingFor(ctx, msg.SessionID, harness.Choice{Harness: msg.Agent, Model: to.Model, Effort: to.Effort})
		if err != nil {
			return protocol.SessionAgentSaveResult{}, err
		}
		if !leaving {
			return protocol.SessionAgentSaveResult{}, fmt.Errorf("chat %s is not switching to %s", msg.SessionID, msg.Agent)
		}
	}
	if err := d.store.SetSessionAgent(msg.SessionID, to, busFact(FactSessionReregistered, string(msg.SessionID))); err != nil {
		return protocol.SessionAgentSaveResult{}, err
	}
	crashpoint.At(pausepoint.ChatSwitchSaved)
	d.announceCommitted()
	if !remote {
		return protocol.SessionAgentSaveResult{}, nil
	}
	copied, err := d.store.SessionCopy(msg.SessionID)
	return protocol.SessionAgentSaveResult{Copy: copied}, err
}

// relearnMonitorAdapter gives the session's monitor what it knows of the adapter the session now names.
func (d *Daemon) relearnMonitorAdapter(session protocol.SessionID) {
	r := d.monitors()
	monitor := r.monitor(session)
	if monitor == nil {
		return
	}
	monitor.Switched(d.agentOf(session))
	r.policyMu.Lock()
	defer r.policyMu.Unlock()
	if current := r.monitor(session); current != nil {
		current.SetPolicy(d.monitorPolicyFrom(d.monitorPolicySources(), session))
	}
}
