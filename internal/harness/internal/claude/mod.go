package claude

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/unixsock"
	"os/exec"
)

// Receipt: 26% of 6,927 Claude turns on oma were still running at 5 minutes (turn_duration in ~/.claude/projects,
// 2026-12-06). The user chose 5 minutes for how long their own words may wait for a turn's end.
const claudeUsersWordsGrace = 5 * time.Minute

const (
	claudeModPollHold           = 25 * time.Second
	claudeModFirstPollTripwire  = 30 * time.Second
	claudeModReachWindow        = 5 * time.Second
	claudeModAckWait            = 10 * time.Second
	claudeVersionLimit          = 5 * time.Second
	claudeModPollPath           = "/claude/next"
	claudeModAckPath            = "/claude/ack"
	claudeModReturnPath         = "/claude/return"
	claudeModCompactedPath      = "/claude/compacted"
	claudeModStopPath           = "/claude/stop"
	claudeModTurnPath           = "/claude/turn"
	claudeModKindEndHold        = "end_hold"
	claudeModOutcomeHeld        = "held"
	claudeModOutcomeAppended    = "appended"
	claudeModOutcomeInterrupted = "interrupted"
	claudeModOutcomeSubmitted   = "submitted"
	claudeModOutcomeStopped     = "stopped"
	claudeModOutcomeRefused     = "refused"
	claudeModOutcomeForTyping   = "for_typing"
	claudeModCompactCompacted   = "compacted"
	claudeModCompactSkipped     = "skipped"
	claudeModCompactBusy        = "busy"
	claudeModCompactReady       = "ready"
	claudeModCompactFailed      = "failed"
	claudeVersionUnknown        = "Claude Code of unknown version"
	claudeModNotConnected       = "the Claude Code mod is not connected in this session"
	claudeShortSessionLength    = 8
)

var errClaudeModStopping = errors.New("the daemon is stopping; retry once it is back")

type claudeMod struct {
	host      harness.Host
	mu        sync.Mutex
	server    *http.Server
	closed    bool
	terminals map[harness.TerminalID]*claudeModTerminal
	firstPoll map[harness.TerminalID]stepclock.Timer
	settling  map[string]bool
}

type claudeModTerminal struct {
	id                harness.TerminalID
	instance          string
	replacedInstances map[string]bool
	poll              *claudeModPoll
	reach             stepclock.Timer
	queued            []*claudeModDelivery
	handed            map[string]*claudeModDelivery
	held              map[string]*claudeModHeld
	compacting        map[string]protocol.SessionID
	refusedCompact    protocol.SessionID
	accepted          uint64
	stop              claudeModStop
	grace             claudeModGrace
}

type claudeModGrace struct {
	turn        string
	timer       stepclock.Timer
	owesEndHold bool
}

type claudeModStop struct {
	turn string
	at   time.Time
}

type claudeModPoll struct {
	given    chan struct{}
	replaced chan struct{}
	delivery *claudeModDelivery
	endHold  string
}

type claudeModEndHold struct {
	Kind string `json:"kind"`
	Turn string `json:"turn"`
}

type claudeModDelivery struct {
	session protocol.SessionID
	input   harness.Input
	compact bool
	answer  chan harness.Custody
}

func (delivery *claudeModDelivery) wire() any {
	if delivery.compact {
		return map[string]string{"id": delivery.input.ID, "kind": "compact"}
	}
	message := claudeModMessage{ID: delivery.input.ID, Kind: "input", Text: delivery.input.Text, UserWords: delivery.input.Voice == harness.VoiceUser, Ring: delivery.input.Ring}
	switch delivery.input.Turn {
	case harness.Steer:
		message.Turn = "steer"
	case harness.Interrupt:
		message.Turn = "interrupt"
	}
	return message
}

type claudeModMessage struct {
	ID        string                    `json:"id"`
	Kind      string                    `json:"kind,omitempty"`
	Text      string                    `json:"text"`
	UserWords bool                      `json:"user_words,omitempty"`
	Turn      string                    `json:"turn,omitempty"`
	Ring      *protocol.InboxRingRecord `json:"ring,omitempty"`
}

type claudeModHeld struct {
	session  protocol.SessionID
	input    harness.Input
	accepted uint64
}

func newClaudeMod(host harness.Host) *claudeMod {
	return &claudeMod{
		host:      host,
		terminals: make(map[harness.TerminalID]*claudeModTerminal),
		firstPoll: make(map[harness.TerminalID]stepclock.Timer),
		settling:  make(map[string]bool),
	}
}

