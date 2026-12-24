package daemon

import (
	"encoding/json"
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/whatsnew"
)

// desktopShortcutSlots is the number of desktops a shortcut reaches, as the desktop app numbers them.
const desktopShortcutSlots = 9

type putSlice func(slice, key string, value any)

// attnCardData is attn's own data as a card reads it: the slices that the desktop app's module feed
// (native/crates/attn-app/src/module) gives a screen, without those that describe the app's window.
func (d *Daemon) attnCardData(profileID string, subjects []any) map[string]json.RawMessage {
	out := map[string]json.RawMessage{}
	putPath := d.cardDataPut(out)
	put := func(slice, key string, value any) { putPath(value, modules.ReservedName, slice, key) }
	facts := &moduleFacts{
		profileID: profileID,
		sessions:  d.sessionsForProfile(profileID, false),
		harnesses: d.harnessCatalog(),
		crew:      d.crewForProfile(profileID),
		asks:      d.openAsks(profileID),
		seeds:     d.cardSeeds(profileID),
	}
	settings := d.settingsSnapshot(profileID)
	facts.putSessions(put)
	facts.putGarden(put)
	d.putAnsweredAsks(profileID, subjects, put)
	facts.putCrew(put)
	d.putDesktops(facts, put)
	d.putMachines(facts, put)
	d.putBots(profileID, subjects, put)
	d.putAutomations(profileID, subjects, put)
	d.putPullRequests(put)
	d.putPrograms(profileID, put)
	for _, bed := range d.gardenBedsForBroadcast(profileID) {
		put("beds", bed.ID, map[string]string{"id": bed.ID, "name": bed.Name, "slug": bed.Slug})
	}
	for key, value := range settings {
		put("settings", key, fmt.Sprint(value))
	}
	for _, harness := range facts.harnesses {
		put("harnesses", harness.ID, map[string]string{"name": harness.Name})
	}
	for _, phone := range d.phonesSnapshot(profileID).Pairings {
		put("phones", phone.DeviceID, map[string]any{"name": phone.Name, "connected": phone.Connected})
	}
	unread := d.notificationsUpdated(profileID)
	put("notifications", "unread", unread.UnreadCount)
	put("notifications", "critical", unread.UnreadCriticalCount)
	if unread.CriticalTitle != nil {
		put("notifications", "critical_title", *unread.CriticalTitle)
	}
	for key, value := range map[string]any{
		"name": "attn", "tagline": "attention hub", "whats_new_release": whatsnew.Release, "whats_new_banner": whatsnew.Banner,
		"whats_new_dismissed": settings[setting.WhatsNewDismissed.Key] == whatsnew.Release, "home_open": false,
	} {
		put("app", key, value)
	}
	return out
}

