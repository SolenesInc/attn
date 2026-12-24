package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/bus"
	seedEvents "github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const StopHoldTimer stepclock.Name = "inbox-stop-hold"

func inboxRingText(tools bool) string {
	return prompts.RenderText("session", "inbox-notification", prompts.Values{"agent_tools": strconv.FormatBool(tools)})
}

var errInboxNoUnread = errors.New("agent inbox has no unread items to start a session for")
var errInboxNoPromptReader = errors.New("agent inbox recipient is a shell pane")
var errInboxDoorbellOutstanding = errors.New("agent inbox ring already outstanding")
var errInboxDoorbellInFlight = errors.New("agent inbox ring already being placed")

func sessionReadsInboxDoorbells(session *protocol.Session) bool {
	return session != nil && !strings.EqualFold(strings.TrimSpace(session.Agent), protocol.AgentShellValue)
}

type inboxGate struct {
	mu     sync.Mutex
	locked bool
	queue  []inboxTurn
}

type inboxTurn struct {
	holdAgain func()
	given     chan struct{}
}

func (g *inboxGate) lock(ctx context.Context) {
	g.mu.Lock()
	if !g.locked {
		g.locked = true
		g.mu.Unlock()
		return
	}
	turn := inboxTurn{holdAgain: stepclock.LetGo(ctx), given: make(chan struct{})}
	g.queue = append(g.queue, turn)
	g.mu.Unlock()
	pausepoint.At(pausepoint.InboxDeliveryAwaited)
	<-turn.given
}

func (g *inboxGate) unlock() {
	g.mu.Lock()
	defer g.mu.Unlock()
	if len(g.queue) == 0 {
		g.locked = false
		return
	}
	next := g.queue[0]
	g.queue = g.queue[1:]
	next.holdAgain()
	close(next.given)
}

type gatedInboxState interface {
	comparable
	inboxGate() *inboxGate
}

type mailboxWake struct {
	gate    inboxGate
	timer   stepclock.Timer
	stopped bool
	refusal string
}

type doorbell struct {
	gate       inboxGate
	timer      stepclock.Timer
	stopHold   stepclock.Timer
	stopped    bool
	pending    *inboxRing
	opening    *inboxOpening
	heldResume string
}

type inboxOpening struct {
	address      who.Address
	memberID     string
	tenderResume *tenderResumeDelivery
}

func (w *mailboxWake) inboxGate() *inboxGate { return &w.gate }
func (b *doorbell) inboxGate() *inboxGate    { return &b.gate }

type inboxRing struct {
	Message            protocol.SessionPlaceMessage `json:"message"`
	FinishingStart     bool                         `json:"finishing_start"`
	Opened             string                       `json:"opened,omitempty"`
	BellWaitsForPrompt bool                         `json:"bell_waits_for_prompt"`
	Resumes            bool                         `json:"resumes,omitempty"`
	HeldUntil          time.Time                    `json:"held_until"`
	At                 time.Time                    `json:"at"`
	LapsedTurns        []string                     `json:"lapsed_turns,omitempty"`
}

func (r *inboxRing) opened() (who.Address, error) {
	if !r.FinishingStart {
		return who.Address{}, nil
	}
	if r.Opened != "" {
		return who.ParseAddress(r.Opened)
	}
	return who.ParseAddress(r.Message.Ring.Address)
}

func (d *Daemon) pendingInboxTargetMatches(pending *inboxRing, session protocol.SessionID) bool {
	if pending.Message.SessionID != session {
		return false
	}
	expected := protocol.Deref(pending.Message.ExpectedDriverRun)
	return expected == "" || (d.store.GetAgentDriverRun(session).RunID == expected && (protocol.Deref(pending.Message.ExpectedConversation) == "" || d.store.GetSessionConversation(session).NativeID == protocol.Deref(pending.Message.ExpectedConversation)))
}

func lockInboxState[K comparable, S gatedInboxState](ctx context.Context, mu *sync.Mutex, states *map[K]S, key K, fresh func() S) S {
	for {
		mu.Lock()
		if *states == nil {
			*states = make(map[K]S)
		}
		state, found := (*states)[key]
		if !found {
			state = fresh()
			(*states)[key] = state
		}
		mu.Unlock()
		state.inboxGate().lock(ctx)
		mu.Lock()
		current := (*states)[key] == state
		mu.Unlock()
		if current {
			return state
		}
		state.inboxGate().unlock()
	}
}

func forgetInboxState[K comparable, S gatedInboxState](mu *sync.Mutex, states *map[K]S, key K, state S) {
	mu.Lock()
	defer mu.Unlock()
	if (*states)[key] == state {
		delete(*states, key)
	}
}

func (d *Daemon) lockMailboxWake(ctx context.Context, a who.Address) *mailboxWake {
	return lockInboxState(ctx, &d.home.inboxMu, &d.home.mailboxWakes, a, func() *mailboxWake { return &mailboxWake{} })
}

func (d *Daemon) lockDoorbell(ctx context.Context, session protocol.SessionID) *doorbell {
	return lockInboxState(ctx, &d.home.inboxMu, &d.home.doorbells, session, func() *doorbell { return &doorbell{} })
}

func (d *Daemon) forgetIdleDoorbell(session protocol.SessionID, bell *doorbell) {
	if bell.timer == nil && bell.stopHold == nil && bell.pending == nil && bell.opening == nil && bell.heldResume == "" {
		forgetInboxState(&d.home.inboxMu, &d.home.doorbells, session, bell)
	}
}

func (d *Daemon) releaseDoorbell(session protocol.SessionID, bell *doorbell) {
	d.forgetIdleDoorbell(session, bell)
	bell.gate.unlock()
}