func (m *claudeMod) forLaunch(terminal harness.TerminalID) (claudeModSpec, error) {
	if err := m.serve(); err != nil {
		return claudeModSpec{}, fmt.Errorf("the Claude Code mod, which carries attn's input to Claude, did not start: %w", err)
	}
	m.awaitFirstPoll(terminal)
	return claudeModSpec{Dir: claudemod.Dir(m.host.DataDir()), Socket: claudemod.SocketPath(m.host.DataDir())}, nil
}

func (m *claudeMod) serve() error {
	if err := m.listen(); err != nil {
		return fmt.Errorf("listen: %w", err)
	}
	dir := claudemod.Dir(m.host.DataDir())
	if err := claudemod.Install(dir); err != nil {
		return fmt.Errorf("install in %s: %w", dir, err)
	}
	return nil
}

func (m *claudeMod) awaitFirstPoll(terminal harness.TerminalID) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if earlier := m.firstPoll[terminal]; earlier != nil {
		earlier.Stop()
	}
	var timer stepclock.Timer
	timer = m.host.Clock().AfterFunc(claudemod.FirstPollTimer, claudeModFirstPollTripwire, func() {
		m.host.Life().Do("claudeModFirstPollMissed", func() { m.firstPollMissed(terminal, &timer) })
	})
	m.firstPoll[terminal] = timer
}

func (m *claudeMod) firstPollMissed(terminal harness.TerminalID, timer *stepclock.Timer) {
	m.mu.Lock()
	missed := m.firstPoll[terminal] == *timer
	if missed {
		delete(m.firstPoll, terminal)
	}
	m.mu.Unlock()
	if !missed {
		return
	}
	claude := m.claudeVersionLabel()
	if session, ok := m.host.Sessions().Showing(terminal); ok {
		m.host.Events().Reach(session, harness.Reach{Reason: claudeModMissedReason(session, claude)})
	}
	if _, live := m.host.Terminals().Live(context.Background())[terminal]; live {
		m.host.Logf("claude mod: first_poll_tripwire=%s; %s in terminal %s launched with the mod but never polled, so its input waits for the mod", claudeModFirstPollTripwire, claude, terminal)
	}
}

func claudeModMissedReason(session protocol.SessionID, claude string) string {
	return fmt.Sprintf("attn resumed Claude session %s, but the mod in %s never polled within %s, so its mail waits; the mail is delivered if the mod polls later. If this Claude Code version broke the mod, attn needs a fix for that version", claudeShortSession(session), claude, claudeModFirstPollTripwire)
}

func claudeShortSession(id protocol.SessionID) string {
	if len(id) <= claudeShortSessionLength {
		return string(id)
	}
	return string(id[:claudeShortSessionLength])
}

func (m *claudeMod) claudeVersionLabel() string {
	binary, err := m.host.Executable(claudeID, harness.Terminal, Facts().Executable, "")
	if err != nil {
		return claudeVersionUnknown
	}
	ctx, cancel := context.WithTimeout(m.host.Life().Context(), claudeVersionLimit)
	defer cancel()
	cmd := exec.CommandContext(ctx, binary, "--version")
	cmd.Env = append(os.Environ(), m.host.LoginEnv()...)
	out, err := cmd.Output()
	version, ok := strings.CutSuffix(strings.TrimSpace(string(out)), " (Claude Code)")
	if err != nil || !ok {
		return claudeVersionUnknown
	}
	return "Claude Code " + version
}

func (m *claudeMod) listen() error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.server != nil {
		return nil
	}
	if m.closed {
		return errClaudeModStopping
	}
	if err := unixsock.EnsurePrivateDir(claudemod.SocketDir(m.host.DataDir())); err != nil {
		return err
	}
	socket := claudemod.SocketPath(m.host.DataDir())
	listener, err := m.host.ListenAgentSocket(socket)
	if err != nil {
		return err
	}
	mux := http.NewServeMux()
	mux.HandleFunc("GET "+claudeModPollPath, m.servePoll)
	mux.HandleFunc("POST "+claudeModAckPath, m.serveAck)
	mux.HandleFunc("POST "+claudeModReturnPath, m.serveReturn)
	mux.HandleFunc("POST "+claudeModCompactedPath, m.serveCompacted)
	mux.HandleFunc("POST "+claudeModStopPath, m.serveStop)
	mux.HandleFunc("POST "+claudeModTurnPath, m.serveTurn)
	server := &http.Server{Handler: mux}
	if !m.host.Life().Go("claudeModServer", func() { _ = server.Serve(listener) }) {
		_ = listener.Close()
		_ = os.Remove(socket)
		return errClaudeModStopping
	}
	m.server = server
	return nil
}

