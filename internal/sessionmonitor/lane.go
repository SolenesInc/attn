package sessionmonitor

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionstate"
)

type Stage uint8

const (
	Deferred Stage = iota
	Placed
	Failed
)

type Placement uint8

const (
	WhenPromptReady Placement = iota
	WhenWorkingOrPromptReady
	AtTurnBoundary
)

type originKind uint8

const (
	originUnknown originKind = iota
	originUserConversation
	originMaintenance
)

type Maintenance string

const (
	InboxRing       Maintenance = "inbox-ring"
	CompactingClose Maintenance = "compacting-close"
	RoutineRun      Maintenance = "routine-run"
	RoutineResult   Maintenance = "routine-result"
)

type inputOrigin struct {
	kind   originKind
	source Maintenance
}

type AttemptID struct {
	domain string
	key    string
}

func NewAttemptID(domain, key string) AttemptID {
	return AttemptID{domain: strings.TrimSpace(domain), key: strings.TrimSpace(key)}
}

func (id AttemptID) String() string {
	if id.domain == "" || id.key == "" {
		return ""
	}
	return id.domain + "/" + id.key
}

type Delivery struct {
	voice                harness.Voice
	Turn                 harness.TurnUse
	ExpectedDriverRun    string
	ExpectedConversation string
	ID                   AttemptID
	Text                 string
	Pictures             []protocol.SessionPlacePicture
	origin               inputOrigin
	Placement            Placement
	AllowUserComposer    bool
	BypassInitialGate    bool
	Compact              bool
	AfterTurn            bool
	Ring                 *protocol.InboxRingRecord
	// From says where attn's own input came from.
	From *protocol.ChatFrom
	// BotInstructions is the version of its bot's instructions up to which Text tells what others changed in them.
	BotInstructions *int
	Ask             string
	// Shown is what the chat shows of the user's Text, when the agent reads more than they wrote.
	Shown string
}

func MaintenanceInput(domain Maintenance, key string, text string, placement Placement) Delivery {
	return Delivery{
		ID:        NewAttemptID(string(domain), key),
		Text:      text,
		voice:     harness.VoiceAttn,
		origin:    inputOrigin{kind: originMaintenance, source: domain},
		Placement: placement,
	}
}

func InboxRingInput(key string, text string, placement Placement, voice harness.Voice) Delivery {
	delivery := MaintenanceInput(InboxRing, key, text, placement)
	delivery.voice = voice
	return delivery
}

func CompactInput(key string) Delivery {
	delivery := MaintenanceInput(CompactingClose, key, "", AtTurnBoundary)
	delivery.Compact = true
	return delivery
}

func ChatCompactInput(key string) Delivery {
	delivery := UserConversationInput(key, "", AtTurnBoundary)
	delivery.ID = NewAttemptID("chat-compact", key)
	delivery.Compact = true
	return delivery
}

func UserConversationInput(key string, text string, placement Placement) Delivery {
	return Delivery{
		ID:        NewAttemptID("user-conversation", key),
		Text:      text,
		voice:     harness.VoiceUser,
		origin:    inputOrigin{kind: originUserConversation},
		Placement: placement,
	}
}

func ComposedInput(key string, text string) Delivery {
	delivery := UserConversationInput(key, text, AtTurnBoundary)
	delivery.AllowUserComposer = true
	return delivery
}

func ReturnedUserInput(key string, text string, joinsTurn bool) Delivery {
	placement := WhenPromptReady
	if joinsTurn {
		placement = WhenWorkingOrPromptReady
	}
	delivery := UserConversationInput(key, text, placement)
	delivery.ID = NewAttemptID("returned-input", key)
	delivery.AllowUserComposer = true
	return delivery
}

func (delivery Delivery) userAwaitsReply() bool {
	return delivery.origin.kind == originUserConversation || delivery.carriesCapture()
}

func (delivery Delivery) carriesCapture() bool {
	return delivery.Ring != nil && len(delivery.Ring.Captures) > 0
}

