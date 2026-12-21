package daemon

import (
	"crypto/rand"
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/surface"
)

// surfaceOwnerModule is the reserved module namespace under which session surfaces travel in
// ModuleDataChangedEvent. Valid module names start with [a-z], so "_surface" can never collide
// with any real module.
const (
	surfaceOwnerModule  = "_surface"
	surfaceAddressStart = "attn://surface/"
	surfaceIDPrefix     = "sf-"
)

type sessionSurfaces struct {
	mu   sync.Mutex
	byID map[string]*sessionSurface
}

type sessionSurface struct {
	id        string
	name      string
	profileID string
	sessionID protocol.SessionID
	title     string
	filePath  string
	host      string
	desktopID string
	tileID    string
	tree      *surface.Surface
	answers   map[string]any
	stream    *surfaceStream
}

type surfaceTile struct {
	Surface string `json:"surface"`
	Title   string `json:"title,omitempty"`
	Host    string `json:"host,omitempty"`
}

func surfaceAddress(id string) string {
	return surfaceAddressStart + id
}

func mintSurfaceID() string {
	const alphabet = "0123456789abcdefghijklmnopqrstuvwxyz"
	buf := make([]byte, 6)
	_, _ = rand.Read(buf)
	out := make([]byte, len(buf))
	for i, b := range buf {
		out[i] = alphabet[int(b)%len(alphabet)]
	}
	return surfaceIDPrefix + string(out)
}

func encodeSurfaceTileParams(id, title, host string) string {
	encoded, _ := json.Marshal(surfaceTile{Surface: id, Title: title, Host: host})
	return string(encoded)
}

func parseSurfaceTileParams(raw string) (surfaceTile, error) {
	var tile surfaceTile
	if err := json.Unmarshal([]byte(raw), &tile); err != nil {
		return tile, fmt.Errorf("surface tile_params %s are not {\"surface\", \"title\"?}", raw)
	}
	if !isSurfaceID(tile.Surface) {
		return tile, fmt.Errorf("surface tile_params name %q, expected an id such as sf-7k3f9m", tile.Surface)
	}
	return tile, nil
}

func isSurfaceID(id string) bool {
	rest, ok := strings.CutPrefix(id, surfaceIDPrefix)
	if !ok || len(rest) == 0 {
		return false
	}
	for i := 0; i < len(rest); i++ {
		c := rest[i]
		if !((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')) {
			return false
		}
	}
	return true
}

func (d *Daemon) surfaceTileParams(profileID, params string) (string, error) {
	if !d.on(setting.SurfacesEnabled) {
		return "", profiles.Errorf(profiles.CodeInvalid, "a surface tile needs the setting %s on", setting.SurfacesEnabled.Key)
	}
	tile, err := parseSurfaceTileParams(params)
	if err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
	}
	d.surfaces.mu.Lock()
	s := d.surfaces.byID[tile.Surface]
	ok := s != nil && s.profileID == profileID
	d.surfaces.mu.Unlock()
	if !ok {
		return "", profiles.Errorf(profiles.CodeNotFound, "no surface %s in this profile", tile.Surface)
	}
	return encodeSurfaceTileParams(tile.Surface, tile.Title, tile.Host), nil
}

func (d *Daemon) surfacesProfile(c command.Caller) (profiles.Profile, error) {
	if !d.on(setting.SurfacesEnabled) {
		return profiles.Profile{}, setting.SurfacesEnabled.Refusal()
	}
	return d.resolveGardenProfile(c.Session, c.Profile, "")
}

func (d *Daemon) lookupSessionSurface(profileID, id string) (*sessionSurface, error) {
	d.surfaces.mu.Lock()
	defer d.surfaces.mu.Unlock()
	s := d.surfaces.byID[id]
	if s == nil || s.profileID != profileID {
		return nil, command.Refuse(command.CodeNotFound, "no surface %s in this profile", id)
	}
	return s, nil
}

func (d *Daemon) broadcastSurfaceChanges(profileID string, changes []modules.Change) {
	if len(changes) == 0 {
		return
	}
	event := protocol.ModuleDataChangedEvent{
		Event:     protocol.EventModuleDataChanged,
		ProfileID: profileID,
		Module:    surfaceOwnerModule,
		Changes:   make([]protocol.ModuleDataChange, len(changes)),
	}
	for i, c := range changes {
		event.Changes[i] = protocol.ModuleDataChange{Path: c.Path, Value: c.Value}
	}
	d.toProfileClients(profileID, event)
}