func (m *claudeMod) close() {
	m.mu.Lock()
	server := m.server
	m.server, m.closed = nil, true
	m.mu.Unlock()
	if server == nil {
		return
	}
	_ = server.Close()
	socket := claudemod.SocketPath(m.host.DataDir())
	_ = os.Remove(socket)
	_ = os.Remove(filepath.Dir(socket))
}

func (m *claudeMod) reachable(terminal harness.TerminalID) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.terminals[terminal] != nil
}

func (m *claudeMod) servePoll(w http.ResponseWriter, r *http.Request) {
	terminal, instance := harness.TerminalID(r.URL.Query().Get("terminal")), r.URL.Query().Get("instance")
	if terminal == "" || instance == "" {
		http.Error(w, "terminal and instance are required", http.StatusBadRequest)
		return
	}
	poll := &claudeModPoll{given: make(chan struct{}), replaced: make(chan struct{})}
	t := m.openPoll(terminal, instance, r.URL.Query().Get("turn"), poll)
	if t == nil {
		w.WriteHeader(http.StatusConflict)
		return
	}
	hold := m.host.Clock().NewTimer(claudemod.PollHoldTimer, claudeModPollHold)
	defer hold.Stop()
	select {
	case <-poll.given:
	case <-poll.replaced:
		w.WriteHeader(http.StatusConflict)
		return
	case <-hold.C():
	case <-r.Context().Done():
	case <-m.host.Life().Context().Done():
	}
	answer := m.closePoll(t, poll, r.Context().Err() != nil)
	if answer == nil {
		w.WriteHeader(http.StatusNoContent)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(answer)
}

func (m *claudeMod) openPoll(terminal harness.TerminalID, instance, runningTurn string, poll *claudeModPoll) *claudeModTerminal {
	m.mu.Lock()
	defer m.mu.Unlock()
	if timer := m.firstPoll[terminal]; timer != nil {
		timer.Stop()
		delete(m.firstPoll, terminal)
	}
	t := m.connectLocked(terminal, instance)
	if t == nil {
		return nil
	}
	if t.poll != nil {
		close(t.poll.replaced)
	}
	t.poll = poll
	if t.reach != nil {
		t.reach.Stop()
		t.reach = nil
	}
	if runningTurn != "" {
		m.countGraceLocked(t, runningTurn)
	}
	m.giveLocked(t)
	if t.poll == poll {
		stepclock.Receipt(claudemod.WaitingReceipt(instance))
	}
	return t
}

func (m *claudeMod) addTerminalLocked(terminal harness.TerminalID) *claudeModTerminal {
	t := &claudeModTerminal{id: terminal, replacedInstances: make(map[string]bool), handed: make(map[string]*claudeModDelivery), held: make(map[string]*claudeModHeld), compacting: make(map[string]protocol.SessionID)}
	m.terminals[terminal] = t
	return t
}

func (m *claudeMod) connectLocked(terminal harness.TerminalID, instance string) *claudeModTerminal {
	t := m.terminals[terminal]
	if t == nil {
		t = m.addTerminalLocked(terminal)
		told := stepclock.Process().Hold()
		if !m.host.Life().Go("claudeModReachable", func() {
			defer told()
			if session, ok := m.host.Sessions().Showing(terminal); ok {
				m.host.Events().Reach(session, harness.Reach{Up: true})
			}
		}) {
			told()
		}
	}
	if t.replacedInstances[instance] {
		return nil
	}
	if t.instance != instance {
		if t.instance != "" {
			t.replacedInstances[t.instance] = true
			for id, delivery := range t.handed {
				delete(t.handed, id)
				delivery.answer <- harness.Custody{Reason: "claude mod: reloaded before answering for input " + id}
			}
			m.returnHeldLocked(t, heldIDs(t), nil)
			m.endGraceLocked(t)
			m.failCompactingLocked(t, "the Claude mod reloaded before it reported the compact")
			if session := t.refusedCompact; session != "" {
				t.refusedCompact = ""
				m.host.Life().Go("claudeModCompactRetry", func() { m.compactReady(session) })
			}
			m.host.Life().Go("claudeModReloaded", func() {
				if session, ok := m.host.Sessions().Showing(terminal); ok {
					m.host.Events().Reloaded(session)
				}
			})
		}
		t.instance = instance
	}
	return t
}

func (m *claudeMod) expectModsToReconnect() {
	sessions := m.host.Sessions()
	live := m.host.Terminals().Live(context.Background())
	for _, session := range sessions.List() {
		if session.Agent != claudeID || session.Kind != harness.Terminal || sessions.Remote(session.ID) {
			continue
		}
		if _, watched := sessions.Evidence(session.ID); !watched {
			continue
		}
		terminal := sessions.PrimaryTerminal(session.ID)
		if _, running := live[terminal]; running {
			m.expectModToReconnect(terminal)
		}
	}
}

func (m *claudeMod) expectModToReconnect(terminal harness.TerminalID) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.terminals[terminal] == nil {
		m.armReachLocked(m.addTerminalLocked(terminal))
	}
}

