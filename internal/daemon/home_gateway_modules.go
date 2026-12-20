package daemon

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
)

const homeGatewayModulesAPI = 27

// desktopShortcutSlots is the number of desktops a shortcut reaches, as the desktop app numbers them.
const desktopShortcutSlots = 9

// homeGatewayDataFrameBytes leaves room in a frame for the attn_data or module_sources envelope around what it carries.
const homeGatewayDataFrameBytes = cloudlink.MaxMessageBytes - 1024

type attnDataKey struct{ slice, key string }

func (d *Daemon) homeGatewaySendModules(conn *homeGatewayConn) error {
	if conn.api < homeGatewayModulesAPI {
		return nil
	}
	on := d.on(setting.ModulesEnabled)
	if conn.sentModules == nil || on != conn.modulesOn {
		if err := d.homeGatewaySendModuleSources(conn); err != nil {
			return err
		}
	}
	data := map[attnDataKey]json.RawMessage{}
	if on {
		data = d.attnData(conn.phone.ProfileID)
	}
	return d.homeGatewaySendAttnData(conn, data)
}

func (d *Daemon) homeGatewaySendModuleSources(conn *homeGatewayConn) error {
	if conn.api < homeGatewayModulesAPI {
		return nil
	}
	on := d.on(setting.ModulesEnabled)
	sources := homegateway.HomeGatewayModuleSources{Event: "module_sources", Modules: []homegateway.HomeGatewayModule{}}
	if on {
		sources.Modules = d.homeGatewayModules(conn.phone.ProfileID)
	}
	conn.modulesOn = on
	held := homegateway.HomeGatewayModuleSources{Event: "module_sources", Modules: []homegateway.HomeGatewayModule{}}
	if conn.sentModules != nil {
		held = *conn.sentModules
	}
	if !wireEqual(held, sources) {
		if err := homeGatewaySend(conn, sources); err != nil {
			return err
		}
	}
	conn.sentModules = &sources
	return nil
}

func (d *Daemon) homeGatewayModules(profileID string) []homegateway.HomeGatewayModule {
	sources, err := d.modules.Sources(profileID)
	if err != nil {
		d.logf("Home Gateway: modules of profile %s: %v", profileID, err)
		return []homegateway.HomeGatewayModule{}
	}
	out := make([]homegateway.HomeGatewayModule, 0, len(sources))
	size := 0
	for _, source := range sources {
		onPhone, offPhone := map[string]bool{}, map[string]bool{}
		for _, screen := range source.Manifest.Screens {
			onPhone[screen.Script] = onPhone[screen.Script] || screen.Place == modules.PlaceSidebar
		}
		for _, screen := range source.Manifest.Screens {
			offPhone[screen.Script] = !onPhone[screen.Script]
		}
		files := homegateway.RecordString{}
		for name, content := range source.Files.Wire() {
			if !offPhone[name] {
				files[name] = content
			}
		}
		screens := []homegateway.HomeGatewayModuleScreen{}
		for _, screen := range source.Manifest.Screens {
			if screen.Surface != "" {
				continue
			}
			screens = append(screens, homegateway.HomeGatewayModuleScreen{Name: screen.Name, Script: screen.Script, Place: string(screen.Place)})
		}
		module := homegateway.HomeGatewayModule{Name: source.Name, Version: source.Version, Screens: screens, Files: files}
		raw, err := json.Marshal(module)
		if err != nil {
			d.logf("Home Gateway: encoding module %s: %v", source.Name, err)
			continue
		}
		if size+len(raw) > homeGatewayDataFrameBytes {
			d.logf("Home Gateway: module %s is %d bytes, past what is left of a frame's %d; the phone does not get it", source.Name, len(raw), homeGatewayDataFrameBytes-size)
			continue
		}
		size += len(raw) + 1
		out = append(out, module)
	}
	return out
}

