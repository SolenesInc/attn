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

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/cloudlink"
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

// APNs caps a notification at 4096 bytes. At these caps the sealed, base64url-encoded note stays near 2.6 KB.
const (
	phonePushTitleRunes = 100
	phonePushTextRunes  = 300
)

const (
	phonePushWaiting       = "waiting"
	phonePushRunFailed     = "run_failed"
	phonePushNeedsApproval = "needs_approval"
	phonePushAsk           = "ask"
)

type phonePushNote struct {
	V           int    `json:"v"`
	HomeID      string `json:"home_id"`
	HomeName    string `json:"home_name"`
	ProfileID   string `json:"profile_id"`
	ProfileName string `json:"profile_name"`
	SessionID   string `json:"session_id"`
	Title       string `json:"title"`
	Kind        string `json:"kind"`
	Text        string `json:"text"`
	AskID       string `json:"ask_id,omitempty"`

	collapseID string
	freshUntil time.Time
	episode    string
	agentTurn  string
	turn       time.Time
}

type phonePushes struct {
	d               *Daemon
	link            *cloudlink.Link
	startedAt       time.Time
	events          chan phonePushEvent
	holdChanged     chan struct{}
	pushedEpisode   map[protocol.SessionID]string
	pushedAgentTurn map[protocol.SessionID]string
}

type phonePushEvent struct {
	fact    bus.Event
	handled chan error
}

