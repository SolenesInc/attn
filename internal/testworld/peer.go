package testworld

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"
	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/ghosttyvt"
	"github.com/victorarias/attn/internal/protocol"
)

type frame struct {
	event    string
	raw      json.RawMessage
	consumed bool
	// took names the sessions AwaitSession accepted from a frame listing several, so each can still take it.
	took map[string]bool
}

type sequencedOutput struct {
	seq  uint32
	data []byte
}

type Peer struct {
	T         testing.TB
	Initial   protocol.InitialStateMessage
	conn      *websocket.Conn
	mu        sync.Mutex
	grew      chan struct{}
	frames    []frame
	screens   map[string][]byte
	received  map[string][]sequencedOutput
	watermark map[string]uint32
	empties   map[string]int
	attached  map[string]bool
	panes     map[string]protocol.Desktop
	closeErr  error
	closing   bool
	typed     int
	syncs     map[string]chan struct{}
	link      bool
	onClose   func()
}

func newPeer(t testing.TB, conn *websocket.Conn) *Peer {
	p := &Peer{
		T:         t,
		conn:      conn,
		grew:      make(chan struct{}),
		screens:   map[string][]byte{},
		received:  map[string][]sequencedOutput{},
		watermark: map[string]uint32{},
		empties:   map[string]int{},
		attached:  map[string]bool{},
		panes:     map[string]protocol.Desktop{},
		syncs:     map[string]chan struct{}{},
	}
	go p.read()
	return p
}

func (p *Peer) read() {
	for {
		kind, data, err := p.conn.Read(context.Background())
		p.mu.Lock()
		if err != nil {
			p.closeErr = err
			close(p.grew)
			for id, answered := range p.syncs {
				close(answered)
				delete(p.syncs, id)
			}
			p.mu.Unlock()
			return
		}
		switch {
		case p.closing:
		case kind == websocket.MessageText && p.answerSync(data):
		case kind == websocket.MessageBinary:
			p.recordOutput(data)
		default:
			p.recordEvent(data)
		}
		close(p.grew)
		p.grew = make(chan struct{})
		p.mu.Unlock()
	}
}

func (p *Peer) recordOutput(data []byte) {
	if len(data) > 0 && p.recordChatFrame(data) {
		return
	}
	terminalID, seq, output, err := protocol.DecodePtyOutputFrame(data)
	sessionID := string(terminalID)
	if err != nil {
		return
	}
	if len(output) == 0 {
		p.empties[sessionID]++
	}
	p.received[sessionID] = append(p.received[sessionID], sequencedOutput{seq: seq, data: output})
	if p.attached[sessionID] {
		p.applyOutput(sessionID, seq, output)
	}
}

func (p *Peer) applyOutput(sessionID string, seq uint32, output []byte) {
	if watermark, ok := p.watermark[sessionID]; ok {
		if seq <= watermark {
			return
		}
		p.watermark[sessionID] = seq
	}
	p.screens[sessionID] = append(p.screens[sessionID], output...)
}

func (p *Peer) recordEvent(data []byte) {
	var envelope struct {
		Event string `json:"event"`
	}
	if err := json.Unmarshal(data, &envelope); err != nil {
		p.T.Errorf("daemon sent a frame that is not JSON: %v: %s", err, data)
		return
	}
	p.frames = append(p.frames, frame{event: envelope.Event, raw: data})
	switch envelope.Event {
	case protocol.EventRuntimeRespawned:
		var event protocol.RuntimeRespawnedMessage
		if json.Unmarshal(data, &event) == nil {
			id := string(event.ID)
			delete(p.attached, id)
			delete(p.received, id)
			delete(p.watermark, id)
			delete(p.screens, id)
		}
	case protocol.EventAttachResult:
		p.recordSnapshot(data)
	case protocol.EventGetScreenSnapshotResult:
		p.recordScreenSnapshot(data)
	case protocol.EventInitialState, protocol.EventProfileArrangementChanged:
		p.recordPanes(envelope.Event, data)
	}
}

