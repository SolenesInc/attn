package daemon

import (
	"context"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/pausepoint"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// opened opens a session in terminal t for a conversation no session holds; it takes only the terminal,
// and from closes into the ledger whole. The caller holds from's lifecycle lock.
func (d *Daemon) opened(t harness.TerminalID, from *protocol.Session, observation agentConversationObservation) error {
	to := protocol.SessionID(uuid.NewString())
	sc := store.Succession{
		To:    to,
		Close: store.SessionClose{Reason: string("cleared; its terminal moved on to " + to)},
	}
	if d.lifetime(from.ID) == harness.InServer {
		startedWithTools := d.carriesAgentTools(from.Agent, from.Kind)
		sc.AgentTools = &startedWithTools
	}
	if member, bound := d.crewMemberForSession(from.ID); bound && !d.othersRun(from.ID, t) {
		sc.Member, sc.Label = member.ID, member.Name
	}
	forkOf := protocol.SessionID("")
	if observation.Forked {
		forkOf = from.ID
	}
	return d.succeed(t, from, sc, observation, forkOf)
}

// shows puts owner, which holds the conversation t reports and runs in no live terminal, in t: a closed
// owner reopens in place, an open one leaves its dead panes. The caller holds both lifecycle locks.
func (d *Daemon) shows(t harness.TerminalID, from *protocol.Session, owner protocol.SessionID, observation agentConversationObservation) error {
	return d.succeed(t, from, store.Succession{
		To:     owner,
		Close:  store.SessionClose{Reason: string("resumed; its terminal moved on to " + owner)},
		KeepTo: d.store.Get(owner) != nil && d.lifetime(owner) == harness.InServer,
	}, observation, "")
}

func (d *Daemon) succeed(t harness.TerminalID, from *protocol.Session, sc store.Succession, observation agentConversationObservation, forkOf protocol.SessionID) error {
	live := d.liveTerminals(context.Background())
	sc.KeepFrom = d.othersRun(from.ID, t) || d.keepsWhenLeft(from.ID)
	sc.Live = make(map[string]bool, len(live))
	for id := range live {
		sc.Live[string(id)] = true
	}
	if !sc.KeepFrom {
		if _, err := d.captureGardenSessionSnapshot(from); err != nil {
			d.logf("garden: preserving execution %s: %v", from.ID, err)
		}
	}
	sc.From = from.ID
	sc.Conversation = store.SessionConversation{NativeID: observation.NativeID, TranscriptPath: observation.TranscriptPath}
	if sc.Member != "" {
		d.lockGardenRoles()
	}
	outcome, err := d.store.CommitSuccession(sc, t, store.SuccessionFacts{
		MemberUpdated: FactCrewUpdated,
		MemberBound:   FactCrewBound,
		Registered:    FactSessionRegistered,
		AskClosed:     FactAskClosed,
	})
	if sc.Member != "" {
		d.unlockGardenRoles()
	}
	if err != nil {
		return err
	}
	crashpoint.At(crashAfterSuccessionCommitted)
	if forkOf != "" {
		d.forkOffers.offer(sc.To, forkOf)
	}
	if outcome.MemberDay.Changed {
		d.invalidateGardenSeedParties("crew handoff")
		d.logf("crew: %s's binding moved from session %s to %s", sc.Member, from.ID, sc.To)
		d.life.Go("crew-retired-clear", func() { d.askRetiredMemberToClose(sc.Member) })
	}
	d.announceCommitted()
	d.publishArrangementChanged(from.ProfileID)
	d.terminalEvent(t, harness.Handed{Profile: from.ProfileID})
	d.mirrorLabel(sc.To)

	if !sc.KeepFrom {
		d.recordSessionClose(from.ID, from, func() (store.SessionClosure, error) {
			return store.SessionClosure{Recorded: true, Asks: outcome.ClosedAsks}, nil
		})
	} else {
		if d.hidden(from.ID) {
			d.forgetProgramStatus(from.ID)
		}
		d.publishFact(FactSessionReregistered, string(from.ID), nil)
	}
	d.logf("terminal %s moved on from session %s to %s for conversation %s", t, from.ID, sc.To, observation.NativeID)
	return nil
}

func (d *Daemon) askRetiredMemberToClose(key string) {
	member, _, err := d.crewMember(key)
	if err != nil {
		d.logf("crew: reading whether cleared member %s is retired: %v", key, err)
		return
	}
	if !member.Retired {
		return
	}
	pausepoint.At(pausepoint.MemberRetiredClearClose)
	if _, err := d.crewClose(crewAsker{profileID: member.ProfileID}, crew.KeyRefPrefix+key); err != nil {
		d.logf("crew: asking retired member %s to close after its clear: %v", member.Name, err)
	}
}