func (d *Daemon) clearPendingDoorbell(session protocol.SessionID, bell *doorbell) error {
	if bell.pending != nil && protocol.Deref(bell.pending.Message.ExpectedDriverRun) != "" {
		if err := d.store.ClearPendingDoorbellInput(session); err != nil {
			return err
		}
	}
	bell.pending = nil
	return nil
}

func (d *Daemon) savePendingDoorbell(session protocol.SessionID, pending *inboxRing) error {
	raw, err := json.Marshal(pending)
	if err != nil {
		return err
	}
	return d.store.SavePendingDoorbellInput(session, string(raw))
}

func (d *Daemon) kickInbox(a who.Address) {
	d.spawnInboxDelivery(func(ctx context.Context) {
		if _, err := d.deliverInbox(ctx, a); err != nil {
			d.logf("inbox: %s: %v", a, err)
		}
	})
}

func (d *Daemon) spawnInboxDelivery(deliver func(ctx context.Context)) {
	ctx, release := d.clock.HoldUnder(context.Background())
	if !d.home.Spawn(d, "inbox", func(homeCtx context.Context) {
		defer release()
		select {
		case <-d.recoverySettledSignal():
		case <-homeCtx.Done():
			return
		}
		if homeCtx.Err() != nil {
			return
		}
		deliver(ctx)
	}) {
		release()
	}
}
func (d *Daemon) inboxRecipient(a who.Address) (*protocol.Session, string, error) {
	id, _ := a.Session()
	key, _ := a.Member()
	memberID := key.String()
	if seedID, seed := a.TenderOf(); seed {
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			return nil, "", err
		}
		id, _ = seed.Tender.Session()
		if _, member := seed.Tender.Member(); member {
			member, found, err := d.seedTenderMember(seed)
			if err != nil {
				return nil, "", err
			}
			if !found {
				return nil, "", nil
			}
			memberID = member.ID
		}
	}
	if memberID != "" {
		var err error
		id, err = d.crewSessionBoundTo(memberID)
		if err != nil {
			return nil, "", err
		}
	}
	return d.store.Get(id), memberID, nil
}

func (d *Daemon) inboxStartRequester(a who.Address) string {
	deliveries, err := d.store.UnreadInboxDeliveries(a)
	if err != nil || len(deliveries) == 0 {
		return ""
	}
	if deliveries[0].Item.Kind == inbox.QuickCapture {
		return "a quick capture"
	}
	if peer := deliveries[0].Peer; peer != nil {
		return d.peerSenderName(peer.Sender)
	}
	return ""
}
func (d *Daemon) inboxHolder(a who.Address) *protocol.Session {
	holder, _, _ := d.inboxRecipient(a)
	return holder
}
func (d *Daemon) deliverInbox(ctx context.Context, a who.Address) (inbox.Receipt, error) {
	if refusal := d.home.Refusal("not running as home"); refusal != "" {
		return inbox.Receipt{Detail: refusal}, nil
	}
	if d.isRecovering() {
		d.kickInbox(a)
		return inbox.Receipt{Detail: "queued until daemon recovery completes"}, nil
	}
	wake := d.lockMailboxWake(ctx, a)
	defer wake.gate.unlock()
	return d.deliverMailboxLocked(ctx, a, wake)
}

func (d *Daemon) kickDoorbell(session protocol.SessionID) {
	d.spawnInboxDelivery(func(ctx context.Context) {
		if _, err := d.ringSession(ctx, session, true); err != nil {
			d.logf("inbox: session %s: %v", session, err)
		}
	})
}

func (d *Daemon) deliverMailboxLocked(ctx context.Context, a who.Address, wake *mailboxWake) (inbox.Receipt, error) {
	receipt := inbox.Receipt{}
	defer func() {
		if wake.timer == nil {
			forgetInboxState(&d.home.inboxMu, &d.home.mailboxWakes, a, wake)
		}
	}()
	if wake.timer != nil {
		wake.timer.Stop()
		wake.timer = nil
	}
	if wake.stopped || d.life.Ended() || !d.home.Active() {
		return receipt, nil
	}
	holder, memberID, err := d.inboxRecipient(a)
	if err != nil {
		return receipt, err
	}
	if holder != nil {
		return d.ringSession(ctx, holder.ID, memberID == "")
	}
	{
		d.lockGardenRoles()
		err := d.discardIneligibleGardenSeedBellsLocked(a)
		d.unlockGardenRoles()
		if err != nil {
			return receipt, err
		}
	}
	attempt, err := d.store.InboxAttempt(a)
	if err != nil || attempt.Unread == 0 || attempt.Live == 0 {
		return receipt, err
	}
	now := d.clock.Now()
	_, seedMail := a.TenderOf()
	if due := inbox.Due(attempt.Last, now); due.After(now) && (attempt.Typed == 0 || seedMail) {
		d.armMailboxWakeLocked(a, wake, due.Sub(now))
		receipt.Detail = wake.refusal
		if receipt.Detail == "" {
			receipt.Detail = agentMessageQueuedDetail(errInboxDoorbellOutstanding)
		}
		return receipt, nil
	}
	if seedID, seedMail := a.TenderOf(); seedMail {
		d.awaitTenderHarness(ctx, seedID)
		if d.life.Ended() {
			return receipt, nil
		}
		waking, held, err := d.seedMailWake(a, seedID)
		if err != nil || held != "" {
			receipt.Detail = held
			return receipt, err
		}
		if memberID != "" {
			return d.startMemberForMailLocked(a, wake, memberID, now)
		}
		return d.resumeWaitingTenderLocked(a, waking, wake, now)
	}
	if memberID != "" {
		return d.startMemberForMailLocked(a, wake, memberID, now)
	}
	receipt.Detail = "queued (recipient is gone; waits for it to return)"
	return receipt, nil
}

