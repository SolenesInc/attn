package sessionmonitor

import (
	"context"
	"errors"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/activity"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/transcript"
)

const (
	transcriptPollInterval   = 500 * time.Millisecond
	TranscriptQuietWindow    = 1500 * time.Millisecond
	assistantDedupWindow     = 2 * time.Second
	TranscriptDiscoveryGrace = 2 * time.Second
)

const TranscriptPoll stepclock.Name = "transcript-poll"

type transcriptWatcher struct {
	monitor       *Monitor
	agent         protocol.SessionAgent
	format        transcript.Format
	cwd           string
	startedAt     time.Time
	preferredPath string
	behavior      harness.TranscriptWatcher
	usageTracker  *usageTracker
	stopCh        chan struct{}
	doneCh        chan struct{}
	firstPassed   func()

	mu             sync.RWMutex
	status         protocol.SessionMessageWindowStatus
	detail         string
	transcriptPath string
	window         *transcript.AssistantWindow
}

type AssistantWindow = harness.AssistantWindow

func newTranscriptWatcher(monitor *Monitor, agent protocol.SessionAgent, format transcript.Format, cwd string, startedAt time.Time, behavior harness.TranscriptWatcher) *transcriptWatcher {
	return &transcriptWatcher{
		monitor:   monitor,
		agent:     agent,
		format:    format,
		cwd:       cwd,
		startedAt: startedAt,
		behavior:  behavior,
		stopCh:    make(chan struct{}),
		doneCh:    make(chan struct{}),
		status:    protocol.SessionMessageWindowStatusDiscovering,
		window:    transcript.NewAnnotatableWindow(),
	}
}

func (w *transcriptWatcher) snapshot() AssistantWindow {
	w.mu.RLock()
	defer w.mu.RUnlock()
	messages, report := w.window.Snapshot()
	return AssistantWindow{Status: w.status, Messages: messages, Report: report, Detail: w.detail}
}

func (w *transcriptWatcher) exactPath() string {
	w.mu.RLock()
	defer w.mu.RUnlock()
	if w.status != protocol.SessionMessageWindowStatusReady {
		return ""
	}
	return w.transcriptPath
}

func (w *transcriptWatcher) setStatus(status protocol.SessionMessageWindowStatus, detail string) bool {
	w.mu.Lock()
	defer w.mu.Unlock()
	changed := w.status != status || w.detail != detail
	w.status = status
	w.detail = detail
	return changed
}

func (w *transcriptWatcher) resetSource(status protocol.SessionMessageWindowStatus, path, detail string, omittedPrefix bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.status = status
	w.detail = detail
	w.transcriptPath = path
	w.window = transcript.NewAnnotatableWindow()
	if omittedPrefix {
		w.window.MarkPrefixOmitted()
	}
}

func (w *transcriptWatcher) applyEvents(events []transcript.Event) bool {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.window.Apply(events)
}

func (m *Monitor) sessionState() protocol.SessionState {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.state.State
}

func isDuplicateAssistantEvent(lastContent string, lastAt time.Time, content string, now time.Time) bool {
	return content == lastContent && !lastAt.IsZero() && now.Sub(lastAt) <= assistantDedupWindow
}

func (m *Monitor) transcriptPart(agent protocol.SessionAgent) (harness.Transcript, bool) {
	return harness.As[harness.Transcript](m.registry.host.Adapter(m.Session(), agent))
}

func (w *transcriptWatcher) resolveExactPath() string {
	m := w.monitor
	for _, path := range []string{strings.TrimSpace(w.preferredPath), m.boundConversation().TranscriptPath} {
		if path == "" {
			continue
		}
		agent, lifetime := m.agentLifetime()
		path = m.registry.host.LocateTranscript(harness.ConversationRef{Harness: agent, Lifetime: lifetime, Path: path})
		if _, err := os.Stat(path); err == nil {
			return path
		}
	}
	return ""
}

