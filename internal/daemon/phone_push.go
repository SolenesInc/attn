package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/approvaljudge"
	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const (
	phonePushConsumer = "phone_push"

	PhonePushLinkWaitTimer stepclock.Name = "phone-push-link-wait"
	PhonePushReleaseTimer  stepclock.Name = "phone-push-release"
)

// phonePushFreshFor drops a push for a wait or ask that began longer ago, so a daemon restart or a consumer that
// fell behind never floods the phone with old news. A push leaves 20 ms after the agent's reply, and StateSince
// survives a restart: a wait 128 s old sent nothing after one, while a wait 3 s old was pushed again 73 ms after
// it, under the same collapse id, so the phone replaces the first notification (s-h6j4pq).
const phonePushFreshFor = 2 * time.Minute

// phonePushWaitingTextRunes is the soft display excerpt for waiting text, and the longest whole ask a push carries
// for the user to dismiss; the hard wire budget is
// cloudlink.MaxPushPlaintextBytes, enforced by fitPhonePushNote.
// phonePushFallbackNameBytes caps title, home_name, and profile_name in the hard fallback floor (3 * 64 = 192 B
// of JSON string content, leaving >2.5 KB for core IDs and envelope fields).
// phonePushInlineMaxChoices matches Android's 3-button notification action row.
// phonePushInlineChoiceMaxRunes bounds inline choice labels to short phrases that stay readable on action buttons.
const (
	phonePushWaitingTextRunes     = 300
	phonePushFallbackNameBytes    = 64
	phonePushInlineMaxChoices     = 3
	phonePushInlineChoiceMaxRunes = 40
)

const phonePushPartialCommand = "Longer than shown: open attn to read all of it."

// sentPhonePushRetention bounds how long orphaned sent_phone_pushes rows stay on disk when no clear fact runs.
// Active rows are deleted on clear, pairing revoke, and profile delete; 30 days covers extended absences and matches
// APNs/FCM's 28-30 day push TTL window.
const sentPhonePushRetention = 30 * 24 * time.Hour

const (
	phonePushTypeNote  = "note"
	phonePushTypeClear = "clear"

	phonePushWaiting       = "waiting"
	phonePushRunFailed     = "run_failed"
	phonePushNeedsApproval = "needs_approval"
	phonePushAsk           = "ask"
)

type phonePushClear struct {
	V         int      `json:"v"`
	Type      string   `json:"type"`
	HomeID    string   `json:"home_id"`
	ProfileID string   `json:"profile_id"`
	IDs       []string `json:"ids"`
	Time      int64    `json:"time"`
}

type phonePushAskChoice struct {
	Label       string `json:"label"`
	Description string `json:"description,omitempty"`
}

type phonePushAskMeta struct {
	QuestionKey   string               `json:"question_key,omitempty"`
	QuestionKind  string               `json:"question_kind,omitempty"`
	Prompt        string               `json:"prompt,omitempty"`
	Choices       []phonePushAskChoice `json:"choices,omitempty"`
	Recommended   string               `json:"recommended,omitempty"`
	QuestionCount int                  `json:"question_count"`
	InlineReply   bool                 `json:"inline_reply,omitempty"`
}

type phonePushApproval struct {
	Call     string   `json:"call"`
	Patterns []string `json:"patterns,omitempty"`
	Partial  bool     `json:"partial,omitempty"`
}

type phonePushNote struct {
	V           int                `json:"v"`
	Type        string             `json:"type"`
	ID          string             `json:"id"`
	Time        int64              `json:"time"`
	HomeID      string             `json:"home_id"`
	HomeName    string             `json:"home_name"`
	ProfileID   string             `json:"profile_id"`
	ProfileName string             `json:"profile_name"`
	SessionID   string             `json:"session_id"`
	Title       string             `json:"title"`
	Kind        string             `json:"kind"`
	Text        string             `json:"text"`
	AskID       string             `json:"ask_id,omitempty"`
	Ask         *phonePushAskMeta  `json:"ask,omitempty"`
	Approval    *phonePushApproval `json:"approval,omitempty"`
	ChatReply   bool               `json:"chat_reply,omitempty"`
	InlineReply bool               `json:"inline_reply,omitempty"`
	Truncated   bool               `json:"truncated,omitempty"`

	freshUntil       time.Time
	nothingWaits     bool
	episode          string
	agentTurn        string
	turnOpenedAt     time.Time
	stateSince       time.Time
	attention        bool
	userStop         bool
	automationsQueue bool
}

type phonePushes struct {
	d               *Daemon
	link            *cloudlink.Link
	facts           chan phonePushFact
	holdChanged     chan struct{}
	held            []store.HeldPhonePush
	restoredAt      time.Time
	pushedEpisode   map[protocol.SessionID]string
	pushedAgentTurn map[protocol.SessionID]string
}

type phonePushFact struct {
	ctx     context.Context
	ev      bus.Event
	handled chan error
}

type phonePushWake struct {
	at        time.Time
	connect   <-chan struct{}
	recovered <-chan struct{}
}

func newPhonePushes(d *Daemon, link *cloudlink.Link) *phonePushes {
	return &phonePushes{
		d:               d,
		link:            link,
		facts:           make(chan phonePushFact),
		holdChanged:     make(chan struct{}, 1),
		pushedEpisode:   map[protocol.SessionID]string{},
		pushedAgentTurn: map[protocol.SessionID]string{},
	}
}

var phonePushFacts = bus.Filter{
	FactSessionStateChanged,
	FactAskOpened,
	FactAskAmended,
	FactAskClosed,
	FactSessionClosed,
	FactSessionUnregistered,
	FactSessionTerminated,
	FactWorktreeSessionsRemoved,
}

func (d *Daemon) registerPhonePush(pushes *phonePushes) {
	if d.eventBus == nil {
		return
	}
	if err := d.eventBus.Register(phonePushConsumer, phonePushFacts, pushes.handle); err != nil {
		d.logf("phone push: %v", err)
	}
}

func (d *Daemon) phoneHoldChanged() {
	d.home.phones.mu.Lock()
	pushes := d.home.phones.pushes
	d.home.phones.mu.Unlock()
	if pushes == nil {
		return
	}
	select {
	case pushes.holdChanged <- struct{}{}:
	default:
	}
}

func (d *Daemon) forgetHeldPhonePushes() {
	if err := d.store.ForgetHeldPhonePushes(); err != nil {
		d.logf("phone push: forgetting held pushes: %v", err)
	}
}