func (d *Daemon) startMemberForMailLocked(a who.Address, wake *mailboxWake, member string, now time.Time) (inbox.Receipt, error) {
	receipt := inbox.Receipt{}
	if d.reviveMembersInterruptedSession(member) {
		d.kickInbox(a)
		return receipt, nil
	}
	cause, err := d.inboxStartCause(a)
	if err != nil {
		return receipt, err
	}
	seedID, seedMail := a.TenderOf()
	session := protocol.SessionID(uuid.NewString())
	bell := d.lockDoorbell(context.Background(), session)
	defer d.releaseDoorbell(session, bell)
	bell.opening = &inboxOpening{address: a, memberID: member}
	d.home.crewStartMu.Lock()
	result, err := d.crewStartSessionLocked(member, "", func() error {
		if seedMail {
			if reopensAt, tripped := d.home.tenderResumes.reopensAt(seedID, d.clock.Now()); tripped {
				return tenderResumeTripwire{reopensAt: reopensAt}
			}
		}
		started, err := d.store.StampInboxWake(a, session, now)
		if err != nil {
			return err
		}
		if !started {
			return errInboxNoUnread
		}
		d.logInboxExhaustion(a)
		if seedMail {
			count := d.home.tenderResumes.charge(seedID, d.clock.Now())
			d.unblockTenderResume(seedID)
			d.logf("tender resume: seed %s started %s for %s (resume %d of %d in %s)", seedID, d.crewMemberName(member), d.seedMailCause(a), count, tenderResumeLimit, tenderResumeWindow)
		}
		return nil
	}, crewStartRequest{RequestedBy: d.inboxStartRequester(a), Cause: cause, SessionID: session})
	d.home.crewStartMu.Unlock()
	if err != nil || result.AlreadyInSession {
		bell.opening = nil
		if forgetErr := d.store.ForgetDoorbell(session); forgetErr != nil {
			return receipt, forgetErr
		}
	}
	if errors.Is(err, errInboxNoUnread) {
		return receipt, nil
	}
	if tripwire := (tenderResumeTripwire{}); errors.As(err, &tripwire) {
		seed, _, readErr := d.readSeed(seedID)
		if readErr != nil {
			return receipt, readErr
		}
		receipt.Detail = d.pauseTenderResume(a, seed, tripwire)
		d.armMailboxWakeLocked(a, wake, tripwire.reopensAt.Sub(d.clock.Now()))
		return receipt, nil
	}
	if retired := (errRetiredMember{}); errors.As(err, &retired) || errors.As(err, new(errMemberHasNoHarness)) {
		receipt.Detail = err.Error()
		return receipt, nil
	}
	if err != nil {
		d.logf("inbox: mail start for %s refused: %v", a, err)
		receipt.Detail = d.retryRefusedStartLocked(a, wake, err.Error())
		return receipt, nil
	}
	if result.AlreadyInSession {
		d.kickInbox(a)
		return receipt, nil
	}
	if seedMail {
		if bell.opening.tenderResume, err = d.memberTenderResume(seedID, session); err != nil {
			return receipt, err
		}
	}
	receipt.Detail = d.memberStartQueuedDetail(member, session)
	return receipt, nil
}

func (d *Daemon) ringSession(ctx context.Context, session protocol.SessionID, outstanding bool) (inbox.Receipt, error) {
	bell := d.lockDoorbell(ctx, session)
	defer bell.gate.unlock()
	return d.ringSessionLocked(ctx, session, bell, outstanding)
}