func (m *claudeMod) closePoll(t *claudeModTerminal, poll *claudeModPoll, clientGone bool) any {
	m.mu.Lock()
	defer m.mu.Unlock()
	if t.poll == poll {
		m.pollEndedLocked(t)
		m.armReachLocked(t)
	}
	delivery := poll.delivery
	switch {
	case poll.endHold != "" && clientGone:
		if t.grace.turn == poll.endHold {
			t.grace.owesEndHold = true
		}
		return nil
	case poll.endHold != "":
		return claudeModEndHold{Kind: claudeModKindEndHold, Turn: poll.endHold}
	case delivery == nil:
		return nil
	case clientGone:
		delete(t.handed, delivery.input.ID)
		t.queued = append([]*claudeModDelivery{delivery}, t.queued...)
		return nil
	case delivery.compact:
		delete(t.handed, delivery.input.ID)
		t.compacting[delivery.input.ID] = delivery.session
		delivery.answer <- harness.Custody{Outcome: harness.Taken, At: m.host.Clock().Wall()}
	}
	return delivery.wire()
}

func (m *claudeMod) pollEndedLocked(t *claudeModTerminal) {
	t.poll = nil
	stepclock.Receipt(claudemod.AwayReceipt(t.instance))
}

func (m *claudeMod) giveLocked(t *claudeModTerminal) {
	poll := t.poll
	switch {
	case poll == nil:
		return
	case t.grace.owesEndHold:
		t.grace.owesEndHold = false
		poll.endHold = t.grace.turn
	case len(t.queued) > 0:
		delivery := t.queued[0]
		t.queued = t.queued[1:]
		t.handed[delivery.input.ID] = delivery
		poll.delivery = delivery
	default:
		return
	}
	m.pollEndedLocked(t)
	close(poll.given)
	m.armReachLocked(t)
}

func (m *claudeMod) countGraceLocked(t *claudeModTerminal, turn string) {
	if t.grace.turn == turn {
		return
	}
	m.endGraceLocked(t)
	t.grace.turn = turn
	t.grace.timer = m.host.Clock().AfterFunc(claudemod.GraceTimer, claudeUsersWordsGrace, func() { m.gracePassed(t, turn) })
}

func (m *claudeMod) endGraceLocked(t *claudeModTerminal) {
	if t.grace.timer != nil {
		t.grace.timer.Stop()
	}
	t.grace = claudeModGrace{}
}

func (m *claudeMod) gracePassed(t *claudeModTerminal, turn string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.terminals[t.id] != t || t.grace.turn != turn {
		return
	}
	m.host.Logf("claude mod: users_words_grace=%s; the turn in terminal %s ran past it, so its mod ends the hold on the user's words and attn types them", claudeUsersWordsGrace, t.id)
	t.grace.owesEndHold = true
	m.giveLocked(t)
}

type claudeModTurn struct {
	Terminal harness.TerminalID `json:"terminal"`
	Instance string             `json:"instance"`
	Turn     string             `json:"turn"`
	Running  bool               `json:"running"`
}