// recordPanes keeps the desktops this peer received; an arrangement names every desktop of its profile.
func (p *Peer) recordPanes(event string, data []byte) {
	var carrier struct {
		Desktops []protocol.Desktop `json:"desktops"`
		Profile  *protocol.Profile  `json:"profile"`
	}
	if err := json.Unmarshal(data, &carrier); err != nil {
		return
	}
	if event == protocol.EventProfileArrangementChanged && carrier.Profile != nil {
		for id, desktop := range p.panes {
			if desktop.ProfileID == carrier.Profile.ID {
				delete(p.panes, id)
			}
		}
	}
	for _, desktop := range carrier.Desktops {
		p.panes[desktop.ID] = desktop
	}
}

// Terminal names the terminal a session's pane holds, as the desktops this peer received show it.
// It waits for a desktop that places the session.
func (p *Peer) Terminal(sessionID string) string {
	p.T.Helper()
	var pane protocol.DesktopPane
	p.until(func() string { return "a pane that shows session " + sessionID }, func() (bool, error) {
		var ok bool
		pane, ok = p.paneShowingLocked(sessionID)
		return ok, nil
	})
	return string(pane.RuntimeID)
}

// Pane is a pane that shows the session, of any kind, as the desktops this peer received place it. It waits for one.
func (p *Peer) Pane(sessionID string) protocol.DesktopPane {
	p.T.Helper()
	var pane protocol.DesktopPane
	p.until(func() string { return "a pane of any kind that shows session " + sessionID }, func() (bool, error) {
		var ok bool
		pane, ok = p.paneOfLocked(sessionID, false)
		return ok, nil
	})
	return pane
}

func (p *Peer) paneShowingLocked(sessionID string) (protocol.DesktopPane, bool) {
	return p.paneOfLocked(sessionID, true)
}

func (p *Peer) paneOfLocked(sessionID string, holdsTerminal bool) (protocol.DesktopPane, bool) {
	for _, desktop := range p.panes {
		for _, pane := range desktop.Panes {
			if pane.SessionID == protocol.SessionID(sessionID) && (pane.RuntimeID != "" || !holdsTerminal) {
				return pane, true
			}
		}
	}
	return protocol.DesktopPane{}, false
}

func (p *Peer) recordSnapshot(data []byte) {
	var result protocol.AttachResultMessage
	if err := json.Unmarshal(data, &result); err != nil || !result.Success {
		return
	}
	p.attached[string(result.ID)] = true
	if protocol.Deref(result.Revived) {
		delete(p.received, string(result.ID))
	}
	if result.Snapshot == nil {
		p.seed(string(result.ID), nil, nil)
		return
	}
	lastSeq := uint32(protocol.Deref(result.LastSeq))
	p.seed(string(result.ID), p.restoreScreen(string(result.ID), result.Snapshot.SnapshotB64), &lastSeq)
}

func (p *Peer) recordScreenSnapshot(data []byte) {
	var result protocol.GetScreenSnapshotResultMessage
	if err := json.Unmarshal(data, &result); err != nil || !result.Success {
		return
	}
	lastSeq := uint32(protocol.Deref(result.LastSeq))
	p.seed(string(result.ID), p.decodeScreen(string(result.ID), protocol.Deref(result.ScreenSnapshot)), &lastSeq)
}

func (p *Peer) decodeScreen(sessionID, encoded string) []byte {
	screen, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		p.T.Errorf("snapshot of %s is not base64: %v", sessionID, err)
	}
	return screen
}

func (p *Peer) restoreScreen(sessionID, encoded string) []byte {
	payload := p.decodeScreen(sessionID, encoded)
	if len(payload) == 0 {
		return nil
	}
	restored, err := ghosttyvt.Restore(payload, ghosttyvt.Options{})
	if err != nil {
		p.T.Errorf("snapshot of %s does not restore: %v", sessionID, err)
		return nil
	}
	defer restored.Close()
	return restored.VTDump()
}

func (p *Peer) seed(sessionID string, screen []byte, lastSeq *uint32) {
	p.screens[sessionID] = screen
	delete(p.watermark, sessionID)
	if lastSeq != nil {
		p.watermark[sessionID] = *lastSeq
	}
	for _, output := range p.received[sessionID] {
		p.applyOutput(sessionID, output.seq, output.data)
	}
}