func (w *transcriptWatcher) discover() string {
	path := w.monitor.registry.host.LocateTranscript(harness.ConversationRef{Harness: w.agent, ID: w.monitor.boundConversation().NativeID})
	if path == "" {
		return ""
	}
	if _, err := os.Stat(path); err != nil {
		return ""
	}
	return path
}

func (w *transcriptWatcher) expectsExactPath() bool {
	return strings.TrimSpace(w.preferredPath) != "" || strings.TrimSpace(w.monitor.boundConversation().TranscriptPath) != ""
}

func (w *transcriptWatcher) discoveryDeadline(now time.Time) time.Time {
	if w.expectsExactPath() {
		return now.Add(TranscriptDiscoveryGrace)
	}
	return now
}

func watcherStopped(w *transcriptWatcher) bool {
	select {
	case <-w.doneCh:
		return true
	default:
		return false
	}
}

func (m *Monitor) EnsureTranscriptWatcher(transcriptPath string) {
	m.startTranscriptWatcher(transcriptPath, false)
}

// transcriptBootstrapBytes is how much of a transcript's tail a new watcher reads back: 256 KiB, as both transcript harnesses asked.
const transcriptBootstrapBytes = 256 * 1024

func (m *Monitor) StartTranscriptWatcher(transcriptPath string) {
	m.startTranscriptWatcher(transcriptPath, true)
}

func (w *transcriptWatcher) follows(agent protocol.SessionAgent, preferredPath string) bool {
	return w != nil && w.agent == agent && w.preferredPath == preferredPath && !watcherStopped(w)
}

func (m *Monitor) startTranscriptWatcher(transcriptPath string, replaceCurrent bool) {
	if m == nil {
		return
	}
	m.mu.Lock()
	agent, cwd, startedAt := m.agent, m.directory, m.startedAt
	m.mu.Unlock()
	part, ok := m.transcriptPart(agent)
	if !ok {
		return
	}
	behavior := part.Watcher()
	if behavior == nil {
		return
	}
	if startedAt.IsZero() {
		startedAt = m.registry.host.Clock().Wall()
	}
	m.mu.Lock()
	if m.usageClosed || m.usageDrains > 0 {
		m.mu.Unlock()
		return
	}
	preferredPath := strings.TrimSpace(transcriptPath)
	if !replaceCurrent && m.transcriptWatch.follows(agent, preferredPath) {
		m.mu.Unlock()
		return
	}
	watcher := newTranscriptWatcher(m, agent, part.Format(), cwd, startedAt, behavior)
	watcher.preferredPath = preferredPath

	predecessorDone := m.lastWatcherDone
	watcher.firstPassed = m.registry.host.Clock().Hold()
	if !m.registry.host.Go("runTranscriptWatcher", func() { watcher.run(predecessorDone) }) {
		watcher.firstPassed()
		m.mu.Unlock()
		return
	}
	m.lastWatcherDone = watcher.doneCh
	m.beginUsageRunLocked()
	previous := m.transcriptWatch
	m.transcriptWatch = watcher
	label := m.label
	m.mu.Unlock()
	if previous != nil {
		close(previous.stopCh)
	}
	m.logf("transcript watcher: started session=%s agent=%s cwd=%s", label, agent, cwd)
}

func (w *transcriptWatcher) applyUsageAvailability(batch transcript.FollowBatch) {
	if len(batch.Records) == 0 || w.format.SupportsUsage() {
		return
	}
	for _, event := range batch.Events {
		if event.Kind == transcript.EventKindAssistant {
			if w.monitor.markCostSource(w.exactPath(), false, true, nil) {
				w.monitor.publishCost()
			}
			break
		}
	}
}

func (m *Monitor) StopTranscriptWatchers() {
	if m == nil {
		return
	}
	m.mu.Lock()
	watcher := m.transcriptWatch
	m.transcriptWatch = nil
	m.mu.Unlock()
	if watcher != nil {
		close(watcher.stopCh)
	}
}

