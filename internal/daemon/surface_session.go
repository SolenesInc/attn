package daemon

import (
	"cmp"
	"crypto/rand"
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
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

func surfaceTileID(id string) string {
	return "tile-surface-" + id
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

func surfaceMetaChanges(id, title, host string) []modules.Change {
	var titleVal, hostVal any
	if title != "" {
		titleVal = title
	}
	if host != "" {
		hostVal = host
	}
	return []modules.Change{
		{Path: []string{id, "title"}, Value: titleVal},
		{Path: []string{id, "host"}, Value: hostVal},
	}
}

func (d *Daemon) surfaceTileParams(profileID, params string) (string, error) {
	if !d.on(setting.SurfacesEnabled) {
		return "", profiles.Errorf(profiles.CodeInvalid, "a surface tile needs the setting %s on", setting.SurfacesEnabled.Key)
	}
	tile, err := parseSurfaceTileParams(params)
	if err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
	}
	d.home.surfaces.mu.Lock()
	s := d.home.surfaces.byID[tile.Surface]
	var ok bool
	var title, host string
	if s != nil && s.profileID == profileID {
		ok = true
		title = cmp.Or(tile.Title, s.title)
		host = cmp.Or(tile.Host, s.host)
	}
	d.home.surfaces.mu.Unlock()
	if !ok {
		return "", profiles.Errorf(profiles.CodeNotFound, "no surface %s in this profile", tile.Surface)
	}
	return encodeSurfaceTileParams(tile.Surface, title, host), nil
}

func (d *Daemon) surfacesProfile(c command.Caller) (profiles.Profile, error) {
	if !d.on(setting.SurfacesEnabled) {
		return profiles.Profile{}, setting.SurfacesEnabled.Refusal()
	}
	return d.resolveGardenProfile(c.Session, c.Profile, "")
}

func (d *Daemon) lookupSessionSurface(profileID, id string) (*sessionSurface, error) {
	d.home.surfaces.mu.Lock()
	defer d.home.surfaces.mu.Unlock()
	s := d.home.surfaces.byID[id]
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
	d.home.homeGateway.noteChanged(surfaceWatches, changes[0].Path[0])
}

func (d *Daemon) sendSessionSurfaces(client *wsClient) {
	profile := client.selectedProfile()
	if profile == "" || !d.on(setting.SurfacesEnabled) {
		return
	}
	d.home.surfaces.mu.Lock()
	var changes []protocol.ModuleDataChange
	for _, id := range slices.Sorted(maps.Keys(d.home.surfaces.byID)) {
		s := d.home.surfaces.byID[id]
		if s.profileID != profile {
			continue
		}
		changes = append(changes, protocol.ModuleDataChange{
			Path:  []string{s.id, "nodes"},
			Value: s.tree.Snapshot(),
		})
		if s.title != "" {
			changes = append(changes, protocol.ModuleDataChange{
				Path:  []string{s.id, "title"},
				Value: s.title,
			})
		}
		if s.host != "" {
			changes = append(changes, protocol.ModuleDataChange{
				Path:  []string{s.id, "host"},
				Value: s.host,
			})
		}
	}
	d.home.surfaces.mu.Unlock()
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
	d.home.surfaces.mu.Lock()
	all := make([]*sessionSurface, 0, len(d.home.surfaces.byID))
	for _, s := range d.home.surfaces.byID {
		all = append(all, s)
	}
	d.home.surfaces.mu.Unlock()
	for _, s := range all {
		d.closeSessionSurface(s)
	}
}

func (d *Daemon) closeSessionSurface(s *sessionSurface) {
	d.home.surfaces.mu.Lock()
	held, exists := d.home.surfaces.byID[s.id]
	if !exists || held != s {
		d.home.surfaces.mu.Unlock()
		return
	}
	delete(d.home.surfaces.byID, s.id)
	stream := s.stream
	s.stream = nil
	profileID := s.profileID
	closedName := cmp.Or(s.name, s.id)
	d.home.surfaces.mu.Unlock()

	if stream != nil {
		stream.notifyClosed(closedName)
	}
	d.broadcastSurfaceChanges(profileID, []modules.Change{{Path: []string{s.id}}})
	d.sweepOrphanSurfaceTiles(profileID)
}

func (d *Daemon) isLiveSurface(profileID, surfaceID string) bool {
	d.home.surfaces.mu.Lock()
	defer d.home.surfaces.mu.Unlock()
	s := d.home.surfaces.byID[surfaceID]
	return s != nil && s.profileID == profileID
}

func (d *Daemon) sweepOrphanSurfaceTiles(profileID string) {
	var profileIDs []string
	if profileID != "" {
		profileIDs = []string{profileID}
	} else {
		liveProfiles, err := d.store.ListProfiles(false)
		if err != nil {
			return
		}
		for _, p := range liveProfiles {
			profileIDs = append(profileIDs, p.ID)
		}
	}
	for _, pid := range profileIDs {
		_, desktops, err := d.store.ProfileArrangement(pid)
		if err != nil {
			continue
		}
		changed := false
		for _, desktop := range desktops {
			var orphans []string
			for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
				if leaf.TileKind != string(layouttree.TileKindSurface) {
					continue
				}
				tile, parseErr := parseSurfaceTileParams(leaf.TileParams)
				if parseErr != nil || !d.isLiveSurface(pid, tile.Surface) {
					orphans = append(orphans, leaf.TileID)
				}
			}
			if len(orphans) == 0 {
				continue
			}
			removed := false
			_, editErr := d.store.EditDesktopArrangement(desktop.ID, func(cur profiles.Desktop) (profiles.Desktop, error) {
				for _, leaf := range layouttree.TileLeaves(cur.Tree) {
					if leaf.TileKind != string(layouttree.TileKindSurface) {
						continue
					}
					tile, parseErr := parseSurfaceTileParams(leaf.TileParams)
					if parseErr != nil || !d.isLiveSurface(pid, tile.Surface) {
						cur.Tree, _ = layouttree.Remove(cur.Tree, leaf.TileID)
						removed = true
					}
				}
				return cur, nil
			})
			if editErr == nil && removed {
				changed = true
			}
		}
		if changed {
			d.publishArrangementChanged(pid)
		}
	}
}

