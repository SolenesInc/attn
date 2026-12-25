package daemon

import (
	"context"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

type parties struct {
	sessions map[protocol.SessionID]sessionParty
	members  map[string]memberParty
	store    *store.Store
	waits    map[string]store.SeedWait
}

type sessionParty struct {
	claim garden.Claim
	open  bool
	name  string
}

type memberParty struct {
	name    string
	session protocol.SessionID
}

type viewLiveness struct {
	live  bool
	state protocol.SessionState
}

type workerLiveness struct {
	showing   map[protocol.SessionID]bool
	views     map[protocol.SessionID]viewLiveness
	closing   map[protocol.SessionID]bool
	launching map[protocol.SessionID]bool
	starting  bool
}

func sessionClaim(c store.SessionClaim, workers workerLiveness) garden.Claim {
	if c.Reserved {
		return garden.ClaimHeld
	}
	launching := c.HasLaunch || workers.launching[c.ID]
	if !c.Open || workers.closing[c.ID] || launching {
		return garden.ClaimLapsed
	}
	if !c.LaunchIntent {
		return garden.ClaimHeld
	}
	state := c.State
	view, hasView := workers.views[c.ID]
	if hasView && view.state != "" {
		state = view.state
	}
	live := sessionRuntimeLive(sessionLivenessFacts{
		Open:        c.Open,
		Closing:     workers.closing[c.ID],
		HasLaunch:   launching,
		State:       state,
		Kind:        c.Kind,
		Host:        c.Host,
		HasView:     hasView,
		ViewLive:    view.live,
		RuntimeLive: c.RuntimeLive,
		HasLivePTY:  workers.showing[c.ID],
	})
	localTerminal := c.Host == "" && c.Kind != protocol.SessionKindChat
	switch {
	case live:
		return garden.ClaimHeld
	case workers.starting && localTerminal && state != protocol.SessionStateRecoverable:
		return garden.ClaimUnknown
	default:
		return garden.ClaimLapsed
	}
}

func (d *Daemon) readParties() (parties, error) {
	claims, err := d.store.SessionClaims()
	if err != nil {
		return parties{}, err
	}
	workers := workerLiveness{
		showing:   d.terminals().showingAny(d.localLiveTerminals(context.Background())),
		views:     d.monitors().liveViews(),
		closing:   d.sessionLifecycles.tearingDownSet(),
		launching: d.sessionLifecycles.launchingSet(),
		starting:  !d.terminalsFound.Load(),
	}
	out := parties{sessions: make(map[protocol.SessionID]sessionParty, len(claims)), store: d.store}
	for _, claim := range claims {
		party := sessionParty{claim: sessionClaim(claim, workers), open: claim.Open, name: shortSessionID(claim.ID)}
		if claim.Open {
			party.name = displayName(claim.ID, claim.Label, claim.Title)
		}
		out.sessions[claim.ID] = party
	}
	out.members = d.readMemberParties(out.sessions)
	out.waits, err = d.store.SeedWaits(d.clock.Now().Add(-endedWaitShownFor))
	return out, err
}

func (d *Daemon) readMemberParties(sessions map[protocol.SessionID]sessionParty) map[string]memberParty {
	identities, err := d.store.CrewIdentities()
	if err != nil {
		d.logf("parties: reading crew names: %v", err)
	}
	members := make(map[string]memberParty, len(identities))
	for key, identity := range identities {
		members[key] = memberParty{name: identity.Name}
	}
	roster, _, err := d.readCrewMembersNamed(identities)
	if err != nil {
		if !docstore.IsUndeclaredCollection(err) {
			d.logf("parties: reading crew bindings: %v", err)
		}
		return members
	}
	for _, member := range roster {
		party, named := members[member.ID]
		if !named {
			party.name = crew.NameFromKey(member.ID)
		}
		if member.BindingSession != "" && sessions[member.BindingSession].claim == garden.ClaimHeld {
			party.session = member.BindingSession
		}
		members[member.ID] = party
	}
	return members
}

func (d *Daemon) partiesNow() parties {
	snapshot, err := d.readParties()
	if err != nil {
		d.logf("parties: reading claim liveness: %v", err)
	}
	return snapshot
}

func (p parties) holds(party who.Party) bool {
	if id, ok := party.Session(); ok {
		return p.sessions[id].claim == garden.ClaimHeld
	}
	_, member := party.Member()
	return member
}

func (p parties) claim(seed garden.Seed) garden.Claim {
	if seed.Tender.IsZero() {
		return garden.ClaimLapsed
	}
	if p.holds(seed.Tender) || p.waiting(seed) {
		return garden.ClaimHeld
	}
	id, _ := seed.Tender.Session()
	return p.sessions[id].claim
}

func (p parties) claimHolds(seed garden.Seed) bool {
	return p.claim(seed) != garden.ClaimLapsed
}

func (p parties) anyOpenWait() bool {
	for _, row := range p.waits {
		if row.Open() {
			return true
		}
	}
	return false
}

func (p parties) withWaitOf(s *store.Store, seedID string) error {
	if _, loaded := p.waits[seedID]; loaded {
		return nil
	}
	row, err := s.SeedWait(seedID)
	if err != nil || row == nil {
		return err
	}
	p.waits[seedID] = *row
	return nil
}

func (p parties) waiting(seed garden.Seed) bool {
	row, found := p.waits[seed.ID]
	return found && waitOf(seed, &row) != nil
}

func (p parties) view(party who.Party) protocol.PartyView {
	view := protocol.PartyView{Ref: protocol.PartyRef(party.String())}
	if key, ok := party.Member(); ok {
		member, known := p.members[key.String()]
		if !known {
			member.name = crew.NameFromKey(key.String())
		}
		view.Name = member.name
		if member.session != "" {
			view.SessionID = protocol.Ptr(member.session)
		}
		return view
	}
	id, _ := party.Session()
	session, known := p.sessions[id]
	if !known || !session.open {
		view.Name = shortSessionID(id)
		return view
	}
	view.Name = session.name
	if session.claim == garden.ClaimHeld {
		view.SessionID = protocol.Ptr(id)
	}
	return view
}

func (p parties) actor(a who.Actor) protocol.ActorView {
	if party, ok := a.Party(); ok {
		view := p.view(party)
		return protocol.ActorView{Ref: protocol.ActorRef(view.Ref), Name: view.Name}
	}
	if id, ok := a.Client(); ok {
		return protocol.ActorView{Ref: protocol.ActorRef(a.String()), Name: clientName(p.store, id)}
	}
	return protocol.ActorView{Ref: protocol.ActorRef(a.String()), Name: actorName(a)}
}

func clientName(clients *store.Store, id string) string {
	if name, found, err := clients.ClientName(id); err == nil && found && name != "" {
		return name
	}
	return who.Client(id).String()
}

func (r *terminalRegistry) showingAny(live map[harness.TerminalID]struct{}) map[protocol.SessionID]bool {
	r.mu.RLock()
	defer r.mu.RUnlock()
	showing := make(map[protocol.SessionID]bool)
	for id, entry := range r.byID {
		if _, ok := live[id]; ok {
			showing[entry.shows] = true
		}
	}
	for id, expected := range r.expected {
		if _, ok := live[id]; ok {
			showing[expected.session] = true
		}
	}
	return showing
}

func (r *monitorIndex) liveViews() map[protocol.SessionID]viewLiveness {
	r.snapMu.RLock()
	defer r.snapMu.RUnlock()
	views := make(map[protocol.SessionID]viewLiveness, len(r.committed))
	for id, view := range r.committed {
		views[id] = viewLiveness{live: view.Live.V, state: view.State.V.State}
	}
	return views
}
