package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/delegationprefs"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	routingHere = "here"
	routingAuto = "auto"
)

// routing is a routing value read against the home's machines: here, auto, one machine, or a group.
type routing struct {
	text  string
	here  bool
	one   bool
	hosts []string
}

func (d *Daemon) routingOn() bool {
	return d.on(setting.DelegationRoutingEnabled) && d.on(setting.RepositoryResolverEnabled)
}

func (d *Daemon) requireDelegationRouting() error {
	if !d.on(setting.DelegationRoutingEnabled) {
		return setting.DelegationRoutingEnabled.Refusal()
	}
	return d.requireRepositoryResolver()
}

// machineGroups is every group of the home's machines, by its lowercase name: its name as first written, and the ids
// of its machines.
func (d *Daemon) machineGroups() (map[string]routing, error) {
	self, err := d.store.SelfMachine()
	if err != nil {
		return nil, err
	}
	rows, err := d.store.ListOutposts()
	if err != nil {
		return nil, err
	}
	groups := map[string]routing{}
	for _, row := range append([]store.Machine{self}, rows...) {
		for _, name := range row.Groups {
			group := groups[strings.ToLower(name)]
			group.text = cmp.Or(group.text, name)
			group.hosts = append(group.hosts, row.ID)
			groups[strings.ToLower(name)] = group
		}
	}
	return groups, nil
}

// readRouting is the routing text names: here, auto, a machine by name or id, or a group, ignoring case.
func (d *Daemon) readRouting(text string) (routing, error) {
	text = strings.TrimSpace(text)
	switch strings.ToLower(text) {
	case routingHere:
		return routing{text: routingHere, here: true}, nil
	case routingAuto:
		return routing{text: routingAuto}, nil
	case "":
		return routing{}, protocol.Refuse(protocol.RefusalInvalidInput, "name a routing: here, auto, a machine or a group")
	}
	machines, err := d.machineNames()
	if err != nil {
		return routing{}, err
	}
	named, err := machinename.Read(text, machines)
	if err == nil {
		name := cmp.Or(named.Name, named.ID)
		if strings.EqualFold(text, machinename.HomeName) {
			name = machinename.HomeName
		}
		return routing{text: name, one: true, hosts: []string{named.ID}}, nil
	}
	var unknown *machinename.Unknown
	if !errors.As(err, &unknown) {
		return routing{}, refuseMachineName(err)
	}
	groups, err := d.machineGroups()
	if err != nil {
		return routing{}, err
	}
	if group, ok := groups[strings.ToLower(text)]; ok {
		return group, nil
	}
	names := []string{}
	for _, group := range groups {
		names = append(names, group.text)
	}
	slices.Sort(names)
	return routing{}, protocol.Refuse(protocol.RefusalNotFound, "no machine or group %q; machines: %s; groups: %s", text, strings.Join(unknown.Names, ", "), cmp.Or(strings.Join(names, ", "), "none"))
}

// routingChoice is the routing value the walk found for a delegation, and where it found it.
type routingChoice struct {
	text  string
	from  protocol.DelegationRouteSource
	setOn protocol.SessionID
}

func (c routingChoice) said() string {
	switch c.from {
	case protocol.DelegationRouteSourceCall:
		return "--host " + c.text
	case protocol.DelegationRouteSourceChain:
		return fmt.Sprintf("routing %s set on %s", c.text, shortSessionID(c.setOn))
	}
	return "delegation.routing " + c.text
}

// chainRouting is the routing set on session or on the nearest dispatcher above it, and the session it was set on.
func (d *Daemon) chainRouting(session protocol.SessionID, routings map[protocol.SessionID]string, dispatchers map[protocol.SessionID]who.Actor) (string, protocol.SessionID, bool) {
	if session == "" {
		return "", "", false
	}
	for _, at := range append([]protocol.SessionID{session}, dispatcherChain(session, dispatchers)...) {
		if text, ok := routings[at]; ok {
			return text, at, true
		}
	}
	return "", "", false
}

// delegationRouting walks to the routing of a delegation from caller: the call's host, the nearest session from the
// caller up its chain of dispatchers that set one, delegation.routing, then here.
func (d *Daemon) delegationRouting(caller protocol.SessionID, call string) (routingChoice, error) {
	if call = strings.TrimSpace(call); call != "" {
		return routingChoice{text: call, from: protocol.DelegationRouteSourceCall}, nil
	}
	routings, err := d.store.SessionRoutings()
	if err != nil {
		return routingChoice{}, err
	}
	if text, setOn, ok := d.chainRouting(caller, routings, d.gardenDispatchersBySession()); ok {
		return routingChoice{text: text, from: protocol.DelegationRouteSourceChain, setOn: setOn}, nil
	}
	return routingChoice{text: d.setting(setting.DelegationRouting), from: protocol.DelegationRouteSourceSetting}, nil
}

