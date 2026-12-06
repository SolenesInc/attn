package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/cloudlink"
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

// phonePushWaitingTextRunes is the soft display excerpt for waiting text; the hard wire budget is
// cloudlink.MaxPushPlaintextBytes, enforced by fitPhonePushNote.
// phonePushFallbackNameBytes caps title, home_name, and profile_name in the hard fallback floor (3 * 64 = 192 B
// of JSON string content, leaving >2.5 KB for core IDs and envelope fields).
const (
	phonePushWaitingTextRunes  = 300
	phonePushFallbackNameBytes = 64
)

const (
	phonePushTypeNote = "note"

	phonePushWaiting       = "waiting"
	phonePushRunFailed     = "run_failed"
	phonePushNeedsApproval = "needs_approval"
	phonePushAsk           = "ask"
)

type phonePushNote struct {
	V           int    `json:"v"`
	Type        string `json:"type"`
	ID          string `json:"id"`
	Time        int64  `json:"time"`
	HomeID      string `json:"home_id"`
	HomeName    string `json:"home_name"`
	ProfileID   string `json:"profile_id"`
	ProfileName string `json:"profile_name"`
	SessionID   string `json:"session_id"`
	Title       string `json:"title"`
	Kind        string `json:"kind"`
	Text        string `json:"text"`
	AskID       string `json:"ask_id,omitempty"`
	Truncated   bool   `json:"truncated,omitempty"`

	freshUntil   time.Time
	episode      string
	agentTurn    string
	turnOpenedAt time.Time
	stateSince   time.Time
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

var phonePushFacts = bus.Filter{FactSessionStateChanged, FactAskOpened}

func (d *Daemon) registerPhonePush(pushes *phonePushes) {
	if d.eventBus == nil {
		return
	}
	if err := d.eventBus.Register(phonePushConsumer, phonePushFacts, pushes.handle); err != nil {
		d.logf("phone push: %v", err)
	}
}

func (d *Daemon) phoneHoldChanged() {
	d.phones.mu.Lock()
	pushes := d.phones.pushes
	d.phones.mu.Unlock()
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
	if held, err := p.d.store.HeldPhonePushes(); err != nil {
		p.d.logf("phone push: reading held pushes: %v", err)
	} else if len(held) > 0 {
		p.held, p.restoredAt = held, p.d.clock.Now()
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
	return p.push(ctx, fact.ev)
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
	now := p.d.clock.Now()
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
	if at := p.releaseAt(); p.d.clock.Now().Before(at) {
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
			return nil
		}
		d.logf("phone push: waiting up to %s for the link to send %s %s: %v", note.freshUntil.Sub(d.clock.Now()), note.Kind, note.SessionID, linkDown)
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
	if session == nil || !ok {
		return phonePushNote{}, false
	}
	if automationsQueueSilences(session, h.Kind, protocol.Deref(session.TurnByAgent)) {
		return phonePushNote{}, false
	}
	if h.Kind == phonePushNeedsApproval {
		if episode, _ := sessionEpisode(session); session.State != protocol.SessionStatePendingApproval || episode != h.Episode {
			return phonePushNote{}, false
		}
	} else if !stillOwed(h, view) {
		return phonePushNote{}, false
	}
	note := d.sessionNote(ctx, session, h.Kind, h.Episode)
	if protocol.Deref(session.TurnByAgent) {
		note.agentTurn = protocol.Deref(session.TurnOpenedAt)
	}
	return note, true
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
		note, ok = d.waitingNote(ctx, pushes, protocol.SessionID(ev.Subject))
	case FactAskOpened:
		note, ok = d.askNote(ev.Subject)
	}
	return note, ok && d.clock.Now().Before(note.freshUntil)
}

func (d *Daemon) sendNote(link *cloudlink.Link, note phonePushNote, reached map[string]bool) (linkDown error) {
	pairings, err := phoneHome{d}.Pairings()
	if err != nil {
		d.logf("phone push: reading pairings: %v", err)
		return nil
	}
	note.V, note.Type, note.Time = 1, phonePushTypeNote, d.clock.Now().UnixMilli()
	note.HomeID, note.HomeName = link.Status().HomeID, link.HomeName()
	if profile, err := d.store.GetProfile(note.ProfileID); err == nil {
		note.ProfileName = profile.Name
	}
	plaintext, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
	if err != nil {
		d.logf("phone push: encoding the note: %v", err)
		return nil
	}
	collapseID := phonePushCollapseID(note.ProfileID, note.ID)
	for _, pairing := range pairings {
		if pairing.ProfileID != note.ProfileID || reached[pairing.PhoneID] {
			continue
		}
		err := link.Push(pairing, plaintext, collapseID)
		switch {
		case errors.Is(err, cloudlink.ErrLinkDown):
			return err
		case err != nil:
			d.logf("phone push: %s %s for phone %s: %v", note.Kind, note.SessionID, pairing.PhoneID, err)
		default:
			d.logf("phone push: sent %s %s to phone %s", note.Kind, note.SessionID, pairing.PhoneID)
		}
		reached[pairing.PhoneID] = true
	}
	return nil
}

func (d *Daemon) phonePushSession(id protocol.SessionID) (*protocol.Session, sessionmonitor.View, bool) {
	session := d.store.Get(id)
	if session == nil {
		return nil, sessionmonitor.View{}, false
	}
	view, ok := d.sessionViewForBroadcast(id)
	if ok {
		session.State = view.State.V.State
		session.StateSince = string(protocol.NewTimestamp(view.State.V.Since))
		store.ApplyTurnStamps(session, storeTurnStamps(view.Turn.V))
	}
	d.decorateSessionWithTurn(session)
	session.AutomationsQueue = automationsQueueField(d.inAutomationsQueue(id))
	return session, view, ok
}

func (d *Daemon) inAutomationsQueue(id protocol.SessionID) bool {
	if root := dispatchRoot(id, d.gardenDispatchersBySession()); root != id {
		_, inQueue := d.automationProvenanceForSession(root)
		return inQueue
	}
	_, inQueue := d.automationProvenanceForSession(id)
	return inQueue
}

func (d *Daemon) waitingNote(ctx context.Context, pushes *phonePushes, sessionID protocol.SessionID) (phonePushNote, bool) {
	session, view, _ := d.phonePushSession(sessionID)
	if session == nil || !protocol.Deref(session.TurnOwed) {
		delete(pushes.pushedEpisode, sessionID)
		delete(pushes.pushedAgentTurn, sessionID)
		return phonePushNote{}, false
	}
	var kind string
	askedForUser := protocol.Deref(session.TurnByAgent)
	var agentTurn string
	if askedForUser {
		agentTurn = protocol.Deref(session.TurnOpenedAt)
	}
	announced := agentTurn != "" && pushes.pushedAgentTurn[sessionID] == agentTurn
	unannouncedAgentTurn := askedForUser && !announced
	switch {
	case session.State == protocol.SessionStateWaitingInput && attention.RunFailed(view.State.V.Reason):
		kind = phonePushRunFailed
	case session.State == protocol.SessionStateWaitingInput && !view.NotificationStop.V:
		kind = phonePushWaiting
	case (session.State == protocol.SessionStateWaitingInput || session.State == protocol.SessionStateIdle) && unannouncedAgentTurn:
		kind = phonePushWaiting
	case session.State == protocol.SessionStatePendingApproval:
		kind = phonePushNeedsApproval
	default:
		return phonePushNote{}, false
	}
	if automationsQueueSilences(session, kind, unannouncedAgentTurn) {
		return phonePushNote{}, false
	}
	episode, began := sessionEpisode(session)
	if pushes.pushedEpisode[sessionID] == episode {
		return phonePushNote{}, false
	}
	note := d.sessionNote(ctx, session, kind, episode)
	note.freshUntil = began.Add(phonePushFreshFor)
	note.agentTurn = agentTurn
	note.turnOpenedAt, note.stateSince = view.Turn.V.OpenedAt, view.State.V.Since
	return note, true
}

func sessionEpisode(session *protocol.Session) (string, time.Time) {
	began := session.StateSince
	if opened := protocol.Deref(session.TurnOpenedAt); protocol.Timestamp(opened).Time().After(protocol.Timestamp(began).Time()) {
		began = opened
	}
	return string(session.State) + "@" + began, protocol.Timestamp(began).Time()
}

func automationsQueueSilences(session *protocol.Session, kind string, agentAsks bool) bool {
	return protocol.Deref(session.AutomationsQueue) && !agentAsks && !phonePushIsAttention(kind)
}

func phonePushIsAttention(kind string) bool {
	switch kind {
	case phonePushNeedsApproval, phonePushAsk, phonePushRunFailed:
		return true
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
	if kind == phonePushWaiting {
		text = lastParagraphTail(d.lastAssistantMessage(ctx, session.ID), phonePushWaitingTextRunes)
	}
	return phonePushNote{
		ID:        "s:" + string(session.ID),
		ProfileID: session.ProfileID,
		SessionID: string(session.ID),
		Title:     strings.TrimSpace(d.phoneSessionTitle(session)),
		Kind:      kind,
		Text:      text,
		episode:   episode,
	}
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
		if turnSnoozedAt(session, d.clock.Now()) {
			return phonePushNote{}, false
		}
		title = d.phoneSessionTitle(session)
	}
	return phonePushNote{
		ID:         "a:" + askID,
		ProfileID:  shown.profileID,
		SessionID:  string(stored.SessionID),
		Title:      strings.TrimSpace(title),
		Kind:       phonePushAsk,
		Text:       strings.TrimSpace(ask.Plain(stored.Subject)),
		AskID:      askID,
		freshUntil: created.Add(phonePushFreshFor),
	}, true
}

func (d *Daemon) phoneSessionTitle(session *protocol.Session) string {
	d.decorateSessionWithTitle(session)
	if title := protocol.Deref(session.Title); title != "" {
		return title
	}
	return session.Label
}

func (d *Daemon) lastAssistantMessage(ctx context.Context, sessionID protocol.SessionID) string {
	answer, err := Call[protocol.MonitorLastAssistantResult](ctx, d.router(), protocol.MonitorLastAssistantMessage{Cmd: protocol.CmdMonitorLastAssistant, SessionID: sessionID})
	if err != nil {
		return ""
	}
	return statemarker.Strip(answer.Text)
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

func fitPhonePushNote(note phonePushNote, maxBytes int) ([]byte, error) {
	raw, err := json.Marshal(note)
	if err != nil || len(raw) <= maxBytes {
		return raw, err
	}

	if note.Kind == phonePushWaiting && note.Text != "" {
		note.Text = ""
		note.Truncated = true
		raw, err = json.Marshal(note)
		if err != nil || len(raw) <= maxBytes {
			return raw, err
		}
	}

	if note.Kind != phonePushWaiting && note.Text != "" {
		originalText := note.Text
		note.Text = ""
		note.Truncated = true
		base, err := json.Marshal(note)
		if err != nil {
			return nil, err
		}
		if avail := maxBytes - len(base); avail > 0 {
			note.Text = clipToJSONBytes(originalText, avail)
		}
		raw, err = json.Marshal(note)
		if err != nil || len(raw) <= maxBytes {
			return raw, err
		}
	}

	note.Text = ""
	note.Truncated = true
	note.Title = clipToJSONBytes(note.Title, phonePushFallbackNameBytes)
	note.HomeName = clipToJSONBytes(note.HomeName, phonePushFallbackNameBytes)
	note.ProfileName = clipToJSONBytes(note.ProfileName, phonePushFallbackNameBytes)
	raw, err = json.Marshal(note)
	if err != nil || len(raw) <= maxBytes {
		return raw, err
	}

	for _, field := range []*string{&note.ProfileName, &note.HomeName, &note.Title} {
		if *field == "" {
			continue
		}
		original := *field
		*field = ""
		base, err := json.Marshal(note)
		if err != nil {
			return nil, err
		}
		if avail := maxBytes - len(base); avail > 0 {
			*field = clipToJSONBytes(original, avail)
		}
		raw, err = json.Marshal(note)
		if err != nil || len(raw) <= maxBytes {
			return raw, err
		}
	}

	return nil, fmt.Errorf("note core fields take %d bytes, over the %d-byte push limit", len(raw), maxBytes)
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
