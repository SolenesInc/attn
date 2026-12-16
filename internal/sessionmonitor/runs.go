package sessionmonitor

import (
	"errors"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/statetrace"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/transcript"
)

// 11% of 4,234 Claude turns on oma ran past 20 minutes, 2026-11-14 to 2026-12-06 (turn_duration in ~/.claude/projects).
const OvertimeAfter = 20 * time.Minute

const OvertimeTimer stepclock.Name = "run-overtime"

const OvertimeRanLong = "ran_long"

type Overtime struct {
	Since time.Time
}

func (o Overtime) Began() bool { return !o.Since.IsZero() }

type RunStart string

const (
	RunStartUser       RunStart = "user"
	RunStartRing       RunStart = "ring"
	RunStartSupervisor RunStart = "supervisor"
	RunStartLaunch     RunStart = "launch"
	RunStartAgent      RunStart = "agent"
)

type RunUsage string

const (
	RunUsageKnown       RunUsage = "known"
	RunUsageUnavailable RunUsage = "unavailable"
	RunUsageIncomplete  RunUsage = "incomplete"
)

type RunEnd string

const RunEndClosed RunEnd = "closed"

type TurnAfterStop string

const (
	TurnAfterStopOwed    TurnAfterStop = "owed"
	TurnAfterStopSnoozed TurnAfterStop = "snoozed"
	TurnAfterStopNone    TurnAfterStop = "none"
)

var ErrRunMessageUnavailable = errors.New("the harness reported no answer and the session has no transcript")

type Run struct {
	StartedBy     RunStart
	Notice        *protocol.SupervisorNotice
	StartedAt     time.Time
	EndedAt       time.Time
	Ended         RunEnd
	OpenedTurn    bool
	QuietStop     bool
	TurnRequested bool
	TurnAfterStop TurnAfterStop
	Answer        *string
	UserInputAt   time.Time
	Approvals     int
	Usage         RunUsage
	Tokens        sessioncost.Ledger
}

type trackedRun struct {
	Run
	number         uint64
	answersCapture bool
	startKnown     bool
	credited       bool
	costAtStart    map[string]*sessioncost.Source
	awaitsBaseline bool
}

type runStop struct {
	openedTurn bool
	quiet      bool
}

type runRecorder struct {
	open              *trackedRun
	ended             []trackedRun
	unreadStop        time.Time
	started           uint64
	captureRun        uint64
	captureNextPrompt bool
	userStop          bool
	overtime          Overtime
	overtimeTimer     stepclock.Timer
}

func (r *runState) start() RunStart {
	switch {
	case r.credited:
		return RunStartUser
	case r.notification.source == InboxRing && r.notification.notice != nil:
		return RunStartSupervisor
	case r.notification.source == InboxRing:
		return RunStartRing
	case r.launch:
		return RunStartLaunch
	default:
		return RunStartAgent
	}
}

func (m *Monitor) observeRunLocked(previous protocol.SessionState, cause Cause, stop runStop, now time.Time) []Run {
	phase, open := m.state.State, m.runs.open
	if RunsIn(previous) && !RunsIn(phase) {
		m.runs.unreadStop = now
	}
	m.followStateForOvertimeLocked()
	switch {
	case phase == protocol.SessionStateWorking && open == nil:
		m.runs.userStop = false
		_, recovered := cause.(StartupRecovery)
		if recovered || RunsIn(previous) || m.input.run == nil {
			return nil
		}
		m.runs.started++
		m.runs.open = &trackedRun{Run: Run{StartedAt: now}, number: m.runs.started, answersCapture: m.runs.started == m.runs.captureRun, startKnown: m.input.run.prompted || !m.runStartInFlightLocked(), costAtStart: m.cost, awaitsBaseline: !m.runs.unreadStop.IsZero()}
		m.runs.open.startedBy(m.input.run)
	case open == nil, phase == protocol.SessionStateWorking:
	case phase == protocol.SessionStatePendingApproval:
		if previous != protocol.SessionStatePendingApproval {
			open.Approvals++
		}
	default:
		open.EndedAt, open.Ended, open.OpenedTurn = now, RunEnd(phase), stop.openedTurn
		open.QuietStop, open.TurnAfterStop = stop.quiet, m.turnAfterStopLocked(now)
		m.runs.userStop = open.StartedBy == RunStartUser || open.credited
		if open.answersCapture {
			m.markCaptureReplyLocked()
		}
		m.runs.open = nil
		m.runs.ended = append(m.runs.ended, *open)
		if watcher := m.transcriptWatch; watcher == nil || watcherStopped(watcher) {
			return m.takeEndedRunsLocked(time.Time{}, true)
		}
	}
	return nil
}