type runRef struct {
	epoch uint64
}

func (r runRef) valid() bool { return r.epoch > 0 }

type Attempt struct {
	Uncertain             bool
	Stage                 Stage
	At                    time.Time
	Err                   error
	Held                  bool
	TakenAs               *protocol.PeerTurn
	steered               bool
	harnessRefusedTurnUse bool
}

type runState struct {
	ref          runRef
	credited     bool
	notification notification
	launch       bool
	prompted     bool
	startedAt    time.Time
}

type notification struct {
	source   Maintenance
	notice   *protocol.SupervisorNotice
	keepTurn bool
}

func (delivery Delivery) notification() notification {
	took := notification{source: delivery.origin.source}
	if delivery.Ring != nil {
		took.notice = delivery.Ring.Notice
		took.keepTurn = protocol.Deref(delivery.Ring.KeepTurn)
	}
	return took
}

func (r *runState) startedByNotification() bool {
	return r.notification.source != "" && !r.credited
}

type lane struct {
	mu      *sync.Mutex
	monitor *Monitor

	run                      *runState
	questionInTurn           bool
	placing                  bool
	placementEnded           *sync.Cond
	placed                   map[string]Attempt
	creditNextRun            bool
	notifyNextRun            notification
	launchNextRun            bool
	stoppedAfterNotification bool
	epoch                    uint64
	lastUserRunAt            time.Time
	userSubmit               bool
	phase                    protocol.SessionState
	stopped                  bool
	closing                  bool
}

var (
	ErrBlockedByApproval       = errors.New("session input blocked by pending approval")
	ErrTargetWorking           = errors.New("session input requires a prompt-ready session, got working")
	ErrTurnUseNotTyped         = errors.New("the target takes input only through its terminal, and attn never types a steer or an interrupt, since typed text reads as the user")
	ErrUserTyping              = errors.New("session input waits because the user typed in the session moments ago")
	ErrLaneClosed              = errors.New("the session's input lane is closed")
	ErrSessionStopped          = errors.New("the user stopped the session; attn's input waits for the user's next prompt")
	ErrSessionClosing          = errors.New("the session is compacting before it closes; attn's input waits until it has closed")
	ErrClosingRefusesUserInput = errors.New("not sent: the session is compacting and closes when that finishes")
	errInitialPrompt           = errors.New("session input blocked while the initial prompt is pending")
	errHarnessStarting         = errors.New("session input waits for the harness to start")
)

var QuietWindow = 30 * time.Second

type quietError struct{ retryAfter time.Duration }

func (e *quietError) Error() string {
	return fmt.Sprintf("%v (retry in %s)", ErrUserTyping, e.retryAfter)
}

func (e *quietError) Unwrap() error { return ErrUserTyping }

type stoppedError struct{ retryAfter time.Duration }

func (e *stoppedError) Error() string {
	return fmt.Sprintf("%v, or %s at most", ErrSessionStopped, e.retryAfter.Round(time.Second))
}

func (e *stoppedError) Unwrap() error { return ErrSessionStopped }

// Over 14x the 4,390 user records in the busiest sampled transcript across 23 days (2026-10-29).
const MaxPlacedDeliveries = 65_536

func RetryDelay(err error) (time.Duration, bool) {
	var quiet *quietError
	if errors.As(err, &quiet) {
		return quiet.retryAfter, true
	}
	var stopped *stoppedError
	if errors.As(err, &stopped) {
		return stopped.retryAfter, true
	}
	return 0, false
}

func DeferredError(err error) bool {
	return errors.Is(err, ErrBlockedByApproval) ||
		errors.Is(err, ErrUserTyping) ||
		errors.Is(err, errInitialPrompt) ||
		errors.Is(err, errHarnessStarting) ||
		errors.Is(err, ErrSessionStopped) ||
		errors.Is(err, ErrSessionClosing)
}

func (m *Monitor) FenceInput() {
	if m == nil {
		return
	}
	m.mu.Lock()
	lane := m.input
	lane.stopLocked()
	m.mu.Unlock()
}