func newPhonePushes(d *Daemon, link *cloudlink.Link) *phonePushes {
	return &phonePushes{
		d:               d,
		link:            link,
		startedAt:       d.clock.Now(),
		events:          make(chan phonePushEvent),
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

func (d *Daemon) unregisterPhonePush() {
	if d.eventBus == nil {
		return
	}
	if err := d.eventBus.Unregister(phonePushConsumer); err != nil {
		d.logf("phone push: %v", err)
	}
}

func (p *phonePushes) handle(ctx context.Context, ev bus.Event) error {
	if ev.Name == FactSessionStateChanged {
		pausepoint.At(pausepoint.PhonePushStateHandling)
	}
	event := phonePushEvent{fact: ev, handled: make(chan error, 1)}
	select {
	case p.events <- event:
	case <-ctx.Done():
		return ctx.Err()
	}
	select {
	case err := <-event.handled:
		if ev.Name == FactAskOpened {
			pausepoint.At(pausepoint.PhonePushAskHandled)
		}
		return err
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (p *phonePushes) run(ctx context.Context) {
	for ctx.Err() == nil {
		next := p.releaseHeld(ctx)
		var due <-chan time.Time
		stop := func() bool { return false }
		if next.after > 0 {
			timer := p.d.clock.NewTimer(PhonePushReleaseTimer, next.after)
			due, stop = timer.C(), timer.Stop
		}
		select {
		case event := <-p.events:
			event.handled <- p.push(ctx, event.fact)
		case <-p.holdChanged:
			if !p.d.on(setting.PhoneHoldWhileActive) {
				p.startedAt = time.Time{}
			}
		case <-due:
		case <-next.connect:
		case <-ctx.Done():
		}
		stop()
	}
}

type phonePushRelease struct {
	after   time.Duration
	connect <-chan struct{}
}

func (p *phonePushes) releaseHeld(ctx context.Context) phonePushRelease {
	d := p.d
	limit := d.presenceIdleLimit()
	held, err := d.store.HeldPhonePushes()
	if err != nil {
		d.logf("phone push: reading held pushes: %v", err)
		return phonePushRelease{after: limit}
	}
	if len(held) == 0 {
		return phonePushRelease{}
	}
	if wait := p.untilRelease(limit); wait > 0 {
		return phonePushRelease{after: wait}
	}
	if d.isRecovering() {
		return phonePushRelease{after: limit}
	}
	var next phonePushRelease
	for _, h := range held {
		connect := p.link.NextConnect()
		err := p.releaseOne(ctx, h)
		switch {
		case errors.Is(err, cloudlink.ErrLinkDown):
			d.logf("phone push: %s %s stays held until the link returns: %v", h.Fact, h.Subject, err)
			return phonePushRelease{connect: connect}
		case err != nil:
			d.logf("phone push: %s %s stays held: %v", h.Fact, h.Subject, err)
			next.after = limit
		}
	}
	return next
}

func (p *phonePushes) untilRelease(limit time.Duration) time.Duration {
	since := p.startedAt
	if p.d.on(setting.PhoneHoldWhileActive) {
		since = latest(since, p.d.appLastUsed())
	}
	if since.IsZero() {
		return 0
	}
	return limit - p.d.clock.Now().Sub(since)
}

func (p *phonePushes) releaseOne(ctx context.Context, h store.HeldPhonePush) error {
	note, ok, err := p.note(ctx, h.Fact, h.Subject, h.Kind)
	if err != nil {
		return err
	}
	if !ok {
		p.d.logf("phone push: dropped held %s %s: it no longer needs a push", h.Fact, h.Subject)
		return p.d.store.RemoveHeldPhonePush(h.Fact, h.Subject)
	}
	if err := p.d.sendNote(p.link, note, map[string]bool{}); err != nil {
		return err
	}
	return p.sent(note, h.Fact, h.Subject)
}

func (p *phonePushes) sent(note phonePushNote, fact, subject string) error {
	if note.episode != "" {
		p.pushedEpisode[protocol.SessionID(note.SessionID)] = note.episode
	}
	if note.agentTurn != "" {
		p.pushedAgentTurn[protocol.SessionID(note.SessionID)] = note.agentTurn
	}
	return p.d.store.RemoveHeldPhonePush(fact, subject)
}

func (p *phonePushes) userActive() bool {
	used := p.d.appLastUsed()
	return p.d.on(setting.PhoneHoldWhileActive) && !used.IsZero() && p.d.clock.Now().Sub(used) < p.d.presenceIdleLimit()
}

func (p *phonePushes) awaitsRelease(ev bus.Event) (bool, error) {
	if p.untilRelease(p.d.presenceIdleLimit()) <= 0 {
		return false, nil
	}
	held, err := p.d.store.HeldPhonePushes()
	if err != nil {
		return false, fmt.Errorf("reading held pushes: %w", err)
	}
	return slices.ContainsFunc(held, func(h store.HeldPhonePush) bool { return h.Fact == ev.Name && h.Subject == ev.Subject }), nil
}

func (p *phonePushes) push(ctx context.Context, ev bus.Event) error {
	d := p.d
	reached := map[string]bool{}
	waited := false
	for {
		nextConnect := p.link.NextConnect()
		note, ok, err := p.note(ctx, ev.Name, ev.Subject, "")
		if err != nil && !errors.Is(err, errPhonePushUnsettled) {
			d.logf("phone push: %s %s: %v", ev.Name, ev.Subject, err)
		}
		if !ok {
			if ev.Name == FactSessionStateChanged && d.answeredAtWork(protocol.SessionID(ev.Subject)) {
				return d.store.RemoveHeldPhonePush(ev.Name, ev.Subject)
			}
			if waited {
				d.logf("phone push: dropped %s %s after waiting for the link: it no longer needs a push", ev.Name, ev.Subject)
			}
			return nil
		}
		hold := p.userActive()
		if !hold {
			if hold, err = p.awaitsRelease(ev); err != nil {
				return err
			}
		}
		if hold {
			d.logf("phone push: held %s %s while the user is active", note.Kind, ev.Subject)
			return d.store.HoldPhonePush(store.HeldPhonePush{Fact: ev.Name, Subject: ev.Subject, Kind: note.Kind, Turn: note.turn})
		}
		unsent := d.sendNote(p.link, note, reached)
		if unsent == nil {
			return p.sent(note, ev.Name, ev.Subject)
		}
		if !errors.Is(unsent, cloudlink.ErrLinkDown) {
			d.logf("phone push: %s %s: %v", note.Kind, note.SessionID, unsent)
			return nil
		}
		patience := note.freshUntil.Sub(d.clock.Now())
		d.logf("phone push: waiting up to %s for the link to send %s %s: %v", patience, note.Kind, note.SessionID, unsent)
		if err := d.awaitConnect(ctx, nextConnect, patience); err != nil {
			if errors.Is(err, errPhonePushExpired) {
				d.logf("phone push: dropped %s %s: the link stayed down past the %s freshness limit: %v", note.Kind, note.SessionID, phonePushFreshFor, unsent)
				return nil
			}
			return err
		}
		waited = true
	}
}

var (
	errPhonePushExpired   = errors.New("the note outlived its freshness limit")
	errPhonePushUnsettled = errors.New("the session's state is still changing")
)

func (d *Daemon) awaitConnect(ctx context.Context, nextConnect <-chan struct{}, patience time.Duration) error {
	expired := d.clock.NewTimer(PhonePushLinkWaitTimer, patience)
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

func (p *phonePushes) note(ctx context.Context, fact, subject, heldKind string) (phonePushNote, bool, error) {
	switch fact {
	case FactSessionStateChanged:
		return p.waitingNote(ctx, protocol.SessionID(subject), heldKind)
	case FactAskOpened:
		return p.d.askNote(subject, heldKind)
	}
	return phonePushNote{}, false, nil
}

func (d *Daemon) sendNote(link *cloudlink.Link, note phonePushNote, reached map[string]bool) error {
	pairings, err := phoneHome{d}.Pairings()
	if err != nil {
		return fmt.Errorf("reading pairings: %w", err)
	}
	note.V, note.HomeID, note.HomeName = 1, link.Status().HomeID, link.HomeName()
	if profile, err := d.store.GetProfile(note.ProfileID); err == nil {
		note.ProfileName = profile.Name
	}
	plaintext, err := json.Marshal(note)
	if err != nil {
		return fmt.Errorf("encoding the note: %w", err)
	}
	for _, pairing := range pairings {
		if pairing.ProfileID != note.ProfileID || reached[pairing.PhoneID] {
			continue
		}
		err := link.Push(pairing, plaintext, note.collapseID)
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

func (p *phonePushes) waitingNote(ctx context.Context, sessionID protocol.SessionID, heldKind string) (phonePushNote, bool, error) {
	d := p.d
	var session *protocol.Session
	if stored := d.store.Get(sessionID); stored != nil {
		session = d.sessionForBroadcast(stored)
	}
	heldStop := heldKind == phonePushWaiting || heldKind == phonePushRunFailed
	if session == nil || !protocol.Deref(session.TurnOwed) && (!heldStop || d.handledByUserOrAgent(session)) {
		delete(p.pushedEpisode, sessionID)
		delete(p.pushedAgentTurn, sessionID)
		return phonePushNote{}, false, nil
	}
	var kind, text string
	askedForUser := protocol.Deref(session.TurnByAgent)
	var agentTurn string
	if askedForUser {
		agentTurn = protocol.Deref(session.TurnOpenedAt)
	}
	notificationStop, runFailed, sameState := d.howRunStopped(session)
	if !sameState {
		return phonePushNote{}, false, errPhonePushUnsettled
	}
	heldStopUnanswered := heldStop && !d.answeredAtWork(sessionID) && session.State != protocol.SessionStatePendingApproval
	announced := agentTurn != "" && p.pushedAgentTurn[sessionID] == agentTurn
	switch {
	case session.State == protocol.SessionStateWaitingInput && runFailed:
		kind = phonePushRunFailed
	case session.State == protocol.SessionStateWaitingInput && !notificationStop:
		kind = phonePushWaiting
	case (session.State == protocol.SessionStateWaitingInput || session.State == protocol.SessionStateIdle) && askedForUser && !announced:
		kind = phonePushWaiting
	case heldStopUnanswered:
		kind = phonePushWaiting
	case session.State == protocol.SessionStatePendingApproval:
		kind = phonePushNeedsApproval
	default:
		return phonePushNote{}, false, nil
	}
	began := session.StateSince
	if opened := protocol.Deref(session.TurnOpenedAt); protocol.Timestamp(opened).Time().After(protocol.Timestamp(began).Time()) {
		began = opened
	}
	episode := string(session.State) + "@" + began
	since := protocol.Timestamp(began).Time()
	if p.pushedEpisode[sessionID] == episode || heldKind == "" && d.clock.Now().Sub(since) > phonePushFreshFor {
		return phonePushNote{}, false, nil
	}
	if kind == phonePushWaiting {
		text = lastParagraphTail(d.lastAssistantMessage(ctx, sessionID), phonePushTextRunes)
	}
	sum := sha256.Sum256([]byte(string(sessionID) + "\n" + episode))
	return phonePushNote{
		ProfileID:  session.ProfileID,
		SessionID:  string(sessionID),
		Title:      clipRunes(d.phoneSessionTitle(session), phonePushTitleRunes),
		Kind:       kind,
		Text:       text,
		collapseID: hex.EncodeToString(sum[:16]),
		freshUntil: since.Add(phonePushFreshFor),
		episode:    episode,
		agentTurn:  agentTurn,
		turn:       protocol.Timestamp(protocol.Deref(session.TurnOpenedAt)).Time(),
	}, true, nil
}

func (d *Daemon) askNote(askID, heldKind string) (phonePushNote, bool, error) {
	stored, err := d.store.GetAsk(askID)
	if err != nil {
		if errors.Is(err, store.ErrAskGone) {
			return phonePushNote{}, false, nil
		}
		return phonePushNote{}, false, fmt.Errorf("reading ask: %w", err)
	}
	shown, err := d.readAsk(stored)
	if err != nil || shown.profileID == "" {
		return phonePushNote{}, false, nil
	}
	created, err := time.Parse(time.RFC3339Nano, stored.CreatedAt)
	if err != nil || stored.Reply != nil || heldKind == "" && d.clock.Now().Sub(created) > phonePushFreshFor {
		return phonePushNote{}, false, nil
	}
	title := protocol.Deref(shown.wire.SeedTitle)
	if session := d.store.Get(stored.SessionID); session != nil {
		if turnSnoozedAt(session, d.clock.Now()) {
			return phonePushNote{}, false, nil
		}
		title = d.phoneSessionTitle(session)
	}
	return phonePushNote{
		ProfileID:  shown.profileID,
		SessionID:  string(stored.SessionID),
		Title:      clipRunes(title, phonePushTitleRunes),
		Kind:       phonePushAsk,
		Text:       clipRunes(ask.Plain(stored.Subject), phonePushTextRunes),
		AskID:      askID,
		collapseID: "ask-" + askID,
		freshUntil: created.Add(phonePushFreshFor),
	}, true, nil
}

func (d *Daemon) dropHeldPushOfSettledTurn(session protocol.SessionID, previous, turn sessionmonitor.TurnStamps) {
	settled := turn.OpenedAt
	if turn.OpenedAt.After(turn.SettledAt) {
		settled = previous.OpenedAt
	}
	if err := d.store.RemoveHeldPhonePushOfTurn(FactSessionStateChanged, string(session), settled); err != nil {
		d.logf("phone push: dropping the held push of %s: %v", session, err)
	}
}

func handledBy(settler sessionmonitor.Settler) bool {
	return settler == sessionmonitor.SettledByUser || settler == sessionmonitor.SettledByAgent
}

func (d *Daemon) handledByUserOrAgent(session *protocol.Session) bool {
	view, ok := d.monitorViewFor(session.ID)
	return !ok || handledBy(view.Turn.V.SettledBy) || turnSnoozedAt(session, d.clock.Now())
}

func (d *Daemon) answeredAtWork(sessionID protocol.SessionID) bool {
	view, ok := d.monitorViewFor(sessionID)
	return ok && view.State.V.State == protocol.SessionStateWorking && view.UserRun.V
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

func clipRunes(text string, limit int) string {
	runes := []rune(strings.TrimSpace(text))
	if len(runes) <= limit {
		return string(runes)
	}
	return strings.TrimSpace(string(runes[:limit-1])) + "…"
}