func (d *Daemon) ringSessionLocked(ctx context.Context, session protocol.SessionID, bell *doorbell, outstanding bool) (inbox.Receipt, error) {
	receipt := inbox.Receipt{}
	defer d.forgetIdleDoorbell(session, bell)
	if bell.timer != nil {
		bell.timer.Stop()
		bell.timer = nil
	}
	if bell.stopHold != nil {
		bell.stopHold.Stop()
		bell.stopHold = nil
	}
	if bell.stopped || d.life.Ended() || !d.home.Active() {
		return receipt, nil
	}
	holder := d.store.Get(session)
	if holder == nil {
		bell.opening, bell.heldResume = nil, ""
		return receipt, d.clearPendingDoorbell(session, bell)
	}
	addresses, err := d.inboxAddressesOf(session)
	if err != nil {
		return receipt, err
	}
	d.lockGardenRoles()
	for _, a := range addresses {
		if err = d.discardIneligibleGardenSeedBellsLocked(a); err != nil {
			break
		}
	}
	d.unlockGardenRoles()
	if err != nil {
		return receipt, err
	}
	attempt, err := d.store.SessionInbox(session, addresses)
	if err != nil {
		return receipt, err
	}
	if bell.pending == nil {
		raw, err := d.store.PendingDoorbellInput(session)
		if err != nil {
			return receipt, err
		}
		if raw != "" {
			var pending inboxRing
			if err := json.Unmarshal([]byte(raw), &pending); err != nil {
				return receipt, err
			}
			bell.pending = &pending
		}
	}
	if attempt.Unread == 0 {
		bell.opening = nil
		return receipt, d.clearPendingDoorbell(session, bell)
	}
	switch d.sessionLifecyclePhase(session) {
	case sessionPhaseClosing:
		receipt.Detail = fmt.Sprintf("queued (%s is closing)", sessionDisplayName(holder))
		return receipt, nil
	case sessionPhaseLaunching:
		receipt.Detail = fmt.Sprintf("queued (%s is launching; lands once it starts)", sessionDisplayName(holder))
		if bell.opening != nil && bell.opening.memberID != "" {
			receipt.Detail = d.memberStartQueuedDetail(bell.opening.memberID, session)
		}
		return receipt, nil
	}
	if host := d.unreachableSessionHost(session); host != "" {
		name := d.outpostName(host)
		receipt.Detail = fmt.Sprintf("queued: %s is on %s, which is unreachable; it rings when %s is back", holder.Label, name, name)
		return receipt, nil
	}
	if bell.heldResume != "" {
		receipt.Detail = fmt.Sprintf("queued: %s takes its mail after the note that attn resumed it for", sessionDisplayName(holder))
		return receipt, nil
	}
	opening := bell.opening
	finishingStart := opening != nil
	var bellHeldUntil time.Time
	if !finishingStart {
		if attempt.Live == 0 && attempt.Typed == 0 {
			return receipt, nil
		}
		now := d.clock.Now()
		due := inbox.Due(attempt.Last, now)
		if due.After(now) && attempt.Typed > 0 {
			bellHeldUntil = due
		} else if due.After(now) {
			d.armDoorbellLocked(session, bell, due.Sub(now))
			receipt.Outstanding = outstanding
			receipt.Detail = agentMessageQueuedDetail(errInboxDoorbellOutstanding)
			return receipt, nil
		}
	}
	if !sessionReadsInboxDoorbells(holder) {
		receipt.Detail = agentMessageQueuedDetail(errInboxNoPromptReader)
		return receipt, nil
	}
	if d.hasChannel(d.adapterOf(holder.Agent, holder.Kind)) {
		if reach := d.channelReach(session); !reach.Up {
			receipt.Detail = fmt.Sprintf("queued (%s: %s; lands once it connects)", sessionDisplayName(holder), reach.Reason)
			if finishingStart && opening.memberID != "" {
				receipt.Detail = d.memberStartQueuedDetail(opening.memberID, session)
			}
			return receipt, nil
		}
	}
	if bell.pending != nil && (!d.pendingInboxTargetMatches(bell.pending, session) || finishingStart && !bell.pending.FinishingStart) {
		if err := d.clearPendingDoorbell(session, bell); err != nil {
			return receipt, err
		}
	}
	holderState, holderReason := d.liveStateWithReason(holder)
	working := sessionmonitor.RunsIn(holderState)
	var (
		pending        *inboxRing
		fresh          bool
		ring           *protocol.InboxRingRecord
		ringAddresses  []who.Address
		opened         who.Address
		placement      sessionmonitor.Attempt
		ringHeldUntil  time.Time
		waitsForPrompt bool
	)
	for retried := false; ; retried = true {
		pending = bell.pending
		fresh = pending == nil
		if pending == nil {
			bellWaitsForPrompt := attempt.Typed > 0 && (retried || !sessionmonitor.PromptReady(holderState, holderReason))
			paste, err := d.inboxPaste(addresses, holder.ProfileID, bellHeldUntil.IsZero() && !bellWaitsForPrompt, working, d.sessionCarriesAgentTools(session))
			if err != nil {
				return receipt, err
			}
			if paste.text == "" {
				if len(paste.lapsedTurns) > 0 {
					if err := d.store.DropPeerTurn(paste.lapsedTurns, ""); err != nil {
						return receipt, err
					}
				}
				if !bellHeldUntil.IsZero() {
					d.armDoorbellLocked(session, bell, bellHeldUntil.Sub(d.clock.Now()))
					receipt.Outstanding = outstanding
					receipt.Detail = agentMessageQueuedDetail(errInboxDoorbellOutstanding)
					return receipt, nil
				}
				receipt.Detail = queuedNotTakingInput
				if finishingStart && opening != nil && opening.memberID != "" {
					receipt.Detail = d.memberStartQueuedDetail(opening.memberID, session)
				}
				return receipt, nil
			}
			openedAddress := ""
			if finishingStart {
				paste.notice = nil
				openedAddress = opening.address.String()
				if opening.tenderResume != nil {
					if len(paste.typed) > 0 {
						paste = inboxPaste{text: d.tenderResumeText(opening.tenderResume), promptReady: true, lapsedTurns: paste.lapsedTurns}
					} else {
						paste.text = d.tenderResumeText(opening.tenderResume) + "\n\n" + paste.text
					}
					paste.from = d.fromSeed(opening.tenderResume.seedID)
				}
			}
			if _, isBot := d.botOfSession(session); isBot && paste.voice() == harness.VoiceAttn {
				paste.text = prompts.RenderText("session", "inbox-note", prompts.Values{"text": paste.text})
			}
			input := sessionmonitor.InboxRingInput(uuid.NewString(), paste.text, paste.when(), paste.voice())
			input.BypassInitialGate = !finishingStart || opening.memberID == ""
			input.Turn = sessionmonitor.TurnUse(paste.turn)
			input.From, input.Ask, input.Shown = paste.from, paste.ask, paste.shown
			at := d.clock.Now()
			input.Ring = &protocol.InboxRingRecord{Address: who.ToSession(session).String(), Addresses: inboxAddressStrings(addresses), SessionID: protocol.Ptr(session), ProfileID: holder.ProfileID, Stamp: store.InboxRingStamp(at), Typed: paste.typed, Notified: paste.notified, Captures: paste.captures, AuthorizedSeeds: paste.authorizedSeeds, Turn: paste.turn, Notice: paste.notice, KeepTurn: optionalTrue(d.hasUnansweredAsks(session))}
			run := d.store.GetAgentDriverRun(session)
			if run.Route == "direct" && run.RunID != "" {
				input.ExpectedDriverRun = run.RunID
				input.ExpectedConversation = d.store.GetSessionConversation(session).NativeID
			}
			pending = &inboxRing{Message: input.Message(session), FinishingStart: finishingStart, Opened: openedAddress, BellWaitsForPrompt: bellWaitsForPrompt, Resumes: finishingStart && opening.tenderResume != nil, HeldUntil: bellHeldUntil, At: at, LapsedTurns: paste.lapsedTurns}
			if input.ExpectedDriverRun != "" {
				if err := d.savePendingDoorbell(session, pending); err != nil {
					return receipt, err
				}
			}
			bell.pending = pending
		}
		if protocol.Deref(pending.Message.ExpectedDriverRun) != "" && protocol.Deref(pending.Message.ExpectedConversation) == "" {
			if native := d.store.GetSessionConversation(session).NativeID; native != "" {
				pending.Message.ExpectedConversation = protocol.Ptr(native)
				if err := d.savePendingDoorbell(session, pending); err != nil {
					return receipt, err
				}
			}
		}
		ring = pending.Message.Ring
		ringAddresses, err = d.heldRingAddresses(*ring)
		if err != nil {
			return receipt, err
		}
		opened, err = pending.opened()
		if err != nil {
			return receipt, err
		}
		finishingStart, waitsForPrompt, ringHeldUntil = pending.FinishingStart, pending.BellWaitsForPrompt, pending.HeldUntil
		if pending.Message.Ring != nil {
			pending.Message.Ring.KeepTurn = optionalTrue(d.hasUnansweredAsks(session))
		}
		placement = d.placeDelivery(ctx, session, sessionmonitor.DeliveryFromMessage(pending.Message))
		if !retried && len(pending.LapsedTurns) > 0 && placement.Stage == sessionmonitor.Deferred && sessionmonitor.TargetRunningTurn(placement.Err) {
			if err := d.clearPendingDoorbell(session, bell); err != nil {
				return receipt, err
			}
			working = true
			continue
		}
		break
	}
	var callError *placementCallError
	if len(pending.LapsedTurns) > 0 && !placement.Uncertain && !errors.As(placement.Err, &callError) && !sessionmonitor.TargetRunningTurn(placement.Err) {
		if err := d.store.DropPeerTurn(pending.LapsedTurns, ""); err != nil {
			return receipt, err
		}
	}
	if placement.Stage == sessionmonitor.Placed {
		readAt, err := d.store.RingSession(session, ringAddresses, opened, ring.Typed, placement.Held, ring.Notified, pending.At)
		pausepoint.Done(pausepoint.InboxRingRecorded, err)
		if err != nil {
			return receipt, err
		}
		bell.pending = nil
		if bell.opening != nil {
			bell.opening.tenderResume = nil
		}
		if pending.Resumes && placement.Held {
			bell.heldResume = pending.Message.DeliveryID
		}
		if _, seedMail := opened.TenderOf(); seedMail {
			if err := d.store.EndInboxWake(opened); err != nil {
				return receipt, err
			}
		}
		facts := make([]bus.Event, 0, len(ring.Captures)+len(ring.AuthorizedSeeds))
		payload := map[string]string{"profile_id": holder.ProfileID, "read_at": readAt}
		for _, captureID := range ring.Captures {
			facts = append(facts, busEventJSON(FactQuickCaptureRead, captureID, payload))
		}
		for _, seedID := range ring.AuthorizedSeeds {
			facts = append(facts, busEventJSON(FactSeedAuthorizationTyped, seedID, payload))
		}
		d.publishFacts(facts)
		if !placement.Held && len(ring.Typed) > 0 {
			d.endWaitsOnReadItems(ring.Typed)
		}
		if !waitsForPrompt {
			bell.opening = nil
		}
		if !finishingStart {
			d.logDoorbellExhaustion(session, ringAddresses)
		}
		if ring.Notified {
			d.armDoorbellLocked(session, bell, inbox.AttemptDelay)
		} else if !ringHeldUntil.IsZero() {
			d.armDoorbellLocked(session, bell, ringHeldUntil.Sub(d.clock.Now()))
		}
		if remaining, err := d.store.SessionInbox(session, addresses); err == nil && remaining.Typed > 0 {
			d.kickDoorbell(session)
		}
		receipt.Rang = true
		receipt.Detail = "notified " + sessionDisplayName(holder)
		if placement.TakenAs != nil {
			if err := d.store.DeliverPeerAs(ring.Typed, *placement.TakenAs); err != nil {
				return receipt, err
			}
		}
		return receipt, nil
	}
	stopped := errors.Is(placement.Err, sessionmonitor.ErrSessionStopped)
	if ring.Turn != nil && (placement.Stage == sessionmonitor.Failed || stopped) {
		receipt.Detail = fmt.Sprintf("queued (%v%s", placement.Err, turnLapsedSuffix)
		if stopped {
			receipt.Detail = agentMessageQueuedDetail(placement.Err)
		}
		if err := d.store.DropPeerTurn(ring.Typed, receipt.Detail); err != nil {
			return receipt, err
		}
		if err := d.clearPendingDoorbell(session, bell); err != nil {
			return receipt, err
		}
		d.kickDoorbell(session)
		return receipt, nil
	}
	if placement.Stage == sessionmonitor.Failed || (!errors.As(placement.Err, &callError) && !placement.Uncertain && (fresh || protocol.Deref(pending.Message.ExpectedDriverRun) == "")) {
		if err := d.clearPendingDoorbell(session, bell); err != nil {
			return receipt, err
		}
	}
	receipt.Detail = agentMessageQueuedDetail(placement.Err)
	if ring.Turn != nil && errors.Is(placement.Err, sessionmonitor.ErrBlockedByApproval) {
		receipt.Detail = fmt.Sprintf("queued (target is waiting on an approval; your %s reaches its turn once the question closes, or waits for the turn to end)", *ring.Turn)
	}
	if receipt.Detail == queuedNotTakingInput && finishingStart && opening != nil && opening.memberID != "" {
		receipt.Detail = d.memberStartQueuedDetail(opening.memberID, session)
	}
	delay, retry := sessionmonitor.RetryDelay(placement.Err)
	switch {
	case retry && stopped:
		d.ringAfterStopHoldLocked(session, bell, delay)
	case retry:
		d.armDoorbellLocked(session, bell, delay)
	}
	return receipt, nil
}

