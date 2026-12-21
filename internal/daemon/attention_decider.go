package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/brout/decision"
)

// The Standard tier answered the supervisor's eval (seed s-56bgcw, C54) in at most 5.9 s on Claude sonnet (108 calls, median 4.1 s) and 10.1 s on Codex gpt-5.6-terra (78 calls, median 4.9 s).
const attentionHeadlessTimeout = 30 * time.Second

const attentionVerdictSchema = `{"type":"object","properties":{"verdict":{"type":"string","enum":["OPEN","QUIET","FINISHED"]},"label":{"type":["string","null"],"enum":["unread report","asks you","nothing wakes it","stuck wait","finished",null]},"reason":{"type":"string"}},"required":["verdict","label","reason"],"additionalProperties":false}`

func (d *Daemon) attentionSupervisor(session protocol.SessionID, agent protocol.SessionAgent) attention.Supervisor {
	s := attention.Supervisor{RulesOnly: !d.on(setting.AttentionSupervisor), Headless: func(ctx context.Context, f attention.Facts) (attention.Verdict, error) {
		return d.attentionHeadless(ctx, session, agent, f)
	}}
	if d.broutDecides() {
		s.Brout = func(ctx context.Context, f attention.Facts) (attention.Verdict, error) {
			return d.attentionBrout(ctx, session, f)
		}
	} else if unavailable := d.broutUnavailableReason(); unavailable != "" {
		d.retryFailedBroutLoad()
		s.Brout = func(context.Context, attention.Facts) (attention.Verdict, error) {
			return attention.Verdict{Failure: attention.FailureUnavailable}, errors.New(unavailable)
		}
	}
	return s
}

type broutVerdict struct {
	choice string
	kind   attention.Kind
	flag   string
}

var broutVerdicts = []broutVerdict{{"OPEN", attention.Open, "open"}, {"QUIET", attention.Quiet, "quiet"}, {"FINISHED", attention.Finished, "finished"}}

type broutLabel struct {
	label attention.Label
	flag  string
}

var broutLabels = []broutLabel{
	{attention.LabelUnreadReport, "unread_report"},
	{attention.LabelAsksYou, "asks_you"},
	{attention.LabelNothingWakesIt, "nothing_wakes_it"},
	{attention.LabelStuckWait, "stuck_wait"},
}

func attentionOptionText(flag string) string {
	return prompts.RenderText("attention", "option", prompts.Values{flag: "true"})
}

var attentionQuestions = sync.OnceValue(func() map[string]decision.Question {
	jsonText := func(text string) json.RawMessage {
		encoded, _ := json.Marshal(text)
		return encoded
	}
	verdicts := make([]decision.Option, len(broutVerdicts))
	for i, v := range broutVerdicts {
		verdicts[i] = decision.Option{Name: v.choice, Description: jsonText(attentionOptionText(v.flag))}
	}
	labels := make([]decision.Option, len(broutLabels))
	for i, l := range broutLabels {
		labels[i] = decision.Option{Name: string(l.label), Description: jsonText(attentionOptionText(l.flag))}
	}
	return map[string]decision.Question{
		"verdict": {Type: decision.Choice, Instructions: jsonText(prompts.RenderText("attention", "typesafe-verdict", nil)), Choices: verdicts},
		"label":   {Type: decision.Choice, Instructions: jsonText(prompts.RenderText("attention", "typesafe-label", nil)), Choices: labels},
	}
})

const broutHarness = "brout"

func (d *Daemon) attentionBrout(ctx context.Context, session protocol.SessionID, f attention.Facts) (attention.Verdict, error) {
	state, _ := json.Marshal(f)
	started := d.clock.Now()
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	var spent atomic.Bool
	budget := d.clock.AfterFunc(BroutRequestTimer, broutRequestBudget, func() {
		spent.Store(true)
		cancel()
	})
	defer budget.Stop()
	answer, attempts, err := d.home.brout.Decide(ctx, decision.Request{State: state, Questions: attentionQuestions()})
	outcome := headlessOutcome(ctx, err)
	if err != nil && spent.Load() {
		err = &decision.Error{Type: "unavailable", Message: fmt.Sprintf("no routing model answered within %s", broutRequestBudget)}
		attempts = nil
		outcome = protocol.ModelCallOutcomeLimit
	}
	made := d.modelCall(headless.TaskAttentionSupervisor, broutHarness, session, started, d.clock.Now().Sub(started), answer.Model,
		harness.OneShotResult{Usage: harness.OneShotUsage{In: answer.Usage.InputTokens, Out: answer.Usage.OutputTokens}}, outcome)
	d.keepModelCall(d.profileOfSession(session), made)
	cost := attention.CostOf(made)
	if err != nil {
		return attention.Verdict{Failure: broutFailure(err), Cost: cost}, broutError(err, attempts)
	}
	verdict, ok := attentionVerdictFrom(answer)
	if !ok {
		return attention.Verdict{Failure: attention.FailureUnusableAnswer, Cost: cost}, fmt.Errorf("%s answered verdict %s and label %s, not a choice attn offered",
			answer.Model, choiceOf(answer.Answers["verdict"]), choiceOf(answer.Answers["label"]))
	}
	verdict.Cost = cost
	return verdict, nil
}

