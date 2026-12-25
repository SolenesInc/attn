package sessionmonitor

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/statetrace"
	"github.com/victorarias/attn/internal/transcript"
)

type classifyAction int

const (
	classifyApply classifyAction = iota
	classifyReadTranscript
	classifyRunClassifier
	classifySkip
)

type classifyDecision struct {
	action classifyAction
	state  string
	reason string
}

type StopClassification struct {
	Yielded                bool
	RunningBackgroundTasks []string
}

func classifyPreTranscript(transcriptEnabled, classifierEnabled bool, stop StopClassification) classifyDecision {
	switch {
	case stop.Yielded && (!transcriptEnabled || !classifierEnabled):
		return classifyDecision{action: classifySkip, reason: "yield_unjudgeable"}
	case !transcriptEnabled:
		return classifyDecision{action: classifyApply, state: protocol.StateIdle, reason: "transcript_disabled"}
	case !classifierEnabled:
		return classifyDecision{action: classifyApply, state: protocol.StateIdle, reason: "classifier_disabled"}
	default:
		return classifyDecision{action: classifyReadTranscript}
	}
}

func classifyPostTranscript(lastMessage string, err error, stop StopClassification) classifyDecision {
	if err != nil {
		if errors.Is(err, harness.ErrNoNewAssistantTurn) {
			return classifyDecision{action: classifySkip, reason: "no_new_assistant_turn"}
		}
		if stop.Yielded {
			return classifyDecision{action: classifySkip, reason: "yield_transcript_parse_error"}
		}
		return classifyDecision{action: classifyApply, state: protocol.StateUnknown, reason: "transcript_parse_error"}
	}
	if strings.TrimSpace(lastMessage) == "" {
		if stop.Yielded {
			return classifyDecision{action: classifySkip, reason: "yield_empty_message"}
		}
		return classifyDecision{action: classifyApply, state: protocol.StateIdle, reason: "empty_last_message"}
	}
	return classifyDecision{action: classifyRunClassifier}
}

func classifyVerdict(state string, err error, stop StopClassification) classifyDecision {
	if err != nil {
		return classifyDecision{action: classifyApply, state: protocol.StateUnknown, reason: "classifier_error"}
	}
	if state == protocol.StateUnknown {
		return classifyDecision{action: classifyApply, state: protocol.StateUnknown, reason: "classifier_unknown_response"}
	}
	if state == classifier.VerdictParked && !stop.Yielded {
		return classifyDecision{action: classifyApply, state: protocol.StateUnknown, reason: "classifier_parked_without_yield"}
	}
	return classifyDecision{action: classifyApply, state: state, reason: "classifier"}
}

func (m *Monitor) ClassifyStop(ctx context.Context, transcriptPath string, stop StopClassification) {
	m.classifyTranscript(ctx, transcriptPath, stop, harness.UnjudgedReplies{})
}

func (m *Monitor) classifyTranscript(ctx context.Context, transcriptPath string, stop StopClassification, unjudged harness.UnjudgedReplies) {
	if m == nil || !m.current() {
		return
	}
	classificationStartTime := m.registry.host.Clock().Wall()
	label := m.Label()
	m.logf("classifySessionState: starting for session=%s, transcript=%s", label, transcriptPath)
	m.mu.Lock()
	session, agent := m.session, m.agent
	m.mu.Unlock()

	m.recordClassifierStarted(classificationStartTime)

	signals := m.registry.host.Adapter(session, agent).Facts().Signals
	transcriptEnabled, classifierEnabled := signals.StopsReadable, signals.StopsClassified

	decision := classifyPreTranscript(transcriptEnabled, classifierEnabled, stop)
	if decision.action != classifyReadTranscript {
		m.applyClassification(classificationStartTime, classificationStartTime, decision)
		return
	}

	resolvedTranscriptPath := m.transcriptPathFor(transcriptPath)
	if resolvedTranscriptPath != transcriptPath {
		m.logf("classifySessionState: session %s resolved transcript path %q -> %q", label, transcriptPath, resolvedTranscriptPath)
	}

	m.logf("classifySessionState: parsing transcript for session %s", label)
	reply, err := m.takeLastReply(ctx, agent, resolvedTranscriptPath, 500, harness.VerdictAsk{At: classificationStartTime, JudgedTurn: m.classifiedTurnID(), Unjudged: unjudged})
	if err != nil {
		m.logf("classifySessionState: transcript read failed for %s: %v (transcript=%s)", label, err, resolvedTranscriptPath)
	}
	if reply.Turn != "" && err == nil {
		defer m.clearClassifyingTurn(reply.Turn)
	}
	m.classifyReply(classificationStartTime, reply, err, stop)
}

func (m *Monitor) ClassifyMessage(lastMessage string, stop StopClassification) {
	if m == nil || !m.current() {
		return
	}
	classificationStartTime := m.registry.host.Clock().Wall()
	m.recordClassifierStarted(classificationStartTime)
	m.classifyReply(classificationStartTime, harness.AssistantReply{Text: lastMessage}, nil, stop)
}

