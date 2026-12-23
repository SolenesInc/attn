package sessionmonitor

import (
	"context"
	"crypto/rand"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionstate"
)

type pendingConversation struct {
	SavedConversation
	candidate *Monitor
	terminal  harness.TerminalID
	receipt   *ConversationReceipt
}

type SavedConversation struct {
	Conversation
	Progress *ConversationProgress `json:",omitempty"`
}

type ConversationProgress struct {
	State              protocol.SessionState
	Since              time.Time
	Updated            time.Time
	Turn               TurnStamps
	LastModelRequestAt time.Time
	JudgedThrough      time.Time
	Verdict            *sessionstate.Observation `json:",omitempty"`
	HarnessEvent       *sessionstate.Observation `json:",omitempty"`
}

func (m *Monitor) conversationProgress() ConversationProgress {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.watch.mu.Lock()
	verdict, harnessEvent := sessionstate.StandingObservations(m.watch.terminal, m.evidence)
	m.watch.mu.Unlock()
	return ConversationProgress{State: m.state.State, Since: m.state.Since, Updated: m.state.Updated, Turn: m.turn,
		LastModelRequestAt: m.lastModelRequestAt, JudgedThrough: m.judged.observed,
		Verdict: verdict, HarnessEvent: harnessEvent}
}

type ConversationReceipt struct {
	done     chan struct{}
	err      error
	moves    bool
	recorded bool
}

func (r *ConversationReceipt) MustWait() bool { return r != nil && !r.moves && !r.recorded }