func (d *Daemon) surfaceTileClosed(profileID, desktopID, leafID, surfaceID string) {
	d.home.surfaces.mu.Lock()
	var match *sessionSurface
	if surfaceID != "" {
		if s := d.home.surfaces.byID[surfaceID]; s != nil && (profileID == "" || s.profileID == profileID) {
			match = s
		}
	}
	if match == nil {
		for _, s := range d.home.surfaces.byID {
			if s.tileID == leafID && (desktopID == "" || s.desktopID == "" || s.desktopID == desktopID) {
				match = s
				break
			}
		}
	}
	d.home.surfaces.mu.Unlock()
	if match != nil {
		d.closeSurfaceUnlessAsked(match)
	}
}

func (d *Daemon) closeSurfaceUnlessAsked(s *sessionSurface) {
	d.placeSurfaceTile(s, desktopTileKey{})
	if !d.openAskLinksSurface(s) {
		d.closeSessionSurface(s)
		return
	}
	tiles, err := d.surfaceTiles(s.profileID, s.id)
	if err != nil {
		d.logf("surface %s: finding its other tiles: %v", s.id, err)
	}
	if len(tiles) > 0 {
		d.placeSurfaceTile(s, tiles[0].key)
	}
}

func (d *Daemon) placeSurfaceTile(s *sessionSurface, key desktopTileKey) {
	d.home.surfaces.mu.Lock()
	defer d.home.surfaces.mu.Unlock()
	s.desktopID, s.tileID = key.desktopID, key.tileID
}