func broutFailure(err error) attention.Failure {
	if failure, ok := errors.AsType[*decision.Error](err); ok && failure.Type != "unavailable" && failure.Type != "canceled" {
		return attention.FailureRejected
	}
	return attention.FailureUnavailable
}

func choiceOf(answer decision.Answer) string {
	if answer.Choice == nil {
		return "none"
	}
	return strconv.Quote(*answer.Choice)
}

func attentionVerdictFrom(answer decision.Response) (attention.Verdict, bool) {
	given := answer.Answers["verdict"]
	at := slices.IndexFunc(broutVerdicts, func(v broutVerdict) bool { return given.Choice != nil && *given.Choice == v.choice })
	if at < 0 {
		return attention.Verdict{}, false
	}
	chosen := broutVerdicts[at]
	verdict := attention.Verdict{Kind: chosen.kind, Decider: "brout/" + answer.Model, Reason: attentionOptionText(chosen.flag), Probabilities: given.Probabilities}
	switch chosen.kind {
	case attention.Finished:
		verdict.Label = attention.LabelFinished
	case attention.Open:
		label := answer.Answers["label"]
		at := slices.IndexFunc(broutLabels, func(l broutLabel) bool { return label.Choice != nil && *label.Choice == string(l.label) })
		if at < 0 {
			return attention.Verdict{}, false
		}
		verdict.Label, verdict.Reason = broutLabels[at].label, attentionOptionText(broutLabels[at].flag)
	}
	return verdict, true
}

func (d *Daemon) attentionHeadless(ctx context.Context, session protocol.SessionID, agent protocol.SessionAgent, f attention.Facts) (attention.Verdict, error) {
	id, _ := d.classifierHarness(agent)
	call, err := d.headless(headless.TaskAttentionSupervisor, id, session)
	if errors.Is(err, headless.ErrRefused) {
		return attention.Verdict{Failure: attention.FailureHeadlessOff}, fmt.Errorf("headless tasks off")
	}
	failed := func(err error) (attention.Verdict, error) {
		return attention.Verdict{Failure: attention.FailureHarness}, err
	}
	if err != nil {
		return failed(err)
	}
	workDir, err := headlessScratchCwd()
	if err != nil {
		return failed(err)
	}
	facts, err := json.MarshalIndent(f, "", "  ")
	if err != nil {
		return failed(err)
	}
	ctx, cancel := context.WithTimeout(ctx, attentionHeadlessTimeout)
	defer cancel()
	standard := d.factsOrNone(id, harness.Terminal).Tiers[modeltiers.Standard]
	choice := harness.ModelChoice{Model: d.resolveTierModel(ctx, call.profile, id, modeltiers.Standard, "", standard.Model), Effort: standard.Effort}
	result, made, err := call.run(ctx, harness.OneShotRequest{
		Model:  choice.Model,
		Effort: choice.Effort,
		Input:  prompts.RenderText("attention", "supervisor", prompts.Values{"facts": string(facts)}),
		Dir:    workDir,
		Bound:  harness.Bound{MaxTurns: classifier.MaxTurns},
		Schema: json.RawMessage(attentionVerdictSchema),
	})
	cost := attention.CostOf(made)
	if err != nil {
		if output := strings.TrimSpace(result.FailureOutput); output != "" {
			err = fmt.Errorf("%w\n%s", err, output)
		}
		return attention.Verdict{Failure: attention.FailureHarness, Cost: cost}, err
	}
	model := choice.Model
	if model == "" {
		model = id
	}
	verdict, ok := parseAttentionVerdict(result.Structured, result.Text)
	if !ok {
		return attention.Verdict{Failure: attention.FailureUnusableAnswer, Cost: cost}, fmt.Errorf("unusable answer from headless/%s", model)
	}
	verdict.Decider = "headless/" + model
	verdict.Cost = cost
	return verdict, nil
}

func parseAttentionVerdict(structured json.RawMessage, text string) (attention.Verdict, bool) {
	answer := []byte(structured)
	if len(answer) == 0 {
		answer = []byte(strings.TrimSpace(text))
	}
	var parsed struct {
		Verdict string          `json:"verdict"`
		Label   attention.Label `json:"label"`
		Reason  string          `json:"reason"`
	}
	if err := json.Unmarshal(answer, &parsed); err != nil {
		return attention.Verdict{}, false
	}
	kinds := map[string]attention.Kind{"OPEN": attention.Open, "QUIET": attention.Quiet, "FINISHED": attention.Finished}
	kind, ok := kinds[parsed.Verdict]
	verdict := attention.Verdict{Kind: kind, Reason: strings.TrimSpace(parsed.Reason)}
	if kind != attention.Quiet && slices.Contains(attention.Labels, parsed.Label) {
		verdict.Label = parsed.Label
	}
	return verdict, ok
}