func (m *Monitor) ResetInput() {
	if m == nil {
		return
	}
	m.FenceInput()
	m.mu.Lock()
	m.input = m.freshLaneLocked()
	m.mu.Unlock()
}

func (m *Monitor) freshLaneLocked() *lane {
	l := &lane{mu: &m.mu, monitor: m, placementEnded: sync.NewCond(&m.mu), stopped: m.registry.closed.Load()}
	l.observePhaseLocked(m.state.State)
	return l
}

func (l *lane) stopLocked() { l.stopped = true }

func (m *Monitor) Place(ctx context.Context, delivery Delivery) Attempt {
	if m == nil {
		return Attempt{Stage: Deferred, Err: ErrLaneClosed}
	}
	saysNothing := strings.TrimSpace(delivery.Text) == "" && len(delivery.Pictures) == 0
	if delivery.ID.String() == "" || saysNothing != delivery.Compact {
		return Attempt{Stage: Failed, Err: errors.New("session input needs an attempt id, and text or a picture unless it is a compact")}
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	defer context.AfterFunc(m.registry.host.Context(), cancel)()
	attempt, credited := m.place(ctx, delivery)
	if credited.valid() {
		m.armAutoSettleForUserInput(credited)
	}
	if attempt.Stage == Placed && delivery.origin.kind == originMaintenance {
		m.notificationPlaced(delivery.carriesCapture())
	}
	return attempt
}

func (m *Monitor) notificationPlaced(capture bool) {
	m.mu.Lock()
	working := m.state.State == protocol.SessionStateWorking
	if !working && !capture {
		m.mu.Unlock()
		return
	}
	if working {
		m.syncAutoSettleLocked()
	}
	view := m.viewLocked()
	m.mu.Unlock()
	m.publish(view)
}

func (m *Monitor) place(ctx context.Context, delivery Delivery) (Attempt, runRef) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.awaitPlacementLocked()
	if steer, waits := m.overtimeSteerLocked(delivery); waits {
		if attempt, credited := m.placeLocked(ctx, steer); !attempt.harnessRefusedTurnUse {
			return attempt, credited
		}
	}
	return m.placeLocked(ctx, delivery)
}

func (m *Monitor) awaitPlacementLocked() {
	if m.input.placing {
		pausepoint.At(pausepoint.InputPlacementAwaited)
	}
	for m.input.placing {
		m.input.placementEnded.Wait()
	}
}

func (m *Monitor) overtimeSteerLocked(delivery Delivery) (Delivery, bool) {
	waitsForTurnEnd := delivery.Turn == harness.Queue && !delivery.AfterTurn && !delivery.Compact && !PromptReady(m.state.State, m.reason)
	if !waitsForTurnEnd || !m.runs.overtime.Began() {
		return delivery, false
	}
	delivery.Turn, delivery.Placement = harness.Steer, WhenWorkingOrPromptReady
	return delivery, true
}