type inboxRingReturned struct {
	ProfileID       string   `json:"profile_id"`
	Captures        []string `json:"captures,omitempty"`
	AuthorizedSeeds []string `json:"authorized_seeds,omitempty"`
}

func (d *Daemon) settleInboxRing(ctx context.Context, msg protocol.InboxRingSettleMessage) (settled struct{}, err error) {
	defer func() { pausepoint.Done(pausepoint.InboxRingSettled, err) }()
	addresses, err := d.heldRingAddresses(msg.Ring)
	if err != nil {
		return struct{}{}, fmt.Errorf("inbox ring %s: %w", msg.DeliveryID, err)
	}
	session := d.heldRingSession(msg.Ring, addresses)
	bell := d.lockDoorbell(ctx, session)
	defer d.releaseDoorbell(session, bell)
	resumeSettled := bell.heldResume != "" && bell.heldResume == msg.DeliveryID
	if resumeSettled {
		bell.heldResume = ""
	}
	if msg.Outcome == protocol.InboxRingOutcomePlaced {
		if err := d.store.PlaceHeldRing(addresses, msg.Ring.Typed, msg.Ring.Stamp, msg.TakenAs); err != nil {
			return struct{}{}, fmt.Errorf("inbox ring %s: %w", msg.DeliveryID, err)
		}
		if len(msg.Ring.Typed) > 0 {
			d.endWaitsOnReadItems(msg.Ring.Typed)
		}
		if resumeSettled {
			d.kickDoorbell(session)
		}
		return struct{}{}, nil
	}
	if msg.Ring.Turn != nil {
		if err := d.store.DropPeerTurn(msg.Ring.Typed, ""); err != nil {
			return struct{}{}, fmt.Errorf("inbox ring %s: %w", msg.DeliveryID, err)
		}
	}
	if bell.pending != nil && bell.pending.Message.DeliveryID == msg.DeliveryID {
		if err := d.clearPendingDoorbell(session, bell); err != nil {
			return struct{}{}, err
		}
	}
	if err := d.store.ReturnInboxRing(session, addresses, msg.Ring.Typed, msg.Ring.Notified, msg.Ring.Stamp); err != nil {
		return struct{}{}, fmt.Errorf("return ring to %s: %w", session, err)
	}
	d.publishFact(FactInboxRingReturned, who.Session(session).Address().String(), inboxRingReturned{ProfileID: msg.Ring.ProfileID, Captures: msg.Ring.Captures, AuthorizedSeeds: msg.Ring.AuthorizedSeeds})
	d.kickDoorbell(session)
	return struct{}{}, nil
}

