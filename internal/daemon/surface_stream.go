package daemon

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"net"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/surface"
	"github.com/victorarias/attn/internal/surface/catalog"
)

type surfaceCallOutcome struct {
	outcome protocol.ModuleCommandOutcome
	reason  string
}

type surfaceStream struct {
	conn         net.Conn
	writeTimeout time.Duration
	out          chan []byte
	closeSignal  chan struct{}
	drainSignal  chan struct{}
	writerDone   chan struct{}

	mu           sync.Mutex
	closed       bool
	closePayload []byte
	calls        map[string]chan surfaceCallOutcome
}

func (d *Daemon) newSurfaceStream(conn net.Conn, writeTimeout time.Duration) *surfaceStream {
	st := &surfaceStream{
		conn:         conn,
		writeTimeout: writeTimeout,
		out:          make(chan []byte),
		closeSignal:  make(chan struct{}),
		drainSignal:  make(chan struct{}),
		writerDone:   make(chan struct{}),
		calls:        map[string]chan surfaceCallOutcome{},
	}
	if !d.life.Go("surfaceStreamWrite", st.writeLoop) {
		st.closed = true
		close(st.closeSignal)
		close(st.drainSignal)
		close(st.writerDone)
		_ = conn.Close()
	}
	return st
}

func (st *surfaceStream) writeLine(payload []byte) error {
	if st.writeTimeout > 0 {
		_ = st.conn.SetWriteDeadline(time.Now().Add(st.writeTimeout))
	}
	_, err := st.conn.Write(payload)
	return err
}

func (st *surfaceStream) writeLoop() {
	defer func() {
		_ = st.conn.Close()
		close(st.writerDone)
	}()
	for {
		select {
		case <-st.closeSignal:
			st.mu.Lock()
			payload := st.closePayload
			st.mu.Unlock()
			if len(payload) > 0 {
				_ = st.writeLine(payload)
			}
			return
		default:
		}
		select {
		case <-st.closeSignal:
			st.mu.Lock()
			payload := st.closePayload
			st.mu.Unlock()
			if len(payload) > 0 {
				_ = st.writeLine(payload)
			}
			return
		case payload := <-st.out:
			if err := st.writeLine(payload); err != nil {
				st.abort("the script stopped reading")
				return
			}
		case <-st.drainSignal:
			return
		}
	}
}

func (st *surfaceStream) say(line any) error {
	encoded, err := json.Marshal(line)
	if err != nil {
		return err
	}
	payload := append(encoded, '\n')
	st.mu.Lock()
	closed := st.closed
	st.mu.Unlock()
	if closed {
		return net.ErrClosed
	}
	select {
	case st.out <- payload:
		return nil
	case <-st.closeSignal:
		return net.ErrClosed
	case <-st.drainSignal:
		return net.ErrClosed
	}
}

type surfaceCall struct {
	Call    string         `json:"call"`
	Command string         `json:"command"`
	Args    map[string]any `json:"args"`
}

func (st *surfaceStream) call(ctx context.Context, runID, action string, args map[string]any) surfaceCallOutcome {
	ch := make(chan surfaceCallOutcome, 1)
	st.mu.Lock()
	if st.closed {
		st.mu.Unlock()
		return surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeUnknown, reason: "the script stream ended"}
	}
	st.calls[runID] = ch
	st.mu.Unlock()

	if err := st.say(surfaceCall{Call: runID, Command: action, Args: args}); err != nil {
		st.mu.Lock()
		delete(st.calls, runID)
		st.mu.Unlock()
		return surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeUnknown, reason: fmt.Sprintf("could not hand the call to the script: %v", err)}
	}
	select {
	case res := <-ch:
		return res
	case <-ctx.Done():
		st.mu.Lock()
		delete(st.calls, runID)
		st.mu.Unlock()
		return surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeUnknown, reason: "attn stopped while the script ran"}
	}
}

func (st *surfaceStream) done(runID, outcome, reason string) {
	st.mu.Lock()
	ch := st.calls[runID]
	delete(st.calls, runID)
	st.mu.Unlock()
	if ch == nil {
		return
	}
	parsed := protocol.ModuleCommandOutcome(outcome)
	switch parsed {
	case protocol.ModuleCommandOutcomeOk, protocol.ModuleCommandOutcomeRefused:
	case protocol.ModuleCommandOutcomeUnknown:
		if reason == "" {
			reason = "the script could not tell whether it acted"
		}
	default:
		reason = fmt.Sprintf("the script answered with outcome %q, which is not ok, refused or unknown", outcome)
		parsed = protocol.ModuleCommandOutcomeUnknown
	}
	ch <- surfaceCallOutcome{outcome: parsed, reason: reason}
}

func (st *surfaceStream) abort(reason string) {
	st.mu.Lock()
	alreadyClosed := st.closed
	st.closed = true
	pending := st.calls
	st.calls = map[string]chan surfaceCallOutcome{}
	if !alreadyClosed {
		close(st.closeSignal)
	}
	st.mu.Unlock()
	for _, ch := range pending {
		ch <- surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeUnknown, reason: reason}
	}
	_ = st.conn.Close()
}