func (d *Daemon) homeGatewaySendAttnData(conn *homeGatewayConn, data map[attnDataKey]json.RawMessage) error {
	changes := []homegateway.HomeGatewayDataChange{}
	for key, value := range data {
		if old, ok := conn.sentData[key]; !ok || string(old) != string(value) {
			changes = append(changes, homegateway.HomeGatewayDataChange{Path: []string{"attn", key.slice, key.key}, Value: value})
		}
	}
	for key := range conn.sentData {
		if _, ok := data[key]; !ok {
			changes = append(changes, homegateway.HomeGatewayDataChange{Path: []string{"attn", key.slice, key.key}})
		}
	}
	slices.SortFunc(changes, func(a, b homegateway.HomeGatewayDataChange) int {
		return strings.Compare(strings.Join(a.Path, "\x00"), strings.Join(b.Path, "\x00"))
	})
	frame, size := []homegateway.HomeGatewayDataChange{}, 0
	flush := func() error {
		if len(frame) == 0 {
			return nil
		}
		err := homeGatewaySend(conn, homegateway.HomeGatewayAttnData{Event: "attn_data", Changes: frame})
		frame, size = []homegateway.HomeGatewayDataChange{}, 0
		return err
	}
	for _, change := range changes {
		raw, err := json.Marshal(change)
		if err != nil {
			return err
		}
		if len(raw) > homeGatewayDataFrameBytes {
			d.logf("Home Gateway: %s is %d bytes, past a frame's %d; the phone does not get it", strings.Join(change.Path, "."), len(raw), homeGatewayDataFrameBytes)
			delete(data, attnDataKey{change.Path[1], change.Path[2]})
			continue
		}
		if size+len(raw) > homeGatewayDataFrameBytes {
			if err := flush(); err != nil {
				return err
			}
		}
		frame, size = append(frame, change), size+len(raw)+1
	}
	if err := flush(); err != nil {
		return err
	}
	conn.sentData = data
	return nil
}

// attnData is attn's own data of the profile as a module screen reads it: the slices and values
// the desktop app's module feed (native/crates/attn-app/src/module/mod.rs) gives its screens.
func (d *Daemon) attnData(profileID string) map[attnDataKey]json.RawMessage {
	out := map[attnDataKey]json.RawMessage{}
	put := func(slice, key string, value any) {
		raw, err := json.Marshal(value)
		if err != nil {
			d.logf("Home Gateway: encoding attn.%s.%s: %v", slice, key, err)
			return
		}
		out[attnDataKey{slice, key}] = raw
	}
	inProfile := func(id string) bool { return id == "" || id == profileID }
	var mine []*protocol.Session
	for _, session := range d.store.List("") {
		if inProfile(session.ProfileID) {
			mine = append(mine, session)
		}
	}
	sessions := d.sessionsForBroadcast(mine)
	for _, session := range sessions {
		put("sessions", string(session.ID), session)
	}
	d.putDesktopsAndPlacements(profileID, sessions, put)
	for key, value := range d.settingsSnapshot(profileID) {
		text, ok := value.(string)
		if !ok {
			text = fmt.Sprint(value)
		}
		put("settings", key, text)
	}
	put("machines", "local", map[string]bool{"reachable": true})
	for _, session := range sessions {
		host := protocol.Deref(session.Host)
		if _, known := out[attnDataKey{"machines", host}]; host == "" || known {
			continue
		}
		_, _, err := d.outpostConn(host)
		put("machines", host, map[string]bool{"reachable": err == nil})
	}
	for id, open := range d.openAsksBySession(profileID, sessions) {
		put("asks", id, map[string]int{"open": open})
	}
	return out
}