func RunsIn(state protocol.SessionState) bool {
	return state == protocol.SessionStateWorking || state == protocol.SessionStatePendingApproval
}

func (m *Monitor) followStateForOvertimeLocked() {
	switch {
	case !RunsIn(m.state.State):
		m.endOvertimeLocked()
	case m.runs.overtimeTimer == nil && !m.runs.overtime.Began():
		m.armOvertimeLocked()
	}
}

func (m *Monitor) armOvertimeLocked() {
	host := m.registry.host
	m.runs.overtimeTimer = host.Clock().AfterFunc(OvertimeTimer, OvertimeAfter, func() {
		host.Do(string(OvertimeTimer), m.enterOvertime)
	})
}

func (m *Monitor) endOvertimeLocked() {
	if m.runs.overtimeTimer != nil {
		m.runs.overtimeTimer.Stop()
		m.runs.overtimeTimer = nil
	}
	m.runs.overtime = Overtime{}
}

func (m *Monitor) enterOvertime() {
	m.mu.Lock()
	if m.stopped || !RunsIn(m.state.State) || m.runs.overtime.Began() {
		m.mu.Unlock()
		return
	}
	m.runs.overtime = Overtime{Since: m.registry.host.Clock().Now()}
	view := m.viewLocked()
	m.mu.Unlock()
	m.Trace(statetrace.Observation{Source: "run", Claim: "overtime", Cause: OvertimeRanLong, Detail: "the run passed " + OvertimeAfter.String(), Outcome: statetrace.OutcomeObserved})
	m.publish(view)
}

func (m *Monitor) runStartInFlightLocked() bool {
	return m.input.userSubmit || m.input.placing || m.evidence.InitialPromptOwed
}

func (m *Monitor) heldCaptureAnsweredByNextPromptLocked() {
	if !m.runs.captureNextPrompt {
		return
	}
	m.runs.captureNextPrompt = false
	answering := m.runs.started
	if m.runs.open == nil {
		answering++
	}
	m.captureAnsweredByLocked(answering)
}

func (m *Monitor) captureAnsweredByLocked(run uint64) {
	switch open := m.runs.open; {
	case open != nil && open.number == run:
		open.answersCapture = true
	case m.runs.started < run:
		m.runs.captureRun = run
	case m.runs.started == run:
		m.markCaptureReplyLocked()
	}
}

func (m *Monitor) runSteeredLocked() {
	if open := m.runs.open; open != nil {
		open.startKnown = true
	}
}

func (m *Monitor) runStartedDuringPlacementLocked() {
	if open := m.runs.open; open != nil && m.input.run != nil {
		open.startedBy(m.input.run)
		open.startKnown = true
	}
}

func (m *Monitor) runHeardUserLocked(now time.Time) {
	if open := m.runs.open; open != nil && open.UserInputAt.IsZero() {
		open.UserInputAt = now
	}
}

func (m *Monitor) turnAfterStopLocked(now time.Time) TurnAfterStop {
	switch {
	case m.turnOwedLocked():
		return TurnAfterStopOwed
	case m.turn.SnoozedUntil.After(now):
		return TurnAfterStopSnoozed
	default:
		return TurnAfterStopNone
	}
}

func (m *Monitor) runAskedForTurnLocked(asked bool) {
	if open := m.runs.open; open != nil {
		open.TurnRequested = asked
	}
}