func (st *surfaceStream) finish(reason string) {
	st.mu.Lock()
	alreadyClosed := st.closed
	st.closed = true
	pending := st.calls
	st.calls = map[string]chan surfaceCallOutcome{}
	if !alreadyClosed {
		close(st.drainSignal)
	}
	st.mu.Unlock()
	for _, ch := range pending {
		ch <- surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeUnknown, reason: reason}
	}
	<-st.writerDone
}

func (st *surfaceStream) notifyClosed(name string) {
	encoded, _ := json.Marshal(map[string]string{"closed": name})
	payload := append(encoded, '\n')
	st.mu.Lock()
	alreadyClosed := st.closed
	st.closed = true
	pending := st.calls
	st.calls = map[string]chan surfaceCallOutcome{}
	if !alreadyClosed {
		st.closePayload = payload
		close(st.closeSignal)
	}
	st.mu.Unlock()
	for _, ch := range pending {
		ch <- surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeUnknown, reason: "the surface tile closed"}
	}
}

func writeSurfaceStreamAckError(conn net.Conn, timeout time.Duration, message string) {
	if timeout > 0 {
		_ = conn.SetWriteDeadline(time.Now().Add(timeout))
	}
	_ = json.NewEncoder(conn).Encode(surfaceStreamAck{OK: false, Error: message})
}

type surfaceStreamAck struct {
	OK        bool   `json:"ok"`
	Surface   string `json:"surface,omitempty"`
	Address   string `json:"address,omitempty"`
	DesktopID string `json:"desktop_id,omitempty"`
	TileID    string `json:"tile_id,omitempty"`
	Error     string `json:"error,omitempty"`
}

type surfaceStreamLine struct {
	Hello   int               `json:"hello"`
	App     string            `json:"app"`
	Surface string            `json:"surface"`
	Title   string            `json:"title"`
	Nodes   json.RawMessage   `json:"nodes"`
	Ops     []json.RawMessage `json:"ops"`
	Done    string            `json:"done"`
	Outcome string            `json:"outcome"`
	Reason  string            `json:"reason"`
}