func (d *Daemon) heldRingAddresses(ring protocol.InboxRingRecord) ([]who.Address, error) {
	recorded := ring.Addresses
	if len(recorded) == 0 {
		recorded = []string{ring.Address}
	}
	addresses := make([]who.Address, 0, len(recorded))
	for _, value := range recorded {
		address, err := d.heldRingAddress(value)
		if err != nil {
			return nil, err
		}
		addresses = append(addresses, address)
	}
	return addresses, nil
}

func (d *Daemon) heldRingSession(ring protocol.InboxRingRecord, addresses []who.Address) protocol.SessionID {
	if ring.SessionID != nil {
		return *ring.SessionID
	}
	if holder := d.inboxHolder(addresses[0]); holder != nil {
		return holder.ID
	}
	return ""
}

func inboxAddressStrings(addresses []who.Address) []string {
	values := make([]string, len(addresses))
	for i, a := range addresses {
		values[i] = a.String()
	}
	return values
}

func (d *Daemon) heldRingAddress(recorded string) (who.Address, error) {
	if profileID, heldSinceBeforeChiefMembers := strings.CutPrefix(recorded, "chief:"); heldSinceBeforeChiefMembers {
		return d.migratedChiefMailbox(profileID)
	}
	return who.ParseAddress(recorded)
}

func (d *Daemon) migratedChiefMailbox(profileID string) (who.Address, error) {
	chiefs, err := d.store.ProfileChiefMembers()
	if err != nil {
		return who.Address{}, err
	}
	key, err := who.ParseMemberKey(chiefs[profileID])
	if err != nil {
		return who.Address{}, fmt.Errorf("profile %s has no Chief member: %w", profileID, err)
	}
	return who.Member(key).Address(), nil
}

func (d *Daemon) projectReturnedRing(ev bus.Event) {
	returned, ok := decodeFact[inboxRingReturned](d, ev)
	if !ok {
		return
	}
	if len(returned.AuthorizedSeeds) > 0 {
		d.projectGardenSeeds()
	}
	for _, captureID := range returned.Captures {
		record, err := d.store.QuickCapture(returned.ProfileID, captureID)
		if err != nil {
			d.logf("returned ring projection: quick capture %s: %v", captureID, err)
			continue
		}
		if record.ReadAt != nil {
			continue
		}
		message := protocol.QuickCaptureUnreadMessage{ProfileID: returned.ProfileID, Event: protocol.EventQuickCaptureUnread, CaptureID: captureID}
		d.wsHub.PublishToMatching(func(client *wsClient) bool {
			return client.isTrustedAppClient() && client.selectedProfile() == returned.ProfileID
		}, message)
	}
}

type inboxPaste struct {
	text            string
	typed           []string
	captures        []string
	authorizedSeeds []string
	lapsedTurns     []string
	notified        bool
	promptReady     bool
	userWords       bool
	turn            *protocol.PeerTurn
	notice          *protocol.SupervisorNotice
	from            *protocol.ChatFrom
	ask             string
	shown           string
}

func (p inboxPaste) voice() harness.Voice {
	if p.userWords {
		return harness.VoiceUser
	}
	return harness.VoiceAttn
}

func (p inboxPaste) when() sessionmonitor.Placement {
	if p.notified || p.promptReady {
		return sessionmonitor.WhenPromptReady
	}
	return sessionmonitor.WhenWorkingOrPromptReady
}

