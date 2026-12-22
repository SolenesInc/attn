package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

const (
	defaultAutoSettleArmSeconds       = 30
	defaultAutoSettleCountdownSeconds = 15

	autoSettleArmMinSeconds       = 5
	autoSettleArmMaxSeconds       = 3600
	autoSettleCountdownMinSeconds = 3
	autoSettleCountdownMaxSeconds = 600
)

func (d *Daemon) autoSettleSettings() sessionmonitor.AutoSettleSettings {
	if d.store == nil {
		return sessionmonitor.AutoSettleSettings{}
	}
	return sessionmonitor.AutoSettleSettings{
		Enabled:   d.on(setting.AutoSettleEnabled),
		Arm:       resolveAutoSettleSeconds(d.setting(setting.AutoSettleArmSeconds), defaultAutoSettleArmSeconds),
		Countdown: resolveAutoSettleSeconds(d.setting(setting.AutoSettleCountdownSeconds), defaultAutoSettleCountdownSeconds),
	}
}

func resolveAutoSettleSeconds(stored string, fallbackSeconds int) time.Duration {
	if n, err := strconv.Atoi(strings.TrimSpace(stored)); err == nil && n > 0 {
		return time.Duration(n) * time.Second
	}
	return time.Duration(fallbackSeconds) * time.Second
}

func (d *Daemon) answerAutoSettleByUser(sessionID protocol.SessionID) (bool, error) {
	if !d.autoSettleAppliesTo(d.decoratedSession(sessionID)) {
		return false, nil
	}
	result, err := d.monitorCommand(sessionID, "cancel_countdown", time.Time{}, "")
	return result.Applied, err
}

func (d *Daemon) autoSettleAppliesTo(session *protocol.Session) bool {
	return session != nil && d.autoSettleSettings().Enabled && !attention.Excluded(d.attentionInputFor(session))
}

func (d *Daemon) decoratedSession(sessionID protocol.SessionID) *protocol.Session {
	if d.store == nil {
		return nil
	}
	pid, err := d.store.SessionProfileID(sessionID)
	if err != nil {
		return nil
	}
	session := d.profileStore(pid).GetSession(sessionID)
	if session == nil {
		return nil
	}
	return d.sessionForBroadcast(session)
}

func (d *Daemon) cancelAllAutoSettle() {
	for _, m := range d.monitors().each() {
		m.ClearAutoSettle()
	}
}

func (d *Daemon) stopAutoSettleTimers() {
	for _, m := range d.monitors().each() {
		m.StopAutoSettle()
	}
}

func (d *Daemon) armAutoSettleForRunningSessions() {
	if d.store == nil {
		return
	}
	for _, monitor := range d.monitors().each() {
		monitor.ArmAutoSettle()
	}
}

func (d *Daemon) liveStateWithReason(session *protocol.Session) (protocol.SessionState, string) {
	if m := d.sessionMonitor(session.ID); m != nil {
		if view, ok := m.LiveView(session.ID); ok {
			return view.State.V.State, view.State.V.Reason
		}
	}
	if view, ok := d.sessionRuntimeView(session.ID); ok {
		return view.State.V.State, view.State.V.Reason
	}
	return session.State, ""
}

func applyCommittedViewToSession(session *protocol.Session, view sessionmonitor.View) {
	state := view.State.V
	session.State = state.State
	session.StateSince = string(protocol.NewTimestamp(state.Since))
	session.StateUpdatedAt = string(protocol.NewTimestamp(state.Updated))
	session.StateReason = nil
	if sessionmonitor.ResolverOwnedStates[state.State] && state.Reason != "" {
		session.StateReason = protocol.Ptr(state.Reason)
	}
	store.ApplyTurnStamps(session, storeTurnStamps(view.Turn.V))
	if !view.LastModelRequestAt.V.IsZero() {
		session.LastModelRequestAt = protocol.Ptr(string(protocol.NewTimestamp(view.LastModelRequestAt.V)))
	}
	auto := view.AutoSettle.V
	session.AutoSettleDismissArmed = nil
	session.AutoSettleHeld = nil
	session.AutoSettleFiresAt = nil
	if auto.DismissArmed {
		session.AutoSettleDismissArmed = protocol.Ptr(true)
	}
	if auto.Held {
		session.AutoSettleHeld = protocol.Ptr(true)
	}
	if !auto.FiresAt.IsZero() {
		session.AutoSettleFiresAt = protocol.Ptr(auto.FiresAt.UTC().Format(time.RFC3339Nano))
	}
}