func (d *Daemon) cardSeeds(profileID string) []protocol.Seed {
	read, err := d.readGarden(profileID)
	if err != nil {
		if !docstore.IsUndeclaredCollection(err) {
			d.logf("Home Gateway: reading seeds for cards: %v", err)
		}
		return nil
	}
	return read.wireWithoutBodies(garden.LiveWindow(read.seeds, read.plots, d.pinnedGardenSeeds(read)))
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

// putAnsweredAsks gives the native view the answered asks that shown cards are about. `ui.ask` draws
// one; a script does not read them, because attn's own data documents only open asks.
func (d *Daemon) putAnsweredAsks(profileID string, subjects []any, put putSlice) {
	for id := range subjectNames(subjects, "ask") {
		stored, err := d.askShownTo(id, profileID)
		if err != nil {
			continue
		}
		if shown, err := d.readAsk(stored); err == nil && shown.wire.Reply != nil {
			put("asks_answered", id, map[string]string{"subject": shown.wire.Subject})
		}
	}
}

func (f *moduleFacts) putSessions(put putSlice) {
	byID := map[protocol.SessionID]*protocol.Session{}
	for i := range f.sessions {
		byID[f.sessions[i].ID] = &f.sessions[i]
	}
	chained := f.dispatchers()
	for i := range f.sessions {
		session := &f.sessions[i]
		id := string(session.ID)
		put("sessions", id, session)
		if session.Kind == protocol.SessionKindChat {
			put("chats", id, map[string]string{"harness": session.Agent})
		}
		if run := startedBy(session, byID); run != nil {
			put("runs", id, map[string]any{"automation": run.DefinitionName, "definition": run.DefinitionID, "superseded": protocol.Deref(run.Superseded)})
		}
		if dispatched(session) || chained[session.ID] {
			put("chains", id, f.chain(session))
		}
	}
}

func startedBy(session *protocol.Session, byID map[protocol.SessionID]*protocol.Session) *protocol.AutomationProvenance {
	seen := map[protocol.SessionID]bool{}
	for session != nil && !seen[session.ID] {
		if session.Automation != nil {
			return session.Automation
		}
		seen[session.ID] = true
		session = byID[protocol.Deref(session.DispatcherSessionID)]
	}
	return nil
}

func dispatched(session *protocol.Session) bool {
	return session.DelegationRole != nil || session.DispatcherSessionID != nil ||
		(session.Dispatcher != nil && (strings.HasPrefix(string(session.Dispatcher.Ref), "member:") || strings.HasPrefix(string(session.Dispatcher.Ref), "session:")))
}

func (f *moduleFacts) dispatchers() map[protocol.SessionID]bool {
	above := map[protocol.SessionID]bool{}
	note := func(id *protocol.SessionID, closed []protocol.ClosedDispatcher) {
		if id != nil {
			above[*id] = true
		}
		for _, c := range closed {
			if c.DispatcherSessionID != nil {
				above[*c.DispatcherSessionID] = true
			}
		}
	}
	for i := range f.sessions {
		note(f.sessions[i].DispatcherSessionID, f.sessions[i].ClosedDispatchers)
	}
	for _, seed := range f.seeds {
		if wait := openWait(seed); wait != nil && wait.Tender != nil {
			note(wait.Tender.DispatcherSessionID, wait.Tender.ClosedDispatchers)
		}
	}
	return above
}

var builtinRoleIcons = map[protocol.BuiltinDelegationRole]string{
	"pathfinder": "search", "builder": "code", "reviewer": "list", "orchestrator": "spark", "prototyper": "layers",
}

var roleIcons = []string{"search", "diamond", "code", "arrow", "list", "bug", "spark", "circle", "layers", "chain"}

func (f *moduleFacts) chain(session *protocol.Session) map[string]any {
	label := "Show delegation chain for " + f.displayName(session)
	role := session.DelegationRole
	if role == nil {
		return map[string]any{"label": label, "mark": map[string]string{"icon": "role-chain"}}
	}
	icon := protocol.Deref(role.Icon)
	if icon == "" && role.Builtin != nil {
		icon = builtinRoleIcons[*role.Builtin]
	}
	mark := map[string]string{"icon": "role-" + icon}
	if !slices.Contains(roleIcons, icon) {
		letter := "○"
		for _, first := range strings.TrimSpace(role.Name) {
			letter = strings.ToUpper(string(first))
			break
		}
		mark = map[string]string{"letter": letter}
	}
	return map[string]any{"label": role.Name + " · " + label, "mark": mark}
}

type cardAsk struct {
	From         string `json:"from"`
	Subject      string `json:"subject"`
	Session      string `json:"session,omitempty"`
	ToChief      bool   `json:"to_chief"`
	Questions    int    `json:"questions"`
	CreatedAt    string `json:"created_at"`
	SnoozedUntil string `json:"snoozed_until,omitempty"`
}

type cardSeed struct {
	ID       string  `json:"id"`
	Title    string  `json:"title"`
	StepSlug string  `json:"step_slug"`
	Status   string  `json:"status"`
	BedID    *string `json:"bed_id,omitempty"`
	Pulse    *string `json:"pulse,omitempty"`
}

type cardWait struct {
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

func (f *moduleFacts) putGarden(put putSlice) {
	open := map[protocol.SessionID]int{}
	for i := range f.asks {
		ask := &f.asks[i]
		for j := range f.sessions {
			if f.askBelongsTo(ask, &f.sessions[j]) {
				open[f.sessions[j].ID]++
			}
		}
		put("asks", ask.ID, f.cardAsk(ask))
	}
	for id, count := range open {
		put("open_asks", string(id), map[string]int{"open": count})
	}
	tended := map[string]bool{}
	for i := range f.sessions {
		tended[protocol.Deref(f.sessions[i].SeedID)] = true
	}
	for _, seed := range f.seeds {
		if tended[seed.ID] {
			put("seeds", seed.ID, cardSeed{ID: seed.ID, Title: seed.Title, StepSlug: seed.StepSlug, Status: seed.Status, BedID: seed.BedID, Pulse: seed.Pulse})
		}
		if openWait(seed) != nil {
			put("waits", seed.ID, f.cardWait(seed))
		}
	}
}

func (f *moduleFacts) cardAsk(ask *protocol.Ask) cardAsk {
	holder := f.askHolder(ask)
	out := cardAsk{From: f.askFrom(ask, holder), Subject: ask.Subject, ToChief: protocol.Deref(ask.Stranded) && f.chief() != nil, CreatedAt: ask.CreatedAt}
	if holder != nil {
		out.Session, out.SnoozedUntil = string(holder.ID), protocol.Deref(holder.TurnSnoozedUntil)
	}
	for _, part := range ask.Parts {
		if part.Question != nil {
			out.Questions++
		}
	}
	return out
}

func (f *moduleFacts) cardWait(seed protocol.Seed) cardWait {
	wait := seed.Wait
	out := cardWait{
		Title: seed.Title, StepSlug: seed.StepSlug, Tender: f.waiterName(seed), Note: wait.Note, Next: firstLine(wait.Note),
		Deadline: wait.Deadline, Wakes: string(wait.Wakes), Conditions: waitConditions(wait), ResumeBlocked: protocol.Deref(wait.ResumeBlocked),
	}
	if wait.Check != nil {
		out.Check, out.CheckReason = string(wait.Check.State), protocol.Deref(wait.Check.Reason)
	}
	return out
}

func (f *moduleFacts) putCrew(put putSlice) {
	for i := range f.crew {
		member := &f.crew[i]
		fields := map[string]any{"id": member.ID, "name": member.Name, "chief": protocol.Deref(member.Chief)}
		if harness := protocol.Deref(member.Agent); harness != "" {
			fields["harness"] = harness
		}
		if desktop := member.LaunchDesktop; desktop != nil && desktop.Label != nil {
			fields["launch_desktop"] = *desktop.Label
		}
		if session := protocol.Deref(member.BindingSession); session != "" {
			fields["session"] = session
		}
		put("crew", member.ID, fields)
	}
}

func (d *Daemon) putMachines(f *moduleFacts, put putSlice) {
	put("machines", "local", map[string]bool{"reachable": true})
	for i := range f.sessions {
		if host := protocol.Deref(f.sessions[i].Host); host != "" {
			put("machines", host, map[string]bool{"reachable": d.machineReached(host)})
		}
	}
}

func (d *Daemon) machineReached(host string) bool {
	_, _, err := d.outpostConn(host)
	return err == nil
}

func (d *Daemon) putDesktops(f *moduleFacts, put putSlice) {
	_, stored, _, err := d.profileStore(f.profileID).ArrangementSeq()
	if err != nil {
		d.logf("Home Gateway: desktops of profile %s: %v", f.profileID, err)
		return
	}
	desktops, err := d.protocolDesktops(stored)
	if err != nil {
		d.logf("Home Gateway: desktops of profile %s: %v", f.profileID, err)
		return
	}
	launches := map[string]bool{}
	for i := range f.crew {
		if launch := f.crew[i].LaunchDesktop; launch != nil && !f.crew[i].Retired {
			launches[protocol.Deref(launch.DesktopID)] = true
		}
	}
	desktopOf := map[protocol.SessionID]string{}
	for _, desktop := range desktops {
		slot := max(protocol.Deref(desktop.ShortcutSlot), 0)
		home := desktop.Kind == protocol.DesktopKindHome
		empty := len(desktop.Panes) == 0 && !holdsTiles(desktop)
		put("desktops", desktop.ID, map[string]any{
			"id": desktop.ID, "name": desktopTitle(desktop, desktops), "home": home, "current": false, "empty": empty,
			"listed":    !home && !f.runsAutomations(desktop) && !(empty && slot == 0 && (protocol.Deref(desktop.Ephemeral) || launches[desktop.ID])),
			"order_key": desktop.OrderKey, "slot": slot,
		})
		for _, pane := range desktop.Panes {
			desktopOf[pane.SessionID] = desktop.ID
		}
	}
	placed := map[string]int{}
	for i := range f.sessions {
		if desktop, ok := desktopOf[f.sessions[i].ID]; ok {
			placed[desktop]++
			put("placements", string(f.sessions[i].ID), map[string]any{"desktop": desktop, "order": placed[desktop]})
		}
	}
}

func holdsTiles(desktop protocol.Desktop) bool {
	tree, err := layouttree.DecodeLayout(desktop.TreeJson)
	return err == nil && len(layouttree.TileLeaves(tree)) > 0
}

func (f *moduleFacts) runsAutomations(desktop protocol.Desktop) bool {
	if protocol.Deref(desktop.ShortcutSlot) > 0 || len(desktop.Panes) == 0 || holdsTiles(desktop) {
		return false
	}
	queued := map[protocol.SessionID]bool{}
	for i := range f.sessions {
		queued[f.sessions[i].ID] = protocol.Deref(f.sessions[i].AutomationsQueue)
	}
	any := false
	for _, pane := range desktop.Panes {
		at := slices.IndexFunc(f.sessions, func(s protocol.Session) bool { return s.ID == pane.SessionID })
		if at < 0 || (!queued[pane.SessionID] && !queued[protocol.Deref(f.sessions[at].ParentSessionID)]) {
			return false
		}
		any = any || queued[pane.SessionID]
	}
	return any
}

// desktopTitle names a desktop as the desktop app's sidebar does (desktop_title in sidebar/model.rs).
func desktopTitle(desktop protocol.Desktop, desktops []protocol.Desktop) string {
	if desktop.Kind == protocol.DesktopKindHome {
		return "Home"
	}
	if name := strings.TrimSpace(desktop.Name); name != "" {
		return name
	}
	if slot := protocol.Deref(desktop.ShortcutSlot); slot > 0 {
		return fmt.Sprintf("Desktop %d", slot)
	}
	ordered := slices.Clone(desktops)
	slices.SortStableFunc(ordered, func(a, b protocol.Desktop) int { return strings.Compare(a.OrderKey, b.OrderKey) })
	extra := 0
	for _, other := range ordered {
		if other.ID == desktop.ID {
			break
		}
		if protocol.Deref(other.ShortcutSlot) <= 0 && other.Kind != protocol.DesktopKindHome {
			extra++
		}
	}
	return fmt.Sprintf("Desktop %d", desktopShortcutSlots+extra+1)
}

func subjectNames(subjects []any, kinds ...string) map[string]bool {
	named := map[string]bool{}
	for _, subject := range subjects {
		fields, _ := subject.(map[string]any)
		for _, kind := range kinds {
			switch id := fields[kind].(type) {
			case string:
				named[id] = true
			case float64:
				named[strconv.Itoa(int(id))] = true
			}
		}
	}
	return named
}

func (d *Daemon) putBots(profileID string, subjects []any, put putSlice) {
	named := subjectNames(subjects, "bot")
	for index, wire := range d.botsFor(profileID) {
		fields := asFields(wire)
		fields["index"] = index
		if named[wire.ID] {
			versions, err := d.profileStore(profileID).BotVersions(wire.ID)
			if err != nil {
				d.logf("bots: read the versions of %s: %v", wire.ID, err)
			}
			fields["versions"] = botVersionsWire(versions)
		}
		put("bots", wire.ID, fields)
	}
}

func (d *Daemon) putAutomations(profileID string, subjects []any, put putSlice) {
	definitions, err := d.automationsAsked(profileID, nil)
	if err != nil {
		d.logf("automations: read those of profile %s: %v", profileID, err)
		return
	}
	named := subjectNames(subjects, "automation", "routine")
	for _, definition := range definitions {
		state, err := d.automationStateWire(definition)
		if err != nil {
			d.logf("automations: read the state of %d: %v", definition.ID, err)
			continue
		}
		fields, id := asFields(state), strconv.Itoa(definition.ID)
		if named[id] {
			versions, err := d.automationVersionsWire(definition.ID)
			if err != nil {
				d.logf("automations: read the versions of %d: %v", definition.ID, err)
			}
			fields["versions"] = versions
		}
		put("automations", id, fields)
	}
}

func asFields(value any) map[string]any {
	raw, _ := json.Marshal(value)
	fields := map[string]any{}
	_ = json.Unmarshal(raw, &fields)
	return fields
}

func (d *Daemon) putPrograms(profileID string, put putSlice) {
	sources, err := d.home.modules.Sources(profileID)
	if err != nil {
		d.logf("modules of profile %s: %v", profileID, err)
		return
	}
	for _, source := range sources {
		for _, program := range d.moduleProgramsEvent(profileID, source).Programs {
			put("programs", source.Name+"/"+program.Program, map[string]string{"module": source.Name, "program": program.Program, "state": string(program.State)})
		}
	}
}

func (d *Daemon) putPullRequests(put putSlice) {
	if off := gitHubPollingOffReasonField(); off != nil {
		if *off != "" {
			put("pull_requests_meta", "polling_off", *off)
		}
		return
	}
	mutedRepos, mutedAuthors := map[string]bool{}, map[string]bool{}
	for _, repo := range d.store.ListRepoStates() {
		mutedRepos[repo.Repo] = mutedRepos[repo.Repo] || repo.Muted
	}
	for _, author := range d.store.ListAuthorStates() {
		mutedAuthors[author.Author] = mutedAuthors[author.Author] || author.Muted
	}
	active := slices.DeleteFunc(d.store.ListPRs(""), func(pr *protocol.PR) bool {
		return pr.Muted || mutedRepos[pr.Repo] || mutedAuthors[pr.Author]
	})
	hosts := map[string]map[string]bool{}
	for _, pr := range active {
		if pr.Host != "" {
			if hosts[pr.Repo] == nil {
				hosts[pr.Repo] = map[string]bool{}
			}
			hosts[pr.Repo][pr.Host] = true
		}
	}
	for index, pr := range active {
		put("pull_requests", pr.ID, cardPullRequest(index, pr, len(hosts[pr.Repo]) > 1))
	}
}

func cardPullRequest(index int, pr *protocol.PR, namesHost bool) map[string]any {
	yours := pr.Role == protocol.PRRoleAuthor
	role, said, mark := "reviewer", "Review requested", "👀"
	switch {
	case yours:
		role, said, mark = "author", "Yours", "✏️"
	case strings.Contains(strings.ToLower(pr.Author), "bot"):
		role, said, mark = "bot-reviewer", "Review requested by a bot", "🤖"
	}
	name := pr.Repo[strings.LastIndexByte(pr.Repo, '/')+1:]
	heading := fmt.Sprintf("#%d", pr.Number)
	if yours {
		heading = name + " " + heading
	}
	fields := map[string]any{
		"id": pr.ID, "repo": pr.Repo, "repo_name": name, "number": pr.Number, "title": pr.Title, "url": pr.URL, "author": pr.Author,
		"heading": heading, "role": role, "role_said": said, "role_mark": mark, "updated": pr.HasNewChanges, "approved": pr.ApprovedByMe,
		"settled": pr.ApprovedByMe && !pr.HasNewChanges, "index": index,
	}
	if namesHost && pr.Host != "" {
		fields["host"] = pr.Host
	}
	if state := protocol.Deref(pr.MergeQueueState); state != "" {
		queue := "Queue"
		if position := protocol.Deref(pr.MergeQueuePosition); position > 0 {
			queue += fmt.Sprintf(" #%d", position)
		}
		fields["queue_said"], fields["queue_state"] = queue, state
	}
	if ci := string(protocol.Deref(pr.CIStatus)); ci != "" && ci != "none" {
		fields["ci"] = ci
	}
	if yours && pr.Reason != "" {
		fields["reason"] = strings.ReplaceAll(string(pr.Reason), "_", " ")
	}
	return fields
}