func (d *Daemon) openAskLinksSurface(s *sessionSurface) bool {
	asks, err := d.store.OpenAsks()
	if err != nil {
		d.logf("surface %s: reading the open asks that may link it: %v", s.id, err)
		return true
	}
	return slices.ContainsFunc(asks, func(asked store.Ask) bool {
		return askLinksSurface(asked, s.id) && d.sessionInProfile(asked.SessionID, s.profileID)
	})
}

func askLinksSurface(asked store.Ask, id string) bool {
	written := []string{asked.Subject, asked.Markdown}
	for _, amendment := range asked.Amendments {
		written = append(written, amendment.Markdown)
	}
	address := surfaceAddress(id)
	return slices.ContainsFunc(written, func(markdown string) bool {
		return strings.Contains(markdown, address) && slices.ContainsFunc(ask.LinkTargets(markdown), func(target string) bool {
			linked, _, _ := strings.Cut(target, "#")
			return linked == address
		})
	})
}

func (d *Daemon) sessionInProfile(session protocol.SessionID, profileID string) bool {
	in, err := d.store.SessionProfileID(session)
	return err == nil && in == profileID
}

func (d *Daemon) subscribeAskedSurfaces() {
	d.home.askedSurfacesUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactAskClosed}, func(bus.Event) {
		d.life.Go("closeSurfacesNoAskLinks", d.closeSurfacesNoAskLinks)
	})
}

func (d *Daemon) unsubscribeAskedSurfaces() {
	if d.home.askedSurfacesUnsubscribe != nil {
		d.home.askedSurfacesUnsubscribe()
		d.home.askedSurfacesUnsubscribe = nil
	}
}

func (d *Daemon) closeSurfacesNoAskLinks() {
	d.home.surfaces.mu.Lock()
	var untiled []*sessionSurface
	for _, s := range d.home.surfaces.byID {
		if s.tileID == "" {
			untiled = append(untiled, s)
		}
	}
	d.home.surfaces.mu.Unlock()
	for _, s := range untiled {
		if tiles, err := d.surfaceTiles(s.profileID, s.id); err != nil || len(tiles) > 0 {
			continue
		}
		if !d.openAskLinksSurface(s) {
			d.closeSessionSurface(s)
		}
	}
}

func (d *Daemon) surfaceTilesMoved(moved []protocol.LeafMoved) {
	if len(moved) == 0 {
		return
	}
	d.home.surfaces.mu.Lock()
	defer d.home.surfaces.mu.Unlock()
	for _, m := range moved {
		for _, s := range d.home.surfaces.byID {
			if s.tileID == m.FromLeafID && (s.desktopID == "" || s.desktopID == m.FromDesktopID) {
				s.desktopID = m.ToDesktopID
				s.tileID = m.ToLeafID
			}
		}
	}
}

func (d *Daemon) closeDesktopSurfaces(desktop profiles.Desktop) {
	if desktop.ID == "" {
		return
	}
	surfaceIDs := map[string]struct{}{}
	for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
		if leaf.TileKind != string(layouttree.TileKindSurface) {
			continue
		}
		if tile, err := parseSurfaceTileParams(leaf.TileParams); err == nil {
			surfaceIDs[tile.Surface] = struct{}{}
		}
	}
	d.home.surfaces.mu.Lock()
	var owned []*sessionSurface
	for _, s := range d.home.surfaces.byID {
		if s.desktopID == desktop.ID {
			owned = append(owned, s)
			continue
		}
		if _, onDesktop := surfaceIDs[s.id]; onDesktop && s.profileID == desktop.ProfileID {
			owned = append(owned, s)
		}
	}
	d.home.surfaces.mu.Unlock()
	for _, s := range owned {
		d.closeSurfaceUnlessAsked(s)
	}
}

func (d *Daemon) closeProfileSurfaces(profileID string) {
	if profileID == "" {
		return
	}
	d.home.surfaces.mu.Lock()
	var owned []*sessionSurface
	for _, s := range d.home.surfaces.byID {
		if s.profileID == profileID {
			owned = append(owned, s)
		}
	}
	d.home.surfaces.mu.Unlock()
	for _, s := range owned {
		d.closeSessionSurface(s)
	}
}