func (d *Daemon) handleSurfaceStream(call socketCall, msg *protocol.SurfaceStreamMessage) {
	ctx, conn, reader, caller, callerProfile := call.ctx, call.conn, call.reader, call.caller, call.profile
	writeTimeout := d.wsWriteTimeoutDuration()
	if !d.on(setting.SurfacesEnabled) {
		writeSurfaceStreamAckError(conn, writeTimeout, setting.SurfacesEnabled.Refusal().Error())
		return
	}
	sessionID := cmp.Or(protocol.TrimID(protocol.Deref(msg.SessionID)), caller)
	profileRef := cmp.Or(strings.TrimSpace(protocol.Deref(msg.ProfileID)), callerProfile)
	profile, err := d.resolveGardenProfile(sessionID, profileRef, "")
	if err != nil {
		writeSurfaceStreamAckError(conn, writeTimeout, err.Error())
		return
	}
	loc, err := d.currentAgentInProfile(sessionID, profile.ID)
	if err != nil {
		writeSurfaceStreamAckError(conn, writeTimeout, err.Error())
		return
	}
	host := callerHost(ctx)
	dir := strings.TrimSpace(protocol.Deref(msg.Directory))
	noFocus := protocol.Deref(msg.NoFocus)

	d.home.surfaces.mu.Lock()
	if d.home.surfaces.byID == nil {
		d.home.surfaces.byID = map[string]*sessionSurface{}
	}
	var s *sessionSurface
	var prevStream *surfaceStream
	var prevName string
	created := false
	if existingID := strings.TrimSpace(protocol.Deref(msg.Surface)); existingID != "" && isSurfaceID(existingID) {
		held := d.home.surfaces.byID[existingID]
		if held == nil || held.profileID != profile.ID {
			d.home.surfaces.mu.Unlock()
			writeSurfaceStreamAckError(conn, writeTimeout, fmt.Sprintf("no surface %s in this profile", existingID))
			return
		}
		if host != "" {
			held.host = host
		}
		s = held
	}
	if s == nil {
		id := mintSurfaceID()
		for d.home.surfaces.byID[id] != nil {
			id = mintSurfaceID()
		}
		title := cmp.Or(strings.TrimSpace(protocol.Deref(msg.Title)), strings.TrimSpace(protocol.Deref(msg.Surface)), id)
		s = &sessionSurface{
			id:        id,
			name:      strings.TrimSpace(protocol.Deref(msg.Surface)),
			profileID: profile.ID,
			sessionID: sessionID,
			title:     title,
			host:      host,
			tileID:    surfaceTileID(id),
			tree:      surface.Load(nil),
		}
		d.home.surfaces.byID[id] = s
		created = true
	}
	id := s.id
	tileID := cmp.Or(s.tileID, surfaceTileID(id))
	title := s.title
	surfaceHost := s.host
	d.home.surfaces.mu.Unlock()

	desktop, dockedTile, err := d.openAgentTile(loc, agentTile{
		tileID:    tileID,
		tileKind:  string(layouttree.TileKindSurface),
		params:    encodeSurfaceTileParams(id, title, surfaceHost),
		sessionID: sessionID,
	}, !noFocus)
	if err != nil {
		if created {
			d.home.surfaces.mu.Lock()
			if d.home.surfaces.byID[id] == s {
				delete(d.home.surfaces.byID, id)
			}
			d.home.surfaces.mu.Unlock()
		}
		writeSurfaceStreamAckError(conn, writeTimeout, err.Error())
		return
	}

	stream := d.newSurfaceStream(conn, writeTimeout)
	stopCancel := context.AfterFunc(ctx, func() { stream.abort("attn stopped") })
	defer stopCancel()

	d.home.surfaces.mu.Lock()
	if d.home.surfaces.byID[id] != s {
		d.home.surfaces.mu.Unlock()
		_ = stream.say(surfaceStreamAck{OK: false, Error: fmt.Sprintf("surface %s closed while opening", id)})
		stream.finish("surface closed while opening")
		return
	}
	prevStream = s.stream
	prevName = cmp.Or(s.name, s.id)
	s.stream = stream
	s.desktopID = desktop.ID
	s.tileID = dockedTile
	d.home.surfaces.mu.Unlock()

	if prevStream != nil {
		prevStream.notifyClosed(prevName)
	}
	d.broadcastSurfaceChanges(profile.ID, surfaceMetaChanges(id, title, surfaceHost))

	if err := stream.say(surfaceStreamAck{
		OK:        true,
		Surface:   id,
		Address:   surfaceAddress(id),
		DesktopID: desktop.ID,
		TileID:    dockedTile,
	}); err != nil {
		stream.finish("the script stopped reading")
		if created {
			d.closeSessionSurface(s)
		} else {
			d.home.surfaces.mu.Lock()
			if s.stream == stream {
				s.stream = nil
			}
			d.home.surfaces.mu.Unlock()
		}
		return
	}

	defer func() {
		d.home.surfaces.mu.Lock()
		wasOwner := s.stream == stream
		if wasOwner {
			s.stream = nil
		}
		empty := s.tree.Count() == 0
		d.home.surfaces.mu.Unlock()
		stream.finish("the script ended before it answered")
		if wasOwner && empty {
			d.closeSessionSurface(s)
		}
	}()

	scanner := bufio.NewScanner(reader)
	scanner.Buffer(make([]byte, 0, 64*1024), moduleProgramLineMax)
	for scanner.Scan() {
		raw := strings.TrimSpace(scanner.Text())
		if raw == "" {
			continue
		}
		var line surfaceStreamLine
		if err := json.Unmarshal([]byte(raw), &line); err != nil {
			_ = stream.say(surfaceRefused{Refused: surfaceRefusal{
				Surface: d.surfaceName(s),
				Refusal: surface.Refusal{Reason: fmt.Sprintf("not valid JSON: %v", err)},
			}})
			continue
		}
		switch {
		case line.Hello > 0:
			kinds := surface.Kinds
			if !d.on(setting.SurfacesEnabled) {
				kinds = []string{}
			}
			_ = stream.say(programHelloReply{Hello: 1, Version: catalog.Version, Kinds: kinds})
		case line.Done != "":
			stream.done(line.Done, line.Outcome, line.Reason)
		case line.Nodes != nil || line.Ops != nil:
			if line.Nodes != nil && line.Ops != nil {
				_ = stream.say(surfaceRefused{Refused: surfaceRefusal{
					Surface: cmp.Or(line.Surface, d.surfaceName(s)),
					Refusal: surface.Refusal{Reason: "a surface line gives ops or nodes, not both"},
				}})
				continue
			}
			d.home.surfaces.mu.Lock()
			if line.Surface != "" && s.name == "" {
				s.name = line.Surface
			}
			titleChanged := line.Title != "" && line.Title != s.title
			if titleChanged {
				s.title = line.Title
			}
			var refused []surface.Refusal
			if line.Nodes != nil {
				refused = s.tree.Replace(line.Nodes)
			} else {
				refused = s.tree.Apply(line.Ops)
			}
			if dir != "" {
				s.tree.ResolveMedia(dir)
			}
			changes := s.tree.Changes(s.id)
			if titleChanged {
				changes = append(changes, modules.Change{Path: []string{s.id, "title"}, Value: s.title})
			}
			s.tree.Commit()
			surfaceName := cmp.Or(line.Surface, s.name, id)
			d.home.surfaces.mu.Unlock()

			d.broadcastSurfaceChanges(profile.ID, changes)
			for _, one := range refused {
				_ = stream.say(surfaceRefused{Refused: surfaceRefusal{Surface: surfaceName, Refusal: one}})
			}
		default:
			_ = stream.say(surfaceRefused{Refused: surfaceRefusal{
				Surface: d.surfaceName(s),
				Refusal: surface.Refusal{Reason: "expected hello, surface (ops or nodes), or done"},
			}})
		}
	}
}

func (d *Daemon) surfaceName(s *sessionSurface) string {
	d.home.surfaces.mu.Lock()
	defer d.home.surfaces.mu.Unlock()
	return cmp.Or(s.name, s.id)
}