func (p *Peer) Send(cmd any) {
	p.T.Helper()
	payload, err := json.Marshal(cmd)
	if err != nil {
		p.T.Fatalf("encode %T: %v", cmd, err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if err := p.conn.Write(ctx, websocket.MessageText, payload); err != nil {
		p.T.Fatalf("send %s: %v", payload, err)
	}
}

// Sync returns once every frame the daemon queued for this peer before the call has arrived. It asks for the bus
// status, which the daemon answers after the frames it queued first, and keeps the answer out of what the peer received.
func (p *Peer) Sync() {
	p.T.Helper()
	id := "sync-" + uuid.NewString()
	answered := make(chan struct{})
	p.mu.Lock()
	if p.closing || p.closeErr != nil {
		p.mu.Unlock()
		return
	}
	p.syncs[id] = answered
	p.mu.Unlock()
	p.Send(protocol.BusStatusGetMessage{Cmd: protocol.CmdBusStatusGet, RequestID: id})
	select {
	case <-answered:
	case <-time.After(fakeagent.HangGuard):
		p.T.Fatalf("the daemon did not answer a bus status request within %s", fakeagent.HangGuard)
	}
}

func (p *Peer) answerSync(data []byte) bool {
	if len(p.syncs) == 0 {
		return false
	}
	var answer struct {
		Event     string `json:"event"`
		RequestID string `json:"request_id"`
	}
	if json.Unmarshal(data, &answer) != nil || answer.Event != protocol.EventBusStatusResult {
		return false
	}
	answered, ok := p.syncs[answer.RequestID]
	if !ok {
		return false
	}
	close(answered)
	delete(p.syncs, answer.RequestID)
	return true
}

func (p *Peer) greeted() bool {
	if p.link {
		return false
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	return slices.ContainsFunc(p.frames, func(f frame) bool { return f.event == protocol.EventInitialState })
}

func (p *Peer) Closed() websocket.CloseError {
	p.T.Helper()
	var closeErr error
	p.until(func() string { return "the daemon to close the connection" }, func() (bool, error) {
		closeErr = p.closeErr
		return closeErr != nil, nil
	})
	var status websocket.CloseError
	if !errors.As(closeErr, &status) {
		p.T.Fatalf("the connection dropped without a close frame: %v", closeErr)
	}
	return status
}

func (p *Peer) AwaitOutputOrDesync(terminal string, match func(uint32, []byte) bool) bool {
	p.T.Helper()
	index := 0
	for {
		var outputs []sequencedOutput
		desync := false
		p.until(func() string { return "output or desync from terminal " + terminal }, func() (bool, error) {
			outputs = append(outputs, p.received[terminal][index:]...)
			index = len(p.received[terminal])
			for i := range p.frames {
				f := &p.frames[i]
				if f.consumed || f.event != protocol.EventPtyDesync {
					continue
				}
				var event protocol.PtyDesyncMessage
				if err := json.Unmarshal(f.raw, &event); err != nil {
					return false, err
				}
				if string(event.ID) == terminal {
					f.consumed = true
					desync = true
					break
				}
			}
			return len(outputs) > 0 || desync, nil
		})
		for _, output := range outputs {
			if match(output.seq, output.data) {
				return true
			}
		}
		if desync {
			return false
		}
	}
}

func (p *Peer) Received() []protocol.WebSocketEvent {
	p.mu.Lock()
	defer p.mu.Unlock()
	events := make([]protocol.WebSocketEvent, 0, len(p.frames))
	for _, f := range p.frames {
		var e protocol.WebSocketEvent
		if err := json.Unmarshal(f.raw, &e); err != nil {
			p.T.Errorf("event %s does not decode: %v", f.event, err)
			continue
		}
		events = append(events, e)
	}
	return events
}

// Log is every event the peer received so far, in arrival order, still encoded.
func (p *Peer) Log() []json.RawMessage {
	p.mu.Lock()
	defer p.mu.Unlock()
	log := make([]json.RawMessage, 0, len(p.frames))
	for _, f := range p.frames {
		log = append(log, f.raw)
	}
	return log
}

func (p *Peer) EventCount() int {
	p.mu.Lock()
	defer p.mu.Unlock()
	return len(p.frames)
}

func (p *Peer) Close() {
	p.mu.Lock()
	closed := p.closing
	p.closing = true
	p.mu.Unlock()
	_ = p.conn.Close(websocket.StatusNormalClosure, "")
	if p.onClose != nil && !closed {
		p.onClose()
	}
}

func (p *Peer) TypeLine(sessionID, text string) {
	p.T.Helper()
	terminal := p.Terminal(sessionID)
	p.attach(terminal)
	p.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: text + "\r"})
}

func (p *Peer) Type(sessionID, keys, source string) {
	p.T.Helper()
	terminal := p.Terminal(sessionID)
	p.attach(terminal)
	p.typed++
	probe := "type-" + strconv.Itoa(p.typed)
	written := Request(p, protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: keys, Source: protocol.Ptr(source), ProbeID: protocol.Ptr(probe)},
		protocol.EventPtyInputProbeResult, func(r protocol.PtyInputProbeResultMessage) bool { return r.ProbeID == probe })
	if !written.Success {
		p.T.Fatalf("typing %q into session %s: %s", keys, sessionID, protocol.Deref(written.Error))
	}
}

