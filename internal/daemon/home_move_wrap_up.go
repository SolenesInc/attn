package daemon

import (
	"fmt"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/homemove"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const stepWrappingUp = "wrapping-up"

const stepCancelled = "cancelled"

// moveWrapUp is a move from the user's Move until the fence: no automation run and no crew member starts, while the
// home's agents finish.
type moveWrapUp struct {
	cancelled chan struct{}
	cancel    sync.Once
}

func (w *moveWrapUp) stop() { w.cancel.Do(func() { close(w.cancelled) }) }

// moveHoldsAgents says why no automation run and no crew member starts now, or is empty when no move holds them.
func (d *Daemon) moveHoldsAgents() string {
	d.homeMove.mu.Lock()
	defer d.homeMove.mu.Unlock()
	if d.homeMove.wrapUp != nil || d.homeMove.held {
		return "the home is moving to another machine, and nothing starts until the move ends"
	}
	return ""
}

func (d *Daemon) endWrapUp() {
	d.homeMove.mu.Lock()
	d.homeMove.wrapUp = nil
	d.homeMove.mu.Unlock()
}

// cancelWrapUp cancels the move that is wrapping up, and answers how it ended. It answers false when no move is
// wrapping up.
func (d *Daemon) cancelWrapUp() (protocol.HomeMove, error, bool) {
	d.homeMove.mu.Lock()
	wrap, run := d.homeMove.wrapUp, d.homeMove.run
	d.homeMove.mu.Unlock()
	if wrap == nil || run == nil {
		return protocol.HomeMove{}, nil, false
	}
	wrap.stop()
	<-run.ended
	return run.outcome, run.err, true
}

// moveAgent is one of the home's agents a move wraps up.
type moveAgent struct {
	protocol.HomeMoveAgent
	memberID  string
	profileID string
	runID     string
	automated int
}

func (a moveAgent) waited() bool {
	switch a.State {
	case protocol.HomeMoveAgentStateInSession, protocol.HomeMoveAgentStateWritingLetter, protocol.HomeMoveAgentStateRunning:
		return true
	}
	return false
}

func automationWorking(session *protocol.Session) bool {
	return session.State == protocol.SessionStateWorking || session.State == protocol.SessionStateLaunching
}

// homeAgents lists the crew members in session and the automation sessions that are working.
func (d *Daemon) homeAgents() []moveAgent {
	var agents []moveAgent
	members, _, err := d.readCrewMembers()
	if err != nil && !docstore.IsUndeclaredCollection(err) {
		d.logf("home move: reading the crew: %v", err)
	}
	for _, member := range members {
		if member.Retired || !d.crewBindingLive(member) {
			continue
		}
		agent := protocol.HomeMoveAgent{Kind: protocol.HomeMoveAgentKindCrew, Name: member.Name, SessionID: member.BindingSession, State: protocol.HomeMoveAgentStateInSession}
		if member.Chief {
			agent.Chief = protocol.Ptr(true)
		}
		agents = append(agents, moveAgent{HomeMoveAgent: agent, memberID: member.ID, profileID: member.ProfileID})
	}
	provenance := d.latestAutomationProvenance()
	for _, session := range d.store.List("") {
		run := provenance[session.ID]
		if run == nil || protocol.Deref(run.Superseded) || !automationWorking(session) {
			continue
		}
		agents = append(agents, moveAgent{
			HomeMoveAgent: protocol.HomeMoveAgent{Kind: protocol.HomeMoveAgentKindAutomation, Name: run.DefinitionName, SessionID: session.ID, State: protocol.HomeMoveAgentStateRunning, Since: protocol.Ptr(session.StateSince)},
			profileID:     session.ProfileID, runID: run.RunID, automated: run.DefinitionID,
		})
	}
	return agents
}

func wireAgents(agents []moveAgent) []protocol.HomeMoveAgent {
	wire := make([]protocol.HomeMoveAgent, 0, len(agents))
	for _, agent := range agents {
		wire = append(wire, agent.HomeMoveAgent)
	}
	return wire
}

// followMoveAgents moves each agent on to the state its session is in now, and counts those the move still waits for.
func (d *Daemon) followMoveAgents(agents []moveAgent) int {
	waiting := 0
	for i := range agents {
		agent := &agents[i]
		switch agent.State {
		case protocol.HomeMoveAgentStateInSession, protocol.HomeMoveAgentStateWritingLetter:
			if member, _, err := d.crewMember(agent.memberID); err != nil || member.BindingSession != agent.SessionID || !d.crewBindingLive(member) {
				agent.State = protocol.HomeMoveAgentStateClosed
			}
		case protocol.HomeMoveAgentStateRunning:
			switch session := d.store.Get(agent.SessionID); {
			case session == nil:
				agent.State = protocol.HomeMoveAgentStateStopped
			case !automationWorking(session):
				agent.State = protocol.HomeMoveAgentStateFinished
			}
		}
		if agent.waited() {
			waiting++
		}
	}
	return waiting
}

// wrappedUp is what a move's wrap-up leaves: each agent in its last state, the runs it stopped, and the profiles
// whose Chief it closed.
type wrappedUp struct {
	agents       []protocol.HomeMoveAgent
	stopped      []homemove.StoppedRun
	closedChiefs []string
}

// wrapUpForMove holds the scheduler and crew start, asks each crew member in session to write its letter and close,
// and waits until each has closed and each automation session that was working has settled or ended. It answers
// false when the move was cancelled while it waited.
func (d *Daemon) wrapUpForMove(id string, steps *moveSteps) (wrappedUp, bool) {
	wrap := &moveWrapUp{cancelled: make(chan struct{})}
	d.homeMove.mu.Lock()
	d.homeMove.wrapUp = wrap
	d.homeMove.mu.Unlock()
	changed := make(chan struct{}, 1)
	unsubscribe := d.eventBus.Subscribe(bus.Filter{FactSessionStateChanged, FactSessionClosed, FactSessionUnregistered, FactSessionTerminated, FactSessionPTYExited}, func(bus.Event) {
		select {
		case changed <- struct{}{}:
		default:
		}
	})
	defer unsubscribe()

	agents := d.homeAgents()
	for i := range agents {
		if agents[i].Kind != protocol.HomeMoveAgentKindCrew {
			continue
		}
		if err := d.requestCrewCloseFor(agents[i].memberID, agents[i].SessionID); err != nil {
			d.logf("home move %s: ask %s to close: %v", id, agents[i].Name, err)
			continue
		}
		agents[i].State = protocol.HomeMoveAgentStateWritingLetter
	}
	ended := false
	if len(agents) > 0 {
		steps.begin("wrap-up")
	}
	for !ended && len(agents) > 0 {
		waiting := d.followMoveAgents(agents)
		d.showWrapUp(id, agents)
		steps.wait(wireAgents(agents))
		if waiting == 0 {
			break
		}
		select {
		case <-changed:
		case <-wrap.cancelled:
			ended = true
		case <-d.life.Done():
			ended = true
		}
	}
	result := wrappedUp{agents: wireAgents(agents)}
	for _, agent := range agents {
		askedToClose := agent.State == protocol.HomeMoveAgentStateClosed || ended && agent.State == protocol.HomeMoveAgentStateWritingLetter
		if protocol.Deref(agent.Chief) && askedToClose && !slices.Contains(result.closedChiefs, agent.profileID) {
			result.closedChiefs = append(result.closedChiefs, agent.profileID)
		}
		if agent.State == protocol.HomeMoveAgentStateStopped {
			result.stopped = append(result.stopped, homemove.StoppedRun{Automation: agent.Name, DefinitionID: agent.automated, RunID: agent.runID, SessionID: string(agent.SessionID), ProfileID: agent.profileID})
		}
	}
	if ended {
		return result, false
	}
	result.stopped = append(result.stopped, d.stopPendingRunsForMove(id)...)
	return result, true
}

func waitsForLetterOf(agents []protocol.HomeMoveAgent, session protocol.SessionID) bool {
	return session != "" && slices.ContainsFunc(agents, func(a protocol.HomeMoveAgent) bool {
		return a.SessionID == session && a.State == protocol.HomeMoveAgentStateWritingLetter
	})
}

func (d *Daemon) requestCrewCloseFor(memberID string, sessionID protocol.SessionID) error {
	d.crewStartMu.Lock()
	defer d.crewStartMu.Unlock()
	member, _, err := d.crewMember(memberID)
	if err != nil {
		return err
	}
	_, err = d.requestCrewClose(member, sessionID)
	return err
}

// showWrapUp has the move's status name the agents it waits for, for a client that did not start the move.
func (d *Daemon) showWrapUp(id string, agents []moveAgent) {
	d.homeMove.mu.Lock()
	defer d.homeMove.mu.Unlock()
	if d.homeMove.checking != nil && protocol.Deref(d.homeMove.checking.ID) == id {
		d.homeMove.checking.Step = stepWrappingUp
		d.homeMove.checking.Agents = wireAgents(agents)
	}
}

// stopPendingRunsForMove cancels the runs still waiting to be delivered. A pending run's snapshot names the old
// machine's paths, so the new home must not deliver it.
func (d *Daemon) stopPendingRunsForMove(id string) []homemove.StoppedRun {
	d.automationMu.Lock()
	defer d.automationMu.Unlock()
	pending, err := d.store.ListPendingAutomationRuns()
	if err != nil {
		d.logf("home move %s: list the runs waiting for delivery: %v", id, err)
		return nil
	}
	var stopped []homemove.StoppedRun
	for i := range pending {
		run := pending[i]
		if _, err := d.cancelAutomationRun(&run, store.AutomationCancelReasonHomeMoved, "the home moved to another machine before this run was delivered"); err != nil {
			d.logf("home move %s: cancel run %s: %v", id, run.ID, err)
			continue
		}
		name := fmt.Sprintf("automation %d", run.DefinitionID)
		if definition, err := d.store.GetAutomationDefinitionIncludingDeleted(run.DefinitionID); err == nil && definition != nil {
			name = definition.Name
		}
		stopped = append(stopped, homemove.StoppedRun{Automation: name, DefinitionID: run.DefinitionID, RunID: run.ID, ProfileID: run.ProfileID})
	}
	return stopped
}

// moveEnding is a move that has ended, as the machine that is then the home tells each Chief about it.
type moveEnding struct {
	id, from, to string
	moved        bool
	stopped      []homemove.StoppedRun
	closedChiefs []string
}

func endingOf(record homemove.Record, moved bool) moveEnding {
	return moveEnding{id: record.ID, from: record.From.Name, to: record.To.Name, moved: moved, stopped: record.StoppedRuns, closedChiefs: record.ClosedChiefs}
}

// settleMoveAgents mails each Chief the move closed, or whose profile had a run stopped, and the mail starts it.
// Every other crew member the move closed stays closed until the user starts it.
func (d *Daemon) settleMoveAgents(ending moveEnding) {
	profiles := slices.Clone(ending.closedChiefs)
	for _, run := range ending.stopped {
		if !slices.Contains(profiles, run.ProfileID) {
			profiles = append(profiles, run.ProfileID)
		}
	}
	for _, profile := range profiles {
		chief, found := d.chiefMember(profile)
		if !found {
			d.logf("home move %s: profile %s has no Chief to tell about the move", ending.id, profile)
			continue
		}
		var runs []string
		for _, run := range ending.stopped {
			if run.ProfileID != profile {
				continue
			}
			if run.SessionID == "" {
				runs = append(runs, fmt.Sprintf("- %s (automation %d): run %s was never delivered", run.Automation, run.DefinitionID, run.RunID))
			} else {
				runs = append(runs, fmt.Sprintf("- %s (automation %d): run %s, session %s", run.Automation, run.DefinitionID, run.RunID, run.SessionID))
			}
		}
		to := who.Member(chief.Key).Address()
		item := inbox.Item{
			ID:   "home-move/" + ending.id + "/" + profile,
			To:   to,
			Kind: inbox.Notice,
			Hint: prompts.RenderText("session", "start-cause-home-move", prompts.Values{"to": ending.to}),
			Text: prompts.RenderText("crew", "home-move-ended", prompts.Values{"from": ending.from, "to": ending.to, "moved": fmt.Sprint(ending.moved), "runs": strings.Join(runs, "\n")}),
		}
		if _, err := d.store.PutInbox(item, time.Now()); err != nil {
			d.logf("home move %s: mail %s: %v", ending.id, chief.Name, err)
			continue
		}
		d.kickInboxAfterCommit(to)
	}
}

// settleEndedMove tells each Chief about a move that ended with this machine as the home, once per move: on the new
// home after the move, on the old home once a rollback gives it the home again, or on the old home after a restart
// ended a move it had staged, which it then forgets.
func (d *Daemon) settleEndedMove() {
	record, found, err := homemove.Latest(d.dataRoot)
	if err != nil || !found || record.Settled {
		return
	}
	var moved bool
	switch {
	case record.Side == homemove.SideFrom && record.Step == homemove.StepAborted:
		d.settleMoveAgents(endingOf(record, false))
		if err := homemove.Abort(d.dataRoot, record.ID); err != nil {
			d.logf("home move %s: forget the aborted move: %v", record.ID, err)
		}
		return
	case record.Side == homemove.SideTo && record.Step == homemove.StepApplied:
		moved = true
	case record.Side == homemove.SideFrom && record.Step == homemove.StepRolledBack && record.TargetReturned:
	default:
		return
	}
	d.settleMoveAgents(endingOf(record, moved))
	record.Settled = true
	if err := homemove.Write(d.dataRoot, record); err != nil {
		d.logf("home move %s: record that its agents are settled: %v", record.ID, err)
	}
}