func (m *Monitor) placeLocked(ctx context.Context, delivery Delivery) (Attempt, runRef) {
	m.awaitPlacementLocked()
	l := m.input
	if placed, ok := l.placed[delivery.ID.String()]; ok {
		return placed, runRef{}
	}
	deferred := func(err error) (Attempt, runRef) {
		return Attempt{Stage: Deferred, Err: err}, runRef{}
	}
	if l.stopped {
		return deferred(ErrLaneClosed)
	}
	if l.closing && delivery.origin.kind == originUserConversation {
		return Attempt{Stage: Failed, Err: ErrClosingRefusesUserInput}, runRef{}
	}
	if l.closing {
		return deferred(ErrSessionClosing)
	}
	if !delivery.BypassInitialGate && m.evidence.InitialPromptOwed {
		return deferred(errInitialPrompt)
	}
	phaseErr := allowedForPhase(delivery.Placement, m.state.State, m.reason)
	duringQuestion := errors.Is(phaseErr, ErrBlockedByApproval) && allowedForPhase(delivery.Placement, protocol.SessionStateWorking, "") == nil
	if phaseErr != nil && !duringQuestion {
		return deferred(phaseErr)
	}
	if len(l.placed) >= MaxPlacedDeliveries {
		return Attempt{Stage: Failed, Err: fmt.Errorf("session %s: max_placed_deliveries=%d, asked for %d; reload the agent to reset its input lane", m.session, MaxPlacedDeliveries, len(l.placed)+1)}, runRef{}
	}

	if !m.deliveryTargetMatchesLocked(delivery) {
		return Attempt{Stage: Failed, Err: errors.New("the input's driver run or native conversation has ended")}, runRef{}
	}
	steering := l.run != nil || duringQuestion
	epochAtPlacing := l.epoch
	runsAtPlacing, runOpenAtPlacing := m.runs.started, m.runs.open != nil
	var attempt Attempt
	handled := false
	attempt, handled = l.placeOverConversationLocked(ctx, delivery, duringQuestion)
	if !handled && duringQuestion {
		return deferred(ErrBlockedByApproval)
	}
	typedAsTheUsers := delivery.Turn == harness.Queue || (delivery.Turn == harness.Steer && delivery.voice == harness.VoiceUser)
	if !handled && !typedAsTheUsers {
		return Attempt{Stage: Failed, Err: ErrTurnUseNotTyped, harnessRefusedTurnUse: true}, runRef{}
	}
	if !handled && delivery.Compact {
		return Attempt{Stage: Failed, Err: errors.New("the session has no link that compacts its conversation")}, runRef{}
	}
	if !handled {
		if !m.deliveryTargetMatchesLocked(delivery) {
			return Attempt{Stage: Failed, Err: errors.New("the input target changed before terminal delivery")}, runRef{}
		}
		attempt = l.placePTYLocked(ctx, delivery)
		attempt.steered = l.run != nil
	}
	if attempt.Stage != Placed {
		return attempt, runRef{}
	}
	if l.placed == nil {
		l.placed = make(map[string]Attempt)
	}
	l.placed[delivery.ID.String()] = attempt
	if delivery.Compact && delivery.origin.source == CompactingClose {
		l.closing = true
	}
	if delivery.origin.kind == originUserConversation {
		m.runHeardUserLocked(m.registry.host.Clock().Wall())
	}
	if steering {
		m.runSteeredLocked()
	}
	switch {
	case delivery.carriesCapture() && attempt.Held:
		m.runs.captureNextPrompt = true
	case delivery.carriesCapture() && runOpenAtPlacing:
		m.captureAnsweredByLocked(runsAtPlacing)
	case delivery.carriesCapture():
		m.captureAnsweredByLocked(runsAtPlacing + 1)
	}
	credited := l.tookLocked(delivery, epochAtPlacing)
	if !steering && !attempt.steered {
		if delivery.origin.kind == originMaintenance {
			l.notificationTookLocked(delivery.notification(), epochAtPlacing)
		}
		if l.epoch != epochAtPlacing {
			m.runStartedDuringPlacementLocked()
		}
	}
	return attempt, credited
}

func (m *Monitor) deliveryTargetMatchesLocked(delivery Delivery) bool {
	native := m.conversation
	if native == "" {
		native = m.conversationInput.NativeID
	}
	return delivery.ExpectedDriverRun == "" || (m.runRecord.ID == delivery.ExpectedDriverRun && (delivery.ExpectedConversation == "" || native == delivery.ExpectedConversation))
}

func (l *lane) notificationTookLocked(took notification, epochAtPlacing uint64) {
	switch {
	case l.epoch == epochAtPlacing:
		l.notifyNextRun = took
	case l.run != nil:
		l.run.notification = took
	}
}

func (l *lane) unlockedWhilePlacing(work func()) {
	l.placing = true
	l.mu.Unlock()
	work()
	l.mu.Lock()
	l.placing = false
	l.placementEnded.Broadcast()
}