func (p *Peer) Watch(sessionID string) {
	p.T.Helper()
	p.attach(p.Terminal(sessionID))
}

// AwaitScreen attaches to the session's terminal once its launch has ended, as the app does, and
// waits for its screen to show text.
func (p *Peer) AwaitScreen(sessionID, text string) {
	p.T.Helper()
	p.awaitLaunchEnded(sessionID)
	p.AwaitTerminalScreen(p.Terminal(sessionID), text)
}

// awaitLaunchEnded waits until the latest frame that shows the session shows it with no launch. It
// reads frames without taking them, so other awaits still see each one.
func (p *Peer) awaitLaunchEnded(sessionID string) {
	p.T.Helper()
	id := protocol.SessionID(sessionID)
	shown, launching, scanned := false, false, 0
	p.until(func() string { return "session " + sessionID + " to end its launch" }, func() (bool, error) {
		for ; scanned < len(p.frames); scanned++ {
			var carrier struct {
				Session  *protocol.Session  `json:"session"`
				Sessions []protocol.Session `json:"sessions"`
			}
			if json.Unmarshal(p.frames[scanned].raw, &carrier) != nil {
				continue
			}
			if carrier.Session != nil {
				carrier.Sessions = append(carrier.Sessions, *carrier.Session)
			}
			for _, s := range carrier.Sessions {
				if s.ID == id {
					shown, launching = true, s.Launch != nil
				}
			}
		}
		return shown && !launching, nil
	})
}

func (p *Peer) AwaitTerminalScreen(terminal, text string) {
	p.T.Helper()
	p.AwaitTerminalScreenWhere(terminal, text, func(screen []byte) bool { return bytes.Contains(screen, []byte(text)) })
}

// AwaitTerminalScreenWhere waits for the output this peer received for terminal to satisfy shows, described by what.
func (p *Peer) AwaitTerminalScreenWhere(terminal, what string, shows func(screen []byte) bool) {
	p.T.Helper()
	for shown := false; !shown; {
		p.attach(terminal)
		settled := p.within(func() string {
			return "the screen of terminal " + terminal + " to show " + what
		}, func() (bool, error) {
			shown = shows(p.screens[terminal])
			return shown || !p.attached[terminal], nil
		})
		if !settled {
			p.T.Fatalf("still awaiting the screen of terminal %s to show %s after fakeagent.HangGuard=%s; it shows:\n%s", terminal, what, fakeagent.HangGuard, p.terminalText(terminal))
		}
	}
}

func (p *Peer) terminalText(terminal string) string {
	p.T.Helper()
	requestID := uuid.NewString()
	result := Request(p, protocol.TerminalReadTextMessage{
		Cmd:        protocol.CmdTerminalReadText,
		TerminalID: protocol.TerminalID(terminal),
		Mode:       protocol.TerminalReadModeScreen,
		RequestID:  protocol.Ptr(requestID),
	}, protocol.EventTerminalReadTextResult, func(r protocol.TerminalReadTextResultMessage) bool { return r.RequestID == requestID })
	if !result.Success {
		return "(cannot read the screen: " + protocol.Deref(result.Error) + ")"
	}
	return protocol.Deref(result.Text)
}

func (p *Peer) Screen(sessionID string) []byte {
	terminal := p.Terminal(sessionID)
	p.mu.Lock()
	defer p.mu.Unlock()
	return append([]byte(nil), p.screens[terminal]...)
}