func (r *ConversationReceipt) Wait(ctx context.Context) error {
	if r == nil {
		return nil
	}
	select {
	case <-r.done:
		return r.err
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (m *Monitor) ProposeConversation(observation ConversationObservation, proposal ConversationProposal, terminal harness.TerminalID, run string) (*ConversationReceipt, bool) {
	if m == nil {
		return nil, false
	}
	m.mu.Lock()
	same := m.conversationInput.ConversationObservation == observation
	inPlace := m.conversation == "" || m.conversation == observation.NativeID
	recorded := m.conversation == observation.NativeID
	linked, profile, boundAtStart := m.watch.linked, m.profile, m.session != ""
	inputTerminal := terminal
	if inputTerminal == "" {
		inputTerminal = m.primaryTerminalLocked()
	}
	if inputTerminal == "" {
		inputTerminal = m.watch.terminalID
	}
	m.mu.Unlock()
	r := m.registry
	if same {
		r.mu.Lock()
		receipt := r.receiptLocked(inputTerminal, observation.NativeID)
		r.mu.Unlock()
		return receipt, true
	}
	r.mu.Lock()
	current := r.currentInTerminalLocked(inputTerminal, m)
	r.mu.Unlock()
	if current != m {
		return current.ProposeConversation(observation, proposal, terminal, run)
	}
	if !inPlace && boundAtStart && !linked {
		m.FinishAndSettleUsage()
	}
	proposed := SavedConversation{Conversation: Conversation{ConversationObservation: observation, Proposal: proposal, Terminal: terminal, Run: run}}
	candidate := m
	if !inPlace {
		candidate = m.candidate(proposed.Conversation, m.registry.host.Clock().Wall())
	}
	r.mu.Lock()
	if !inPlace && !linked && !boundAtStart && m.Session() != "" {
		r.mu.Unlock()
		m.FinishAndSettleUsage()
		r.mu.Lock()
	}
	current = r.currentInTerminalLocked(inputTerminal, m)
	if current != m {
		r.mu.Unlock()
		return current.ProposeConversation(observation, proposal, terminal, run)
	}
	if linked {
		if existing := r.conversationLocked(profile, observation.NativeID); existing != nil {
			candidate = existing
		}
	}
	if candidate != m {
		candidate.TakeUserSubmit(m)
		progress := candidate.conversationProgress()
		proposed.Progress = &progress
	}
	owner := r.owners[inputTerminal]
	if owner == nil {
		owner = m
	}
	owner.mu.Lock()
	moves := terminal != "" && !inPlace
	for _, pending := range owner.pendingConversations {
		if pending.terminal == inputTerminal && pending.NativeID == observation.NativeID && pending.receipt != nil {
			moves = pending.receipt.moves
		}
	}
	receipt := &ConversationReceipt{done: make(chan struct{}), moves: moves, recorded: recorded}
	owner.pendingConversations = append(owner.pendingConversations, pendingConversation{SavedConversation: proposed, candidate: candidate, terminal: inputTerminal, receipt: receipt})
	owner.pendingDirty = true
	view := owner.viewLocked()
	owner.mu.Unlock()
	r.monitors[candidate] = struct{}{}
	r.owners[inputTerminal] = owner
	r.inputs[inputTerminal] = candidate
	r.mu.Unlock()
	candidate.Arm()
	if !owner.save(view) {
		return nil, false
	}
	if !owner.savePending() {
		owner.releaseSaveIfIdle(view)
		return nil, false
	}
	crashpoint.At(CrashConversationPending)
	if !owner.publish(view) {
		owner.releaseSaveIfIdle(view)
		return receipt, false
	}
	return receipt, true
}

func (r *Registry) receiptLocked(terminal harness.TerminalID, native string) *ConversationReceipt {
	owner := r.owners[terminal]
	if owner == nil {
		return nil
	}
	owner.mu.Lock()
	defer owner.mu.Unlock()
	for i := len(owner.pendingConversations) - 1; i >= 0; i-- {
		pending := owner.pendingConversations[i]
		if pending.terminal == terminal && pending.NativeID == native {
			return pending.receipt
		}
	}
	return nil
}

func (r *Registry) currentInTerminalLocked(terminal harness.TerminalID, fallback *Monitor) *Monitor {
	if current := r.inputs[terminal]; current != nil {
		return current
	}
	shown := protocol.SessionID(r.host.ViewOwner(terminal))
	for candidate := range r.monitors {
		candidate.mu.Lock()
		matches := candidate.session == shown && !candidate.stopped
		candidate.mu.Unlock()
		if shown != "" && matches {
			return candidate
		}
	}
	return fallback
}

func (m *Monitor) candidate(proposed Conversation, judgedThrough time.Time) *Monitor {
	m.mu.Lock()
	defer m.mu.Unlock()
	w := m.watch
	if w.linked {
		w = &TerminalWatch{terminalID: w.terminalID, linked: true, monitors: make(map[*Monitor]struct{})}
	}
	now := m.registry.host.Clock().Wall()
	candidate := &Monitor{registry: m.registry, watch: w, epoch: rand.Text(), commitGate: make(chan struct{}, 1), conversation: proposed.NativeID,
		conversationInput: proposed, agent: m.agent, profile: m.profile, lifetime: m.lifetime, startedAt: now, directory: m.directory, branch: m.branch,
		policy: m.policy, initialized: true, runRecord: m.runRecord,
		state:  StateView{State: protocol.SessionStateIdle, Since: now, Updated: now},
		judged: judgedRepliesThrough(judgedThrough, now)}
	if proposed.Terminal != "" && proposed.NativeID != m.conversationInput.NativeID {
		candidate.policy.TitlesAllowed = true
	}
	candidate.home = m.registry.host.HomeFor(candidate)
	candidate.input = candidate.freshLaneLocked()
	candidate.SetTerminals(m.terminalViews().owner, m.terminalViews().terminals)
	return candidate
}

const CrashConversationPending = "monitor-conversation-pending"

func (m *Monitor) pendingHeadLocked() Conversation {
	if len(m.pendingConversations) == 0 {
		return Conversation{}
	}
	return m.pendingConversations[0].Conversation
}

func savedConversations(pending []pendingConversation) []SavedConversation {
	var saved []SavedConversation
	for _, conversation := range pending {
		saved = append(saved, conversation.SavedConversation)
	}
	return saved
}

func (m *Monitor) saveProgress() {
	r := m.registry
	if r.saver == nil {
		return
	}
	progress := m.conversationProgress()
	r.mu.Lock()
	defer r.mu.Unlock()
	for owner := range r.monitors {
		if owner == m {
			continue
		}
		owner.mu.Lock()
		moved := false
		for i := range owner.pendingConversations {
			pending := &owner.pendingConversations[i]
			if pending.candidate == m && (pending.Progress == nil || *pending.Progress != progress) {
				pending.Progress, moved = &progress, true
			}
		}
		if moved {
			owner.pendingDirty = true
			owner.savePendingLocked()
		}
		owner.mu.Unlock()
	}
}

func (m *Monitor) PendingConversation() (Conversation, bool) {
	if m == nil {
		return Conversation{}, false
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	pending := m.pendingHeadLocked()
	return pending, pending.NativeID != ""
}

func (r *Registry) Input(terminal harness.TerminalID, fallback *Monitor) *Monitor {
	if fallback == nil {
		pausepoint.At(pausepoint.ConversationInputLookup)
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.currentInTerminalLocked(terminal, fallback)
}

func (m *Monitor) Candidate(conversation string) *Monitor {
	if m == nil {
		return nil
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if len(m.pendingConversations) == 0 || m.pendingConversations[0].NativeID != conversation {
		return nil
	}
	return m.pendingConversations[0].candidate
}

func (m *Monitor) rebuiltCandidate(saved SavedConversation) *Monitor {
	progress := saved.Progress
	if progress == nil {
		return m.candidate(saved.Conversation, time.Time{})
	}
	candidate := m.candidate(saved.Conversation, progress.JudgedThrough)
	candidate.state = StateView{State: progress.State, Since: progress.Since, Updated: progress.Updated}
	candidate.turn = progress.Turn
	candidate.lastModelRequestAt = progress.LastModelRequestAt
	candidate.evidence.LastClassifier = progress.Verdict
	candidate.evidence.LastHarnessEvent = progress.HarnessEvent
	candidate.resolveSoonLocked()
	return candidate
}

func (m *Monitor) RebuildCandidates() {
	if m == nil {
		return
	}
	r := m.registry
	r.mu.Lock()
	m.mu.Lock()
	for i := range m.pendingConversations {
		pending := &m.pendingConversations[i]
		if pending.candidate != nil {
			continue
		}
		proposed := pending.Conversation
		terminal := proposed.Terminal
		if terminal == "" {
			terminal = m.primaryTerminalLocked()
		}
		if terminal == "" {
			terminal = m.watch.terminalID
		}
		linked, profile := m.watch.linked, m.profile
		same := m.conversation == "" || m.conversation == proposed.NativeID
		m.mu.Unlock()
		candidate := m
		if !same {
			candidate = m.rebuiltCandidate(pending.SavedConversation)
		}
		if linked {
			if existing := r.conversationLocked(profile, proposed.NativeID); existing != nil {
				candidate = existing
			}
		}
		m.mu.Lock()
		pending.candidate, pending.terminal = candidate, terminal
		if pending.receipt == nil {
			pending.receipt = &ConversationReceipt{done: make(chan struct{}), moves: proposed.Terminal != "" && !same}
		}
		r.monitors[candidate] = struct{}{}
		r.owners[terminal] = m
		r.inputs[terminal] = candidate
	}
	m.mu.Unlock()
	r.mu.Unlock()
}

func (m *Monitor) SettleConversation(nativeID string, bound *Monitor, reason string) bool {
	if m == nil || bound == nil {
		return false
	}
	m.mu.Lock()
	further := false
	if len(m.pendingConversations) > 0 {
		for _, pending := range m.pendingConversations[1:] {
			further = further || pending.terminal == m.pendingConversations[0].terminal
		}
	}
	m.mu.Unlock()
	bound.mu.Lock()
	linked := bound.watch.linked
	bound.mu.Unlock()
	if further && !linked {
		bound.FinishAndSettleUsage()
	}
	bound.mu.Lock()
	final := bound.viewLocked()
	bound.mu.Unlock()
	if !bound.save(final) {
		return false
	}
	releaseTarget := final
	published := false
	defer func() {
		if !published {
			bound.releaseSaveIfIdle(releaseTarget)
		}
	}()
	if !bound.savePending() {
		return false
	}
	r := m.registry
	r.mu.Lock()
	m.mu.Lock()
	if len(m.pendingConversations) == 0 || m.pendingConversations[0].NativeID != nativeID {
		m.mu.Unlock()
		r.mu.Unlock()
		return false
	}
	head := m.pendingConversations[0]
	var tail, remaining []pendingConversation
	for _, pending := range m.pendingConversations[1:] {
		if pending.terminal == head.terminal {
			tail = append(tail, pending)
		} else {
			remaining = append(remaining, pending)
		}
	}
	if bound != m {
		bound.mu.Lock()
	}
	target := append([]pendingConversation(nil), bound.pendingConversations...)
	if bound == m {
		target = remaining
	}
	target = append(target, tail...)
	var err error
	if r.saver != nil {
		err = r.saver.MovePending(m.pendingSession, bound.session, savedConversations(remaining), savedConversations(target))
	}
	if err != nil {
		m.logf("monitor pending handoff: %v", err)
		m.retrySaveLocked()
	} else {
		m.pendingConversations = remaining
		bound.pendingConversations = target
		m.pendingDirty, bound.pendingDirty = false, false
		m.pendingSession, bound.pendingSession = m.session, bound.session
		if head.candidate == bound {
			bound.conversationInput = head.Conversation
			bound.conversation = head.NativeID
		}
		delete(r.owners, head.terminal)
		for _, pending := range tail {
			r.owners[pending.terminal] = bound
		}
		if len(tail) == 0 {
			delete(r.inputs, head.terminal)
		}
		if head.receipt != nil {
			if reason != "" {
				head.receipt.err = errors.New(reason)
			}
			close(head.receipt.done)
		}
	}
	next := bound.viewLocked()
	if bound != m {
		bound.mu.Unlock()
	}
	m.mu.Unlock()
	r.mu.Unlock()
	if err != nil {
		return false
	}
	if head.candidate != nil && head.candidate != bound {
		r.discardUnbound(head.candidate)
	}
	published = bound.publish(next)
	return true
}

func (r *Registry) DropPendingConversations(terminal harness.TerminalID) {
	r.mu.Lock()
	owner := r.owners[terminal]
	delete(r.owners, terminal)
	delete(r.inputs, terminal)
	var dropped []*Monitor
	if owner != nil {
		owner.mu.Lock()
		var remaining []pendingConversation
		for _, pending := range owner.pendingConversations {
			if pending.terminal != terminal {
				remaining = append(remaining, pending)
				continue
			}
			dropped = append(dropped, pending.candidate)
			if pending.receipt != nil {
				pending.receipt.err = errors.New("terminal runtime ended before its conversation was bound")
				close(pending.receipt.done)
			}
		}
		owner.pendingConversations = remaining
		owner.pendingDirty = true
		owner.savePendingLocked()
		owner.mu.Unlock()
	}
	r.mu.Unlock()
	for _, m := range dropped {
		if m != owner {
			r.discardUnbound(m)
		}
	}
	if owner != nil {
		owner.Refresh()
	}
}

func (m *Monitor) SetConversation(observation ConversationObservation) {
	if m == nil {
		return
	}
	m.mu.Lock()
	if len(m.pendingConversations) == 0 {
		m.conversationInput = Conversation{ConversationObservation: observation}
	}
	m.mu.Unlock()
}

func (m *Monitor) QueueConversationWhile(absent func() bool, observation ConversationObservation) bool {
	if m == nil {
		return false
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if !absent() {
		return false
	}
	m.queuedConversation = &observation
	return true
}

func (m *Monitor) TakeQueuedConversation() (ConversationObservation, bool) {
	if m == nil {
		return ConversationObservation{}, false
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	observation := m.queuedConversation
	m.queuedConversation = nil
	if observation == nil {
		return ConversationObservation{}, false
	}
	return *observation, true
}

func (m *Monitor) ObserveResumeID(nativeID string) (*ConversationReceipt, bool) {
	return m.ProposeConversation(ConversationObservation{NativeID: nativeID}, ConversationReported, "", "")
}

func (r *Registry) Monitors() []*Monitor { return r.each() }

func (m *Monitor) SessionFacts() harness.SessionFacts {
	if m == nil {
		return harness.SessionFacts{}
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.sessionFactsLocked()
}

func (m *Monitor) sessionFactsLocked() harness.SessionFacts {
	conversation := m.conversationInput.ConversationObservation
	if m.conversation != "" {
		conversation.NativeID = m.conversation
	}
	return harness.SessionFacts{
		Session: m.session, Harness: string(m.agent), Profile: m.profile, Lifetime: m.lifetime, Terminal: m.primaryTerminalLocked(),
		Conversation: conversation.NativeID, Path: conversation.TranscriptPath,
		Run: m.runRecord.ID, RunOwner: m.runRecord.Owner, Route: m.runRecord.Route,
	}
}

func (m *Monitor) AdoptDropped(candidate *Monitor) {
	if m == nil || candidate == nil {
		return
	}
	candidate.mu.Lock()
	state, evidence, turn, lastModelRequestAt, judged := candidate.state, candidate.evidence, candidate.turn, candidate.lastModelRequestAt, candidate.judged
	candidate.mu.Unlock()
	m.mu.Lock()
	if len(m.pendingConversations) == 0 {
		m.mu.Unlock()
		return
	}
	conversation := m.pendingConversations[0].Conversation
	m.conversation, m.state, m.evidence, m.judged = conversation.NativeID, state, evidence, judged
	m.unseenRun = sessionstate.Resolution{}
	m.conversationInput, m.turn, m.lastModelRequestAt = conversation, turn, lastModelRequestAt
	m.input.observePhaseLocked(state.State)
	m.armWakeLocked()
	m.mu.Unlock()
	m.StartTranscriptWatcher(conversation.TranscriptPath)
}

func (m *Monitor) savePending() bool {
	r := m.registry
	if r.saver == nil {
		return true
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.savePendingLocked()
}

func (m *Monitor) savePendingLocked() bool {
	if m.registry.saver == nil || !m.pendingDirty && m.pendingSession == m.session {
		return true
	}
	if err := m.registry.saver.MovePending(m.pendingSession, m.session, nil, savedConversations(m.pendingConversations)); err != nil {
		m.logf("monitor save pending: %v", err)
		m.retrySaveLocked()
		return false
	}
	m.pendingSession = m.session
	m.pendingDirty = false
	return true
}

func (r *Registry) Conversation(profile, native string) *Monitor {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.conversationLocked(profile, native)
}

func (r *Registry) conversationLocked(profile, native string) *Monitor {
	var unbound *Monitor
	for m := range r.monitors {
		m.mu.Lock()
		matches := m.watch.linked && m.profile == profile && m.conversation == native && !m.stopped
		bound := m.session != ""
		m.mu.Unlock()
		if matches {
			if bound {
				return m
			}
			unbound = m
		}
	}
	return unbound
}

func (r *Registry) discardUnbound(candidate *Monitor) {
	r.mu.Lock()
	if candidate.Session() != "" {
		r.mu.Unlock()
		return
	}
	for owner := range r.monitors {
		owner.mu.Lock()
		referenced := false
		for _, pending := range owner.pendingConversations {
			referenced = referenced || pending.candidate == candidate
		}
		owner.mu.Unlock()
		if referenced {
			r.mu.Unlock()
			return
		}
	}
	r.forgetLocked(candidate)
	r.mu.Unlock()
	candidate.Stop()
}