func (d *Daemon) inboxPaste(addresses []who.Address, profileID string, bell, working, tools bool) (inboxPaste, error) {
	deliveries, err := d.store.UnreadInboxDeliveries(addresses...)
	if err != nil {
		return inboxPaste{}, err
	}
	var lapsed []string
	for _, delivery := range deliveries {
		peer := delivery.Peer
		switch {
		case peer == nil:
		case peer.Turn != "" && working:
			return d.peerPaste(delivery.Item.ID, *peer, tools), nil
		case peer.Turn != "":
			lapsed = append(lapsed, delivery.Item.ID)
		}
	}
	var paste inboxPaste
	paste.lapsedTurns = lapsed
	var texts []string
	var untyped []store.InboxDelivery
	for _, delivery := range deliveries {
		item := delivery.Item
		answered, answers := strings.CutPrefix(item.Key, askAnsweredKey)
		followsUp := strings.HasPrefix(item.Key, askFollowUpKey)
		if (answers || followsUp) && len(paste.typed) > 0 {
			break
		}
		if answers {
			return inboxPaste{text: item.Text, typed: []string{item.ID}, userWords: true, lapsedTurns: lapsed, ask: answered}, nil
		}
		if followsUp {
			text, err := d.followUpToBot(item.Item)
			return inboxPaste{text: text, typed: []string{item.ID}, userWords: true, lapsedTurns: lapsed, shown: item.Text}, err
		}
		if !inbox.UsersVoice(item.Kind, delivery.Peer) {
			untyped = append(untyped, delivery)
			continue
		}
		switch item.Kind {
		case inbox.QuickCapture:
			record, err := d.store.QuickCapture(profileID, item.Source)
			if err != nil {
				return inboxPaste{}, fmt.Errorf("quick capture %s: %w", item.Source, err)
			}
			texts = append(texts, inbox.QuickCaptureText(item.Text, record.Attachments))
			paste.captures = append(paste.captures, item.Source)
		case inbox.PeerMessage:
			texts = append(texts, delivery.Peer.Body)
		default:
			texts = append(texts, item.Text)
		}
		if item.Kind == inbox.Authorization {
			paste.authorizedSeeds = append(paste.authorizedSeeds, item.Source)
		}
		paste.typed = append(paste.typed, item.ID)
	}
	paste.notified = bell && len(untyped) > 0 && len(paste.typed) == 0
	if paste.notified {
		texts = append(texts, inboxRingText(tools))
		paste.notice = onlySupervisorNotices(deliveries)
		paste.from = d.ringFrom(untyped)
	}
	paste.text = strings.Join(texts, "\n\n")
	paste.userWords = len(paste.typed) > 0
	return paste, nil
}

func (d *Daemon) followUpToBot(item inbox.Item) (string, error) {
	asked, err := d.store.GetAsk(item.Source)
	if err != nil {
		return "", fmt.Errorf("the ask %s that the user followed up on: %w", item.Source, err)
	}
	return ask.FollowUpToBot(asked.Subject, item.Text)
}

func onlySupervisorNotices(deliveries []store.InboxDelivery) *protocol.SupervisorNotice {
	var newest *protocol.SupervisorNotice
	for _, delivery := range deliveries {
		if delivery.Item.Notice == nil {
			return nil
		}
		newest = delivery.Item.Notice
	}
	return newest
}

func (d *Daemon) peerPaste(item string, message inbox.Message, tools bool) inboxPaste {
	paste := inboxPaste{text: message.Body, typed: []string{item}, userWords: inbox.UsersVoice(inbox.PeerMessage, &message), turn: protocol.Ptr(message.Turn)}
	if !paste.userWords {
		paste.text = d.peerRingText(message, tools)
		paste.from = d.fromPeer(message)
	}
	return paste
}
func (d *Daemon) logDoorbellExhaustion(session protocol.SessionID, addresses []who.Address) {
	attempt, err := d.store.SessionInbox(session, addresses)
	if err == nil && attempt.Unread > 0 && attempt.Live == 0 {
		d.logf("inbox: stopped ringing session %s after %d attempts (inbox.MaxAttempts=%d); %d unread wait for a read or a new item", session, inbox.MaxAttempts, inbox.MaxAttempts, attempt.Unread)
	}
}
func (d *Daemon) logInboxExhaustion(a who.Address) {
	attempt, err := d.store.InboxAttempt(a)
	if err == nil && attempt.Unread > 0 && attempt.Live == 0 {
		d.logf("inbox: stopped ringing %s after %d attempts (inbox.MaxAttempts=%d); %d unread wait for a read or a new item", a, inbox.MaxAttempts, inbox.MaxAttempts, attempt.Unread)
	}
}
func (d *Daemon) memberStartQueuedDetail(memberID string, sessionID protocol.SessionID) string {
	return fmt.Sprintf("started %s in session %s; notification queued until it reaches a safe prompt", d.crewMemberName(memberID), shortSessionID(sessionID))
}
func (d *Daemon) retryRefusedStartLocked(a who.Address, wake *mailboxWake, refusal string) string {
	wake.refusal = refusal
	d.armMailboxWakeLocked(a, wake, inbox.AttemptDelay)
	return refusal
}

func (d *Daemon) armMailboxWakeLocked(a who.Address, wake *mailboxWake, delay time.Duration) {
	if wake.timer != nil {
		wake.timer.Stop()
	}
	var timer stepclock.Timer
	timer = d.life.AfterFunc(d.clock, "inbox", delay, func() {
		wake.gate.lock(context.Background())
		defer wake.gate.unlock()
		if wake.timer != timer || wake.stopped {
			return
		}
		wake.timer = nil
		if _, err := d.deliverMailboxLocked(context.Background(), a, wake); err != nil {
			d.logf("inbox: %s: %v", a, err)
		}
	})
	wake.timer = timer
}