func (m *Monitor) classifyReply(classificationStartTime time.Time, reply harness.AssistantReply, err error, stop StopClassification) {
	label := m.Label()
	judgedThrough := reply.At
	if judgedThrough.IsZero() {
		judgedThrough = classificationStartTime
	}
	decision := classifyPostTranscript(reply.Text, err, stop)
	if decision.action != classifyRunClassifier {
		m.applyClassification(classificationStartTime, judgedThrough, decision)
		return
	}
	lastMessage := strings.TrimSpace(reply.Text)

	logMsg := lastMessage
	if len(logMsg) > 100 {
		logMsg = logMsg[:100] + "..."
	}
	m.logf("classifySessionState: last message for session %s: %s", label, logMsg)

	classifierInput := lastMessage
	if stop.Yielded {
		classifierInput = classifier.ComposeYieldInput(lastMessage, stop.RunningBackgroundTasks)
	}

	m.mu.Lock()
	session, profile, agent, directory, headlessTasks := m.session, m.profile, m.agent, m.directory, m.policy.Headless
	m.mu.Unlock()
	m.logf("classifySessionState: calling classifier for session %s", label)
	state, err := m.runClassifier(ClassifyRequest{Session: session, Profile: profile, Agent: agent, Directory: directory, Text: classifierInput, Timeout: 30 * time.Second}, headlessTasks)
	if err != nil {
		m.logf("classifySessionState: classifier error for %s: %v", label, err)
	}
	decision = classifyVerdict(state, err, stop)
	if reply.Turn != "" {
		m.finishClassifyingTurn(reply.Turn)
	}
	m.applyClassification(classificationStartTime, judgedThrough, decision)
}

func (m *Monitor) applyClassification(classificationStartTime, judgedThrough time.Time, decision classifyDecision) {
	pausepoint.At(pausepoint.ClassifierVerdictReached)
	label := m.Label()
	if decision.action != classifyApply {
		m.logf("classifySessionState: session=%s no state applied reason=%s", label, decision.reason)
		m.Trace(statetrace.Observation{Source: StateSourceClassifier, Reason: decision.reason, Outcome: statetrace.OutcomeSkipped})
		m.concludeClassification(classificationStartTime, nil, time.Time{})
		return
	}
	m.logf("classifySessionState: session=%s state=%s reason=%s", label, decision.state, decision.reason)
	m.Trace(statetrace.Observation{Source: StateSourceClassifier, Detail: decision.reason, ObservedAt: classificationStartTime, Claim: decision.state, Outcome: statetrace.OutcomeObserved})
	m.concludeClassification(classificationStartTime, classifierVerdictMutation(decision.state, classificationStartTime), judgedThrough)
	pausepoint.At(pausepoint.ClassifierVerdictApplied)
}

func (m *Monitor) runClassifier(request ClassifyRequest, headlessTasks bool) (string, error) {
	if !headlessTasks {
		m.logf("headless task refused (classifier)")
		return ClassifyFromMarker(m.registry.host.Logf, m.Label(), request.Text)
	}
	ctx, cancel := context.WithTimeout(context.Background(), request.Timeout)
	defer cancel()
	return m.registry.host.Classify(ctx, request)
}

func ClassifyFromMarker(logf func(string, ...any), label, text string) (string, error) {
	state, err := statemarker.Parse(text)
	switch {
	case err != nil:
		logf("classifySessionState: session=%s state marker unusable: %v", label, err)
		return protocol.StateUnknown, err
	case state == "":
		return protocol.StateUnknown, headless.Refusal("classifier")
	}
	logf("classifySessionState: session=%s state marker verdict=%s (headless tasks off)", label, state)
	return state, nil
}

func (m *Monitor) takeLastReply(ctx context.Context, agent protocol.SessionAgent, transcriptPath string, maxChars int, ask harness.VerdictAsk) (harness.AssistantReply, error) {
	reply, err := m.lastReply(ctx, agent, transcriptPath, maxChars, ask)
	if err != nil {
		return harness.AssistantReply{}, err
	}
	reply.Turn = strings.TrimSpace(reply.Turn)
	if reply.Turn != "" && !m.beginClassifyingTurn(reply.Turn) {
		return harness.AssistantReply{}, harness.ErrNoNewAssistantTurn
	}
	return reply, nil
}

func (m *Monitor) lastReply(ctx context.Context, agent protocol.SessionAgent, transcriptPath string, maxChars int, ask harness.VerdictAsk) (harness.AssistantReply, error) {
	if part, ok := m.transcriptPart(agent); ok {
		return part.LastAssistant(ctx, transcriptPath, maxChars, ask)
	}
	content, err := transcript.ExtractLastAssistantMessage(transcriptPath, maxChars)
	return harness.AssistantReply{Text: content}, err
}
