package daemon

import (
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func (h monitorHost) RunEnded(m *sessionmonitor.Monitor, run sessionmonitor.Run) {
	d := h.daemon
	session := m.Session()
	captured := d.analyticsCapturedSince(run.StartedAt)
	if run.Notice == nil && !captured {
		return
	}
	props := d.runProps(session, run)
	if run.Notice != nil {
		d.keepNoticeRun(session, run, props)
	}
	if !captured {
		return
	}
	if err := d.appendAnalyticsAt(analytics.StreamRun, "run", string(session), run.EndedAt, props); err != nil {
		d.logf("analytics: %v", err)
	}
}

type runTokens struct {
	Input      int64 `json:"input"`
	Output     int64 `json:"output"`
	CacheRead  int64 `json:"cache_read"`
	CacheWrite int64 `json:"cache_write"`
}

func (e harnessEvents) ModelCalled(session protocol.SessionID, at time.Time, call harness.ModelCall) {
	d := e.daemon
	if !d.analyticsCapturedSince(at.Add(-call.Took)) {
		return
	}
	props := agentModelCallProps{
		Model: call.Provider + "/" + call.Model, Attempt: call.Attempt, Outcome: agentModelCallFailed, DurationMs: call.Took.Milliseconds(),
		Tokens: runTokens{Input: call.Usage.InputTokens, Output: call.Usage.OutputTokens, CacheRead: call.Usage.CacheReadInputTokens, CacheWrite: call.Usage.CacheWrite5mInputTokens},
	}
	if call.Answered {
		props.Outcome = agentModelCallAnswered
	}
	if call.FirstToken != nil {
		props.FirstTokenMs = protocol.Ptr(call.FirstToken.Milliseconds())
	}
	if traits := d.sessionTraits(session); traits != nil {
		props.Harness = traits.Harness
	}
	ledger := sessioncost.Ledger{}
	ledger.Add(sessioncost.RequestLedgerKey(call.Model, sessioncost.PurposeAgent, call.Usage), call.Usage)
	if usd, known, _ := sessioncost.Price(ledger, d.settingValues()); known {
		props.USD = &usd
	}
	if err := d.appendAnalyticsAt(analytics.StreamRun, "agent_model_call", string(session), at, props); err != nil {
		d.logf("analytics: %v", err)
	}
}

type agentModelCallOutcome string

const (
	agentModelCallAnswered agentModelCallOutcome = "answered"
	agentModelCallFailed   agentModelCallOutcome = "failed"
)

type agentModelCallProps struct {
	Harness      string                `json:"harness"`
	Model        string                `json:"model"`
	Attempt      int                   `json:"attempt"`
	Outcome      agentModelCallOutcome `json:"outcome"`
	DurationMs   int64                 `json:"duration_ms"`
	FirstTokenMs *int64                `json:"first_token_ms,omitempty"`
	Tokens       runTokens             `json:"tokens"`
	USD          *float64              `json:"usd,omitempty"`
}

type runProps struct {
	StartedBy        sessionmonitor.RunStart       `json:"started_by"`
	NoticeKind       protocol.SupervisorNoticeKind `json:"notice_kind,omitempty"`
	NoticeCheckpoint string                        `json:"notice_checkpoint,omitempty"`
	NoticeVerdictAt  string                        `json:"notice_verdict_at,omitempty"`
	NoticeAbout      protocol.SessionID            `json:"notice_about,omitempty"`
	DurationMs       int64                         `json:"duration_ms"`
	Ended            sessionmonitor.RunEnd         `json:"ended"`
	OpenedTurn       bool                          `json:"opened_turn"`
	QuietStop        bool                          `json:"quiet_stop"`
	TurnRequested    bool                          `json:"turn_requested"`
	TurnAfterStop    sessionmonitor.TurnAfterStop  `json:"turn_after_stop"`
	UserInputMs      *int64                        `json:"user_input_ms,omitempty"`
	Approvals        int                           `json:"approvals"`
	Usage            sessionmonitor.RunUsage       `json:"usage"`
	Tokens           *runTokens                    `json:"tokens,omitempty"`
	USD              *float64                      `json:"usd,omitempty"`
	Session          *analytics.SessionTraits      `json:"session,omitempty"`
	BotChat          *botChatProps                 `json:"bot_chat,omitempty"`
}

func (d *Daemon) runProps(session protocol.SessionID, run sessionmonitor.Run) runProps {
	props := runProps{
		StartedBy:     run.StartedBy,
		DurationMs:    run.EndedAt.Sub(run.StartedAt).Milliseconds(),
		Ended:         run.Ended,
		OpenedTurn:    run.OpenedTurn,
		QuietStop:     run.QuietStop,
		TurnRequested: run.TurnRequested,
		TurnAfterStop: run.TurnAfterStop,
		Approvals:     run.Approvals,
		Usage:         run.Usage,
		BotChat:       d.botChatProps(session, run),
	}
	if notice := run.Notice; notice != nil {
		props.NoticeKind, props.NoticeCheckpoint, props.NoticeVerdictAt, props.NoticeAbout = notice.Kind, notice.Checkpoint, notice.VerdictAt, notice.About
	}
	if !run.UserInputAt.IsZero() {
		props.UserInputMs = protocol.Ptr(run.UserInputAt.Sub(run.StartedAt).Milliseconds())
	}
	if traits := d.sessionTraits(session); traits != nil {
		traits.State = ""
		props.Session = traits
	}
	if run.Usage != sessionmonitor.RunUsageKnown {
		return props
	}
	var tokens runTokens
	for _, usage := range run.Tokens {
		tokens.Input += usage.InputTokens
		tokens.Output += usage.OutputTokens
		tokens.CacheRead += usage.CacheReadInputTokens
		tokens.CacheWrite += usage.CacheWrite5mInputTokens + usage.CacheWrite1hInputTokens + usage.UnclassifiedCacheWriteTokens
	}
	props.Tokens = &tokens
	if usd, known, _ := sessioncost.Price(run.Tokens, d.settingValues()); known {
		props.USD = &usd
	}
	return props
}