func (d *Daemon) decorateSessionRouting(session *protocol.Session, routings map[protocol.SessionID]string, dispatchers map[protocol.SessionID]who.Actor) {
	session.DelegatesTo = nil
	if len(routings) == 0 {
		return
	}
	if text, setOn, ok := d.chainRouting(session.ID, routings, dispatchers); ok {
		session.DelegatesTo = &protocol.SessionDelegatesTo{Routing: text, SetOn: setOn}
	}
}

func (d *Daemon) sessionRoutings() map[protocol.SessionID]string {
	if !d.routingOn() {
		return nil
	}
	routings, err := d.store.SessionRoutings()
	if err != nil {
		d.logf("read session routings: %v", err)
	}
	return routings
}

// delegationPlace is where a delegation goes: its machine, the repository it names by identity when it is placed
// through the resolver, whether a pin placed it, and how routing chose the machine.
type delegationPlace struct {
	host        string
	repository  string
	pinned      bool
	route       *protocol.DelegationRoute
	cascade     string
	reservation *startReservation
}

func (d *Daemon) placeDelegation(ctx context.Context, msg *protocol.DelegateMessage) (delegationPlace, error) {
	source := protocol.Deref(msg.SourceSessionID)
	if !d.routingOn() {
		return d.placeOnHost(ctx, msg, msg.Host, strings.TrimSpace(protocol.Deref(msg.Host)) != "")
	}
	choice, err := d.delegationRouting(protocol.TrimID(source), protocol.Deref(msg.Host))
	if err != nil {
		return delegationPlace{}, err
	}
	value, err := d.readRouting(choice.text)
	if err != nil {
		return delegationPlace{}, fmt.Errorf("%s: %w", choice.said(), err)
	}
	cascade := ""
	if choice.from == protocol.DelegationRouteSourceCall {
		cascade = value.text
	}
	route := func(place delegationPlace, reason string) (delegationPlace, error) {
		place.cascade = cascade
		place.route = &protocol.DelegationRoute{Routing: value.text, From: choice.from, Machine: d.repositoryMachineName(place.host), Reason: reason}
		return place, nil
	}
	if value.here || value.one && choice.from == protocol.DelegationRouteSourceCall {
		host := (*string)(nil)
		if value.one {
			host = &value.hosts[0]
		}
		explicit := choice.from == protocol.DelegationRouteSourceCall
		if value.here && explicit {
			caller, err := d.resolveCallerHost(source, nil)
			if err != nil {
				return delegationPlace{}, err
			}
			host = &caller
		}
		place, err := d.placeOnHost(ctx, msg, host, explicit)
		if err != nil {
			return place, err
		}
		reason := choice.said()
		if place.pinned {
			reason = "the repository is pinned there"
		}
		return route(place, reason)
	}
	caller, err := d.resolveCallerHost(source, nil)
	if err != nil {
		return delegationPlace{}, err
	}
	identity, why, err := d.routedRepository(ctx, msg, caller)
	if err != nil {
		return delegationPlace{}, err
	}
	if identity == "" {
		place, err := d.placeOnHost(ctx, msg, nil, false)
		if err != nil {
			return place, err
		}
		return route(place, fmt.Sprintf("%s, but %s, so it runs on the caller's machine", choice.said(), why))
	}
	id, err := git.ParseIdentity(identity)
	if err != nil {
		return delegationPlace{}, err
	}
	if value.one {
		pin, err := d.repositoryPin(id)
		if err != nil {
			return delegationPlace{}, err
		}
		if pin != "" {
			return route(delegationPlace{host: pin, repository: identity, pinned: true}, "the repository is pinned there")
		}
		return route(delegationPlace{host: value.hosts[0], repository: identity}, choice.said())
	}
	pool := value.hosts
	if value.text == routingAuto {
		pool = nil
	}
	picked, err := d.routeRepository(ctx, id, d.delegationOffer(msg), pool, caller)
	if err != nil {
		return delegationPlace{}, fmt.Errorf("%s: %w", choice.said(), err)
	}
	place := delegationPlace{host: picked.host, repository: identity, reservation: picked.reservation}
	if pin, _ := d.repositoryPin(id); pin == picked.host {
		place.pinned = true
	}
	if picked.host == caller && msg.Repo == nil {
		place.repository = ""
	}
	return route(place, fmt.Sprintf("%s: %s", choice.said(), picked.reason))
}