func (m *Monitor) RecordRunAnswer(answer string) {
	if m == nil {
		return
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if open := m.runs.open; open != nil {
		open.Answer = &answer
	}
}

func (m *Monitor) runPromptedLocked() {
	open := m.runs.open
	if open == nil || open.startKnown {
		return
	}
	open.startKnown = true
	open.startedBy(m.input.run)
}

func (run *Run) startedBy(r *runState) {
	run.StartedBy, run.Notice = r.start(), nil
	if run.StartedBy == RunStartSupervisor {
		run.Notice = r.notification.notice
	}
}

func (m *Monitor) takeEndedRunsLocked(measuredFrom time.Time, unmeasured bool) []Run {
	var taken []Run
	kept := m.runs.ended[:0]
	for _, run := range m.runs.ended {
		switch {
		case run.EndedAt.Before(measuredFrom):
			taken = append(taken, run.measured(m.cost))
		case unmeasured:
			run.Usage = RunUsageUnavailable
			taken = append(taken, run.Run)
		default:
			kept = append(kept, run)
		}
	}
	m.runs.ended = kept
	if unmeasured || !m.runs.unreadStop.Before(measuredFrom) {
		return taken
	}
	m.runs.unreadStop = time.Time{}
	if open := m.runs.open; open != nil && open.awaitsBaseline {
		open.costAtStart, open.awaitsBaseline = m.cost, false
	}
	return taken
}

func (run trackedRun) measured(costAtEnd map[string]*sessioncost.Source) Run {
	start := sessioncost.Checkpoint{Sources: run.costAtStart}.Usage()
	end := sessioncost.Checkpoint{Sources: costAtEnd}.Usage()
	measured := run.Run
	measured.Usage = RunUsageKnown
	switch {
	case run.awaitsBaseline:
		measured.Usage = RunUsageIncomplete
		return measured
	case end.UsageUnavailable:
		measured.Usage = RunUsageUnavailable
		return measured
	case end.MeasurementIncomplete:
		measured.Usage = RunUsageIncomplete
		return measured
	}
	tokens, ok := end.Ledger.Since(start.Ledger)
	if !ok {
		measured.Usage = RunUsageIncomplete
		return measured
	}
	measured.Tokens = tokens
	return measured
}

func (m *Monitor) Agent() protocol.SessionAgent {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.agent
}

// Switched makes agent the session's harness, as a chat that switches harness does, once the input being placed with
// the harness it leaves has gone in, so the harness it takes finds that input in the chat.
func (m *Monitor) Switched(agent protocol.SessionAgent) {
	if m == nil {
		return
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.input.placing {
		pausepoint.At(pausepoint.ChatSwitchAwaitsInput)
	}
	m.awaitPlacementLocked()
	m.agent = agent
}

func (m *Monitor) RunLastMessage(run Run, maxChars int) (string, error) {
	if run.Answer != nil {
		message := statemarker.Strip(*run.Answer)
		return message[max(0, len(message)-maxChars):], nil
	}
	path := m.transcriptPathFor("")
	if path == "" {
		return "", ErrRunMessageUnavailable
	}
	message, err := transcript.ExtractLastAssistantMessageBetween(path, maxChars, run.StartedAt, run.EndedAt)
	return statemarker.Strip(message), err
}

func (m *Monitor) EndRunsAtClose() {
	if m == nil {
		return
	}
	m.mu.Lock()
	open := m.runs.open
	if open == nil {
		m.mu.Unlock()
		return
	}
	open.EndedAt, open.Ended, open.TurnAfterStop = time.Now(), RunEndClosed, TurnAfterStopNone
	m.runs.open = nil
	run := open.measured(m.cost)
	m.mu.Unlock()
	m.reportRuns([]Run{run})
}

func (m *Monitor) handOverEndedRuns(measuredFrom time.Time, unmeasured bool) {
	m.mu.Lock()
	runs := m.takeEndedRunsLocked(measuredFrom, unmeasured)
	m.mu.Unlock()
	m.reportRuns(runs)
}

func (m *Monitor) reportRuns(runs []Run) {
	for _, run := range runs {
		m.registry.host.RunEnded(m, run)
	}
}
