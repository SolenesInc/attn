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

type moveWrapUp struct {
	cancelled chan struct{}
	cancel    sync.Once
}

func (w *moveWrapUp) stop() { w.cancel.Do(func() { close(w.cancelled) }) }

func (d *Daemon) moveHoldsAgents() string {
	d.home.homeMove.mu.Lock()
	wrapping := d.home.homeMove.wrapUp != nil
	d.home.homeMove.mu.Unlock()
	if wrapping || d.home.Held() {
		return "the home is moving to another machine, and nothing starts until the move ends"
	}
	return ""
}

func (d *Daemon) endWrapUp() {
	d.home.homeMove.mu.Lock()
	d.home.homeMove.wrapUp = nil
	d.home.homeMove.mu.Unlock()
}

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

func automationWorkingState(state protocol.SessionState) bool {
	return state == protocol.SessionStateWorking || state == protocol.SessionStateLaunching
}

func (d *Daemon) sessionAutomationWorking(session *protocol.Session) bool {
	if view, ok := d.sessionRuntimeView(session.ID); ok {
		return automationWorkingState(view.State.V.State)
	}
	return automationWorkingState(session.State)
}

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
	provenance, _ := d.latestAutomationProvenance()
	for _, session := range d.store.List("") {
		run := provenance[session.ID]
		if run == nil || protocol.Deref(run.Superseded) || !d.sessionAutomationWorking(session) {
			continue
		}
		since := session.StateSince
		if view, ok := d.sessionRuntimeView(session.ID); ok && !view.State.V.Since.IsZero() {
			since = string(protocol.NewTimestamp(view.State.V.Since))
		}
		agents = append(agents, moveAgent{
			HomeMoveAgent: protocol.HomeMoveAgent{Kind: protocol.HomeMoveAgentKindAutomation, Name: run.DefinitionName, SessionID: session.ID, State: protocol.HomeMoveAgentStateRunning, Since: protocol.Ptr(since)},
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

func (d *Daemon) followMoveAgents(agents []moveAgent, finished map[protocol.SessionID]bool) int {
	waiting := 0
	for i := range agents {
		agent := &agents[i]
		switch agent.State {
		case protocol.HomeMoveAgentStateInSession, protocol.HomeMoveAgentStateWritingLetter:
			if member, _, err := d.crewMember(agent.memberID); err != nil || member.BindingSession != agent.SessionID || !d.crewBindingLive(member) {
				agent.State = protocol.HomeMoveAgentStateClosed
			}
		case protocol.HomeMoveAgentStateRunning:
			switch session := d.profileStore(agent.profileID).GetSession(agent.SessionID); {
			case session == nil:
				agent.State = protocol.HomeMoveAgentStateStopped
			case finished[agent.SessionID] || !d.sessionAutomationWorking(session):
				agent.State = protocol.HomeMoveAgentStateFinished
			}
		}
		if agent.waited() {
			waiting++
		}
	}
	return waiting
}

type wrappedUp struct {
	agents       []protocol.HomeMoveAgent
	stopped      []homemove.StoppedRun
	closedChiefs []string
}

func (d *Daemon) wrapUpForMove(id string, steps *moveSteps) (wrappedUp, bool) {
	wrap := &moveWrapUp{cancelled: make(chan struct{})}
	d.home.homeMove.mu.Lock()
	d.home.homeMove.wrapUp = wrap
	d.home.homeMove.mu.Unlock()
	var finishedMu sync.Mutex
	finished := map[protocol.SessionID]bool{}
	changed := make(chan struct{}, 1)
	unsubscribe := d.eventBus.Subscribe(bus.Filter{FactSessionStateChanged, FactSessionClosed, FactSessionUnregistered, FactSessionTerminated, FactSessionPTYExited}, func(ev bus.Event) {
		if ev.Name == FactSessionStateChanged {
			if payload, ok := decodeSessionRuntimeFact(ev); ok && !automationWorkingState(payload.Snapshot.State) {
				finishedMu.Lock()
				finished[protocol.SessionID(ev.Subject)] = true
				finishedMu.Unlock()
			}
		}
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
		finishedMu.Lock()
		snapshotFinished := make(map[protocol.SessionID]bool, len(finished))
		for k, v := range finished {
			snapshotFinished[k] = v
		}
		finishedMu.Unlock()
		waiting := d.followMoveAgents(agents, snapshotFinished)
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
	d.home.crewStartMu.Lock()
	defer d.home.crewStartMu.Unlock()
	member, _, err := d.crewMember(memberID)
	if err != nil {
		return err
	}
	_, err = d.requestCrewClose(member, sessionID)
	return err
}

func (d *Daemon) showWrapUp(id string, agents []moveAgent) {
	d.home.homeMove.mu.Lock()
	defer d.home.homeMove.mu.Unlock()
	if d.home.homeMove.checking != nil && protocol.Deref(d.home.homeMove.checking.ID) == id {
		d.home.homeMove.checking.Step = stepWrappingUp
		d.home.homeMove.checking.Agents = wireAgents(agents)
	}
}

func (d *Daemon) stopPendingRunsForMove(id string) []homemove.StoppedRun {
	d.home.automationMu.Lock()
	defer d.home.automationMu.Unlock()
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
		if definition, err := d.profileStore(run.ProfileID).GetAutomationDefinitionIncludingDeleted(run.DefinitionID); err == nil && definition != nil {
			name = definition.Name
		}
		stopped = append(stopped, homemove.StoppedRun{Automation: name, DefinitionID: run.DefinitionID, RunID: run.ID, ProfileID: run.ProfileID})
	}
	return stopped
}

type moveEnding struct {
	id, from, to string
	moved        bool
	stopped      []homemove.StoppedRun
	closedChiefs []string
}

func endingOf(record homemove.Record, moved bool) moveEnding {
	return moveEnding{id: record.ID, from: record.From.Name, to: record.To.Name, moved: moved, stopped: record.StoppedRuns, closedChiefs: record.ClosedChiefs}
}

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
			Text: prompts.RenderText("crew", "home-move-ended", prompts.Values{"from": ending.from, "to": ending.to, "moved": fmt.Sprint(ending.moved), "runs": strings.Join(runs, "\n"), "agent_tools": fmt.Sprint(d.addressCarriesAgentTools(to))}),
		}
		if _, err := d.store.PutInbox(item, time.Now()); err != nil {
			d.logf("home move %s: mail %s: %v", ending.id, chief.Name, err)
			continue
		}
		d.kickInboxAfterCommit(to)
	}
}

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