func (d *Daemon) sendSessionSurfaces(client *wsClient) {
	profile := client.selectedProfile()
	if profile == "" || !d.on(setting.SurfacesEnabled) {
		return
	}
	d.surfaces.mu.Lock()
	var changes []protocol.ModuleDataChange
	for _, id := range slices.Sorted(maps.Keys(d.surfaces.byID)) {
		s := d.surfaces.byID[id]
		if s.profileID != profile {
			continue
		}
		changes = append(changes, protocol.ModuleDataChange{
			Path:  []string{s.id, "nodes"},
			Value: s.tree.Snapshot(),
		})
	}
	d.surfaces.mu.Unlock()
	if len(changes) == 0 {
		return
	}
	d.sendToClient(client, protocol.ModuleDataChangedEvent{
		Event:     protocol.EventModuleDataChanged,
		ProfileID: profile,
		Module:    surfaceOwnerModule,
		Changes:   changes,
	})
}

func (d *Daemon) surfacesSettingChanged(on bool) {
	if on {
		d.wsHub.ForEachClient(d.sendSessionSurfaces)
		return
	}
	d.surfaces.mu.Lock()
	all := make([]*sessionSurface, 0, len(d.surfaces.byID))
	for _, s := range d.surfaces.byID {
		all = append(all, s)
	}
	d.surfaces.mu.Unlock()
	for _, s := range all {
		d.closeSessionSurface(s, true)
	}
}

func (d *Daemon) closeSessionSurface(s *sessionSurface, removeTile bool) {
	d.surfaces.mu.Lock()
	held, exists := d.surfaces.byID[s.id]
	if !exists || held != s {
		d.surfaces.mu.Unlock()
		return
	}
	delete(d.surfaces.byID, s.id)
	stream := s.stream
	s.stream = nil
	desktopID, tileID := s.desktopID, s.tileID
	profileID := s.profileID
	closedName := s.name
	if closedName == "" {
		closedName = s.id
	}
	d.surfaces.mu.Unlock()

	if stream != nil {
		stream.notifyClosed(closedName)
	}
	d.broadcastSurfaceChanges(profileID, []modules.Change{{Path: []string{s.id}}})
	if removeTile && desktopID != "" && tileID != "" {
		d.removeSurfaceTile(desktopID, tileID)
	}
}

func (d *Daemon) removeSurfaceTile(desktopID, tileID string) {
	removed := false
	desktop, err := d.store.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		if _, found := tileLeafByID(desktop.Tree, tileID); found {
			desktop.Tree, _ = layouttree.Remove(desktop.Tree, tileID)
			removed = true
		}
		return desktop, nil
	})
	if err == nil && removed {
		d.publishArrangementChanged(desktop.ProfileID)
	}
}

func (d *Daemon) surfaceTileClosed(desktopID, leafID string) {
	d.surfaces.mu.Lock()
	var match *sessionSurface
	for _, s := range d.surfaces.byID {
		if s.tileID == leafID && (desktopID == "" || s.desktopID == "" || s.desktopID == desktopID) {
			match = s
			break
		}
	}
	d.surfaces.mu.Unlock()
	if match != nil {
		d.closeSessionSurface(match, false)
	}
}

func (d *Daemon) surfaceTilesMoved(moved []protocol.LeafMoved) {
	if len(moved) == 0 {
		return
	}
	d.surfaces.mu.Lock()
	defer d.surfaces.mu.Unlock()
	for _, m := range moved {
		for _, s := range d.surfaces.byID {
			if s.tileID == m.FromLeafID && (s.desktopID == "" || s.desktopID == m.FromDesktopID) {
				s.desktopID = m.ToDesktopID
				s.tileID = m.ToLeafID
			}
		}
	}
}

func (d *Daemon) closeDesktopSurfaces(desktopID string) {
	if desktopID == "" {
		return
	}
	d.surfaces.mu.Lock()
	var owned []*sessionSurface
	for _, s := range d.surfaces.byID {
		if s.desktopID == desktopID {
			owned = append(owned, s)
		}
	}
	d.surfaces.mu.Unlock()
	for _, s := range owned {
		d.closeSessionSurface(s, false)
	}
}

func (d *Daemon) closeProfileSurfaces(profileID string) {
	if profileID == "" {
		return
	}
	d.surfaces.mu.Lock()
	var owned []*sessionSurface
	for _, s := range d.surfaces.byID {
		if s.profileID == profileID {
			owned = append(owned, s)
		}
	}
	d.surfaces.mu.Unlock()
	for _, s := range owned {
		d.closeSessionSurface(s, false)
	}
}