func (r *Registry) StopTranscriptWatchers() {
	monitors := r.each()
	for _, m := range monitors {
		m.StopTranscriptWatchers()
	}
	for _, m := range monitors {
		m.reconcileDeferredUsage()
	}
}

func (m *Monitor) deferFinalUsage(reconcile func()) {
	m.mu.Lock()
	m.finalUsage = append(m.finalUsage, reconcile)
	m.mu.Unlock()
}

func (m *Monitor) beginUsageRunLocked() {
	m.usageRuns++
	if m.usageIdle == nil {
		m.usageIdle = make(chan struct{})
	}
}

func (m *Monitor) endUsageRun() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.usageRuns--
	if m.usageRuns > 0 {
		return
	}
	close(m.usageIdle)
	m.usageIdle = nil
}

func (m *Monitor) reconcileDeferredUsage() {
	m.mu.Lock()
	reconciles := m.finalUsage
	m.finalUsage = nil
	m.mu.Unlock()
	for _, reconcile := range reconciles {
		reconcile()
	}
}

func (m *Monitor) FinishUsage() {
	m.drainUsage(func(*usageTracker) {})
}

func (m *Monitor) drainUsage(settle func(*usageTracker)) {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.usageDrains++
	watcher, idle := m.transcriptWatch, m.usageIdle
	m.transcriptWatch = nil
	m.mu.Unlock()
	pausepoint.At(pausepoint.TranscriptUsageDraining)
	if watcher != nil {
		close(watcher.stopCh)
	}
	if idle != nil {
		<-idle
	}
	m.reconcileDeferredUsage()
	var tracker *usageTracker
	if watcher != nil {
		tracker = watcher.usageTracker
	}
	settle(tracker)
	m.mu.Lock()
	m.usageDrains--
	m.mu.Unlock()
}

func (m *Monitor) CloseUsage() {
	if m == nil {
		return
	}
	m.refuseUsage()
	m.FinishAndSettleUsage()
}

func (m *Monitor) refuseUsage() {
	m.mu.Lock()
	m.usageClosed = true
	m.mu.Unlock()
}

func (m *Monitor) ReopenUsage() {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.usageClosed = false
	m.mu.Unlock()
}

func (m *Monitor) AssistantWindow(agent protocol.SessionAgent) (AssistantWindow, bool) {
	if m == nil {
		return AssistantWindow{}, false
	}
	m.mu.Lock()
	watcher := m.transcriptWatch
	m.mu.Unlock()
	if watcher == nil || watcher.agent != agent {
		return AssistantWindow{}, false
	}
	return watcher.snapshot(), true
}

func (m *Monitor) LiveTranscriptPath(agent protocol.SessionAgent) string {
	if m == nil {
		return ""
	}
	m.mu.Lock()
	watcher := m.transcriptWatch
	m.mu.Unlock()
	if watcher == nil || watcher.agent != agent {
		return ""
	}
	return watcher.exactPath()
}

func (m *Monitor) transcriptPathFor(path string) string {
	path = strings.TrimSpace(path)
	if path != "" {
		if _, err := os.Stat(path); err == nil {
			return path
		}
	}
	if bound := strings.TrimSpace(m.boundConversation().TranscriptPath); bound != "" {
		if _, err := os.Stat(bound); err == nil {
			return bound
		}
	}
	m.mu.Lock()
	agent := m.agent
	m.mu.Unlock()
	if watched := m.LiveTranscriptPath(agent); watched != "" {
		return watched
	}
	return path
}

func (m *Monitor) ActivityTranscript() string {
	if m == nil {
		return ""
	}
	return m.transcriptPathFor("")
}