func (d *Daemon) unregisterPhonePush() {
	if d.eventBus == nil {
		return
	}
	if err := d.eventBus.Unregister(phonePushConsumer); err != nil {
		d.logf("phone push: %v", err)
	}
}

func (p *phonePushes) handle(ctx context.Context, ev bus.Event) error {
	fact := phonePushFact{ctx: ctx, ev: ev, handled: make(chan error, 1)}
	select {
	case p.facts <- fact:
	case <-ctx.Done():
		return ctx.Err()
	}
	return <-fact.handled
}

func (p *phonePushes) run(ctx context.Context) {
	cutoff := p.d.clock.Wall().Add(-sentPhonePushRetention).UnixMilli()
	if err := p.d.store.PruneSentPhonePushesBefore(cutoff); err != nil {
		p.d.logf("phone push: pruning sent pushes: %v", err)
	}
	if held, err := p.d.store.HeldPhonePushes(); err != nil {
		p.d.logf("phone push: reading held pushes: %v", err)
	} else if len(held) > 0 {
		p.held, p.restoredAt = held, p.d.clock.Wall()
	}
	for {
		wake := p.releaseDue(ctx)
		var due <-chan time.Time
		stop := func() bool { return false }
		if !wake.at.IsZero() {
			timer := p.d.clock.NewTimerAt(PhonePushReleaseTimer, wake.at)
			due, stop = timer.C(), timer.Stop
		}
		select {
		case fact := <-p.facts:
			fact.handled <- p.pushWithin(ctx, fact)
		case <-p.holdChanged:
		case <-due:
		case <-wake.connect:
		case <-wake.recovered:
		case <-ctx.Done():
			stop()
			return
		}
		stop()
	}
}

func (p *phonePushes) pushWithin(link context.Context, fact phonePushFact) error {
	ctx, cancel := context.WithCancel(fact.ctx)
	defer cancel()
	defer context.AfterFunc(link, cancel)()
	return p.handleFact(ctx, fact.ev)
}

func (p *phonePushes) handleFact(ctx context.Context, ev bus.Event) error {
	switch ev.Name {
	case FactAskClosed:
		p.forget(FactAskOpened, ev.Subject)
		return p.clearID(ctx, "a:"+ev.Subject, p.d.clock.Wall().UnixMilli())
	case FactSessionClosed, FactSessionUnregistered, FactSessionTerminated:
		sessionID := protocol.SessionID(ev.Subject)
		delete(p.pushedEpisode, sessionID)
		delete(p.pushedAgentTurn, sessionID)
		p.forget(FactSessionStateChanged, ev.Subject)
		return p.clearID(ctx, "s:"+ev.Subject, p.d.clock.Wall().UnixMilli())
	case FactWorktreeSessionsRemoved:
		return p.sweepRemovedSessions(ctx, p.d.clock.Wall().UnixMilli())
	case FactSessionStateChanged:
		sessionID := protocol.SessionID(ev.Subject)
		session, view, hasView := p.d.phonePushSessionForEvent(sessionID, ev)
		if i := p.heldAt(FactSessionStateChanged, ev.Subject); i >= 0 {
			if session == nil || (hasView && !p.d.heldSessionValid(p.held[i], session, view)) {
				p.forget(FactSessionStateChanged, ev.Subject)
			}
		}
		if p.shouldClearSessionPush(sessionID, session, view) {
			if session == nil || !protocol.Deref(session.TurnOwed) {
				delete(p.pushedEpisode, sessionID)
				delete(p.pushedAgentTurn, sessionID)
			}
			return p.clearID(ctx, "s:"+ev.Subject, p.d.clock.Wall().UnixMilli())
		}
		return p.push(ctx, ev)
	case FactAskAmended:
		return p.clearRows(ctx, "a:"+ev.Subject, p.d.clock.Wall().UnixMilli(), func(row store.SentPhonePush) bool { return row.InlineReply })
	case FactAskOpened:
		return p.push(ctx, ev)
	default:
		return nil
	}
}

func (p *phonePushes) shouldClearSessionPush(sessionID protocol.SessionID, session *protocol.Session, view sessionmonitor.View) bool {
	if session == nil || !protocol.Deref(session.TurnOwed) {
		return true
	}
	switch session.State {
	case protocol.SessionStateWorking, protocol.SessionStateLaunching, protocol.SessionStateScheduled:
		return p.pushedApproval(sessionID) || view.UserRun.V
	default:
		return false
	}
}

func (p *phonePushes) pushedApproval(sessionID protocol.SessionID) bool {
	return strings.HasPrefix(p.pushedEpisode[sessionID], string(protocol.SessionStatePendingApproval)+"@")
}

func (p *phonePushes) sweepRemovedSessions(ctx context.Context, clearTimeMs int64) error {
	for i := len(p.held) - 1; i >= 0; i-- {
		h := p.held[i]
		if h.Fact == FactSessionStateChanged && p.d.store.Get(protocol.SessionID(h.Subject)) == nil {
			p.forget(h.Fact, h.Subject)
		}
	}
	rows, err := p.d.store.SentSessionPhonePushes()
	if err != nil {
		p.d.logf("phone push: reading sent session pushes: %v", err)
		return nil
	}
	seen := map[string]bool{}
	for _, row := range rows {
		if seen[row.ID] {
			continue
		}
		seen[row.ID] = true
		sessionID := protocol.SessionID(row.SessionID)
		if p.d.store.Get(sessionID) != nil {
			continue
		}
		delete(p.pushedEpisode, sessionID)
		delete(p.pushedAgentTurn, sessionID)
		if err := p.clearID(ctx, row.ID, clearTimeMs); err != nil {
			return err
		}
	}
	return nil
}

func (p *phonePushes) clearID(ctx context.Context, id string, clearTimeMs int64) error {
	return p.clearRows(ctx, id, clearTimeMs, func(store.SentPhonePush) bool { return true })
}