func (d *Daemon) closeSessionSurfaces(sessionID protocol.SessionID) {
	if sessionID == "" {
		return
	}
	d.surfaces.mu.Lock()
	var owned []*sessionSurface
	for _, s := range d.surfaces.byID {
		if s.sessionID == sessionID {
			owned = append(owned, s)
		}
	}
	d.surfaces.mu.Unlock()
	for _, s := range owned {
		d.closeSessionSurface(s, true)
	}
}

func (d *Daemon) handleSurfaceAction(client *wsClient, msg *protocol.SurfaceActionMessage) {
	event := protocol.SurfaceActionResultEvent{
		Event:     protocol.EventSurfaceActionResult,
		RequestID: msg.RequestID,
	}
	if !d.on(setting.SurfacesEnabled) {
		event.Error = protocol.Ptr(setting.SurfacesEnabled.Refusal().Error())
		d.sendToClient(client, event)
		return
	}
	s, err := d.lookupSessionSurface(msg.ProfileID, msg.Surface)
	if err != nil {
		event.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, event)
		return
	}
	d.surfaces.mu.Lock()
	stream := s.stream
	d.surfaces.mu.Unlock()

	if stream != nil {
		args := map[string]any{}
		for k, v := range msg.Args {
			args[k] = v
		}
		if _, has := args["surface"]; !has {
			name := s.name
			if name == "" {
				name = s.id
			}
			args["surface"] = name
		}
		if _, has := args["id"]; !has {
			args["id"] = msg.NodeID
		}
		outcome, reason := stream.call(d.life.Context(), msg.RunID, msg.Action, args)
		event.Success = true
		event.Outcome = &outcome
		if reason != "" {
			event.Reason = protocol.Ptr(reason)
		}
		d.sendToClient(client, event)
		return
	}

	d.deliverSurfaceAnswers(s, msg.Action, msg.NodeID, msg.Args)
	ok := protocol.ModuleCommandOutcomeOk
	event.Success = true
	event.Outcome = &ok
	d.sendToClient(client, event)
}

func (d *Daemon) deliverSurfaceAnswers(s *sessionSurface, action, nodeID string, args map[string]any) {
	recorded := map[string]any{}
	for k, v := range args {
		if k == "surface" || k == "id" {
			continue
		}
		recorded[k] = v
	}
	if len(recorded) == 0 {
		recorded["action"] = action
		recorded["node_id"] = nodeID
	}

	d.surfaces.mu.Lock()
	s.answers = recorded
	sessionID := s.sessionID
	title := s.title
	if title == "" {
		title = s.id
	}
	id := s.id
	d.surfaces.mu.Unlock()

	if sessionID == "" {
		return
	}
	to, reachable := d.workMailOf(sessionID)
	if !reachable {
		return
	}
	summary := formatSurfaceAnswers(recorded)
	text := prompts.RenderText("surface", "answers-sent", prompts.Values{
		"title":   strconv.Quote(title),
		"surface": id,
		"summary": summary,
	})
	if _, err := d.sendToInbox(inbox.Item{To: to, Kind: inbox.SurfaceAnswers, Source: title, Text: text}); err != nil {
		d.logf("surface %s: sending answers to inbox: %v", id, err)
		return
	}
	if holder := d.inboxHolder(to); holder != nil && holder.State != protocol.SessionStatePendingApproval {
		d.handBackTurn(holder.ID)
	}
}

func formatSurfaceAnswers(recorded map[string]any) string {
	var lines []string
	if items, ok := recorded["items"].(map[string]any); ok && len(items) > 0 {
		for _, itemID := range slices.Sorted(maps.Keys(items)) {
			entry, _ := items[itemID].(map[string]any)
			verdict, _ := entry["verdict"].(string)
			vals, _ := entry["values"].(map[string]any)
			if len(vals) == 0 {
				lines = append(lines, fmt.Sprintf("- %s: %s", itemID, verdict))
				continue
			}
			encoded, _ := json.Marshal(vals)
			lines = append(lines, fmt.Sprintf("- %s (%s): %s", itemID, verdict, string(encoded)))
		}
	}
	if values, ok := recorded["values"].(map[string]any); ok && len(values) > 0 && len(lines) == 0 {
		for _, key := range slices.Sorted(maps.Keys(values)) {
			encoded, _ := json.Marshal(values[key])
			lines = append(lines, fmt.Sprintf("- %s = %s", key, string(encoded)))
		}
	}
	if len(lines) == 0 {
		encoded, _ := json.Marshal(recorded)
		return string(encoded)
	}
	return strings.Join(lines, "\n")
}