func (m *claudeMod) serveTurn(w http.ResponseWriter, r *http.Request) {
	var turn claudeModTurn
	if err := json.NewDecoder(r.Body).Decode(&turn); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	if turn.Turn == "" {
		http.Error(w, "turn is required", http.StatusBadRequest)
		return
	}
	m.mu.Lock()
	if t := m.terminals[turn.Terminal]; t != nil && t.instance == turn.Instance {
		switch {
		case turn.Running:
			m.countGraceLocked(t, turn.Turn)
		case t.grace.turn == turn.Turn:
			m.endGraceLocked(t)
		}
	}
	m.mu.Unlock()
	if !turn.Running {
		w.WriteHeader(http.StatusNoContent)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]int64{"grace_ms": claudeUsersWordsGrace.Milliseconds()})
}

func (m *claudeMod) armReachLocked(t *claudeModTerminal) {
	if t.reach != nil {
		t.reach.Stop()
	}
	var timer stepclock.Timer
	timer = m.host.Clock().AfterFunc(claudemod.ReachTimer, claudeModReachWindow, func() { m.reachLost(t, &timer) })
	t.reach = timer
}

func (m *claudeMod) reachLost(t *claudeModTerminal, timer *stepclock.Timer) {
	if !m.dropUnreachable(t, timer) {
		return
	}
	if session, ok := m.host.Sessions().Showing(t.id); ok {
		m.host.Events().Reach(session, harness.Reach{})
	}
}

func (m *claudeMod) dropUnreachable(t *claudeModTerminal, timer *stepclock.Timer) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.terminals[t.id] != t || t.reach != *timer || t.poll != nil {
		return false
	}
	if len(t.handed) > 0 {
		m.armReachLocked(t)
		return false
	}
	delete(m.terminals, t.id)
	m.endGraceLocked(t)
	if t.instance == "" {
		m.host.Logf("claude mod: reach_window=%s; terminal %s did not reconnect after the daemon started, so its input waits for the mod", claudeModReachWindow, t.id)
	}
	for _, delivery := range t.queued {
		delivery.answer <- harness.Custody{Reason: "claude mod: reach_window=" + claudeModReachWindow.String() + "; the mod stopped polling before taking input " + delivery.input.ID + ", send it again"}
	}
	t.queued = nil
	m.returnHeldLocked(t, heldIDs(t), nil)
	m.failCompactingLocked(t, "the Claude mod stopped polling before it reported the compact")
	return true
}

func heldIDs(t *claudeModTerminal) []string {
	ids := make([]string, 0, len(t.held))
	for id := range t.held {
		ids = append(ids, id)
	}
	return ids
}

type claudeModAck struct {
	Terminal     harness.TerminalID        `json:"terminal"`
	Instance     string                    `json:"instance"`
	ID           string                    `json:"id"`
	Outcome      string                    `json:"outcome"`
	Reason       string                    `json:"reason"`
	Ring         *protocol.InboxRingRecord `json:"ring"`
	StoppedTurn  string                    `json:"stopped_turn"`
	StoppedMsAgo int64                     `json:"stopped_ms_ago"`
}

func (a claudeModAck) takenAs() *protocol.PeerTurn {
	switch a.Outcome {
	case claudeModOutcomeAppended:
		return protocol.Ptr(protocol.PeerTurnSteer)
	case claudeModOutcomeInterrupted:
		return protocol.Ptr(protocol.PeerTurnInterrupt)
	}
	return nil
}