func (p *phonePushes) clearRows(ctx context.Context, id string, clearTimeMs int64, wanted func(store.SentPhonePush) bool) error {
	d := p.d
	deadline := d.clock.Wall().Add(phonePushFreshFor)
	for {
		rows, err := d.store.SentPhonePushesForID(id)
		if err != nil {
			d.logf("phone push: reading sent ledger for %s: %v", id, err)
			return nil
		}
		rows = slices.DeleteFunc(rows, func(row store.SentPhonePush) bool { return !wanted(row) })
		if len(rows) == 0 {
			return nil
		}
		nextConnect := p.link.NextConnect()
		linkDown := d.sendClear(p.link, id, rows, clearTimeMs)
		if linkDown == nil {
			return nil
		}
		d.logf("phone push: waiting up to %s for the link to clear %s: %v", deadline.Sub(d.clock.Wall()), id, linkDown)
		if err := d.awaitConnect(ctx, nextConnect, deadline); err != nil {
			if errors.Is(err, errPhonePushExpired) {
				d.logf("phone push: dropped clear %s: the link stayed down past the %s freshness limit: %v", id, phonePushFreshFor, linkDown)
				d.deleteSentPhonePushRows(rows)
				return nil
			}
			return err
		}
	}
}

func (p *phonePushes) releaseAt() time.Time {
	if !p.d.on(setting.PhoneHoldAtComputer) {
		return time.Time{}
	}
	at := p.d.presentUntil(nil)
	if !p.restoredAt.IsZero() {
		at = latest(at, p.restoredAt.Add(p.d.presenceIdleLimit()))
	}
	return at
}

func (p *phonePushes) holds(fact, subject string) bool {
	now := p.d.clock.Wall()
	if !now.Before(p.releaseAt()) {
		return false
	}
	return now.Before(p.d.presentUntil(nil)) || p.heldAt(fact, subject) >= 0
}

func (p *phonePushes) releaseDue(ctx context.Context) phonePushWake {
	if len(p.held) == 0 {
		p.restoredAt = time.Time{}
		return phonePushWake{}
	}
	if at := p.releaseAt(); p.d.clock.Wall().Before(at) {
		return phonePushWake{at: at}
	}
	if p.d.isRecovering() {
		return phonePushWake{recovered: p.d.recoverySettledSignal()}
	}
	for len(p.held) > 0 {
		h := p.held[0]
		connect := p.link.NextConnect()
		if note, ok := p.heldNote(ctx, h); !ok {
			p.d.logf("phone push: dropped held %s %s: it no longer needs a push", h.Kind, h.Subject)
		} else if linkDown := p.d.sendNote(p.link, note, map[string]bool{}); linkDown != nil {
			p.d.logf("phone push: held %s %s waits for the link: %v", h.Kind, h.Subject, linkDown)
			return phonePushWake{connect: connect}
		} else {
			p.sent(note)
		}
		p.forget(h.Fact, h.Subject)
	}
	return phonePushWake{}
}

func (p *phonePushes) push(ctx context.Context, ev bus.Event) error {
	d := p.d
	reached := map[string]bool{}
	waited := false
	for {
		nextConnect := p.link.NextConnect()
		note, ok := d.phoneNote(ctx, p, ev)
		if !ok {
			if waited {
				d.logf("phone push: dropped %s %s after waiting for the link: it no longer needs a push", ev.Name, ev.Subject)
			}
			return nil
		}
		if p.holds(ev.Name, ev.Subject) {
			return p.hold(ev, note)
		}
		linkDown := d.sendNote(p.link, note, reached)
		if linkDown == nil {
			p.sent(note)
			p.forget(ev.Name, ev.Subject)
			pausepoint.At(pausepoint.PhonePushSent)
			return nil
		}
		d.logf("phone push: waiting up to %s for the link to send %s %s: %v", note.freshUntil.Sub(d.clock.Wall()), note.Kind, note.SessionID, linkDown)
		if err := d.awaitConnect(ctx, nextConnect, note.freshUntil); err != nil {
			if errors.Is(err, errPhonePushExpired) {
				d.logf("phone push: dropped %s %s: the link stayed down past the %s freshness limit: %v", note.Kind, note.SessionID, phonePushFreshFor, linkDown)
				return nil
			}
			return err
		}
		waited = true
	}
}

func (p *phonePushes) hold(ev bus.Event, note phonePushNote) error {
	held := store.HeldPhonePush{Fact: ev.Name, Subject: ev.Subject, Kind: note.Kind, Episode: note.episode, TurnOpenedAt: note.turnOpenedAt, StateSince: note.stateSince}
	i := p.heldAt(ev.Name, ev.Subject)
	if i >= 0 && p.held[i] == held {
		return nil
	}
	if err := p.d.store.HoldPhonePush(held); err != nil {
		return err
	}
	if i >= 0 {
		p.held[i] = held
	} else {
		p.held = append(p.held, held)
	}
	p.d.logf("phone push: held %s %s while you are at the computer", note.Kind, ev.Subject)
	return nil
}

func (p *phonePushes) heldAt(fact, subject string) int {
	for i, h := range p.held {
		if h.Fact == fact && h.Subject == subject {
			return i
		}
	}
	return -1
}

func (p *phonePushes) forget(fact, subject string) {
	i := p.heldAt(fact, subject)
	if i < 0 {
		return
	}
	if err := p.d.store.ForgetHeldPhonePush(fact, subject); err != nil {
		p.d.logf("phone push: forgetting held %s %s: %v", fact, subject, err)
	}
	p.held = append(p.held[:i], p.held[i+1:]...)
}

func answeredSince(h store.HeldPhonePush, view sessionmonitor.View) bool {
	return view.LastUserRunAt.V.After(h.StateSince)
}

func (p *phonePushes) sent(note phonePushNote) {
	if note.episode != "" {
		p.pushedEpisode[protocol.SessionID(note.SessionID)] = note.episode
	}
	if note.agentTurn != "" {
		p.pushedAgentTurn[protocol.SessionID(note.SessionID)] = note.agentTurn
	}
}

func (p *phonePushes) heldNote(ctx context.Context, h store.HeldPhonePush) (phonePushNote, bool) {
	d := p.d
	if h.Fact == FactAskOpened {
		return d.askNote(h.Subject)
	}
	sessionID := protocol.SessionID(h.Subject)
	session, view, ok := d.phonePushSession(sessionID)
	if !ok || !d.heldSessionValid(h, session, view) {
		return phonePushNote{}, false
	}
	note := d.sessionNote(ctx, session, h.Kind, stateEpisode(h.Episode))
	if note.nothingWaits {
		return phonePushNote{}, false
	}
	askedForUser := protocol.Deref(session.TurnByAgent)
	var agentTurn string
	if askedForUser {
		agentTurn = protocol.Deref(session.TurnOpenedAt)
	}
	unannouncedAgentTurn := askedForUser && (agentTurn == "" || p.pushedAgentTurn[sessionID] != agentTurn)
	note.agentTurn = agentTurn
	note.attention = phonePushIsAttention(h.Kind, unannouncedAgentTurn)
	note.userStop = view.UserStop.V
	note.automationsQueue = protocol.Deref(session.AutomationsQueue)
	return note, true
}

