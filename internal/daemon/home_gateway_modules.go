package daemon

import (
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
)

const homeGatewayModulesAPI = 33

// desktopShortcutSlots is the number of desktops a shortcut reaches, as the desktop app numbers them.
const desktopShortcutSlots = 9

type attnDataKey struct{ slice, key string }

type putAttnData func(slice, key string, value any)

var gardenModuleSlices = []string{"open_asks", "asks", "waits"}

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
	conn.moduleFacts = nil
	if on {
		data, conn.moduleFacts = d.attnData(conn.phone.ProfileID)
	}
	return d.homeGatewaySendAttnData(conn, data)
}

// homeGatewaySendGardenModuleData sends what a garden change can move in attn's module data,
// built over the sessions, crew and harnesses of the last full send.
func (d *Daemon) homeGatewaySendGardenModuleData(conn *homeGatewayConn, read gardenRead) error {
	if conn.moduleFacts == nil {
		return nil
	}
	facts := *conn.moduleFacts
	facts.asks = d.openAsks(facts.profileID)
	asked := map[string]bool{}
	for i := range facts.asks {
		asked[protocol.Deref(facts.asks[i].SeedID)] = true
	}
	facts.seeds = read.wireWithoutBodies(slices.DeleteFunc(d.liveSeeds(read), func(seed garden.Seed) bool {
		return !read.parties.waiting(seed) && !asked[seed.ID]
	}))
	data := maps.Clone(conn.sentData)
	maps.DeleteFunc(data, func(key attnDataKey, _ json.RawMessage) bool {
		return slices.Contains(gardenModuleSlices, key.slice)
	})
	facts.putGardenModuleSlices(d.attnDataPut(data))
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
	sources, err := d.home.modules.Sources(profileID)
	if err != nil {
		d.logf("Home Gateway: modules of profile %s: %v", profileID, err)
		return []homegateway.HomeGatewayModule{}
	}
	out := make([]homegateway.HomeGatewayModule, 0, len(sources))
	for _, source := range sources {
		files := homegateway.RecordString{}
		for name, content := range source.Files.Wire() {
			files[name] = content
		}
		screens := []homegateway.HomeGatewayModuleScreen{}
		for _, screen := range source.Manifest.Screens {
			if screen.Surface != "" {
				continue
			}
			screens = append(screens, homegateway.HomeGatewayModuleScreen{Name: screen.Name, Script: screen.Script, Place: string(screen.Place)})
		}
		module := homegateway.HomeGatewayModule{Name: source.Name, Version: source.Version, Screens: screens, Files: files}
		for _, data := range source.Manifest.Data {
			if data.In != modules.DataAtHome {
				module.LocalData = append(module.LocalData, homegateway.HomeGatewayModuleLocalData{Name: data.Name, In: homegateway.HomeGatewayModuleDataIn(data.In)})
			}
		}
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
		return slices.Compare(a.Path, b.Path)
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
		if size+len(raw) > cloudlink.MaxMessageBytes {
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
func (d *Daemon) attnData(profileID string) (map[attnDataKey]json.RawMessage, *moduleFacts) {
	out := map[attnDataKey]json.RawMessage{}
	put := d.attnDataPut(out)
	mine := d.profileStore(profileID).ListSessions("")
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
	facts := &moduleFacts{
		profileID: profileID,
		sessions:  sessions,
		harnesses: d.harnessCatalog(),
		crew:      d.crewForBroadcast(),
		asks:      d.openAsks(profileID),
		seeds:     d.moduleSeeds(profileID),
	}
	facts.putGardenModuleSlices(put)
	return out, facts
}

func (d *Daemon) attnDataPut(out map[attnDataKey]json.RawMessage) putAttnData {
	return func(slice, key string, value any) {
		raw, err := json.Marshal(value)
		if err != nil {
			d.logf("Home Gateway: encoding %s: %v", modules.FormatPath([]string{"attn", slice, key}), err)
			return
		}
		out[attnDataKey{slice, key}] = raw
	}
}

func (f *moduleFacts) putGardenModuleSlices(put putAttnData) {
	for id, open := range f.openAsksBySession() {
		put("open_asks", string(id), map[string]int{"open": open})
	}
	for i := range f.asks {
		put("asks", f.asks[i].ID, f.moduleAsk(&f.asks[i]))
	}
	for i := range f.seeds {
		if openWait(f.seeds[i]) != nil {
			put("waits", f.seeds[i].ID, f.moduleWait(f.seeds[i]))
		}
	}
}

func (d *Daemon) putDesktopsAndPlacements(profileID string, sessions []protocol.Session, put putAttnData) {
	_, stored, _, err := d.profileStore(profileID).ArrangementSeq()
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

func (d *Daemon) openAsks(profileID string) []protocol.Ask {
	var open []protocol.Ask
	for _, shown := range d.asks() {
		if askShownIn(profileID, shown.profileID) && shown.wire.Reply == nil {
			open = append(open, shown.wire)
		}
	}
	return open
}

func (f *moduleFacts) openAsksBySession() map[protocol.SessionID]int {
	counts := map[protocol.SessionID]int{}
	for i := range f.asks {
		for j := range f.sessions {
			if f.askBelongsTo(&f.asks[i], &f.sessions[j]) {
				counts[f.sessions[j].ID]++
			}
		}
	}
	return counts
}

type moduleAsk struct {
	From         string `json:"from"`
	Subject      string `json:"subject"`
	Session      string `json:"session,omitempty"`
	ToChief      bool   `json:"to_chief"`
	Questions    int    `json:"questions"`
	CreatedAt    string `json:"created_at"`
	SnoozedUntil string `json:"snoozed_until,omitempty"`
}

func (f *moduleFacts) moduleAsk(ask *protocol.Ask) moduleAsk {
	holder := f.askHolder(ask)
	out := moduleAsk{
		From:      f.askFrom(ask, holder),
		Subject:   ask.Subject,
		ToChief:   protocol.Deref(ask.Stranded) && f.chief() != nil,
		CreatedAt: ask.CreatedAt,
	}
	if holder != nil {
		out.Session = string(holder.ID)
		out.SnoozedUntil = protocol.Deref(holder.TurnSnoozedUntil)
	}
	for _, part := range ask.Parts {
		if part.Question != nil {
			out.Questions++
		}
	}
	return out
}

type moduleWait struct {
	Title         string `json:"title"`
	StepSlug      string `json:"step_slug"`
	Tender        string `json:"tender"`
	Note          string `json:"note"`
	Next          string `json:"next"`
	Deadline      string `json:"deadline"`
	Wakes         string `json:"wakes"`
	Conditions    string `json:"conditions,omitempty"`
	Check         string `json:"check,omitempty"`
	CheckReason   string `json:"check_reason,omitempty"`
	ResumeBlocked string `json:"resume_blocked,omitempty"`
}

func (f *moduleFacts) moduleWait(seed protocol.Seed) moduleWait {
	wait := seed.Wait
	out := moduleWait{
		Title:         seed.Title,
		StepSlug:      seed.StepSlug,
		Tender:        f.waiterName(seed),
		Note:          wait.Note,
		Next:          firstLine(wait.Note),
		Deadline:      wait.Deadline,
		Wakes:         string(wait.Wakes),
		Conditions:    waitConditions(wait),
		ResumeBlocked: protocol.Deref(wait.ResumeBlocked),
	}
	if wait.Check != nil {
		out.Check, out.CheckReason = string(wait.Check.State), protocol.Deref(wait.Check.Reason)
	}
	return out
}