func (d *Daemon) closeSessionSurfaces(sessionID protocol.SessionID) {
	if sessionID == "" {
		return
	}
	d.home.surfaces.mu.Lock()
	var owned []*sessionSurface
	for _, s := range d.home.surfaces.byID {
		if s.sessionID == sessionID {
			owned = append(owned, s)
		}
	}
	d.home.surfaces.mu.Unlock()
	for _, s := range owned {
		d.closeSessionSurface(s)
	}
}

func (d *Daemon) handleSurfaceAction(client *wsClient, msg *protocol.SurfaceActionMessage) {
	event := protocol.SurfaceActionResultEvent{
		Event:     protocol.EventSurfaceActionResult,
		RequestID: msg.RequestID,
	}
	ran, err := d.runSurfaceAction(surfaceAction{
		profileID: msg.ProfileID, surface: msg.Surface, nodeID: msg.NodeID,
		action: msg.Action, runID: msg.RunID, args: msg.Args,
	})
	if err != nil {
		event.Error = protocol.Ptr(err.Error())
	} else {
		event.Success = true
		event.Outcome = &ran.outcome
		event.Reason = optionalText(ran.reason)
	}
	d.sendToClient(client, event)
}

type surfaceAction struct {
	profileID string
	surface   string
	nodeID    string
	action    string
	runID     string
	args      map[string]any
}

func (d *Daemon) runSurfaceAction(a surfaceAction) (surfaceCallOutcome, error) {
	if !d.on(setting.SurfacesEnabled) {
		return surfaceCallOutcome{}, setting.SurfacesEnabled.Refusal()
	}
	s, err := d.lookupSessionSurface(a.profileID, a.surface)
	if err != nil {
		return surfaceCallOutcome{}, err
	}
	d.home.surfaces.mu.Lock()
	stream := s.stream
	surfaceName := cmp.Or(s.name, s.id)
	d.home.surfaces.mu.Unlock()

	if stream != nil {
		args := map[string]any{}
		maps.Copy(args, a.args)
		args["surface"] = surfaceName
		if _, has := args["id"]; !has {
			args["id"] = a.nodeID
		}
		return stream.call(d.life.Context(), a.runID, a.action, args), nil
	}
	if err := d.deliverSurfaceAnswers(s, a.action, a.nodeID, a.args); err != nil {
		return surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeRefused, reason: err.Error()}, nil
	}
	return surfaceCallOutcome{outcome: protocol.ModuleCommandOutcomeOk}, nil
}

func (d *Daemon) deliverSurfaceAnswers(s *sessionSurface, action, nodeID string, args map[string]any) error {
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

	d.home.surfaces.mu.Lock()
	sessionID := s.sessionID
	title := cmp.Or(s.title, s.id)
	id := s.id
	d.home.surfaces.mu.Unlock()

	if sessionID == "" {
		return fmt.Errorf("no script or session is listening for answers from surface %s", id)
	}
	to, reachable := d.workMailOf(sessionID)
	if !reachable {
		return fmt.Errorf("session %s is not reachable to receive answers from surface %s", sessionID, id)
	}
	summary := formatSurfaceAnswers(recorded)
	text := prompts.RenderText("surface", "answers-sent", prompts.Values{
		"sender":  "The user",
		"title":   strconv.Quote(title),
		"surface": id,
		"summary": summary,
	})
	if _, err := d.sendToInbox(inbox.Item{To: to, Kind: inbox.SurfaceAnswers, Source: title, Text: text}); err != nil {
		d.logf("surface %s: sending answers to inbox: %v", id, err)
		return fmt.Errorf("could not deliver answers to session %s: %v", sessionID, err)
	}
	d.home.surfaces.mu.Lock()
	s.answers = recorded
	d.home.surfaces.mu.Unlock()
	if holder := d.inboxHolder(to); holder != nil && holder.State != protocol.SessionStatePendingApproval {
		d.handBackTurn(holder.ID)
	}
	return nil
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