func (d *Daemon) heldSessionValid(h store.HeldPhonePush, session *protocol.Session, view sessionmonitor.View) bool {
	if session == nil || d.turnSnoozed(session) {
		return false
	}
	if h.Kind == phonePushNeedsApproval {
		episode, _ := sessionEpisode(session)
		return session.State == protocol.SessionStatePendingApproval && stateEpisode(h.Episode) == episode
	}
	return stillOwed(h, view)
}

func stillOwed(h store.HeldPhonePush, view sessionmonitor.View) bool {
	turn := view.Turn.V
	if !turn.OpenedAt.Equal(h.TurnOpenedAt) || answeredSince(h, view) {
		return false
	}
	return turn.OpenedAt.After(turn.SettledAt) || turn.SettledBy == sessionmonitor.SettledByAttn
}

var errPhonePushExpired = errors.New("the note outlived its freshness limit")

func (d *Daemon) awaitConnect(ctx context.Context, nextConnect <-chan struct{}, freshUntil time.Time) error {
	expired := d.clock.NewTimerAt(PhonePushLinkWaitTimer, freshUntil)
	defer expired.Stop()
	select {
	case <-nextConnect:
		return nil
	case <-expired.C():
		return errPhonePushExpired
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (d *Daemon) phoneNote(ctx context.Context, pushes *phonePushes, ev bus.Event) (phonePushNote, bool) {
	var note phonePushNote
	var ok bool
	switch ev.Name {
	case FactSessionStateChanged:
		note, ok = d.waitingNote(ctx, pushes, ev)
	case FactAskOpened:
		note, ok = d.askNote(ev.Subject)
	}
	return note, ok && d.clock.Wall().Before(note.freshUntil)
}

func (d *Daemon) sendNote(link *cloudlink.Link, note phonePushNote, reached map[string]bool) (linkDown error) {
	now := d.clock.Wall()
	pairings, err := d.store.ActivePhonePairings(d.clock.Now())
	if err != nil {
		d.logf("phone push: reading pairings: %v", err)
		return nil
	}
	var bells []store.PhonePushBell
	if note.SessionID != "" {
		bells, err = d.store.LiveSessionPhonePushBells(note.ProfileID, note.SessionID, d.clock.Now())
		if err != nil {
			d.logf("phone push: reading push bells for %s: %v", note.SessionID, err)
		}
	}
	ruleAllows := d.phonePushRulesAllow(note)
	var plaintext []byte
	var collapseID string
	var fittedTruncated, fittedInlineReply bool
	for _, stored := range pairings {
		if stored.ProfileID != note.ProfileID || reached[stored.PhoneID] {
			continue
		}
		if reason := phonePushSuppressionReason(stored, bells, ruleAllows, note); reason != "" {
			d.logf("phone push: suppressed %s %s for phone %s reason=%s", note.Kind, note.SessionID, stored.PhoneID, reason)
			reached[stored.PhoneID] = true
			continue
		}
		pairing := cloudlinkPairing(stored)
		if pairing.PushKey == nil {
			d.logf("phone push: %s %s for phone %s: phone %s has no push key yet; it gets one when it next connects", note.Kind, note.SessionID, pairing.PhoneID, pairing.PhoneID)
			reached[pairing.PhoneID] = true
			continue
		}
		if plaintext == nil {
			note.V, note.Type, note.Time = 1, phonePushTypeNote, now.UnixMilli()
			note.HomeID, note.HomeName = link.Status().HomeID, link.HomeName()
			if profile, err := d.store.GetProfile(note.ProfileID); err == nil {
				note.ProfileName = profile.Name
			}
			encoded, truncated, inlineReply, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
			if err != nil {
				d.logf("phone push: encoding the note: %v", err)
				return nil
			}
			plaintext = encoded
			fittedTruncated = truncated
			fittedInlineReply = inlineReply
			collapseID = phonePushCollapseID(note.ProfileID, note.ID)
		}
		if connected, _ := link.PushCapabilities(); !connected {
			return cloudlink.ErrLinkDown
		}
		if err := d.store.RecordSentPhonePush(store.SentPhonePush{
			ID:          note.ID,
			ProfileID:   note.ProfileID,
			SessionID:   note.SessionID,
			PhoneID:     pairing.PhoneID,
			SentAtMs:    note.Time,
			InlineReply: fittedInlineReply,
		}); err != nil {
			d.logf("phone push: recording sent push %s for phone %s: %v", note.ID, pairing.PhoneID, err)
		}
		err := link.Push(pairing, plaintext, collapseID)
		switch {
		case errors.Is(err, cloudlink.ErrLinkDown):
			return err
		case err != nil:
			d.logf("phone push: %s %s for phone %s: %v", note.Kind, note.SessionID, pairing.PhoneID, err)
		default:
			d.logf("phone push: sent %s %s to phone %s bytes=%d truncated=%t inline_reply=%t", note.Kind, note.SessionID, pairing.PhoneID, len(plaintext), fittedTruncated, fittedInlineReply)
		}
		reached[pairing.PhoneID] = true
	}
	return nil
}

type phonePairingKey struct {
	profileID string
	phoneID   string
}

func (d *Daemon) sendClear(link *cloudlink.Link, id string, rows []store.SentPhonePush, clearTimeMs int64) error {
	connected, pushSilent := link.PushCapabilities()
	if !connected {
		return cloudlink.ErrLinkDown
	}
	if !pushSilent {
		d.logf("phone push: skipped silent clear %s: the Cloud Relay does not advertise push_silent", id)
		d.deleteSentPhonePushRows(rows)
		return nil
	}
	pairings, err := phoneHome{d}.Pairings()
	if err != nil {
		d.logf("phone push: reading pairings for clear %s: %v", id, err)
		return nil
	}
	byKey := make(map[phonePairingKey]cloudlink.Pairing, len(pairings))
	for _, pairing := range pairings {
		byKey[phonePairingKey{pairing.ProfileID, pairing.PhoneID}] = pairing
	}
	homeID := link.Status().HomeID
	var currentProfile, collapseID string
	var plaintext []byte
	for i, row := range rows {
		pairing, ok := byKey[phonePairingKey{row.ProfileID, row.PhoneID}]
		if !ok || pairing.PushKey == nil || pairing.API < homeGatewayPushClearAPI {
			d.deleteSentPhonePushRow(row)
			continue
		}
		if plaintext == nil || row.ProfileID != currentProfile {
			encoded, err := json.Marshal(phonePushClear{
				V:         1,
				Type:      phonePushTypeClear,
				HomeID:    homeID,
				ProfileID: row.ProfileID,
				IDs:       []string{id},
				Time:      clearTimeMs,
			})
			if err != nil {
				d.logf("phone push: encoding clear %s: %v", id, err)
				d.deleteSentPhonePushRow(row)
				continue
			}
			currentProfile = row.ProfileID
			plaintext = encoded
			collapseID = phonePushCollapseID(row.ProfileID, "clear:"+id)
		}
		err := link.PushSilent(pairing, plaintext, collapseID)
		switch {
		case errors.Is(err, cloudlink.ErrLinkDown):
			return err
		case errors.Is(err, cloudlink.ErrSilentPushUnsupported):
			d.logf("phone push: skipped silent clear %s: the Cloud Relay does not advertise push_silent", id)
			d.deleteSentPhonePushRows(rows[i:])
			return nil
		case err != nil:
			d.logf("phone push: clear %s for phone %s: %v", id, pairing.PhoneID, err)
		default:
			d.logf("phone push: sent silent clear %s to phone %s", id, pairing.PhoneID)
		}
		d.deleteSentPhonePushRow(row)
	}
	return nil
}

func (d *Daemon) deleteSentPhonePushRow(row store.SentPhonePush) {
	if err := d.store.DeleteSentPhonePush(row.ID, row.ProfileID, row.PhoneID); err != nil {
		d.logf("phone push: deleting sent ledger row %s for phone %s: %v", row.ID, row.PhoneID, err)
	}
}

func (d *Daemon) deleteSentPhonePushRows(rows []store.SentPhonePush) {
	for _, row := range rows {
		d.deleteSentPhonePushRow(row)
	}
}

func (d *Daemon) phonePushSession(id protocol.SessionID) (*protocol.Session, sessionmonitor.View, bool) {
	session := d.store.Get(id)
	if session == nil {
		return nil, sessionmonitor.View{}, false
	}
	view, ok := d.sessionRuntimeView(id)
	if ok {
		applyCommittedViewToSession(session, view)
	}
	d.decorateSessionWithTurn(session)
	session.AutomationsQueue = automationsQueueField(d.inAutomationsQueue(id))
	return session, view, ok
}

func (d *Daemon) phonePushSessionForEvent(id protocol.SessionID, ev bus.Event) (*protocol.Session, sessionmonitor.View, bool) {
	session := d.store.Get(id)
	if session == nil {
		return nil, sessionmonitor.View{}, false
	}
	view, ok := d.sessionEventView(id, ev)
	if ok {
		applyCommittedViewToSession(session, view)
	}
	d.decorateSessionWithTurn(session)
	session.AutomationsQueue = automationsQueueField(d.inAutomationsQueue(id))
	return session, view, ok
}

func (d *Daemon) phonePushTurnSuperseded(evView, liveView sessionmonitor.View) bool {
	evTurn, liveTurn := evView.Turn.V, liveView.Turn.V
	if d.snoozing(liveTurn.SnoozedUntil) {
		return true
	}
	if liveTurn.OpenedAt.After(evTurn.OpenedAt) {
		return true
	}
	if liveView.LastUserRunAt.V.After(evView.State.V.Since) {
		return true
	}
	if liveTurn.SettledAt.After(evTurn.SettledAt) && !liveTurn.OpenedAt.After(liveTurn.SettledAt) && liveTurn.SettledBy != sessionmonitor.SettledByAttn {
		return true
	}
	if evView.State.V.State == protocol.SessionStatePendingApproval && liveView.State.V.State != protocol.SessionStatePendingApproval {
		return true
	}
	return false
}

func (d *Daemon) inAutomationsQueue(id protocol.SessionID) bool {
	if root := dispatchRoot(id, d.gardenDispatchersBySession()); root != id {
		_, inQueue := d.automationProvenanceForSession(root)
		return inQueue
	}
	_, inQueue := d.automationProvenanceForSession(id)
	return inQueue
}

func (d *Daemon) waitingNote(ctx context.Context, pushes *phonePushes, ev bus.Event) (phonePushNote, bool) {
	sessionID := protocol.SessionID(ev.Subject)
	session, view, _ := d.phonePushSessionForEvent(sessionID, ev)
	if session == nil || !protocol.Deref(session.TurnOwed) || d.turnSnoozed(session) {
		delete(pushes.pushedEpisode, sessionID)
		delete(pushes.pushedAgentTurn, sessionID)
		return phonePushNote{}, false
	}
	if _, hasSnap := decodeSessionRuntimeFact(ev); hasSnap {
		if liveView, ok := d.sessionRuntimeView(sessionID); ok && d.phonePushTurnSuperseded(view, liveView) {
			return phonePushNote{}, false
		}
	}
	var kind string
	askedForUser := protocol.Deref(session.TurnByAgent)
	var agentTurn string
	if askedForUser {
		agentTurn = protocol.Deref(session.TurnOpenedAt)
	}
	announced := agentTurn != "" && pushes.pushedAgentTurn[sessionID] == agentTurn
	unannouncedAgentTurn := askedForUser && !announced
	botChat := d.monitors().monitor(sessionID).Policy().Bot
	var said botSaid
	if botChat {
		if d.botChatSeen(sessionID) {
			return phonePushNote{}, false
		}
		if said = d.botLastSaid(ctx, sessionID); session.State == protocol.SessionStateIdle && (said.line.Text == "" || said.asks || d.saidEarlier(ctx, sessionID, said)) {
			return phonePushNote{}, false
		}
	}
	switch {
	case session.State == protocol.SessionStateWaitingInput && d.failedRunIsNewest(ctx, sessionID, said):
		kind = phonePushWaiting
	case session.State == protocol.SessionStateWaitingInput && (botChat || attention.RunFailed(view.State.V.Reason)):
		kind = phonePushRunFailed
	case session.State == protocol.SessionStateWaitingInput && !view.NotificationStop.V:
		kind = phonePushWaiting
	case (session.State == protocol.SessionStateWaitingInput || session.State == protocol.SessionStateIdle) && unannouncedAgentTurn:
		kind = phonePushWaiting
	case session.State == protocol.SessionStateIdle && botChat && (said.card != "" || !view.State.V.Silent):
		kind = phonePushWaiting
	case session.State == protocol.SessionStatePendingApproval:
		kind = phonePushNeedsApproval
	default:
		return phonePushNote{}, false
	}
	episode, began := sessionEpisode(session)
	if said.card != "" && kind == phonePushWaiting {
		episode, began = said.card, said.at
	}
	if pushes.pushedEpisode[sessionID] == episode {
		return phonePushNote{}, false
	}
	note := d.sessionNote(ctx, session, kind, episode)
	if note.nothingWaits || pushes.pushedEpisode[sessionID] == note.episode {
		return phonePushNote{}, false
	}
	note.freshUntil = began.Add(phonePushFreshFor)
	note.agentTurn = agentTurn
	note.turnOpenedAt, note.stateSince = view.Turn.V.OpenedAt, view.State.V.Since
	note.attention = phonePushIsAttention(kind, unannouncedAgentTurn)
	note.userStop = view.UserStop.V
	note.automationsQueue = protocol.Deref(session.AutomationsQueue)
	return note, true
}

func sessionEpisode(session *protocol.Session) (string, time.Time) {
	began := session.StateSince
	if opened := protocol.Deref(session.TurnOpenedAt); protocol.Timestamp(opened).Time().After(protocol.Timestamp(began).Time()) {
		began = opened
	}
	return string(session.State) + "@" + began, protocol.Timestamp(began).Time()
}

func phonePushSuppressionReason(pairing store.PhonePairing, bells []store.PhonePushBell, ruleAllows bool, note phonePushNote) string {
	if pairing.PushPaused {
		return "paused"
	}
	if bell, ok := store.EffectivePhonePushBell(bells, pairing.PhoneID); ok {
		if phonePushLevelAllows(bell.Level, note.attention) {
			return ""
		}
		if bell.DeviceID != "" {
			return "bell_phone=" + bell.Level
		}
		return "bell_session=" + bell.Level
	}
	if !ruleAllows {
		return "profile_roles"
	}
	if note.automationsQueue && pairing.PushDefault == store.PhonePushLevelAll {
		if note.attention || note.userStop {
			return ""
		}
		return "automations_queue"
	}
	if !phonePushLevelAllows(pairing.PushDefault, note.attention) {
		return "default=" + pairing.PushDefault
	}
	return ""
}

func phonePushLevelAllows(level string, isAttention bool) bool {
	switch level {
	case store.PhonePushLevelNone:
		return false
	case store.PhonePushLevelAttention:
		return isAttention
	default:
		return true
	}
}

func phonePushIsAttention(kind string, agentOpenedTurn bool) bool {
	switch kind {
	case phonePushNeedsApproval, phonePushAsk, phonePushRunFailed:
		return true
	case phonePushWaiting:
		return agentOpenedTurn
	default:
		return false
	}
}

func phonePushCollapseID(profileID, id string) string {
	sum := sha256.Sum256([]byte(profileID + "\n" + id))
	return hex.EncodeToString(sum[:16])
}

func (d *Daemon) sessionNote(ctx context.Context, session *protocol.Session, kind, episode string) phonePushNote {
	var text string
	var approval *phonePushApproval
	chatReply, inlineReply, nothingWaits := false, false, false
	switch {
	case kind == phonePushWaiting:
		if d.chat(session) {
			text = head(d.chatReplyLine(ctx, session.ID), phonePushWaitingTextRunes)
			chatReply = text != ""
		} else {
			text = lastParagraphTail(statemarker.Strip(d.lastAssistant(ctx, session.ID).Text), phonePushWaitingTextRunes)
		}
		inlineReply = d.sessionInlineReplyEligible(session)
	case kind == phonePushNeedsApproval && d.chat(session):
		text, approval, nothingWaits = d.waitingApproval(ctx, session.ID)
		inlineReply = approval != nil
	}
	return phonePushNote{
		ID:           "s:" + string(session.ID),
		ProfileID:    session.ProfileID,
		SessionID:    string(session.ID),
		Title:        strings.TrimSpace(d.phoneSessionTitle(session)),
		Kind:         kind,
		Text:         text,
		Approval:     approval,
		ChatReply:    chatReply,
		InlineReply:  inlineReply,
		nothingWaits: nothingWaits,
		episode:      approvalEpisode(episode, approval),
	}
}

func approvalEpisode(episode string, approval *phonePushApproval) string {
	if approval == nil {
		return episode
	}
	return episode + "#" + approval.Call
}

func stateEpisode(episode string) string {
	state, _, _ := strings.Cut(episode, "#")
	return state
}

func (d *Daemon) waitingApproval(ctx context.Context, session protocol.SessionID) (text string, approval *phonePushApproval, nothingWaits bool) {
	read, err := Call[chatRows](ctx, d.router(), protocol.ChatRowsMessage{Cmd: protocol.CmdChatRows, SessionID: session, Waiting: protocol.Ptr(true)})
	if err != nil {
		d.logf("phone push: reading the calls %s waits on: %v", session, err)
		return "", nil, false
	}
	raw, err := courier.Inflate(read.Page)
	if err != nil {
		d.logf("phone push: reading the calls %s waits on: %v", session, err)
		return "", nil, false
	}
	var page struct {
		Rows []protocol.ChatCallRow `json:"rows"`
	}
	if err := json.Unmarshal(raw, &page); err != nil {
		d.logf("phone push: reading the calls %s waits on: %v", session, err)
		return "", nil, false
	}
	for _, row := range page.Rows {
		waiting := row.Approval
		if row.Tag != "call" || waiting == nil || waiting.State != protocol.ChatCallApprovalStateWaiting {
			continue
		}
		approval = &phonePushApproval{Call: row.ID}
		text = protocol.Deref(row.Subject)
		if protocol.Deref(waiting.Command) != text {
			approval.Partial = true
			return text + "\n" + phonePushPartialCommand, approval, false
		}
		if pick := int(protocol.Deref(waiting.Pick)); pick < len(waiting.Choices) {
			approval.Patterns = approvaljudge.Patterns(waiting.Commands, waiting.Choices[pick])
		}
		if text == "" {
			text = protocol.Deref(row.Summary)
		}
		return lastParagraphTail(text, phonePushWaitingTextRunes), approval, false
	}
	return "", nil, true
}

func (d *Daemon) sessionInlineReplyEligible(session *protocol.Session) bool {
	if session == nil || d.store.GetSessionExit(session.ID) != nil {
		return false
	}
	if host := protocol.Deref(session.Host); host != "" {
		if _, _, err := d.outpostConn(host); err != nil {
			return false
		}
	}
	if d.isSessionLaunching(session.ID) {
		return false
	}
	return d.chat(session) || d.primaryTerminal(session.ID) != ""
}

func (d *Daemon) askNote(askID string) (phonePushNote, bool) {
	stored, err := d.store.GetAsk(askID)
	if err != nil {
		d.logf("phone push: reading ask %s: %v", askID, err)
		return phonePushNote{}, false
	}
	shown, err := d.readAsk(stored)
	if err != nil || shown.profileID == "" {
		return phonePushNote{}, false
	}
	created, err := time.Parse(time.RFC3339Nano, stored.CreatedAt)
	if err != nil || stored.Reply != nil {
		return phonePushNote{}, false
	}
	title := protocol.Deref(shown.wire.SeedTitle)
	if session := d.store.Get(stored.SessionID); session != nil {
		if d.turnSnoozed(session) {
			return phonePushNote{}, false
		}
		title = d.phoneSessionTitle(session)
	}
	askMeta, inlineReply := phonePushAskMetadata(shown)
	return phonePushNote{
		ID:          "a:" + askID,
		ProfileID:   shown.profileID,
		SessionID:   string(stored.SessionID),
		Title:       strings.TrimSpace(title),
		Kind:        phonePushAsk,
		Text:        strings.TrimSpace(ask.Plain(stored.Subject)),
		AskID:       askID,
		Ask:         askMeta,
		InlineReply: inlineReply,
		freshUntil:  created.Add(phonePushFreshFor),
		attention:   true,
	}, true
}

func phonePushAskMetadata(shown shownAsk) (*phonePushAskMeta, bool) {
	questions := ask.Questions(shown.wire.Parts)
	meta := &phonePushAskMeta{QuestionCount: len(questions)}
	if len(questions) == 0 {
		meta.Prompt, meta.InlineReply = askWholeInPush(shown)
		return meta, meta.InlineReply
	}
	if len(questions) != 1 {
		return meta, false
	}
	q := questions[0]
	meta.QuestionKey = q.Key
	meta.QuestionKind = string(q.Kind)
	meta.Prompt = strings.TrimSpace(ask.Plain(q.Prompt))
	meta.Recommended = strings.TrimSpace(protocol.Deref(q.Recommended))
	if len(q.Choices) > 0 {
		meta.Choices = make([]phonePushAskChoice, 0, len(q.Choices))
		for _, choice := range q.Choices {
			meta.Choices = append(meta.Choices, phonePushAskChoice{
				Label:       choice.Label,
				Description: strings.TrimSpace(ask.Plain(protocol.Deref(choice.Description))),
			})
		}
	}
	eligible := askInlineReplyEligible(shown, q)
	meta.InlineReply = eligible
	return meta, eligible
}

func askWholeInPush(shown shownAsk) (string, bool) {
	if shown.wire.Re != nil || len(shown.wire.References) > 0 {
		return "", false
	}
	var paragraphs []string
	for _, part := range shown.wire.Parts {
		written, onlyWords := ask.PlainParagraphs(protocol.Deref(part.Markdown))
		if !onlyWords {
			return "", false
		}
		paragraphs = append(paragraphs, written...)
	}
	if len(paragraphs) > 1 && paragraphs[0] == strings.TrimSpace(ask.Plain(shown.stored.Subject)) {
		paragraphs = paragraphs[1:]
	}
	text := strings.Join(paragraphs, "\n\n")
	if utf8.RuneCountInString(text) > phonePushWaitingTextRunes {
		return "", false
	}
	return text, true
}

func askInlineReplyEligible(shown shownAsk, q protocol.AskQuestion) bool {
	if protocol.Deref(shown.wire.Stranded) || shown.wire.Re != nil || len(shown.wire.References) > 0 {
		return false
	}
	if len(ask.ImagePaths(shown.wire.Parts, shown.stored.BaseDir)) > 0 {
		return false
	}
	if strings.TrimSpace(protocol.Deref(q.Context)) != "" {
		return false
	}
	for _, part := range shown.wire.Parts {
		if part.Markdown != nil && strings.TrimSpace(*part.Markdown) != "" {
			return false
		}
	}
	if q.Key == "" || strings.TrimSpace(q.Prompt) == "" {
		return false
	}
	switch q.Kind {
	case protocol.AskQuestionKindText:
		return true
	case protocol.AskQuestionKindOne:
		if len(q.Choices) == 0 || len(q.Choices) > phonePushInlineMaxChoices {
			return false
		}
		for _, choice := range q.Choices {
			label := strings.TrimSpace(choice.Label)
			if label == "" || utf8.RuneCountInString(label) > phonePushInlineChoiceMaxRunes {
				return false
			}
		}
		return true
	default:
		return false
	}
}

func (d *Daemon) phoneSessionTitle(session *protocol.Session) string {
	d.decorateSessionWithTitle(session)
	if title := protocol.Deref(session.Title); title != "" {
		return title
	}
	return session.Label
}

func (d *Daemon) chatReplyLine(ctx context.Context, sessionID protocol.SessionID) string {
	if d.monitors().monitor(sessionID).Policy().Bot {
		return d.botLastSaid(ctx, sessionID).line.Text
	}
	return protocol.Deref(d.lastAssistant(ctx, sessionID).FirstLine)
}

func (d *Daemon) lastAssistant(ctx context.Context, sessionID protocol.SessionID) protocol.MonitorLastAssistantResult {
	answer, err := Call[protocol.MonitorLastAssistantResult](ctx, d.router(), protocol.MonitorLastAssistantMessage{Cmd: protocol.CmdMonitorLastAssistant, SessionID: sessionID})
	if err != nil {
		return protocol.MonitorLastAssistantResult{}
	}
	return answer
}

func head(text string, limit int) string {
	runes := []rune(text)
	if len(runes) <= limit {
		return text
	}
	return strings.TrimSpace(string(runes[:limit-1])) + "…"
}

func lastParagraphTail(text string, limit int) string {
	text = strings.TrimSpace(text)
	if i := strings.LastIndex(text, "\n\n"); i >= 0 {
		text = strings.TrimSpace(text[i:])
	}
	runes := []rune(text)
	if len(runes) <= limit {
		return text
	}
	return "…" + strings.TrimSpace(string(runes[len(runes)-limit+1:]))
}

func clonePhonePushAsk(note phonePushNote) phonePushNote {
	if note.Ask == nil {
		return note
	}
	copied := *note.Ask
	if len(copied.Choices) > 0 {
		copied.Choices = append([]phonePushAskChoice(nil), copied.Choices...)
	}
	note.Ask = &copied
	return note
}

func clearPhonePushInlineReply(note *phonePushNote) bool {
	changed := note.InlineReply || note.Approval != nil
	note.InlineReply, note.Approval = false, nil
	if note.Ask != nil && note.Ask.InlineReply {
		note.Ask.InlineReply = false
		changed = true
	}
	return changed
}

func phonePushHasInlineReply(note phonePushNote) bool {
	return note.InlineReply || (note.Ask != nil && note.Ask.InlineReply)
}

func fitPhonePushNote(note phonePushNote, maxBytes int) ([]byte, bool, bool, error) {
	if note.Truncated && phonePushHasInlineReply(note) {
		note = clonePhonePushAsk(note)
		clearPhonePushInlineReply(&note)
	}
	raw, err := json.Marshal(note)
	if err != nil {
		return nil, false, false, err
	}
	if len(raw) <= maxBytes {
		return raw, note.Truncated, phonePushHasInlineReply(note), nil
	}

	note = clonePhonePushAsk(note)
	note.Truncated = true

	if clearPhonePushInlineReply(&note) {
		raw, err = json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if len(raw) <= maxBytes {
			return raw, note.Truncated, phonePushHasInlineReply(note), nil
		}
	}

	if note.Ask != nil && len(note.Ask.Choices) > 0 {
		droppedDesc := false
		for i := range note.Ask.Choices {
			if note.Ask.Choices[i].Description != "" {
				note.Ask.Choices[i].Description = ""
				droppedDesc = true
			}
		}
		if droppedDesc {
			raw, err = json.Marshal(note)
			if err != nil {
				return nil, false, false, err
			}
			if len(raw) <= maxBytes {
				return raw, note.Truncated, phonePushHasInlineReply(note), nil
			}
		}
	}

	if note.Kind == phonePushWaiting && note.Text != "" {
		note.Text = ""
		raw, err = json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if len(raw) <= maxBytes {
			return raw, note.Truncated, phonePushHasInlineReply(note), nil
		}
	}

	if note.Ask != nil && note.Ask.Prompt != "" {
		originalPrompt := note.Ask.Prompt
		note.Ask.Prompt = "x"
		withOne, err := json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		note.Ask.Prompt = ""
		if avail := maxBytes - (len(withOne) - 1); avail > 0 {
			note.Ask.Prompt = clipToJSONBytes(originalPrompt, avail)
		}
		raw, err = json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if len(raw) <= maxBytes {
			return raw, note.Truncated, phonePushHasInlineReply(note), nil
		}
	}

	if note.Ask != nil && len(note.Ask.Choices) > 0 {
		note.Ask.Choices = nil
		note.Ask.Recommended = ""
		raw, err = json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if len(raw) <= maxBytes {
			return raw, note.Truncated, phonePushHasInlineReply(note), nil
		}
	}

	if note.Ask != nil && note.Ask.Recommended != "" {
		note.Ask.Recommended = ""
		raw, err = json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if len(raw) <= maxBytes {
			return raw, note.Truncated, phonePushHasInlineReply(note), nil
		}
	}

	if note.Kind != phonePushWaiting && note.Text != "" {
		originalText := note.Text
		note.Text = ""
		base, err := json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if avail := maxBytes - len(base); avail > 0 {
			note.Text = clipToJSONBytes(originalText, avail)
		}
		raw, err = json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if len(raw) <= maxBytes {
			return raw, note.Truncated, phonePushHasInlineReply(note), nil
		}
	}

	note.Text = ""
	note.Ask = nil
	note.Title = clipToJSONBytes(note.Title, phonePushFallbackNameBytes)
	note.HomeName = clipToJSONBytes(note.HomeName, phonePushFallbackNameBytes)
	note.ProfileName = clipToJSONBytes(note.ProfileName, phonePushFallbackNameBytes)
	raw, err = json.Marshal(note)
	if err != nil {
		return nil, false, false, err
	}
	if len(raw) <= maxBytes {
		return raw, note.Truncated, phonePushHasInlineReply(note), nil
	}

	for _, field := range []*string{&note.ProfileName, &note.HomeName, &note.Title} {
		if *field == "" {
			continue
		}
		original := *field
		*field = ""
		base, err := json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if avail := maxBytes - len(base); avail > 0 {
			*field = clipToJSONBytes(original, avail)
		}
		raw, err = json.Marshal(note)
		if err != nil {
			return nil, false, false, err
		}
		if len(raw) <= maxBytes {
			return raw, note.Truncated, phonePushHasInlineReply(note), nil
		}
	}

	return nil, false, false, fmt.Errorf("note core fields take %d bytes, over the %d-byte push limit", len(raw), maxBytes)
}

func clipToJSONBytes(s string, maxJSONBytes int) string {
	if jsonStringBytes(s) <= maxJSONBytes {
		return s
	}
	const ellipsis = "…"
	if maxJSONBytes <= len(ellipsis) {
		return ""
	}
	used, end := 0, 0
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		cost := jsonRuneBytes(r, size)
		if used+cost+len(ellipsis) > maxJSONBytes {
			break
		}
		used += cost
		i += size
		end = i
	}
	prefix := strings.TrimRightFunc(s[:end], unicode.IsSpace)
	if prefix == "" {
		return ""
	}
	return prefix + ellipsis
}

func jsonStringBytes(s string) int {
	total := 0
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		total += jsonRuneBytes(r, size)
		i += size
	}
	return total
}

func jsonRuneBytes(r rune, size int) int {
	if r == utf8.RuneError && size == 1 {
		return 6
	}
	switch r {
	case '\\', '"', '\n', '\r', '\t':
		return 2
	case '<', '>', '&', '\u2028', '\u2029':
		return 6
	}
	if r < 0x20 {
		return 6
	}
	return size
}