const screenLogTailBytes = 4096

func (p *Peer) LogScreens() {
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, id := range slices.Sorted(maps.Keys(p.screens)) {
		screen := p.screens[id]
		tail := screen[max(0, len(screen)-screenLogTailBytes):]
		p.T.Logf("output this peer received for terminal %s (last %d of %d bytes): %q", id, len(tail), len(screen), tail)
	}
}

func (p *Peer) EmptyOutputs(sessionID string) int {
	terminal := p.Terminal(sessionID)
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.empties[terminal]
}

func (p *Peer) attach(terminal string) {
	p.T.Helper()
	p.mu.Lock()
	attached := p.attached[terminal]
	p.mu.Unlock()
	if attached {
		return
	}
	result := Request(p, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal)},
		protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return r.ID == protocol.TerminalID(terminal) })
	if !result.Success {
		p.T.Fatalf("attach %s refused: %s", terminal, protocol.Deref(result.Error))
	}
}

func (p *Peer) until(awaiting func() string, check func() (bool, error)) {
	p.T.Helper()
	if !p.within(awaiting, check) {
		p.mu.Lock()
		described := awaiting()
		p.mu.Unlock()
		p.T.Fatalf("still awaiting %s after fakeagent.HangGuard=%s", described, fakeagent.HangGuard)
	}
}

func (p *Peer) within(awaiting func() string, check func() (bool, error)) bool {
	p.T.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		done, grew, closeErr, described, err := p.observe(awaiting, check)
		switch {
		case err != nil:
			p.T.Fatalf("while awaiting %s: %v", described, err)
		case done:
			return true
		case closeErr != nil:
			p.T.Fatalf("connection closed (%v) while awaiting %s", closeErr, described)
		}
		select {
		case <-grew:
		case <-guard.C:
			return false
		}
	}
}

func (p *Peer) observe(awaiting func() string, check func() (bool, error)) (done bool, grew chan struct{}, closeErr error, described string, err error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	done, err = check()
	return done, p.grew, p.closeErr, awaiting(), err
}

func Await[T any](p *Peer, event string, match func(T) bool) T {
	p.T.Helper()
	return AwaitSince(p, 0, event, match)
}

func FindHarness(harnesses []protocol.Harness, id string) (protocol.Harness, bool) {
	for _, h := range harnesses {
		if h.ID == id {
			return h, true
		}
	}
	return protocol.Harness{}, false
}

// AwaitSince is Await over the frames from mark on, a len(p.Log()) taken earlier.
func AwaitSince[T any](p *Peer, mark int, event string, match func(T) bool) T {
	p.T.Helper()
	var found T
	p.takeSince(mark, event, func(f frame) (bool, error) {
		if f.event != event {
			return false, nil
		}
		var candidate T
		if err := json.Unmarshal(f.raw, &candidate); err != nil {
			return false, fmt.Errorf("decode %s: %w: %s", event, err, f.raw)
		}
		if match != nil && !match(candidate) {
			return false, nil
		}
		found = candidate
		return true, nil
	})
	return found
}

func AwaitEvent(p *Peer, awaiting string, match func(protocol.WebSocketEvent) bool) protocol.WebSocketEvent {
	p.T.Helper()
	var found protocol.WebSocketEvent
	p.take(awaiting, func(f frame) (bool, error) {
		var candidate protocol.WebSocketEvent
		if err := json.Unmarshal(f.raw, &candidate); err != nil {
			return false, fmt.Errorf("decode %s: %w: %s", f.event, err, f.raw)
		}
		if !match(candidate) {
			return false, nil
		}
		found = candidate
		return true, nil
	})
	return found
}

func Request[T any](p *Peer, cmd any, event string, match func(T) bool) T {
	p.T.Helper()
	p.Send(cmd)
	return Await(p, event, match)
}

func Refused(p *Peer) protocol.WebSocketEvent {
	p.T.Helper()
	return Await[protocol.WebSocketEvent](p, protocol.EventCommandError, nil)
}

func AwaitSession(p *Peer, id string, match func(protocol.Session) bool) protocol.Session {
	p.T.Helper()
	return AwaitSessionSince(p, 0, id, match)
}