func (d *Daemon) armDoorbellLocked(session protocol.SessionID, bell *doorbell, delay time.Duration) {
	if bell.timer != nil {
		bell.timer.Stop()
	}
	var timer stepclock.Timer
	timer = d.life.AfterFunc(d.clock, "inbox", delay, func() {
		bell.gate.lock(context.Background())
		defer bell.gate.unlock()
		if bell.timer != timer || bell.stopped {
			return
		}
		bell.timer = nil
		if _, err := d.ringSessionLocked(context.Background(), session, bell, true); err != nil {
			d.logf("inbox: session %s: %v", session, err)
		}
	})
	bell.timer = timer
}
func (d *Daemon) ringAfterStopHoldLocked(session protocol.SessionID, bell *doorbell, delay time.Duration) {
	var timer stepclock.Timer
	timer = d.clock.AfterFunc(StopHoldTimer, delay, func() {
		d.life.Do("inbox", func() {
			bell.gate.lock(context.Background())
			defer bell.gate.unlock()
			if bell.stopHold != timer || bell.stopped {
				return
			}
			bell.stopHold = nil
			if _, err := d.ringSessionLocked(context.Background(), session, bell, true); err != nil {
				d.logf("inbox: session %s: %v", session, err)
			}
		})
	})
	bell.stopHold = timer
}

func (d *Daemon) recoverInbox() {
	addresses, err := d.store.UnreadInboxAddresses()
	if err != nil {
		d.logf("inbox: recover: %v", err)
		return
	}
	for _, a := range addresses {
		d.kickInbox(a)
	}
}
func (d *Daemon) kickSessionInbox(sessionID protocol.SessionID, state string) {
	if sessionmonitor.PhaseAllows(sessionmonitor.WhenWorkingOrPromptReady, protocol.SessionState(state)) {
		d.kickDoorbell(sessionID)
	}
}
func (d *Daemon) kickSeedInboxes() {
	addresses, err := d.store.UnreadInboxAddresses()
	if err != nil {
		d.logf("inbox: seed holder change: %v", err)
		return
	}
	for _, address := range addresses {
		if _, seed := address.TenderOf(); seed {
			d.kickInbox(address)
		}
	}
}
func (d *Daemon) subscribeInboxFacts() {
	d.home.inboxUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactCrewBound, FactCrewReleased, FactCrewUpdated, FactSessionRegistered, FactSessionLaunchChanged, FactSessionUnregistered, FactSessionClosed, FactSessionPTYExited,
		seedEvents.NameTended, seedEvents.NameParked, seedEvents.NameHarvested, seedEvents.NameWithered, seedEvents.NameReplanted}, func(ev bus.Event) {
		if !d.home.Active() {
			return
		}
		switch ev.Name {
		case seedEvents.NameTended, seedEvents.NameParked, seedEvents.NameHarvested, seedEvents.NameWithered, seedEvents.NameReplanted:
			d.kickInbox(who.ToTenderOf(ev.Subject))
		case FactCrewBound, FactCrewReleased, FactCrewUpdated:
			if address, err := memberAddress(ev.Subject); err != nil {
				d.logf("inbox: crew fact for %q: %v", ev.Subject, err)
			} else {
				d.kickInbox(address)
			}
			d.spawnHeld("inbox-seed-holder-change", func(context.Context) { d.kickSeedInboxes() })
		case FactSessionLaunchChanged:
			id := protocol.SessionID(ev.Subject)
			if d.isSessionLaunching(id) {
				return
			}
			d.spawnHeld("inbox-holder-change", func(context.Context) {
				d.kickSessionInboxAddresses(id)
				d.kickSeedInboxes()
			})
		default:
			d.spawnHeld("inbox-holder-change", func(context.Context) {
				d.kickSessionInboxAddresses(protocol.SessionID(ev.Subject))
				d.kickSeedInboxes()
			})
		}
	})
}

func (d *Daemon) pauseInbox() {
	d.home.inboxMu.Lock()
	wakes := make([]*mailboxWake, 0, len(d.home.mailboxWakes))
	for _, wake := range d.home.mailboxWakes {
		wakes = append(wakes, wake)
	}
	bells := make([]*doorbell, 0, len(d.home.doorbells))
	for _, bell := range d.home.doorbells {
		bells = append(bells, bell)
	}
	d.home.inboxMu.Unlock()
	for _, wake := range wakes {
		wake.gate.lock(context.Background())
		if wake.timer != nil {
			wake.timer.Stop()
			wake.timer = nil
		}
		wake.gate.unlock()
	}
	for _, bell := range bells {
		bell.gate.lock(context.Background())
		if bell.timer != nil {
			bell.timer.Stop()
			bell.timer = nil
		}
		if bell.stopHold != nil {
			bell.stopHold.Stop()
			bell.stopHold = nil
		}
		bell.gate.unlock()
	}
}
func (d *Daemon) stopInbox() {
	d.home.inboxMu.Lock()
	wakes := make([]*mailboxWake, 0, len(d.home.mailboxWakes))
	for _, wake := range d.home.mailboxWakes {
		wakes = append(wakes, wake)
	}
	bells := make([]*doorbell, 0, len(d.home.doorbells))
	for _, bell := range d.home.doorbells {
		bells = append(bells, bell)
	}
	d.home.inboxMu.Unlock()
	for _, wake := range wakes {
		wake.gate.lock(context.Background())
		wake.stopped = true
		if wake.timer != nil {
			wake.timer.Stop()
			wake.timer = nil
		}
		wake.gate.unlock()
	}
	for _, bell := range bells {
		bell.gate.lock(context.Background())
		bell.stopped = true
		if bell.timer != nil {
			bell.timer.Stop()
			bell.timer = nil
		}
		if bell.stopHold != nil {
			bell.stopHold.Stop()
			bell.stopHold = nil
		}
		bell.gate.unlock()
	}
}
