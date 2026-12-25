package daemon

import (
	"bytes"
	"cmp"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	seedEvents "github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

type HomeGatewayPhone struct {
	PhoneID   string
	ProfileID string
	PushKey   *cloudlink.PushKey
}

type HomeGatewayStream interface {
	Recv() ([]byte, error)
	Send([]byte) error
	Close() error
}

var phoneAccessOff = setting.PhoneAccessEnabled.Refusal().Error()

var homeGatewayFacts = bus.Filter{
	FactSessionRegistered,
	FactSessionReregistered,
	FactSessionStateChanged,
	FactSessionLaunchChanged,
	FactSessionTitleChanged,
	FactSessionRenamed,
	FactSessionUnregistered,
	FactSessionClosed,
	FactSessionTerminated,
	FactSessionReconciled,
	FactWorktreeSessionsRemoved,
	FactOutpostChanged,
	FactProfileRenamed,
	FactSettingChanged,
	FactAskOpened,
	FactAskAmended,
	FactAskClosed,
	FactAskCommandEnded,
	FactCrewRegistered,
	FactCrewBound,
	FactCrewReleased,
	FactCrewUpdated,
	FactPhonesChanged,
}

var homeGatewayStates = map[protocol.SessionState]homegateway.HomeGatewaySessionState{
	protocol.SessionStateWorking:         homegateway.HomeGatewaySessionStateWorking,
	protocol.SessionStateWaitingInput:    homegateway.HomeGatewaySessionStateWaiting,
	protocol.SessionStatePendingApproval: homegateway.HomeGatewaySessionStateNeedsApproval,
	protocol.SessionStateIdle:            homegateway.HomeGatewaySessionStateIdle,
	protocol.SessionStateScheduled:       homegateway.HomeGatewaySessionStateScheduled,
	protocol.SessionStateLaunching:       homegateway.HomeGatewaySessionStateLaunching,
	protocol.SessionStateRecoverable:     homegateway.HomeGatewaySessionStateRecoverable,
}

const homeGatewayLaunchAPI = 11

const homeGatewayWaitAPI = 12

const homeGatewayAskConditionalAPI = 15

const homeGatewayPushBellAPI = 16

// homeGatewayPushClearAPI is the first phone api whose app handles a silent clear push and reads turn_owed.
const homeGatewayPushClearAPI = 17

func iconPNG(member crew.Member) *string {
	if len(member.IconPNG) == 0 {
		return nil
	}
	return protocol.Ptr(base64.StdEncoding.EncodeToString(member.IconPNG))
}

const homeGatewayPushRulesAPI = 24

const homeGatewayAttnDocAPI = 26

const homeGatewayMentionsAPI = 37

const homeGatewayChatDraftsAPI = 38

func homeGatewayDelegationRole(role protocol.SessionDelegationRole) *homegateway.HomeGatewayDelegationRole {
	out := &homegateway.HomeGatewayDelegationRole{Name: role.Name, Icon: role.Icon}
	if role.Builtin != nil {
		out.Builtin = protocol.Ptr(string(*role.Builtin))
	}
	return out
}

func homeGatewayLaunch(steps []protocol.LaunchStep) *homegateway.HomeGatewayLaunch {
	for _, step := range steps {
		if step.State != protocol.LaunchStepStateDone {
			return &homegateway.HomeGatewayLaunch{Step: step.Label, Error: step.Error}
		}
	}
	return nil
}

func homeGatewayState(state protocol.SessionState) homegateway.HomeGatewaySessionState {
	if mapped, ok := homeGatewayStates[state]; ok {
		return mapped
	}
	return homegateway.HomeGatewaySessionStateUnknown
}

type homeGatewayConns struct {
	mu    sync.Mutex
	conns map[*homeGatewayConn]struct{}
}

type homeGatewayConn struct {
	phone         HomeGatewayPhone
	caller        who.Actor
	stream        HomeGatewayStream
	sendMu        sync.Mutex
	changed       chan struct{}
	gardenChanged chan struct{}
	seedChanges   chan struct{}
	pinged        chan struct{}
	api           int
	sent          *homegateway.HomeGatewaySessions
	sentPushPrefs *homegateway.HomeGatewayPushPrefs

	sentAskIDs []string
	sentAsks   map[string][]byte

	sentSeedIDs []string
	sentSeeds   map[string][]byte

	changedSeedsMu sync.Mutex
	changedSeeds   map[string]struct{}

	draftChanges    chan struct{}
	changedDraftsMu sync.Mutex
	changedDrafts   map[string]struct{}

	artifacts      *phoneWatches
	surfaces       *phoneWatches
	surfaceResults chan homegateway.HomeGatewaySurfaceActionResult
	cards          *phoneCards

	order       terminalOrder
	terminalsMu sync.Mutex
	terminals   map[protocol.TerminalID]*homeGatewayTerminal

	ctx       context.Context
	chats     *chatWatches
	chatQueue *homeGatewayQueue
	files     phoneFiles

	parts []byte
}

func (g *homeGatewayConns) add(conn *homeGatewayConn) {
	g.mu.Lock()
	defer g.mu.Unlock()
	if g.conns == nil {
		g.conns = map[*homeGatewayConn]struct{}{}
	}
	g.conns[conn] = struct{}{}
}

func (g *homeGatewayConns) remove(conn *homeGatewayConn) {
	g.mu.Lock()
	defer g.mu.Unlock()
	delete(g.conns, conn)
}

func (g *homeGatewayConns) hasConns() bool {
	g.mu.Lock()
	defer g.mu.Unlock()
	return len(g.conns) > 0
}

func (d *Daemon) subscribeHomeGatewayFacts() {
	if d.eventBus == nil || d.home.homeGatewayUnsubscribe != nil {
		return
	}
	d.home.homeGatewayUnsubscribe = d.eventBus.Subscribe(bus.All, d.handleHomeGatewayFact)
}

func (d *Daemon) unsubscribeHomeGatewayFacts() {
	if d.home.homeGatewayUnsubscribe != nil {
		d.home.homeGatewayUnsubscribe()
		d.home.homeGatewayUnsubscribe = nil
	}
}

func (d *Daemon) handleHomeGatewayFact(ev bus.Event) {
	if !d.home.homeGateway.hasConns() {
		return
	}
	if homeGatewayFacts.Matches(ev.Name) {
		d.home.homeGateway.nudge()
	} else if askStrandingFacts.Matches(ev.Name) && d.mayStrandShownAsks(ev) {
		d.home.homeGateway.nudge()
	}
	if strings.HasPrefix(ev.Name, "garden.seed.") && ev.Name != seedEvents.NameBodyEdited && ev.Name != seedEvents.NamePlanted {
		d.home.homeGateway.seedChanged(ev.Subject)
	}
	if ev.Name == FactDocumentChanged {
		if seedID, ok := strings.CutPrefix(ev.Subject, docstore.Target(garden.Namespace, garden.CollectionSeedBodies)+"/"); ok && seedID != "" {
			d.home.homeGateway.seedChanged(seedID)
		}
	}
	if attnDataFacts.Matches(ev.Name) || (ev.Name == FactDocumentChanged && (isGardenSeedsFact(ev.Subject) || isGardenBedsFact(ev.Subject))) {
		d.cardModuleChanged(modules.ReservedName)
	}
	if ev.Name == FactArtifactChanged {
		d.home.homeGateway.noteChanged(artifactWatches, ev.Subject)
	}
	if d.homeGatewayGardenChanged(ev) {
		d.home.homeGateway.nudgeGarden()
	}
}

func (d *Daemon) homeGatewayGardenChanged(ev bus.Event) bool {
	if d.store == nil {
		return false
	}
	switch ev.Name {
	case FactSessionRegistered, FactSessionUnregistered, FactSessionRespawned,
		factConversationKeptChanged, FactSeedAuthorizationTyped:
		return true
	case FactDocumentChanged, FactDocumentCollectionRemoved, FactDocumentCollectionRedeclared:
		return isGardenSeedsFact(ev.Subject) || isGardenBedsFact(ev.Subject)
	case FactSettingChanged:
		if ev.Subject == setting.GardenV2Enabled.Key {
			return true
		}
		if ev.Subject == setting.GardenTenderResume.Key {
			return d.anyOpenSeedWait()
		}
		return false
	case FactOutpostChanged, FactWorktreeCreated, FactWorktreeDeleted, FactCrewUpdated:
		return d.anyOpenSeedWait()
	case FactSeedWaitViewChanged:
		return d.seedWaitOpen(ev.Subject)
	case FactInboxRingReturned:
		returned, ok := decodeFact[inboxRingReturned](d, ev)
		return ok && len(returned.AuthorizedSeeds) > 0
	default:
		return false
	}
}

func (g *homeGatewayConns) nudge() {
	g.signal(func(conn *homeGatewayConn) chan struct{} { return conn.changed })
}

func (g *homeGatewayConns) nudgeGarden() {
	g.signal(func(conn *homeGatewayConn) chan struct{} { return conn.gardenChanged })
}

func (g *homeGatewayConns) seedChanged(seedID string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	for conn := range g.conns {
		conn.changedSeedsMu.Lock()
		if conn.changedSeeds == nil {
			conn.changedSeeds = map[string]struct{}{}
		}
		conn.changedSeeds[seedID] = struct{}{}
		conn.changedSeedsMu.Unlock()
		select {
		case conn.seedChanges <- struct{}{}:
		default:
		}
	}
}

func (g *homeGatewayConns) signal(channel func(*homeGatewayConn) chan struct{}) {
	g.mu.Lock()
	defer g.mu.Unlock()
	for conn := range g.conns {
		select {
		case channel(conn) <- struct{}{}:
		default:
		}
	}
}

func (d *Daemon) phoneAccessEnabled() bool {
	return d.on(setting.PhoneAccessEnabled)
}

func (d *Daemon) ServeHomeGateway(phone HomeGatewayPhone, stream HomeGatewayStream) error {
	defer stream.Close()
	release, ok := d.life.Hold("home-gateway")
	if !ok {
		return errDaemonStopping
	}
	defer release()
	stopClosing := context.AfterFunc(d.life.Context(), func() { stream.Close() })
	defer stopClosing()

	conn := &homeGatewayConn{phone: phone, caller: phoneCaller(phone), stream: stream, changed: make(chan struct{}, 1), gardenChanged: make(chan struct{}, 1), seedChanges: make(chan struct{}, 1), pinged: make(chan struct{}, 1), terminals: map[protocol.TerminalID]*homeGatewayTerminal{},
		draftChanges: make(chan struct{}, 1), changedDrafts: map[string]struct{}{},
		artifacts: newPhoneWatches(), surfaces: newPhoneWatches(), surfaceResults: make(chan homegateway.HomeGatewaySurfaceActionResult), cards: newPhoneCards(), chatQueue: newHomeGatewayQueue()}
	ctx, cancel := context.WithCancel(d.life.Context())
	defer cancel()
	conn.ctx = ctx
	conn.chats = d.homeGatewayChatWatches(conn)
	d.home.homeGateway.add(conn)
	defer d.home.homeGateway.remove(conn)
	if err := d.homeGatewayWelcome(conn); err != nil {
		return err
	}

	if !d.life.Go("homeGatewaySendQueued", func() { d.homeGatewaySendQueued(ctx, conn) }) {
		return errDaemonStopping
	}
	ended := make(chan error, 1)
	received := make(chan struct{})
	if !d.life.Go("homeGatewayReceive", func() { defer close(received); ended <- d.homeGatewayReceive(conn) }) {
		return errDaemonStopping
	}
	defer func() {
		stream.Close()
		<-received
		conn.chats.leave()
		d.homeGatewayDetachAll(conn)
	}()
	for {
		select {
		case <-conn.changed:
			if !d.phoneAccessEnabled() {
				return d.homeGatewayRefuse(conn, phoneAccessOff)
			}
			d.homeGatewayResumeAwaiting(conn)
			if err := d.homeGatewaySendState(conn); err != nil {
				return err
			}
		case <-conn.gardenChanged:
			if !d.phoneAccessEnabled() {
				return d.homeGatewayRefuse(conn, phoneAccessOff)
			}
			if err := d.homeGatewaySendGarden(conn); err != nil {
				return err
			}
		case <-conn.seedChanges:
			if !d.phoneAccessEnabled() {
				return d.homeGatewayRefuse(conn, phoneAccessOff)
			}
			if err := d.homeGatewaySendSeedChanges(conn); err != nil {
				return err
			}
		case <-conn.draftChanges:
			if err := d.homeGatewaySendDraftChanges(conn); err != nil {
				return err
			}
		case <-conn.artifacts.pending:
			if err := d.homeGatewaySendArtifactChanges(conn); err != nil {
				return err
			}
		case <-conn.surfaces.pending:
			if err := d.homeGatewaySendSurfaceChanges(conn); err != nil {
				return err
			}
		case result := <-conn.surfaceResults:
			if err := d.homeGatewaySendSurfaceChangesThenResult(conn, result); err != nil {
				return err
			}
		case <-conn.cards.pending:
			if err := d.homeGatewaySendCardChanges(conn); err != nil {
				return err
			}
		case result := <-conn.cards.results:
			if err := d.homeGatewaySendCardChangesThenResult(conn, result); err != nil {
				return err
			}
		case <-conn.pinged:
			if err := homeGatewaySend(conn, homegateway.HomeGatewayPong{Event: "pong"}); err != nil {
				return err
			}
		case <-conn.chatQueue.behind:
			return errPhoneBehind
		case err := <-ended:
			return err
		}
	}
}

func (d *Daemon) homeGatewayWelcome(conn *homeGatewayConn) error {
	frame, err := conn.stream.Recv()
	if err != nil {
		return err
	}
	var hello homegateway.HomeGatewayHello
	if err := json.Unmarshal(frame, &hello); err != nil || hello.Cmd != "hello" {
		return d.homeGatewayRefuse(conn, "the first message must be hello")
	}
	if !d.phoneAccessEnabled() {
		return d.homeGatewayRefuse(conn, phoneAccessOff)
	}
	select {
	case <-d.ptyRecovered:
	case <-d.life.Done():
		return errDaemonStopping
	}
	if hello.API < homegateway.OldestAPIVersion {
		return d.homeGatewayRefuse(conn, fmt.Sprintf("this phone speaks api %d and this home serves api %d to %d; update the attn phone app", hello.API, homegateway.OldestAPIVersion, homegateway.APIVersion))
	}
	profile, err := d.store.GetProfile(conn.phone.ProfileID)
	if err != nil || profile.Deleted() {
		return d.homeGatewayRefuse(conn, fmt.Sprintf("profile %s is gone from this home; pair the phone again", conn.phone.ProfileID))
	}
	conn.api = min(hello.API, homegateway.APIVersion)
	if err := d.store.SetPhonePairingAPI(conn.phone.PhoneID, conn.phone.ProfileID, conn.api); err != nil {
		d.logf("Home Gateway: recording phone %s's api: %v", conn.phone.PhoneID, err)
	}
	welcome := homegateway.HomeGatewayWelcome{
		Event:    "welcome",
		API:      conn.api,
		HomeName: homeDisplayName(),
		Profile:  homegateway.HomeGatewayProfile{ID: profile.ID, Name: profile.Name},
	}
	if key := conn.phone.PushKey; key != nil {
		welcome.PushKey = &homegateway.HomeGatewayPushKey{ID: base64.RawURLEncoding.EncodeToString(key.ID), Key: base64.RawURLEncoding.EncodeToString(key.Key)}
	}
	if conn.api >= homeGatewayPushBellAPI {
		if prefs := d.homeGatewayPushPrefs(conn.phone, conn.api); prefs != nil {
			welcome.PushPrefs = prefs
			copied := *prefs
			conn.sentPushPrefs = &copied
		}
	}
	if err := homeGatewaySend(conn, welcome); err != nil {
		return err
	}
	if err := d.homeGatewaySendState(conn); err != nil {
		return err
	}
	if err := d.homeGatewaySendDrafts(conn); err != nil {
		return err
	}
	return d.homeGatewaySendGarden(conn)
}

func (d *Daemon) homeGatewaySendState(conn *homeGatewayConn) error {
	if err := d.homeGatewaySendSessions(conn); err != nil {
		return err
	}
	if err := d.homeGatewaySendAsks(conn); err != nil {
		return err
	}
	return d.homeGatewaySendPushPrefs(conn)
}

func (d *Daemon) homeGatewayPushPrefs(phone HomeGatewayPhone, api int) *homegateway.HomeGatewayPushPrefs {
	pairings, err := d.profileStore(phone.ProfileID).ActivePhonePairings(d.clock.Now())
	if err != nil {
		d.logf("Home Gateway: reading push prefs for phone %s: %v", phone.PhoneID, err)
		return nil
	}
	for _, pairing := range pairings {
		if pairing.PhoneID != phone.PhoneID || pairing.ProfileID != phone.ProfileID {
			continue
		}
		prefs := &homegateway.HomeGatewayPushPrefs{
			DefaultLevel: homegateway.HomeGatewayPushLevel(pairing.PushDefault),
			Paused:       optionalTrue(pairing.PushPaused),
		}
		if pairing.PushPaused && !pairing.PushPausedUntil.IsZero() {
			until := pairing.PushPausedUntil.UTC()
			prefs.PausedUntil = &until
		}
		if api >= homeGatewayPushRulesAPI {
			prefs.Rules = homeGatewayPushRules(d.phonePushRules(phone.ProfileID))
		}
		return prefs
	}
	return nil
}

func (d *Daemon) homeGatewaySendPushPrefs(conn *homeGatewayConn) error {
	if conn.api < homeGatewayPushBellAPI {
		return nil
	}
	prefs := d.homeGatewayPushPrefs(conn.phone, conn.api)
	if prefs == nil {
		return nil
	}
	if conn.sentPushPrefs != nil && wireEqual(*conn.sentPushPrefs, *prefs) {
		return nil
	}
	if err := homeGatewaySend(conn, homegateway.HomeGatewayPushPrefsEvent{Event: "push_prefs", PushPrefs: *prefs}); err != nil {
		return err
	}
	copied := *prefs
	conn.sentPushPrefs = &copied
	return nil
}

func (d *Daemon) homeGatewayReceive(conn *homeGatewayConn) error {
	var unsent error
	for {
		frame, err := conn.stream.Recv()
		if err != nil {
			return cmp.Or(unsent, err)
		}
		frame, whole, err := conn.join(frame)
		if err != nil {
			return d.homeGatewayRefuse(conn, err.Error())
		}
		if !whole {
			continue
		}
		if err := d.homeGatewayServeMessage(conn, frame); err != nil {
			unsent = cmp.Or(unsent, err)
			conn.stream.Close()
		}
	}
}

func (d *Daemon) homeGatewayServeMessage(conn *homeGatewayConn, frame []byte) (unsent error) {
	var message struct {
		Cmd       string `json:"cmd"`
		RequestID string `json:"request_id"`
	}
	_ = json.Unmarshal(frame, &message)
	if message.Cmd == "ping" {
		select {
		case conn.pinged <- struct{}{}:
		default:
		}
		return nil
	}
	if serve, served := homeGatewayCommands[message.Cmd]; served {
		return serve(d, conn, message.Cmd, frame)
	}
	d.logf("Home Gateway: phone %s sent %q, which this home does not serve", conn.phone.PhoneID, message.Cmd)
	if message.RequestID == "" {
		return nil
	}
	return homeGatewaySend(conn, homegateway.HomeGatewayUnserved{Event: "unserved", RequestID: message.RequestID, Cmd: message.Cmd})
}

func (d *Daemon) homeGatewayRefuse(conn *homeGatewayConn, message string) error {
	if err := homeGatewaySend(conn, homegateway.HomeGatewayRefused{Event: "refused", Message: message}); err != nil {
		return err
	}
	return errors.New("the Home Gateway refused phone " + conn.phone.PhoneID + ": " + message)
}

func (d *Daemon) homeGatewaySendSessions(conn *homeGatewayConn) error {
	sessions := d.homeGatewaySessions(conn.phone, conn.api)
	if conn.sent != nil && wireEqual(*conn.sent, sessions) {
		return nil
	}
	if err := homeGatewaySend(conn, sessions); err != nil {
		return err
	}
	conn.sent = &sessions
	return nil
}

func (d *Daemon) homeGatewaySessions(phone HomeGatewayPhone, api int) homegateway.HomeGatewaySessions {
	profileID := phone.ProfileID
	roster := d.homeGatewayRoster(profileID)
	chief := d.chiefOfProfile(profileID)
	sessions := []homegateway.HomeGatewaySession{}
	launches := d.store.SessionLaunches()
	roles := d.sessionDelegationRoles()
	bots := d.botSessions().bots
	ps := d.profileStore(profileID)
	var bellsBySession map[string][]store.PhonePushBell
	if api >= homeGatewayPushBellAPI {
		if bells, err := ps.LivePhonePushBells(d.clock.Now()); err != nil {
			d.logf("Home Gateway: reading push bells for profile %s: %v", profileID, err)
		} else if len(bells) > 0 {
			bellsBySession = make(map[string][]store.PhonePushBell, len(bells))
			for _, bell := range bells {
				bellsBySession[bell.SessionID] = append(bellsBySession[bell.SessionID], bell)
			}
		}
	}
	for _, session := range ps.ListSessions("") {
		if d.heldInPlaceOfPanes(session.ID) || d.monitors().monitor(session.ID).Policy().Routine {
			continue
		}
		d.decorateSessionWithMonitorState(session)
		state := homeGatewayState(session.State)
		out := homegateway.HomeGatewaySession{ID: string(session.ID), Title: d.phoneSessionTitle(session), Agent: string(session.Agent), State: state}
		launch, launching := launches[session.ID]
		if terminal := d.primaryTerminal(session.ID); terminal != "" && !launching {
			out.TerminalID = protocol.Ptr(string(terminal))
		}
		if state == homegateway.HomeGatewaySessionStateWaiting || state == homegateway.HomeGatewaySessionStateNeedsApproval {
			if since := protocol.Timestamp(session.StateSince); !since.IsZero() {
				out.WaitingSince = protocol.Ptr(since.Time().UTC())
			}
		}
		if host := protocol.Deref(session.Host); host != "" {
			_, name, err := d.outpostConn(host)
			out.Host = protocol.Ptr(name)
			out.Offline = err != nil
		}
		if member, bound := roster.bySession[session.ID]; bound {
			out.CrewMember, out.CrewMemberName = protocol.Ptr(member.ID), protocol.Ptr(member.Name)
			out.CrewMemberIcon, out.CrewMemberIconPng = optionalText(member.Icon), iconPNG(member)
		}
		if session.ID == chief {
			out.Chief = protocol.Ptr(true)
		}
		if role := roles[session.ID]; role != nil {
			out.DelegationRole = homeGatewayDelegationRole(*role)
		}
		if api >= homeGatewayLaunchAPI {
			out.Launch = homeGatewayLaunch(launch.Steps)
		}
		d.decorateSessionWithTurn(session)
		if api >= homeGatewayChatAPI {
			out.Kind = protocol.Ptr(homegateway.HomeGatewaySessionKind(session.Kind))
			out.AgentName = optionalText(d.harnessOf(session.Agent).DisplayName)
		}
		if api >= homeGatewayMentionsAPI {
			out.Bot = optionalText(bots[session.ID])
		}
		if api >= homeGatewayPushClearAPI && protocol.Deref(session.TurnOwed) {
			out.TurnOwed = protocol.Ptr(true)
		}
		if bottom := d.adapterOf(session.Agent, session.Kind).Facts().ScrollToBottom; bottom != "" {
			out.ScrollToBottom = protocol.Ptr(bottom)
		}
		if api >= homeGatewayPushBellAPI {
			if bell, ok := store.EffectivePhonePushBell(bellsBySession[string(session.ID)], phone.PhoneID); ok {
				scope := homegateway.HomeGatewayPushBellScopeSession
				if bell.DeviceID != "" {
					scope = homegateway.HomeGatewayPushBellScopePhone
				}
				wireBell := &homegateway.HomeGatewayPushBell{
					Level: homegateway.HomeGatewayPushLevel(bell.Level),
					Scope: scope,
				}
				if !bell.Until.IsZero() {
					until := bell.Until.UTC()
					wireBell.Until = &until
				}
				out.PushBell = wireBell
			}
		}
		sessions = append(sessions, out)
	}
	return homegateway.HomeGatewaySessions{Event: "sessions", Sessions: sessions, CrewBetweenSessions: roster.betweenSessions}
}

func (d *Daemon) homeGatewaySessionsClosed(conn *homeGatewayConn, command homegateway.HomeGatewaySessionsClosed) error {
	result := homegateway.HomeGatewaySessionsClosedResult{Event: "sessions_closed_result", RequestID: command.RequestID, Closed: []string{}}
	ps := d.profileStore(conn.phone.ProfileID)
	for _, id := range command.Ids {
		if entry := ps.SessionLedgerEntry(protocol.SessionID(id)); entry != nil && entry.ClosedAt != nil {
			result.Closed = append(result.Closed, id)
		}
	}
	return homeGatewaySend(conn, result)
}

type homeGatewayRoster struct {
	bySession       map[protocol.SessionID]crew.Member
	betweenSessions []homegateway.HomeGatewayCrewMemberBetweenSessions
}

func (d *Daemon) homeGatewayRoster(profileID string) homeGatewayRoster {
	roster := homeGatewayRoster{bySession: map[protocol.SessionID]crew.Member{}}
	members, _, err := d.readCrewMembers()
	if err != nil {
		if !docstore.IsUndeclaredCollection(err) {
			d.logf("Home Gateway: reading the crew of profile %s: %v", profileID, err)
		}
		return roster
	}
	for _, member := range members {
		if member.ProfileID != profileID {
			continue
		}
		if d.crewBindingLive(member) {
			roster.bySession[member.BindingSession] = member
			continue
		}
		if member.Retired {
			continue
		}
		between := homegateway.HomeGatewayCrewMemberBetweenSessions{CrewMember: member.ID, CrewMemberName: member.Name, CrewMemberIcon: optionalText(member.Icon), CrewMemberIconPng: iconPNG(member)}
		if member.Chief {
			between.Chief = protocol.Ptr(true)
		}
		roster.betweenSessions = append(roster.betweenSessions, between)
	}
	return roster
}

func (d *Daemon) homeGatewayCrewStart(conn *homeGatewayConn, command homegateway.HomeGatewayCrewStart) {
	result := homegateway.HomeGatewayCrewStartResult{Event: "crew_start_result", RequestID: command.RequestID, CrewMember: command.CrewMember}
	if _, err := d.crewStartAsked(&protocol.CrewStartMessage{Member: crew.KeyRefPrefix + command.CrewMember, ProfileID: protocol.Ptr(conn.phone.ProfileID)}, crewStartRequest{RequestedBy: d.phoneName(conn.phone)}); err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	_ = homeGatewaySend(conn, result)
}

func (d *Daemon) phoneName(phone HomeGatewayPhone) string {
	pairings, err := d.profileStore(phone.ProfileID).PhonePairings()
	if err != nil {
		d.logf("phones: reading the name of phone %s: %v", phone.PhoneID, err)
	}
	for _, pairing := range pairings {
		if pairing.PhoneID == phone.PhoneID && pairing.ProfileID == phone.ProfileID {
			return pairing.Name
		}
	}
	return "a phone"
}

func homeGatewaySend(conn *homeGatewayConn, message any) error {
	frame, err := homeGatewayMarshal(message)
	if err != nil {
		return err
	}
	return conn.sendRaw(frame)
}

func (c *homeGatewayConn) sendRaw(message []byte) error {
	c.sendMu.Lock()
	defer c.sendMu.Unlock()
	if len(message) <= cloudlink.MaxMessageBytes || c.api < protocol.HomeGatewayPartsAPI {
		return c.stream.Send(message)
	}
	const sliceBytes = cloudlink.MaxMessageBytes - 2
	for start := 0; start < len(message); start += sliceBytes {
		end := min(start+sliceBytes, len(message))
		last := byte(0)
		if end == len(message) {
			last = 1
		}
		if err := c.stream.Send(append([]byte{protocol.BinaryFrameTypePart, last}, message[start:end]...)); err != nil {
			return err
		}
	}
	return nil
}

func (c *homeGatewayConn) join(frame []byte) (message []byte, whole bool, err error) {
	if len(frame) == 0 || frame[0] != protocol.BinaryFrameTypePart {
		return frame, true, nil
	}
	if len(frame) < 2 || frame[1] > 1 {
		return nil, false, errors.New("this phone sent a malformed part of a message")
	}
	if len(c.parts)+len(frame)-2 > protocol.MaxSocketFrameBytes {
		return nil, false, fmt.Errorf("this phone sent a message larger than %d MiB", protocol.MaxSocketFrameBytes>>20)
	}
	c.parts = append(c.parts, frame[2:]...)
	if frame[1] == 0 {
		return nil, false, nil
	}
	message, c.parts = c.parts, nil
	return message, true, nil
}

func homeGatewayMarshal(message any) ([]byte, error) {
	var frame bytes.Buffer
	encoder := json.NewEncoder(&frame)
	encoder.SetEscapeHTML(false)
	if err := encoder.Encode(message); err != nil {
		return nil, err
	}
	return bytes.TrimSuffix(frame.Bytes(), []byte("\n")), nil
}