func (m *Monitor) TranscriptEvents(cursor string) (activity.Window, error) {
	if m == nil {
		return activity.Window{}, errNoActivityTranscript
	}
	path := m.ActivityTranscript()
	if path == "" {
		return activity.Window{}, errNoActivityTranscript
	}
	m.mu.Lock()
	agent := m.agent
	m.mu.Unlock()
	var format transcript.Format
	if part, ok := m.transcriptPart(agent); ok {
		format = part.Format()
	}
	return activity.Read(path, format, cursor)
}

func (m *Monitor) TranscriptHead() (string, error) {
	if m == nil {
		return "", errNoActivityTranscript
	}
	path := m.ActivityTranscript()
	if path == "" {
		return "", errNoActivityTranscript
	}
	return activity.SeedCursor(path)
}

var errNoActivityTranscript = errors.New("the session has no live transcript")

func (w *transcriptWatcher) run(predecessorDone <-chan struct{}) {
	m := w.monitor
	label := m.Label()
	defer m.endUsageRun()
	var finalMeasureAt time.Time
	defer func() { w.handOverRunsAtExit(finalMeasureAt) }()
	defer close(w.doneCh)

	clock := m.registry.host.Clock()
	poll := startTranscriptPoll(clock, w.firstPassed)
	defer poll.stop()

	if predecessorDone != nil {
		<-predecessorDone
	}

	if w.behavior == nil {
		m.logf("transcript watcher: no behavior configured session=%s agent=%s", label, w.agent)
		return
	}

	var (
		transcriptPath string
		follower       *transcript.Follower
		readFileInfo   os.FileInfo

		lastAssistantAt time.Time
		lastAssistant   string
		unansweredReply time.Time
		assistantSeq    int64
		classifiedSeq   int64
		skipLoggedSeq   int64

		discoveryDeadline = w.discoveryDeadline(clock.Now())
		fallbackAttempted bool
		usageState        = m.sessionState()
	)
	defer func() {
		if w.usageTracker != nil {
			finalMeasureAt = clock.Wall()
			w.usageTracker.Reconcile()
		}
	}()

	for pass := 0; ; pass++ {
		if pass > 0 {
			poll.finishPass()
			select {
			case <-w.stopCh:
				m.logf("transcript watcher: stopped session=%s", label)
				return
			case <-m.registry.host.Done():
				if w.usageTracker != nil {
					m.deferFinalUsage(w.usageTracker.Reconcile)
					w.usageTracker = nil
				}
				return
			case done := <-poll.passes:
				poll.take(done)
			}
		}

		passStartedAt := clock.Wall()
		sessionState := m.sessionState()
		usageSettled := usageState == protocol.SessionStateWorking && sessionState != protocol.SessionStateWorking
		usageState = sessionState
		windowChanged := false

		if transcriptPath == "" {
			transcriptPath = w.resolveExactPath()
			if transcriptPath == "" && clock.Now().Before(discoveryDeadline) {
				continue
			}
			if transcriptPath == "" && sessionState == protocol.SessionStateLaunching {
				continue
			}
			if transcriptPath == "" && !fallbackAttempted {
				fallbackAttempted = true
				transcriptPath = w.discover()
			}
			if transcriptPath == "" && w.expectsExactPath() {
				continue
			}
			if transcriptPath == "" {
				if w.setStatus(protocol.SessionMessageWindowStatusUnavailable, "no exact transcript is bound to this live session") {
					m.assistantWindowChanged()
				}
				m.logf("transcript watcher: exact transcript unavailable session=%s agent=%s cwd=%s", label, w.agent, w.cwd)
				return
			}
			info, err := os.Stat(transcriptPath)
			if err != nil {
				m.logf("transcript watcher: transcript stat failed session=%s path=%s err=%v", label, transcriptPath, err)
				w.resetSource(protocol.SessionMessageWindowStatusUnavailable, "", "the exact live transcript could not be opened", false)
				m.assistantWindowChanged()
				return
			}
			startOffset := info.Size()
			bootstrapBytes := int64(transcriptBootstrapBytes)
			if bootstrapBytes > 0 && info.Size() > bootstrapBytes {
				startOffset = info.Size() - bootstrapBytes
			} else if bootstrapBytes > 0 {
				startOffset = 0
			}
			follower, err = transcript.NewFollower(transcriptPath, w.format, startOffset)
			if err != nil {
				m.logf("transcript watcher: follower init failed session=%s path=%s err=%v", label, transcriptPath, err)
				w.resetSource(protocol.SessionMessageWindowStatusUnavailable, "", "the exact live transcript could not be read", false)
				m.assistantWindowChanged()
				return
			}
			w.resetSource(protocol.SessionMessageWindowStatusReady, transcriptPath, "", startOffset > 0)
			windowChanged = true
			fallbackAttempted = false
			w.usageTracker = newUsageTracker(w, transcriptPath)
			m.logf("transcript watcher: transcript discovered session=%s path=%s offset=%d", label, transcriptPath, startOffset)
		}

		info, err := os.Stat(transcriptPath)
		if err != nil {
			m.logf("transcript watcher: transcript unavailable, rediscovering session=%s path=%s err=%v", label, transcriptPath, err)
			w.resetSource(protocol.SessionMessageWindowStatusUnavailable, "", "the exact live transcript became unavailable", false)
			m.assistantWindowChanged()
			transcriptPath = ""
			follower = nil
			w.usageTracker = nil
			readFileInfo = nil
			discoveryDeadline = w.discoveryDeadline(clock.Now())
			fallbackAttempted = false
			continue
		}

		transcriptMoved := readFileInfo == nil ||
			info.Size() != readFileInfo.Size() ||
			!info.ModTime().Equal(readFileInfo.ModTime()) ||
			!os.SameFile(info, readFileInfo)
		if follower != nil && transcriptMoved {
			batch, readErr := follower.Read()
			if errors.Is(readErr, transcript.ErrCursorMismatch) || errors.Is(readErr, transcript.ErrCursorPastEnd) {
				m.logf("transcript watcher: transcript replaced session=%s path=%s", label, transcriptPath)
				w.resetSource(protocol.SessionMessageWindowStatusUnavailable, "", "the exact live transcript was replaced", false)
				m.assistantWindowChanged()
				return
			}
			if readErr != nil {
				m.logf("transcript watcher: read delta error session=%s path=%s err=%v", label, transcriptPath, readErr)
				w.resetSource(protocol.SessionMessageWindowStatusUnavailable, "", "the exact live transcript could not be read", false)
				m.assistantWindowChanged()
				return
			}

			for _, record := range batch.Records {
				if len(record.Raw) == 0 {
					continue
				}
				now := clock.Wall()

				lineResult := w.behavior.HandleLine(record.Raw)
				if lineResult.Log != "" {
					m.logf("%s session=%s", lineResult.Log, label)
				}
				if lineResult.Title != "" {
					m.ReportHarnessTitle(lineResult.Title)
				}
				if lineResult.Aborted {
					if skip, reason := staleTranscriptAbort(lineResult.AbortAt, w.startedAt); skip {
						m.logf("transcript watcher: ignoring turn abort session=%s reason=%s abort_at=%s", label, reason, lineResult.AbortAt.Format(time.RFC3339Nano))
					} else {
						m.RecordTurnAborted(lineResult.AbortDetail, lineResult.AbortAt, now)
						classifiedSeq = assistantSeq
					}
				}

				for _, event := range record.Events {
					if event.Kind == transcript.EventKindUser {
						unansweredReply = time.Time{}
					}
					if event.Kind != transcript.EventKindAssistant || strings.TrimSpace(event.Text) == "" {
						continue
					}
					unansweredReply = protocol.Timestamp(event.Timestamp).Time()
					content := event.Text
					if w.behavior.DeduplicateAssistantEvents() &&
						isDuplicateAssistantEvent(lastAssistant, lastAssistantAt, content, clock.Now()) {
						continue
					}
					assistantSeq++
					lastAssistant = content
					lastAssistantAt = clock.Now()
					logMsg := content
					if len(logMsg) > 120 {
						logMsg = logMsg[:120] + "..."
					}
					m.logf("transcript watcher: assistant event session=%s seq=%d chars=%d preview=%q", label, assistantSeq, len(content), logMsg)
				}
			}
			windowChanged = w.applyEvents(batch.Events) || windowChanged
			w.applyUsageAvailability(batch)
			if w.usageTracker != nil {
				w.usageTracker.Reconcile()
			}
			readFileInfo = info
		}
		if windowChanged {
			m.assistantWindowChanged()
		}
		if usageSettled && w.usageTracker != nil {
			w.usageTracker.Reconcile()
		}
		if w.usageTracker != nil {
			m.handOverEndedRuns(passStartedAt, false)
		} else {
			m.handOverEndedRuns(time.Time{}, true)
		}

		unjudged := m.unjudgedReplies()
		owed := unjudged.Include(unansweredReply)
		quietSince := w.behavior.QuietSince(lastAssistantAt)
		if owed {
			quietSince = lastAssistantAt
		}
		if assistantSeq > classifiedSeq &&
			!lastAssistantAt.IsZero() &&
			!quietSince.IsZero() &&
			clock.Now().Sub(quietSince) >= TranscriptQuietWindow {
			current := m.sessionState()
			if owed && !settledState(current) {
				continue
			}
			if skip, reason := w.behavior.SkipClassification(current, m.lastSeen(), clock.Wall()); skip && !owed {
				if strings.TrimSpace(reason) == "" {
					reason = "transcript watcher: skipping classification"
				}
				if assistantSeq > skipLoggedSeq {
					skipLoggedSeq = assistantSeq
					m.logf("%s session=%s seq=%d state=%s", reason, label, assistantSeq, current)
				}
				continue
			}

			classifiedSeq = assistantSeq
			m.logf(
				"transcript watcher: quiet window reached session=%s seq=%d transcript=%s quiet_since=%s",
				label,
				assistantSeq,
				transcriptPath,
				quietSince.Format(time.RFC3339Nano),
			)
			path := transcriptPath
			ctx, classified := m.registry.host.Clock().HoldUnder(context.Background())
			if !m.registry.host.Go("classifySessionState", func() {
				defer classified()
				m.classifyTranscript(ctx, path, StopClassification{}, unjudged)
			}) {
				classified()
			}
		}
	}
}