// AwaitSessionFromConnect is AwaitSession that also accepts the session as the peer's initial_state showed it,
// for a state the daemon can reach before this peer connects.
func AwaitSessionFromConnect(p *Peer, id string, match func(protocol.Session) bool) protocol.Session {
	p.T.Helper()
	for _, s := range p.Initial.Sessions {
		if s.ID == protocol.SessionID(id) && match(s) {
			return s
		}
	}
	return AwaitSession(p, id, match)
}

// AwaitSessionSince is AwaitSession over the frames from mark on, a len(p.Log()) taken earlier.
func AwaitSessionSince(p *Peer, mark int, id string, match func(protocol.Session) bool) protocol.Session {
	p.T.Helper()
	var found protocol.Session
	scanned := mark
	var shown []string
	p.until(func() string {
		return fmt.Sprintf("an update of session %s; this peer was shown: %s", id, strings.Join(shown, ", "))
	}, func() (bool, error) {
		for ; scanned < len(p.frames); scanned++ {
			f := &p.frames[scanned]
			var carrier struct {
				Session  *protocol.Session  `json:"session"`
				Sessions []protocol.Session `json:"sessions"`
			}
			if err := json.Unmarshal(f.raw, &carrier); err != nil {
				continue
			}
			listed := len(carrier.Sessions) > 1
			if carrier.Session != nil {
				carrier.Sessions = append(carrier.Sessions, *carrier.Session)
			}
			taken := f.took[id] || (f.consumed && (!listed || f.took == nil))
			for _, s := range carrier.Sessions {
				if s.ID == protocol.SessionID(id) {
					shown = append(shown, shownState(s, taken))
				}
			}
			if taken {
				continue
			}
			for _, s := range carrier.Sessions {
				if s.ID == protocol.SessionID(id) && match(s) {
					found = s
					if listed {
						if f.took == nil {
							f.took = make(map[string]bool)
						}
						f.took[id] = true
					}
					f.consumed = true
					return true, nil
				}
			}
			if f.event == protocol.EventCommandError && !f.consumed {
				return false, fmt.Errorf("the daemon refused a command: %s", f.raw)
			}
		}
		return false, nil
	})
	return found
}

func shownState(s protocol.Session, taken bool) string {
	state := string(s.State)
	if reason := protocol.Deref(s.StateReason); reason != "" {
		state += " (" + reason + ")"
	}
	if taken {
		state += " to an earlier wait"
	}
	return state
}

func AwaitStateAfter(p *Peer, previous protocol.Session, match func(protocol.Session) bool) protocol.Session {
	p.T.Helper()
	after := stateSince(p.T, previous)
	return AwaitSession(p, string(previous.ID), func(s protocol.Session) bool {
		return stateSince(p.T, s).After(after) && match(s)
	})
}

func stateSince(t testing.TB, s protocol.Session) time.Time {
	t.Helper()
	since, err := time.Parse(time.RFC3339Nano, s.StateSince)
	if err != nil {
		t.Fatalf("session %s state_since %q: %v", s.ID, s.StateSince, err)
	}
	return since
}

func (p *Peer) take(awaiting string, accept func(frame) (bool, error)) {
	p.T.Helper()
	p.takeSince(0, awaiting, accept)
}

func (p *Peer) takeSince(mark int, awaiting string, accept func(frame) (bool, error)) {
	p.T.Helper()
	scanned := mark
	p.until(func() string { return awaiting }, func() (bool, error) {
		for ; scanned < len(p.frames); scanned++ {
			f := &p.frames[scanned]
			if f.consumed {
				continue
			}
			accepted, err := accept(*f)
			if err != nil {
				return false, err
			}
			if accepted {
				f.consumed = true
				return true, nil
			}
			if f.event == protocol.EventCommandError {
				return false, fmt.Errorf("the daemon refused a command: %s", f.raw)
			}
		}
		return false, nil
	})
}

func (p *Peer) SelectedProfile() string {
	if selected := protocol.Deref(p.Initial.SelectedProfileID); selected != "" {
		return selected
	}
	if len(p.Initial.Profiles) > 0 {
		return p.Initial.Profiles[0].ID
	}
	return ""
}

func (p *Peer) Placed(sessionID string) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	_, placed := p.paneShowingLocked(sessionID)
	return placed
}