func (d *Daemon) decorateSessionWithMonitorState(session *protocol.Session) {
	view, ok := d.committedSessionView(session.ID)
	if !ok {
		session.StateReason = nil
		session.AutoSettleDismissArmed = nil
		session.AutoSettleHeld = nil
		session.AutoSettleFiresAt = nil
		return
	}
	applyCommittedViewToSession(session, view)
}

func (d *Daemon) committedSessionView(session protocol.SessionID) (sessionmonitor.View, bool) {
	return d.monitors().snapshot(session)
}

func (d *Daemon) sessionRuntimeView(session protocol.SessionID) (sessionmonitor.View, bool) {
	if view, ok := d.committedSessionView(session); ok {
		return view, true
	}
	return d.storedMonitorViewIfKnown(session)
}

func (d *Daemon) runClassifier(ctx context.Context, session protocol.SessionID, profile string, agent protocol.SessionAgent, directory, text string, timeout time.Duration) (string, error) {
	id, own := d.classifierHarness(agent)
	if !own {
		directory = ""
	}
	var call headlessCall
	var err error
	if session != "" {
		call, err = d.headless(headless.TaskClassifier, id, session)
	} else {
		call, err = d.headlessForProfile(headless.TaskClassifier, id, profile)
	}
	if err != nil {
		return protocol.StateUnknown, err
	}
	if strings.TrimSpace(text) == "" {
		classifier.DefaultLogger("classifier: empty text, returning idle")
		return protocol.StateIdle, nil
	}
	classifier.DefaultLogger("classifier: input text (%d chars): %q", len(text), text)
	choice := d.classifierChoice(ctx, call.profile, id)
	classifier.DefaultLogger("classifier: calling %s model=%s effort=%s timeout=%d seconds work_dir=%q",
		id, choice.Model, choice.Effort, int(timeout.Seconds()), directory)
	runCtx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	result, err := call.Run(runCtx, harness.OneShotRequest{
		Model:  choice.Model,
		Effort: choice.Effort,
		Input:  classifier.BuildPrompt(text),
		Schema: json.RawMessage(classifier.VerdictSchema),
		Dir:    directory,
		Bound:  harness.Bound{MaxTurns: classifier.MaxTurns},
	})
	if err != nil {
		classifier.DefaultLogger("classifier: %s failed model=%s err=%v output=%s", id, choice.Model, err, classifier.TruncateForLog(result.FailureOutput))
		return protocol.StateUnknown, fmt.Errorf("%s classifier: %w", id, err)
	}
	classifier.DefaultLogger("classifier: %s answered num_turns=%d cost_usd=%.4f structured_output=%s text=%s", id, result.Usage.Turns, result.Usage.CostUSD,
		classifier.TruncateForLog(string(result.Structured)), classifier.TruncateForLog(result.Text))
	state, ok := classifier.ParseVerdictText(result.Text)
	if len(result.Structured) > 0 {
		state, ok = classifier.ParseVerdict(result.Structured)
	}
	if ok {
		return state, nil
	}
	classifier.DefaultLogger("classifier: %s response missing explicit WAITING/DONE verdict, returning unknown", id)
	return protocol.StateUnknown, nil
}

func (d *Daemon) classifierHarness(agent protocol.SessionAgent) (id harness.ID, own bool) {
	if d.answersOneShot(string(agent)) {
		return string(agent), true
	}
	return "claude", false
}

func (d *Daemon) classifierChoice(ctx context.Context, profile string, id harness.ID) harness.ModelChoice {
	env := "ATTN_" + strings.ToUpper(id) + "_CLASSIFIER_"
	choice := harness.ModelChoice{Effort: d.factsOrNone(id, harness.Terminal).Tiers[modeltiers.Light].Effort}
	if effort := strings.TrimSpace(strings.ToLower(os.Getenv(env + "REASONING_EFFORT"))); effort != "" {
		choice.Effort = effort
	}
	choice.Model = d.resolveTierModel(ctx, profile, id, modeltiers.Light, os.Getenv(env+"MODEL"), d.factsOrNone(id, harness.Terminal).Tiers[modeltiers.Light].Model)
	return choice
}