func (d *Daemon) putDesktopsAndPlacements(profileID string, sessions []protocol.Session, put func(slice, key string, value any)) {
	_, stored, _, err := d.store.ProfileArrangementSeq(profileID)
	if err != nil {
		d.logf("Home Gateway: desktops of profile %s: %v", profileID, err)
		return
	}
	desktops, err := d.protocolDesktops(stored)
	if err != nil {
		d.logf("Home Gateway: desktops of profile %s: %v", profileID, err)
		return
	}
	desktopOf := map[protocol.SessionID]string{}
	for _, desktop := range desktops {
		slot := 0
		if desktop.ShortcutSlot != nil && *desktop.ShortcutSlot > 0 {
			slot = *desktop.ShortcutSlot
		}
		put("desktops", desktop.ID, map[string]any{"order_key": desktop.OrderKey, "slot": slot, "name": desktopTitle(desktop, desktops)})
		for _, pane := range desktop.Panes {
			desktopOf[pane.SessionID] = desktop.ID
		}
	}
	placed := map[string]int{}
	for _, session := range sessions {
		desktop, ok := desktopOf[session.ID]
		if !ok {
			continue
		}
		placed[desktop]++
		put("placements", string(session.ID), map[string]any{"desktop": desktop, "order": placed[desktop]})
	}
}

// desktopTitle names a desktop as the desktop app's sidebar does (desktop_title in sidebar/model.rs).
func desktopTitle(desktop protocol.Desktop, desktops []protocol.Desktop) string {
	if desktop.Kind == protocol.DesktopKindHome {
		return "Home"
	}
	if name := strings.TrimSpace(desktop.Name); name != "" {
		return name
	}
	if desktop.ShortcutSlot != nil && *desktop.ShortcutSlot > 0 {
		return fmt.Sprintf("Desktop %d", *desktop.ShortcutSlot)
	}
	ordered := slices.Clone(desktops)
	slices.SortStableFunc(ordered, func(a, b protocol.Desktop) int { return strings.Compare(a.OrderKey, b.OrderKey) })
	extra := 0
	for _, other := range ordered {
		if other.ID == desktop.ID {
			break
		}
		if (other.ShortcutSlot == nil || *other.ShortcutSlot <= 0) && other.Kind != protocol.DesktopKindHome {
			extra++
		}
	}
	return fmt.Sprintf("Desktop %d", desktopShortcutSlots+extra+1)
}

// openAsksBySession counts each session's open asks as the desktop app does (belongs_to in asks/mod.rs).
func (d *Daemon) openAsksBySession(profileID string, sessions []protocol.Session) map[string]int {
	var open []protocol.Ask
	seeded := false
	for _, shown := range d.asks() {
		if askShownIn(profileID, shown.profileID) && shown.wire.Reply == nil {
			open = append(open, shown.wire)
			seeded = seeded || protocol.Deref(shown.wire.SeedID) != ""
		}
	}
	counts := map[string]int{}
	if len(open) == 0 {
		return counts
	}
	tenders := map[string]*protocol.PartyView{}
	if seeded {
		seeds, _, _ := d.seedsForBroadcast(profileID)
		for _, seed := range seeds {
			tenders[seed.ID] = seed.Tender
		}
	}
	for _, session := range sessions {
		for _, ask := range open {
			if askBelongsTo(ask, session, tenders) {
				counts[string(session.ID)]++
			}
		}
	}
	return counts
}

func askBelongsTo(ask protocol.Ask, session protocol.Session, tenders map[string]*protocol.PartyView) bool {
	if seed := protocol.Deref(ask.SeedID); seed != "" {
		tender, known := tenders[seed]
		if !known {
			return protocol.Deref(session.SeedID) == seed
		}
		if tender == nil {
			return false
		}
		member := protocol.Deref(session.CrewMember)
		return (member != "" && string(tender.Ref) == "member:"+member) || (tender.SessionID != nil && *tender.SessionID == session.ID)
	}
	if member := protocol.Deref(ask.CrewMember); member != "" {
		return protocol.Deref(session.CrewMember) == member
	}
	return ask.SessionID == session.ID
}