// placeOnHost places a delegation the way a delegation without routing goes: on host when it names one, or the
// caller's machine, and a --repo there or on the repository's pin.
func (d *Daemon) placeOnHost(ctx context.Context, msg *protocol.DelegateMessage, host *string, explicit bool) (delegationPlace, error) {
	resolved, err := d.resolveCallerHost(protocol.Deref(msg.SourceSessionID), host)
	if err != nil {
		return delegationPlace{}, err
	}
	place := delegationPlace{host: resolved}
	if protocol.Deref(msg.Repo) != "" {
		place.repository, place.host, place.pinned, err = d.delegationRepository(ctx, msg, resolved, explicit)
	}
	return place, err
}

// routedRepository is the identity of the repository a delegation names, read on the caller's machine for a
// --cwd with --new-worktree, or why the delegation names no repository it can be routed with.
func (d *Daemon) routedRepository(ctx context.Context, msg *protocol.DelegateMessage, caller string) (string, string, error) {
	if protocol.Deref(msg.Repo) != "" {
		identity, _, _, err := d.delegationRepository(ctx, msg, caller, false)
		return identity, "", err
	}
	checkout := msg.Checkout
	switch {
	case checkout == nil:
		return "", "it names a folder, not a repository", nil
	case checkout.Kind == protocol.DelegateCheckoutKindReuse:
		return "", "it reuses a checkout", nil
	case checkout.Kind == protocol.DelegateCheckoutKindExistingBranchWorktree:
		return "", "its branch " + checkout.Branch + " is local to the caller's machine", nil
	}
	cwd := msg.Cwd
	if base := protocol.Deref(msg.CwdBase); base != "" && d.originPlace(ctx).ID() == caller && !filepath.IsAbs(cwd) && !namesHome(cwd) {
		cwd = base + string(filepath.Separator) + cwd
	}
	inspection, err := d.delegationCheckout(caller, cwd, checkout)
	if err != nil {
		return "", "", err
	}
	identity := protocol.Deref(inspection.Identity)
	from := protocol.Deref(checkout.From)
	switch {
	case inspection.MainRepo == "":
		return "", "it names a folder outside Git", nil
	case identity == "":
		return "", "its repository has no origin that names it on another machine", nil
	case !slices.ContainsFunc(inspection.Refs, func(r protocol.CheckoutRef) bool { return r.Ref == from && protocol.Deref(r.Remote) }):
		return "", fmt.Sprintf("--from %s is not a remote branch, so only the caller's machine has it", from), nil
	}
	return identity, "", nil
}

// delegationOffer says whether a machine can start the delegation's agent: the agent it names, or the harness its
// role resolves to.
func (d *Daemon) delegationOffer(msg *protocol.DelegateMessage) func(ctx context.Context, host string) error {
	agent := protocol.Deref(msg.Agent)
	if usesDelegationPreferences(msg) {
		if resolved, err := d.delegationSelection(msg); err == nil {
			agent = resolved
		}
	}
	return d.agentOffer(&protocol.SpawnSessionMessage{Agent: agent})
}

// startsInFlightLocked is the delegations each machine accepted whose session is not stored yet, with the picks made
// and not yet accepted. The caller holds routingMu.
func (d *Daemon) startsInFlightLocked() map[string]int {
	counts := map[string]int{}
	records, err := d.store.PendingDelegationOperations()
	if err != nil {
		d.logf("count delegations in flight: %v", err)
	}
	for _, record := range records {
		var target delegationTarget
		if json.Unmarshal([]byte(record.RequestJSON), &target) == nil && target.Host != "" && d.store.Get(record.Operation.SessionID) == nil {
			counts[target.Host]++
		}
	}
	for host, picks := range d.routingPicks {
		counts[host] += picks
	}
	return counts
}

// startReservation counts a pick as an agent on its machine until the start it picked for is accepted, so starts
// picked together spread.
type startReservation struct {
	d    *Daemon
	host string
}

func (d *Daemon) reserveStartLocked(host string) *startReservation {
	if d.routingPicks == nil {
		d.routingPicks = map[string]int{}
	}
	d.routingPicks[host]++
	return &startReservation{d: d, host: host}
}