func (l *lane) placeOverConversationLocked(ctx context.Context, delivery Delivery, duringQuestion bool) (Attempt, bool) {
	in := harness.Input{ID: delivery.ID.String(), Text: delivery.Text, Pictures: delivery.Pictures, Voice: delivery.voice, From: delivery.From, BotInstructions: delivery.BotInstructions, Ask: delivery.Ask, Shown: delivery.Shown, Ring: delivery.Ring, Turn: delivery.Turn, AfterTurn: delivery.AfterTurn, PendingApproval: duringQuestion, AskedInTurn: l.questionInTurn}
	facts := l.monitor.sessionFactsLocked()
	var custody harness.Custody
	l.unlockedWhilePlacing(func() {
		pausepoint.At(pausepoint.SessionInputDelivering)
		conversation := l.monitor.registry.host.Conversation(facts)
		if delivery.Compact {
			custody = conversation.Compact(ctx, in)
		} else {
			custody = conversation.Deliver(ctx, in)
		}
		pausepoint.At(pausepoint.SessionInputHanded)
	})
	switch custody.Outcome {
	case harness.NotMine:
		return Attempt{}, false
	case harness.Stopped:
		if delivery.origin.kind == originUserConversation {
			return Attempt{}, false
		}
		return Attempt{Stage: Deferred, Err: &stoppedError{retryAfter: custody.At.Add(harness.StopHold).Sub(l.monitor.registry.host.Clock().Now())}}, true
	case harness.Rejected:
		return Attempt{Stage: Failed, Err: errors.New(custody.Reason), harnessRefusedTurnUse: delivery.Turn != harness.Queue}, true
	case harness.Deferred:
		return Attempt{Stage: Deferred, Err: errors.New(custody.Reason), Uncertain: custody.Uncertain}, true
	}
	held := custody.Outcome == harness.Held
	return Attempt{Stage: Placed, At: custody.At, Held: held, TakenAs: PeerTurn(custody.TookAs), steered: held}, true
}

func (l *lane) tookLocked(delivery Delivery, epochAtPlacing uint64) runRef {
	if !delivery.userAwaitsReply() {
		return runRef{}
	}
	l.titleLocked(delivery)
	if l.run != nil {
		l.creditLocked(l.run)
		return l.run.ref
	}
	if l.epoch == epochAtPlacing {
		l.creditNextRun = true
	}
	return runRef{}
}

func (l *lane) titleLocked(delivery Delivery) {
	m, text := l.monitor, delivery.Text
	m.registry.host.Go("maybeGenerateSessionTitleFromPrompt", func() { m.TitleFromPrompt(text, true) })
}

func (l *lane) claimNextLocked() bool {
	credit := l.creditNextRun
	l.creditNextRun = false
	return credit
}

func PromptReady(state protocol.SessionState, reason string) bool {
	return settledState(state) || state == protocol.SessionStateWorking && reason == string(sessionstate.ReasonBackgroundParked)
}

func TargetWorking(err error) bool {
	return errors.Is(err, ErrTargetWorking) || (err != nil && err.Error() == ErrTargetWorking.Error())
}

func TargetRunningTurn(err error) bool {
	return TargetWorking(err) || errors.Is(err, ErrBlockedByApproval)
}

func allowedForPhase(placement Placement, state protocol.SessionState, reason string) error {
	if state == protocol.SessionStatePendingApproval {
		return ErrBlockedByApproval
	}
	promptReady := PromptReady(state, reason)
	if placement == WhenPromptReady && !promptReady {
		if state == protocol.SessionStateWorking {
			return ErrTargetWorking
		}
		return fmt.Errorf("session input requires a prompt-ready session, got %s", state)
	}
	if placement == WhenWorkingOrPromptReady && !promptReady && state != protocol.SessionStateWorking {
		return fmt.Errorf("session input requires a working or prompt-ready session, got %s", state)
	}
	return nil
}

func PhaseAllows(placement Placement, state protocol.SessionState) bool {
	return allowedForPhase(placement, state, "") == nil
}