func (w *transcriptWatcher) handOverRunsAtExit(measuredFrom time.Time) {
	m := w.monitor
	select {
	case <-m.registry.host.Done():
		return
	default:
	}
	m.mu.Lock()
	successor := m.transcriptWatch
	runs := m.takeEndedRunsLocked(measuredFrom, successor == nil || watcherStopped(successor))
	m.mu.Unlock()
	m.reportRuns(runs)
}

func staleTranscriptAbort(abortAt, sessionStartedAt time.Time) (bool, string) {
	if abortAt.IsZero() {
		return true, "undated"
	}
	if !sessionStartedAt.IsZero() && abortAt.Before(sessionStartedAt) {
		return true, "predates session"
	}
	return false, ""
}

func (m *Monitor) boundConversation() ConversationObservation {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.conversationInput.ConversationObservation
}

func (m *Monitor) lastSeen() string {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.touchedAt.IsZero() {
		return ""
	}
	return string(protocol.NewTimestamp(m.touchedAt))
}

func (m *Monitor) assistantWindowChanged() {
	m.mu.Lock()
	m.windowRevision++
	view := m.viewLocked()
	m.mu.Unlock()
	m.publish(view)
}

func (m *Monitor) agentLifetime() (string, harness.Lifetime) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return string(m.agent), m.lifetime
}