func (r *startReservation) release() {
	if r == nil || r.host == "" {
		return
	}
	r.d.routingMu.Lock()
	defer r.d.routingMu.Unlock()
	if r.d.routingPicks[r.host]--; r.d.routingPicks[r.host] <= 0 {
		delete(r.d.routingPicks, r.host)
	}
	r.host = ""
}

// launcherPool is the machines a routed start from the launcher may go to: those delegation.routing names when it
// names a machine or a group, and every machine otherwise (D27).
func (d *Daemon) launcherPool() []string {
	if !d.routingOn() {
		return nil
	}
	value, err := d.readRouting(d.setting(setting.DelegationRouting))
	if err != nil || value.here || value.text == routingAuto {
		return nil
	}
	return value.hosts
}

// delegationSelection is the harness a delegation's role resolves to, with no machine's catalog asked.
func (d *Daemon) delegationSelection(msg *protocol.DelegateMessage) (string, error) {
	cfg, err := d.store.GetDelegationPreferences()
	if err != nil {
		return "", err
	}
	resolved, err := delegationprefs.Resolve(prompts.ExpandDelegationPreferences(cfg), delegationprefs.Request{Role: protocol.Deref(msg.Role), Choice: protocol.Deref(msg.Choice), Fallback: protocol.Deref(msg.Fallback), Harness: msg.Agent, Kind: msg.Kind, Model: msg.Model, Effort: msg.Effort})
	if err != nil {
		return "", err
	}
	return resolved.Selection.Harness, nil
}

var groupName = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]*$`) })

func (d *Daemon) setMachineGroups(msg *protocol.SetMachineGroupsMessage) error {
	if err := d.requireDelegationRouting(); err != nil {
		return err
	}
	target, err := d.readMachine(msg.Machine)
	if err != nil {
		return err
	}
	machines, err := d.machineNames()
	if err != nil {
		return err
	}
	groups := []string{}
	for _, raw := range msg.Groups {
		name := strings.TrimSpace(raw)
		switch {
		case !groupName().MatchString(name):
			return protocol.Refuse(protocol.RefusalInvalidInput, "group %q: use letters, digits, '.', '_' and '-', starting with a letter or digit", raw)
		case reservedRoutingName(name):
			return protocol.Refuse(protocol.RefusalInvalidInput, "group %q: here, auto and home are reserved", name)
		case slices.ContainsFunc(machines, func(m machinename.Machine) bool { return strings.EqualFold(m.Name, name) }):
			return protocol.Refuse(protocol.RefusalInvalidInput, "group %q: a machine has that name", name)
		case slices.ContainsFunc(groups, func(g string) bool { return strings.EqualFold(g, name) }):
			continue
		}
		groups = append(groups, name)
	}
	if err := d.store.SetMachineGroups(target.ID(), groups, busFact(FactOutpostChanged, target.ID())); err != nil {
		return err
	}
	d.announceCommitted()
	return nil
}

func reservedRoutingName(name string) bool {
	return slices.Contains([]string{routingHere, routingAuto, machinename.HomeName}, strings.ToLower(strings.TrimSpace(name)))
}

func (d *Daemon) setSessionRouting(session protocol.SessionID, text string) (string, error) {
	if err := d.requireDelegationRouting(); err != nil {
		return "", err
	}
	if d.store.Get(session) == nil {
		return "", protocol.Refuse(protocol.RefusalNotFound, "no live session %s", session)
	}
	stored := ""
	if strings.TrimSpace(text) != "" {
		value, err := d.readRouting(text)
		if err != nil {
			return "", err
		}
		stored = value.text
	}
	if err := d.store.SetSessionRouting(session, stored); err != nil {
		return "", err
	}
	d.projectSessionStateChanged(session)
	d.projectDelegatesBelow(session)
	return stored, nil
}

func (d *Daemon) handleSetSessionRouting(client *wsClient, msg *protocol.SetSessionRoutingMessage) {
	_, err := d.setSessionRouting(protocol.TrimID(msg.SessionID), protocol.Deref(msg.Routing))
	d.sendToClient(client, routingResult(msg.RequestID, err))
}

func (d *Daemon) handleSetMachineGroups(client *wsClient, msg *protocol.SetMachineGroupsMessage) {
	d.sendToClient(client, routingResult(msg.RequestID, d.setMachineGroups(msg)))
}

func routingResult(requestID string, err error) *protocol.RoutingResultMessage {
	result := &protocol.RoutingResultMessage{Event: protocol.EventRoutingResult, RequestID: requestID, Success: err == nil}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return result
}
