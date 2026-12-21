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

	"github.com/victorarias/attn/internal/layouttree"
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
	conn    net.Conn
	writing sync.Mutex
	mu      sync.Mutex
	closed  bool
	calls   map[string]chan surfaceCallOutcome
}

func newSurfaceStream(conn net.Conn) *surfaceStream {
	return &surfaceStream{
		conn:  conn,
		calls: map[string]chan surfaceCallOutcome{},
	}
}

func (st *surfaceStream) say(line any) error {
	encoded, err := json.Marshal(line)
	if err != nil {
		return err
	}
	st.writing.Lock()
	defer st.writing.Unlock()
	_, err = st.conn.Write(append(encoded, '\n'))
	return err
}

func (st *surfaceStream) call(ctx context.Context, runID, action string, args map[string]any) (protocol.ModuleCommandOutcome, string) {
	ch := make(chan surfaceCallOutcome, 1)
	st.mu.Lock()
	if st.closed {
		st.mu.Unlock()
		return protocol.ModuleCommandOutcomeUnknown, "the script stream ended"
	}
	st.calls[runID] = ch
	st.mu.Unlock()

	if err := st.say(programCall{Call: runID, Command: action, Args: args}); err != nil {
		st.mu.Lock()
		delete(st.calls, runID)
		st.mu.Unlock()
		return protocol.ModuleCommandOutcomeUnknown, fmt.Sprintf("could not hand the call to the script: %v", err)
	}
	select {
	case res := <-ch:
		return res.outcome, res.reason
	case <-ctx.Done():
		st.mu.Lock()
		delete(st.calls, runID)
		st.mu.Unlock()
		return protocol.ModuleCommandOutcomeUnknown, "attn stopped while the script ran"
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

func (st *surfaceStream) failPending(reason string) {
	st.mu.Lock()
	st.closed = true
	pending := st.calls
	st.calls = map[string]chan surfaceCallOutcome{}
	st.mu.Unlock()
	for _, ch := range pending {
		ch <- surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeUnknown, reason: reason}
	}
}

func (st *surfaceStream) notifyClosed(name string) {
	st.failPending("the surface tile closed")
	_ = st.say(map[string]string{"closed": name})
	_ = st.conn.Close()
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

func (d *Daemon) handleSurfaceStream(ctx context.Context, conn net.Conn, reader *bufio.Reader, msg *protocol.SurfaceStreamMessage, caller protocol.SessionID, callerProfile string) {
	if !d.on(setting.SurfacesEnabled) {
		_ = json.NewEncoder(conn).Encode(surfaceStreamAck{OK: false, Error: setting.SurfacesEnabled.Refusal().Error()})
		return
	}
	sessionID := cmp.Or(protocol.TrimID(protocol.Deref(msg.SessionID)), caller)
	profileRef := cmp.Or(strings.TrimSpace(protocol.Deref(msg.ProfileID)), callerProfile)
	profile, err := d.resolveGardenProfile(sessionID, profileRef, "")
	if err != nil {
		_ = json.NewEncoder(conn).Encode(surfaceStreamAck{OK: false, Error: err.Error()})
		return
	}
	loc, err := d.currentAgentInProfile(sessionID, profile.ID)
	if err != nil {
		_ = json.NewEncoder(conn).Encode(surfaceStreamAck{OK: false, Error: err.Error()})
		return
	}
	host := callerHost(ctx)
	stream := newSurfaceStream(conn)
	dir := strings.TrimSpace(protocol.Deref(msg.Directory))
	noFocus := protocol.Deref(msg.NoFocus)

	d.surfaces.mu.Lock()
	if d.surfaces.byID == nil {
		d.surfaces.byID = map[string]*sessionSurface{}
	}
	var s *sessionSurface
	var prevStream *surfaceStream
	var prevName string
	created := false
	if existingID := strings.TrimSpace(protocol.Deref(msg.Surface)); existingID != "" && isSurfaceID(existingID) {
		held := d.surfaces.byID[existingID]
		if held == nil || held.profileID != profile.ID {
			d.surfaces.mu.Unlock()
			_ = json.NewEncoder(conn).Encode(surfaceStreamAck{OK: false, Error: fmt.Sprintf("no surface %s in this profile", existingID)})
			return
		}
		s = held
	}
	if s == nil {
		id := mintSurfaceID()
		for d.surfaces.byID[id] != nil {
			id = mintSurfaceID()
		}
		title := cmp.Or(strings.TrimSpace(protocol.Deref(msg.Title)), strings.TrimSpace(protocol.Deref(msg.Surface)), id)
		s = &sessionSurface{
			id:        id,
			name:      strings.TrimSpace(protocol.Deref(msg.Surface)),
			profileID: profile.ID,
			sessionID: loc.sessionID,
			title:     title,
			host:      host,
			tileID:    "tile-surface-" + id,
			tree:      surface.Load(nil),
		}
		d.surfaces.byID[id] = s
		created = true
	}
	id := s.id
	tileID := s.tileID
	title := s.title
	d.surfaces.mu.Unlock()

	desktop, dockedTile, err := d.openAgentTile(loc, agentTile{
		tileID:    tileID,
		tileKind:  string(layouttree.TileKindSurface),
		params:    encodeSurfaceTileParams(id, title, host),
		sessionID: loc.sessionID,
	}, !noFocus)
	if err != nil {
		if created {
			d.surfaces.mu.Lock()
			if d.surfaces.byID[id] == s {
				delete(d.surfaces.byID, id)
			}
			d.surfaces.mu.Unlock()
		}
		_ = json.NewEncoder(conn).Encode(surfaceStreamAck{OK: false, Error: err.Error()})
		return
	}

	d.surfaces.mu.Lock()
	if d.surfaces.byID[id] != s {
		d.surfaces.mu.Unlock()
		_ = json.NewEncoder(conn).Encode(surfaceStreamAck{OK: false, Error: fmt.Sprintf("surface %s closed while opening", id)})
		return
	}
	prevStream = s.stream
	prevName = cmp.Or(s.name, s.id)
	s.stream = stream
	s.desktopID = desktop.ID
	s.tileID = dockedTile
	d.surfaces.mu.Unlock()

	if prevStream != nil {
		prevStream.notifyClosed(prevName)
	}

	if err := stream.say(surfaceStreamAck{
		OK:        true,
		Surface:   id,
		Address:   surfaceAddress(id),
		DesktopID: desktop.ID,
		TileID:    dockedTile,
	}); err != nil {
		if created {
			d.closeSessionSurface(s, true)
		} else {
			d.surfaces.mu.Lock()
			if s.stream == stream {
				s.stream = nil
			}
			d.surfaces.mu.Unlock()
		}
		return
	}

	defer func() {
		stream.failPending("the script ended before it answered")
		d.surfaces.mu.Lock()
		wasOwner := s.stream == stream
		if wasOwner {
			s.stream = nil
		}
		empty := s.tree.Count() == 0
		d.surfaces.mu.Unlock()
		if wasOwner && empty {
			d.closeSessionSurface(s, true)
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
				Surface: cmp.Or(s.name, id),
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
					Surface: cmp.Or(line.Surface, s.name, id),
					Refusal: surface.Refusal{Reason: "a surface line gives ops or nodes, not both"},
				}})
				continue
			}
			d.surfaces.mu.Lock()
			if line.Surface != "" && s.name == "" {
				s.name = line.Surface
			}
			if line.Title != "" {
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
			s.tree.Commit()
			surfaceName := cmp.Or(line.Surface, s.name, id)
			d.surfaces.mu.Unlock()

			d.broadcastSurfaceChanges(profile.ID, changes)
			for _, one := range refused {
				_ = stream.say(surfaceRefused{Refused: surfaceRefusal{Surface: surfaceName, Refusal: one}})
			}
		default:
			_ = stream.say(surfaceRefused{Refused: surfaceRefusal{
				Surface: cmp.Or(s.name, id),
				Refusal: surface.Refusal{Reason: "expected hello, surface (ops or nodes), or done"},
			}})
		}
	}
}