func (d *Daemon) updateEvidence(sessionID protocol.SessionID, unchanged func(*sessionmonitor.Evidence) bool, mutate func(*sessionmonitor.Evidence)) bool {
	if d.store == nil || d.store.Get(sessionID) == nil {
		return false
	}
	return d.sessionMonitor(sessionID).UpdateEvidence(unchanged, mutate)
}

func (d *Daemon) restoreTranscriptWatchers() {
	if d.store == nil || d.ptyBackend == nil {
		return
	}
	live := d.liveSessions(context.Background())
	for _, session := range d.store.List("") {
		if session == nil || session.Agent == protocol.SessionAgentShell {
			continue
		}
		if _, ok := live[session.ID]; !ok {
			continue
		}
		binding := d.store.GetSessionConversation(session.ID)
		if binding.NativeID == "" {
			continue
		}
		d.sessionMonitor(session.ID).StartTranscriptWatcher(binding.TranscriptPath)
	}
}

func (d *Daemon) armPluginDriverSilenceWatch(pluginName string) {
	if d.store == nil {
		return
	}
	for _, run := range d.store.ListAgentDriverRuns(pluginName) {
		d.sessionMonitor(run.SessionID).ArmDriverSilence(run.RunID, pluginName)
	}
}

func (d *Daemon) armPluginDriverSilenceWatchForEveryRun() {
	if d.store == nil {
		return
	}
	for _, run := range d.store.ListPluginDriverRuns() {
		d.sessionMonitor(run.SessionID).ArmDriverSilence(run.RunID, run.PluginName)
	}
}

func (d *Daemon) notePluginDriverReport(sessionID protocol.SessionID) {
	if d.sessionMonitor(sessionID).NoteDriverReport() {
		d.logf("plugin driver silence cleared: session=%s", sessionID)
	}
}

func (d *Daemon) writeTerminalPTY(ctx context.Context, terminal harness.TerminalID, data []byte, source string) error {
	sessionID, shown := d.shownIn(terminal)
	if !shown {
		if d.ptyBackend == nil {
			return errNoPTYBackend
		}
		return d.ptyBackend.Input(ctx, terminal, data)
	}
	return d.monitorInTerminal(terminal, sessionID).WriteInput(ctx, terminal, data, strings.TrimSpace(source))
}

var errNoPTYBackend = errors.New("session has no PTY backend")

func (d *Daemon) endAgentDriverRun(session protocol.SessionID) store.AgentDriverReportCursor {
	ended := d.sessionMonitor(session).EndRun()
	return store.AgentDriverReportCursor{PluginName: ended.Owner, RunID: ended.ID, Seq: ended.Sequence, Route: ended.Route}
}

func (d *Daemon) classifyPluginStop(session *protocol.Session, text string) (string, error) {
	if !headless.Enabled() {
		d.logf("headless task refused (classifier)")
		label := ""
		if session != nil {
			label = string(session.ID)
		}
		return sessionmonitor.ClassifyFromMarker(d.logf, label, text)
	}
	timeout := 30 * time.Second
	ctx, cancel := context.WithTimeout(context.Background(), timeout)
	defer cancel()
	var id protocol.SessionID
	var profile string
	var agent protocol.SessionAgent
	var directory string
	if session != nil {
		id, profile, agent, directory = session.ID, session.ProfileID, session.Agent, session.Directory
	}
	return d.runClassifier(ctx, id, profile, agent, directory, text, timeout)
}

func (d *Daemon) quietNotifications() bool {
	return d.on(setting.QueueQuietNotifications) && d.queueFlowOn()
}

func (d *Daemon) queueFlowOn() bool {
	return d.on(setting.QueueModeEnabled)
}

func (d *Daemon) touchSession(sessionID protocol.SessionID) {
	d.sessionMonitor(sessionID).Touch(d.clock.Wall())
}

func (d *Daemon) syncMonitorConversation(sessionID protocol.SessionID) {
	binding := d.store.GetSessionConversation(sessionID)
	d.sessionMonitor(sessionID).SetConversation(sessionmonitor.ConversationObservation{NativeID: binding.NativeID, TranscriptPath: binding.TranscriptPath})
}