func (m *claudeMod) serveAck(w http.ResponseWriter, r *http.Request) {
	var ack claudeModAck
	if err := json.NewDecoder(r.Body).Decode(&ack); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	switch ack.Outcome {
	case claudeModOutcomeHeld, claudeModOutcomeAppended, claudeModOutcomeInterrupted, claudeModOutcomeSubmitted, claudeModOutcomeStopped, claudeModOutcomeRefused, claudeModOutcomeForTyping:
	default:
		http.Error(w, "unknown outcome "+ack.Outcome, http.StatusBadRequest)
		return
	}
	m.acknowledge(ack)
	if ack.Outcome == claudeModOutcomeStopped {
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]int64{"hold_ms": harness.StopHold.Milliseconds()})
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (m *claudeMod) acknowledge(ack claudeModAck) {
	m.mu.Lock()
	defer m.mu.Unlock()
	t := m.terminals[ack.Terminal]
	if t != nil && t.instance != "" && t.instance != ack.Instance {
		return
	}
	if ack.Ring != nil && (t == nil || t.held[ack.ID] == nil) {
		m.settledLocked(ack.ID, *ack.Ring, true, ack.takenAs())
	}
	if t == nil {
		return
	}
	delivery := t.handed[ack.ID]
	delete(t.handed, ack.ID)
	answer := func(custody harness.Custody) {
		if delivery != nil {
			delivery.answer <- custody
		}
	}
	taken := harness.Custody{Outcome: harness.Taken, At: m.host.Clock().Wall()}
	switch ack.Outcome {
	case claudeModOutcomeHeld:
		if delivery != nil {
			t.accepted++
			t.held[ack.ID] = &claudeModHeld{session: delivery.session, input: delivery.input, accepted: t.accepted}
		}
		answer(harness.Custody{Outcome: harness.Held, At: taken.At})
	case claudeModOutcomeSubmitted, claudeModOutcomeInterrupted:
		m.typedLocked(t, ack.ID, ack.takenAs())
		answer(taken)
	case claudeModOutcomeAppended:
		m.typedLocked(t, ack.ID, ack.takenAs())
	case claudeModOutcomeStopped:
		answer(m.stoppedLocked(t, ack))
	case claudeModOutcomeRefused:
		answer(harness.Custody{Reason: "claude mod: Claude refused input " + ack.ID + ": " + ack.Reason})
	case claudeModOutcomeForTyping:
		m.host.Logf("claude mod: input %s goes to terminal %s by typing: %s", ack.ID, t.id, ack.Reason)
		answer(harness.Custody{Outcome: harness.NotMine})
	}
}

func (m *claudeMod) stoppedLocked(t *claudeModTerminal, ack claudeModAck) harness.Custody {
	now := m.host.Clock().Now()
	if t.stop.at.IsZero() || t.stop.turn != ack.StoppedTurn {
		t.stop = claudeModStop{turn: ack.StoppedTurn, at: now.Add(-time.Duration(ack.StoppedMsAgo) * time.Millisecond)}
	}
	if now.Sub(t.stop.at) < harness.StopHold {
		return harness.Custody{Outcome: harness.Stopped, At: t.stop.at}
	}
	m.host.Logf("claude mod: input %s waited out the %s stop hold in terminal %s, so attn types it", ack.ID, harness.StopHold, t.id)
	return harness.Custody{Outcome: harness.NotMine}
}

type claudeModReturn struct {
	Terminal harness.TerminalID `json:"terminal"`
	Instance string             `json:"instance"`
	Returns  []claudeModMessage `json:"returns"`
}

func (m *claudeMod) serveReturn(w http.ResponseWriter, r *http.Request) {
	var ret claudeModReturn
	if err := json.NewDecoder(r.Body).Decode(&ret); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	session, shown := m.host.Sessions().Showing(ret.Terminal)
	m.mu.Lock()
	settled := m.takeReturnsLocked(ret, session, shown)
	m.mu.Unlock()
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string][]string{"settled": settled})
}

func (m *claudeMod) takeReturnsLocked(ret claudeModReturn, session protocol.SessionID, shown bool) []string {
	t := m.terminals[ret.Terminal]
	switch {
	case t == nil || t.instance == "":
		t = m.connectLocked(ret.Terminal, ret.Instance)
		m.armReachLocked(t)
	case t.instance != ret.Instance:
		return nil
	}
	settled := []string{}
	var known []string
	turns := map[string]harness.TurnUse{}
	for _, back := range ret.Returns {
		held := t.held[back.ID] != nil
		switch {
		case back.Ring != nil:
			done, settling := m.settling[back.ID]
			if done {
				delete(m.settling, back.ID)
				settled = append(settled, back.ID)
			} else if !settling {
				m.settling[back.ID] = false
				if held {
					known = append(known, back.ID)
				} else {
					m.settledLocked(back.ID, *back.Ring, false, nil)
				}
			}
		case held:
			known = append(known, back.ID)
			turns[back.ID] = back.returnedTurn()
			settled = append(settled, back.ID)
		case back.UserWords && shown:
			m.host.Events().Returned(session, back.ID, back.Text, back.returnedTurn())
			settled = append(settled, back.ID)
		case !back.UserWords:
			m.host.Logf("claude mod: dropped returned input %s; the next one replaces it", back.ID)
			settled = append(settled, back.ID)
		}
	}
	m.returnHeldLocked(t, known, turns)
	return settled
}

func (m claudeModMessage) returnedTurn() harness.TurnUse {
	if m.Turn == "steer" {
		return harness.Steer
	}
	return harness.Queue
}