func (m *Monitor) ObservePromptSubmitted(at time.Time) (typed bool) {
	if m == nil {
		return false
	}
	m.harnessStarted()
	m.mu.Lock()
	l := m.input
	typed = l.userSubmit
	l.userSubmit = false
	current := l.ensureRunLocked()
	if l.claimNextLocked() || typed {
		l.creditLocked(current)
	}
	current.prompted = true
	m.runPromptedLocked()
	m.heldCaptureAnsweredByNextPromptLocked()
	run, credited := current.ref, current.credited
	m.mu.Unlock()
	m.MarkModelRequestStarted(at)
	if credited {
		m.armAutoSettleForUserInput(run)
	}
	return typed
}

func (l *lane) ensureRunLocked() *runState {
	if l.run != nil {
		return l.run
	}
	l.epoch++
	l.run = &runState{ref: runRef{epoch: l.epoch}, notification: l.notifyNextRun, launch: l.launchNextRun, startedAt: l.monitor.registry.host.Clock().Wall()}
	if l.claimNextLocked() {
		l.creditLocked(l.run)
	}
	l.notifyNextRun, l.launchNextRun = notification{}, false
	l.stoppedAfterNotification = false
	return l.run
}

func (l *lane) launchPromptTakenLocked() {
	if l.run != nil {
		l.run.launch = true
		return
	}
	l.launchNextRun = true
}

func (l *lane) observePhaseLocked(phase protocol.SessionState) {
	previous := l.phase
	l.phase = phase
	l.questionInTurn = phase == protocol.SessionStatePendingApproval && (previous == protocol.SessionStateWorking || l.questionInTurn)
	if phase == protocol.SessionStateWorking {
		if previous == protocol.SessionStatePendingApproval {
			l.userSubmit = false
		}
		l.ensureRunLocked()
		return
	}
	if previous == protocol.SessionStateWorking && l.monitor.policy.Signals.TurnStarts != harness.TurnStartsReported {
		l.userSubmit = false
	}
	if l.run != nil {
		l.stoppedAfterNotification = l.run.startedByNotification()
	}
	l.run = nil
}

func (l *lane) inNotificationRunLocked() bool {
	return l.run != nil && l.run.startedByNotification()
}

func (l *lane) notificationKeepsTurnLocked() bool {
	return l.run != nil && l.run.notification.keepTurn
}

func (l *lane) runStartedAfterLocked(at time.Time) bool {
	return l.run != nil && l.run.startedAt.After(at)
}

func (l *lane) stopFollowsNotificationLocked() bool {
	if l.run != nil {
		return l.run.startedByNotification()
	}
	return l.stoppedAfterNotification
}

func (m *Monitor) ReopenInput() {
	if m == nil {
		return
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	m.input.closing = false
}

func (m *Monitor) LatestRun() uint64 {
	if m == nil {
		return 0
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.input.epoch
}

func (l *lane) creditLocked(run *runState) {
	run.credited = true
	l.lastUserRunAt = l.monitor.registry.host.Clock().Wall()
	if open := l.monitor.runs.open; open != nil {
		open.credited = true
	}
}

func (l *lane) currentUserRunLocked() (runRef, bool) {
	if l.run == nil || !l.run.credited {
		return runRef{}, false
	}
	return l.run.ref, true
}

func (m *Monitor) ReportStep(at time.Time) bool {
	if m == nil {
		return false
	}
	m.mu.Lock()
	m.lastStepAt = at
	view := m.viewLocked()
	m.mu.Unlock()
	return m.publish(view)
}

func (m *Monitor) MarkModelRequestStarted(at time.Time) bool {
	if m == nil {
		return false
	}
	m.mu.Lock()
	if at.IsZero() || !at.After(m.lastModelRequestAt) {
		m.mu.Unlock()
		return false
	}
	m.lastModelRequestAt = at
	view := m.viewLocked()
	m.mu.Unlock()
	return m.publish(view)
}