func (m *claudeMod) returnHeldLocked(t *claudeModTerminal, ids []string, turns map[string]harness.TurnUse) {
	var back []*claudeModHeld
	for _, id := range ids {
		if held := t.held[id]; held != nil {
			delete(t.held, id)
			back = append(back, held)
		}
	}
	slices.SortFunc(back, func(a, b *claudeModHeld) int { return cmp.Compare(a.accepted, b.accepted) })
	for _, held := range back {
		switch {
		case held.input.Ring != nil:
			m.settledLocked(held.input.ID, *held.input.Ring, false, nil)
		case held.input.Voice == harness.VoiceUser:
			m.host.Events().Returned(held.session, held.input.ID, held.input.Text, turns[held.input.ID])
		default:
			m.host.Logf("claude mod: dropped returned input %s; the next one replaces it", held.input.ID)
		}
	}
}

func (m *claudeMod) typedLocked(t *claudeModTerminal, id string, takenAs *protocol.PeerTurn) {
	held := t.held[id]
	delete(t.held, id)
	if held != nil && held.input.Ring != nil {
		m.settledLocked(id, *held.input.Ring, true, takenAs)
	}
}

func (m *claudeMod) settledLocked(id string, ring protocol.InboxRingRecord, placed bool, takenAs *protocol.PeerTurn) {
	m.host.Events().Settled(id, ring, placed, takenAs, func() { m.reported(id) })
}

func (m *claudeMod) reported(id string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, askedByMod := m.settling[id]; askedByMod {
		m.settling[id] = true
	}
}

func (m *claudeMod) compactReady(session protocol.SessionID) {
	m.host.Events().Compaction(session, harness.Compaction{Result: harness.CompactionReady})
}

type claudeModCompacted struct {
	Terminal harness.TerminalID `json:"terminal"`
	Instance string             `json:"instance"`
	ID       string             `json:"id"`
	Outcome  string             `json:"outcome"`
	Reason   string             `json:"reason"`
}

func (c claudeModCompacted) outcome() (harness.Compaction, bool) {
	switch c.Outcome {
	case claudeModCompactCompacted:
		return harness.Compaction{Result: harness.Compacted}, true
	case claudeModCompactSkipped:
		return harness.Compaction{Result: harness.CompactionFailed, Reason: "Claude skipped it: " + c.Reason}, true
	case claudeModCompactFailed:
		return harness.Compaction{Result: harness.CompactionFailed, Reason: c.Reason}, true
	}
	return harness.Compaction{Result: harness.Compacted}, false
}

func (m *claudeMod) serveCompacted(w http.ResponseWriter, r *http.Request) {
	var compacted claudeModCompacted
	if err := json.NewDecoder(r.Body).Decode(&compacted); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	outcome, ok := compacted.outcome()
	if !ok && compacted.Outcome != claudeModCompactBusy && compacted.Outcome != claudeModCompactReady {
		http.Error(w, "unknown outcome "+compacted.Outcome, http.StatusBadRequest)
		return
	}
	m.mu.Lock()
	var session protocol.SessionID
	if t := m.terminals[compacted.Terminal]; t != nil && t.instance == compacted.Instance {
		if compacted.Outcome == claudeModCompactReady {
			session, t.refusedCompact = t.refusedCompact, ""
		} else {
			session = t.compacting[compacted.ID]
			delete(t.compacting, compacted.ID)
		}
		if session != "" && compacted.Outcome == claudeModCompactBusy {
			t.refusedCompact = session
		}
	}
	m.mu.Unlock()
	switch {
	case session == "":
	case compacted.Outcome == claudeModCompactBusy:
		m.host.Events().Compaction(session, harness.Compaction{Input: compacted.ID, Result: harness.CompactionBusy, Reason: compacted.Reason})
	case compacted.Outcome == claudeModCompactReady:
		m.compactReady(session)
	default:
		outcome.Input = compacted.ID
		m.host.Events().Compaction(session, outcome)
	}
	w.WriteHeader(http.StatusNoContent)
}

func (m *claudeMod) failCompactingLocked(t *claudeModTerminal, why string) {
	for id, session := range t.compacting {
		delete(t.compacting, id)
		m.host.Life().Go("claudeModCompactLost", func() {
			m.host.Events().Compaction(session, harness.Compaction{Input: id, Result: harness.CompactionFailed, Reason: why})
		})
	}
}
