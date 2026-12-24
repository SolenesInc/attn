package rustvalues

import (
	"encoding/json"
	"errors"
	"fmt"
	"math/rand/v2"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionstate"
)

func TestTheRustDaemonsHarnessPackagesAnswerAsGos(t *testing.T) {
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	askSessionState(ask)
	askAttention(ask)
	askHarness(t, ask)
	askHeadless(t, ask)
	askChats(t, ask)
	Matches(t, "../../rust/attn-harness/testdata/values.json", values)
}

var stateBase = time.Date(2026, 7, 25, 12, 0, 0, 0, time.UTC)

type seenAsked struct {
	Source sessionstate.Source
	Claim  sessionstate.Claim
	Detail string
	At     int64
}

type stateAsked struct {
	Policy                                                             string
	Heartbeat, Status, Process, Event, Verdict                         *seenAsked
	Busy, Moved, BackgroundEnded, PromptIdle, Classifying              *int64
	Reviewer, Turn, EverTurn, Tool, Work, Cron, Compacting, PromptOwed bool
}

func instantOf(ns *int64) time.Time {
	if ns == nil {
		return time.Time{}
	}
	return stateBase.Add(time.Duration(*ns))
}

func (s *seenAsked) observation() *sessionstate.Observation {
	if s == nil {
		return nil
	}
	return &sessionstate.Observation{Source: s.Source, Claim: s.Claim, Detail: s.Detail, ObservedAt: instantOf(&s.At)}
}

var statePolicies = map[string]sessionstate.Policy{
	"slow":         sessionstate.PolicyFor(harness.Signals{Heartbeat: 1500 * time.Millisecond}),
	"unregistered": sessionstate.PolicyFor(sessionstate.Unregistered),
	"shell":        sessionstate.PolicyFor(sessionstate.Shell),
}

func madeUpStates(count int) []string {
	r := rand.New(rand.NewPCG(uint64(count), 1))
	var out []string
	for range count {
		asked := stateAsked{Policy: []string{"slow", "unregistered", "shell"}[r.IntN(3)]}
		p := statePolicies[asked.Policy]
		lifetimes := []time.Duration{0, p.HeartbeatTTL, p.HeartbeatSettleAfter, p.StaleAfter, p.StaleAfter + p.SettleGrace, p.SettleGrace, p.StuckAfter, p.ClassifierTimeout, p.ReviewerDwell, p.ParkedAfter}
		near := func() int64 {
			jitter := int64(r.IntN(3) - 1)
			if r.IntN(2) == 0 {
				jitter = r.Int64N(int64(4*time.Second)) - int64(2*time.Second)
			}
			return jitter - int64(lifetimes[r.IntN(len(lifetimes))])
		}
		one := func(in int) bool { return r.IntN(in) == 0 }
		instant := func(in int) *int64 {
			if !one(in) {
				return nil
			}
			at := near()
			return &at
		}
		seen := func(in int, source sessionstate.Source, claims ...sessionstate.Claim) *seenAsked {
			if !one(in) {
				return nil
			}
			return &seenAsked{source, claims[r.IntN(len(claims))], []string{"", "esc to interrupt", "Allow?"}[r.IntN(3)], near()}
		}
		const busy, settled, approval, needs, idle, parked = sessionstate.ClaimBusy, sessionstate.ClaimSettled, sessionstate.ClaimApprovalPending, sessionstate.ClaimNeedsInput, sessionstate.ClaimIdle, sessionstate.ClaimParked
		asked.Heartbeat = seen(2, sessionstate.SourceHeartbeat, busy, settled)
		asked.Status = seen(3, []sessionstate.Source{sessionstate.SourceProgramStatus, sessionstate.SourceAppServer}[r.IntN(2)], busy, settled, approval, needs, sessionstate.ClaimStopFailed)
		asked.Process = seen(20, sessionstate.SourceProcess, sessionstate.ClaimExited)
		asked.Event = seen(3, sessionstate.SourceHarnessEvent, busy, settled, approval, needs, idle, parked, sessionstate.ClaimExited, sessionstate.ClaimStopFailed, sessionstate.ClaimTurnAborted, sessionstate.ClaimFolderTrust)
		asked.Verdict = seen(2, sessionstate.SourceClassifier, needs, idle, parked)
		asked.Busy, asked.Moved = instant(2), instant(2)
		asked.BackgroundEnded, asked.PromptIdle, asked.Classifying = instant(5), instant(3), instant(3)
		asked.Reviewer, asked.Turn, asked.EverTurn, asked.Tool = one(3), one(3), one(2), one(5)
		asked.Work, asked.Cron, asked.Compacting, asked.PromptOwed = one(3), one(4), one(8), one(3)
		out = append(out, jsonOf(asked))
	}
	return out
}

func askSessionState(ask func(string, func(string) string, ...string)) {
	shown := func(r sessionstate.Resolution) string {
		return fmt.Sprintf("%s %s %q %v", r.State, r.Reason, r.Detail, r.Hold)
	}
	ask("sessionstate.resolve", func(question string) string {
		asked := read[stateAsked](question)
		terminal := sessionstate.TerminalEvidence{
			Heartbeat: asked.Heartbeat.observation(), ProgramStatus: asked.Status.observation(), Process: asked.Process.observation(),
			ReviewerInLoop: asked.Reviewer, LastBusyAt: instantOf(asked.Busy), LastMovement: instantOf(asked.Moved),
		}
		conversation := sessionstate.ConversationEvidence{
			LastHarnessEvent: asked.Event.observation(), LastClassifier: asked.Verdict.observation(),
			TurnOpen: asked.Turn, TurnEverOpened: asked.EverTurn, ToolOpen: asked.Tool, BackgroundWork: asked.Work, BackgroundEndedAt: instantOf(asked.BackgroundEnded),
			PendingCron: asked.Cron, Compacting: asked.Compacting, InitialPromptOwed: asked.PromptOwed, PromptIdleAt: instantOf(asked.PromptIdle), ClassifyingSince: instantOf(asked.Classifying),
		}
		policy := statePolicies[asked.Policy]
		said := []string{shown(sessionstate.Resolve(terminal, conversation, policy, stateBase))}
		at := stateBase
		for range 3 {
			next, ok := sessionstate.NextChange(terminal, conversation, policy, at)
			if !ok {
				break
			}
			said = append(said, fmt.Sprintf("%d %s", next.Sub(stateBase), shown(sessionstate.Resolve(terminal, conversation, policy, next))))
			at = next
		}
		verdict, event := sessionstate.StandingObservations(terminal, conversation)
		said = append(said, fmt.Sprint(sessionstate.Parked(terminal, conversation, policy, stateBase), int64(sessionstate.DwellFor(protocol.SessionStatePendingApproval, terminal, conversation, policy)),
			int64(sessionstate.DwellFor(protocol.SessionStateIdle, terminal, conversation, policy)), sessionstate.ClassifierVerdictPending(conversation, policy, stateBase), verdict != nil, event != nil, sessionstate.TookATurn(conversation)))
		sessionstate.ClearProgramStatus(&terminal, &conversation)
		return strings.Join(append(said, shown(sessionstate.Resolve(terminal, conversation, policy, stateBase))), "; ")
	}, madeUpStates(600)...)
	ask("sessionstate.recoverable", func(string) string { return string(protocol.SessionStateRecoverable) }, "")
}

func askAttention(ask func(string, func(string) string, ...string)) {
	age := func(d time.Duration) *attention.Age { a := attention.Age(d); return &a }
	yes, no := true, false
	facts := map[string]attention.Facts{
		"empty": {Launch: attention.LaunchedByUser, ResultGoesTo: attention.ResultToUser},
		"full": {
			Checkpoint: attention.CheckpointElapsed20m, State: protocol.SessionStateIdle, InStateFor: attention.Age(90*time.Minute + 1500*time.Millisecond), RunStartedBy: attention.RunStartedByUser,
			SinceModelRequest: age(499 * time.Millisecond), TurnOwed: true, ReportUnread: true, UserFocusedAfterStop: true,
			OpenTool:   &attention.Tool{Reason: "AskUserQuestion", OpenFor: attention.Age(time.Hour)},
			Background: attention.Background{Reported: true, Tasks: []attention.Task{{ID: "t", Kind: "shell", Description: "d", Command: "a && b < c", AgentType: "x", Name: "n", Server: "s", Tool: "u", WakesAgent: "exit", Age: attention.Age(3 * time.Second)}, {}}},
			Wakes:      []attention.Wake{{Kind: attention.WakeWatchedSeed, Seed: "s-1", SeedStatus: "growing", TenderLive: &yes, TenderState: protocol.SessionStateIdle, TenderActive: &no}, {Kind: attention.WakeWait, In: age(time.Minute), Waited: age(0)}, {Kind: attention.WakeSnooze, Subject: "é"}},
			Delegates:  []attention.Delegate{{Session: "d", Stake: "s-2", Live: true, State: protocol.SessionStateWorking, Active: true, OwesUserTurn: true, ReportsHere: true}},
			Launch:     attention.LaunchedByDelegation, ResultGoesTo: attention.ResultToDispatcher,
			Automation:    &attention.Automation{Name: "nightly", NextRunIn: age(26 * time.Hour), Replaced: true},
			Stake:         &attention.Seed{ID: "s-3", Slug: "sl", Title: "T", Status: "harvested", ChecksDone: 1, ChecksTotal: 2},
			Tended:        []attention.Seed{{ID: "s-4", Status: "growing"}},
			WatchedPRs:    []attention.PR{{URL: "u", State: "open", CI: "green", CheckedAt: "now"}, {URL: "v", State: "merged"}},
			DaemonDownFor: age(2 * time.Second), LastMessage: "Done.\n\xe2\x80\xa8<b>",
		},
	}
	names := []string{"empty", "full"}
	ask("attention.facts", func(name string) string { return jsonOf(facts[name]) }, names...)
	ask("attention.fingerprint", func(name string) string { return facts[name].Fingerprint() }, names...)
	probabilities := map[string]float64{"open": 0.1, "quiet": 1e-7, "unsure": 1}
	verdicts := map[string]attention.Verdict{
		"rule":     attention.Rules(attention.Facts{TurnOwed: true}),
		"none":     attention.Rules(attention.Facts{}),
		"fallback": {Kind: attention.Quiet, Decider: "haiku", Reason: "r <", Failure: attention.FailureHarness, Fallback: attention.FailureUnavailable, FallbackReason: "down", Probabilities: probabilities, Latency: time.Second},
	}
	ask("attention.verdict", func(name string) string { return verdicts[name].String() + "\n" + jsonOf(verdicts[name]) }, "rule", "none", "fallback")
	at := "2026-01-02T03:04:05.123456789Z"
	ask("attention.log_entry", func(question string) string { return jsonOf(read[attention.LogEntry](question)) },
		"{}", `{"kind":"verdict","at":"`+at+`","session":"s","to":"t","checkpoint":"stop","subjects":["a"],"key":"k","stop":"`+at+`","wait_since":"0001-01-01T00:00:00Z","silent_since":"2026-01-02T03:04:05Z","verdict":"quiet","decider":"d","label":"finished","reason":"r","failure":"harness","fallback":"rejected","fallback_reason":"f","probabilities":{"b":0.25,"a":1e21},"latency_ms":5,"verdict_at":"`+at+`","follow_up":"u","facts":{"z": 1,"a":"<"}}`,
		`{"kind":"marked","at":"`+at+`","session":"","facts":null,"other":1}`)
	costs := []string{"{}", `{"TokensIn":1,"TokensOut":2,"USD":0.5,"Source":"reported"}`, `{"TokensIn":3,"USD":0.1,"Source":"priced"}`, `{"TokensOut":4,"Source":"unpriced"}`, `{"Source":"unpriced"}`, `{"Source":"reported"}`}
	var pairs []string
	for _, a := range costs {
		for _, b := range costs {
			pairs = append(pairs, a+"|"+b)
		}
	}
	ask("attention.cost_plus", func(question string) string {
		a, b := two(question)
		return jsonOf(read[attention.Cost](a).Plus(read[attention.Cost](b)))
	}, pairs...)
	ask("attention.turn", func(question string) string {
		var at [3]time.Time
		for i, second := range question {
			if second != '0' {
				at[i] = time.Unix(int64(second), 0)
			}
		}
		return fmt.Sprint(attention.TurnByAgent(at[0], at[1], at[2]), attention.CaptureReplyOwed(at[0], at[1], at[2]))
	}, "000", "100", "010", "001", "110", "101", "011", "111", "211", "121", "112", "122", "212", "221", "123", "321", "202", "022", "220")
	ask("attention.states", func(state string) string {
		s := protocol.SessionState(state)
		return fmt.Sprint(attention.OpensTurn(s), attention.OpensTurnAfterNotification(s), attention.SessionActive(s), attention.RunFailed(state), attention.ClosesAgent(state))
	}, "", "idle", "working", "launching", "scheduled", "recoverable", "unknown", "waiting_input", "pending_approval", "program_error", "stop_failed", "rule:delegate_finished")
}

func askHarness(t *testing.T, ask func(string, func(string) string, ...string)) {
	ask("harness.logo", func(question string) string {
		size, body := two(question)
		view, err := strconv.ParseFloat(size, 64)
		if err != nil {
			t.Fatal(err)
		}
		if count, err := strconv.Atoi(body); err == nil {
			body = strings.Repeat("x", count)
		}
		logo, err := harness.NewLogo(view, body)
		return or(logo.Hash(), err)
	}, "24|<path/>", "0.5|é", "1e21|a", "1e-7|a", "100000|", "0|a", "-1|a", "NaN|a", "+Inf|a", "-Inf|a", "24|65536", "24|65537")
	ask("harness.map_at_launch", func(at string) string {
		served, carried := harness.AgentTools{URL: at, Credential: "c", Instructions: "map", Name: "n"}.MapAtLaunch()
		plain, none := harness.AgentTools{URL: at}.MapAtLaunch()
		return fmt.Sprintf("%s %s %q %q %q", served.URL, carried, served.Instructions, plain.URL, none)
	}, "http://127.0.0.1:9849/mcp", "http://h/mcp?z=1&a=b+c&a=%20d&map=x#f", "http://h/mcp?a;b=1&c=%zz&=v&n", "://bad", "", "http://h/%zz", "http://u:p@h/a b?q=é")
	ask("harness.launch_carries_map", func(raw string) string {
		query, _ := url.ParseQuery(raw)
		return fmt.Sprint(harness.LaunchCarriesMap(query))
	}, "", "map=launch", "map=x&map=launch", "map=launch&map=x", "ma%70=l%61unch", "map=launch;x=1", "Map=launch", "map=lau+nch", "%zz=1&map=launch")
	lookup := func(name string) string { return "<" + name + ">" }
	ask("harness.env_ref", func(value string) string {
		single, isSingle := harness.SingleEnvRef(value)
		bearer, isBearer := harness.BearerEnvRef(" authorization ", value)
		_, other := harness.BearerEnvRef("X-Key", value)
		return fmt.Sprintf("%q %v %q %v %v %v %s", single, isSingle, bearer, isBearer, other, harness.HasEnvRef(value), harness.ExpandEnvTemplate(value, lookup))
	}, "", "plain", "$A", "${A}", "${A", "${}", "${1A}", "${A1_b}", "x${A}y${B}", "${${A}}", "${a b}${C}", "Bearer ${TOKEN}", "bearer   ${T} ", "Bearer x${T}", "Bearer ", "Bearerx${T}", "é${é}${E}", "${A}}", "$${A}", "${A}${", "éééééééé")
	environment := func(question string, answer func() string) string {
		for _, entry := range strings.Split(question, "|") {
			if name, value, ok := strings.Cut(entry, "="); ok {
				t.Setenv(name, value)
				defer os.Unsetenv(name)
			}
		}
		return answer()
	}
	ask("harness.capability_env", func(question string) string {
		id, set := two(question)
		return environment(set, func() string {
			yes, said := harness.CapabilityEnv(id, "HOOKS")
			facts := harness.ApplyCapabilityEnv(id, harness.AdapterFacts{Signals: harness.Signals{ReportsSteps: true, ReportsBackgroundTasks: true, Titles: harness.TitlesClaude}, Options: harness.Options{Resume: true}})
			return fmt.Sprint(yes, said, facts.Signals.TurnStarts == harness.TurnStartsReported, facts.Signals.ReportsTools, facts.Signals.ReportsBackgroundTasks, facts.Signals.ReportsSteps, facts.Signals.StopsReadable, facts.Signals.StopsClassified,
				facts.Signals.Titles == harness.TitlesNone, facts.Options.Resume, facts.Options.Yolo, facts.Options.InitialPrompt, facts.Options.LaunchInstructions, facts.Options.ModelPin, facts.Options.EffortPin)
		})
	}, "claude|", "claude|ATTN_AGENT_CLAUDE_HOOKS=on", "claude|ATTN_AGENT_CLAUDE_HOOKS= OFF ", "claude|ATTN_AGENT_CLAUDE_HOOKS=maybe", "claude|ATTN_AGENT_CLAUDE_HOOKS=T", "claude|ATTN_AGENT_CLAUDE_HOOKS=",
		" my-agent.v2 |ATTN_AGENT_MY_AGENT_V2_HOOKS=1|ATTN_AGENT_MY_AGENT_V2_RESUME=0|ATTN_AGENT_MY_AGENT_V2_YOLO=yes|ATTN_AGENT_MY_AGENT_V2_HARNESS_SIGNALS=no|ATTN_AGENT_MY_AGENT_V2_TRANSCRIPT=1|ATTN_AGENT_MY_AGENT_V2_CLASSIFIER=1",
		"--|ATTN_AGENT_UNKNOWN_HOOKS=1|ATTN_AGENT_UNKNOWN_HARNESS_SIGNALS=1|ATTN_AGENT_UNKNOWN_INITIAL_PROMPT=1|ATTN_AGENT_UNKNOWN_LAUNCH_INSTRUCTIONS=1|ATTN_AGENT_UNKNOWN_MODEL_PIN=1|ATTN_AGENT_UNKNOWN_EFFORT_PIN=f", "aéb|ATTN_AGENT_A_B_HOOKS=1", "ıx|ATTN_AGENT_IX_HOOKS=1")
	ask("harness.resolve_executable", func(question string) string {
		configured, set := two(question)
		return environment(set, func() string {
			return harness.ResolveExecutable("ATTN_TEST_PROGRAM", configured, "fallback") + "," + harness.ResolveExecutable("", configured, "fallback")
		})
	}, "|", " /a b |ATTN_TEST_PROGRAM=/c", " |ATTN_TEST_PROGRAM= /c ", "|ATTN_TEST_PROGRAM= ")
	callers := []harness.CallerEnv{{Conversation: "ONLY"}, {Scope: "SCOPE_A", Conversation: "CONV_A"}, {Scope: "SCOPE_B", Conversation: "CONV_A"}}
	ask("harness.terminal_from_env", func(set string) string {
		for _, name := range []string{"ATTN_TERMINAL_ID", "ATTN_SESSION_ID"} {
			t.Setenv(name, "")
		}
		return environment(set, func() string {
			return string(harness.TerminalFromEnv(callers...)) + " " + strings.Join(harness.CallerEnvKeys(callers...), ",")
		})
	}, "", "ATTN_TERMINAL_ID=t|ATTN_SESSION_ID=s", "ATTN_SESSION_ID=s", "ATTN_SESSION_ID=s|SCOPE_A=a", "SCOPE_B=b|CONV_A= c ", "SCOPE_A=a|SCOPE_B=b|CONV_A=c", "ONLY=x|ATTN_SESSION_ID=s")
	ask("harness.server_caller", func(terminal string) string {
		caller, ok := harness.ParseServerCaller(protocol.TerminalID(terminal))
		session, isChat := harness.ChatOfAnchor(protocol.TerminalID(terminal))
		return fmt.Sprintf("%q %q %q %v %s %q %v", caller.Variable, caller.Scope, caller.Conversation, ok, caller.Terminal(), session, isChat)
	}, "", "server-env:V@s:c", " server-env:V:c:d ", "server-env:V", "server-env:@:", "server-env:V@a@b:c", "chat/s", string(harness.ChatAnchor("x")), "x")
	ask("harness.direct_command", func(question string) string {
		command := harness.DirectCommand("PROGRAM", question, []string{"claude", "--a", "b c"}, []string{"PROGRAM=x", "PROGRAM_B=y", "PROGRAM", "A=1=2"})
		return jsonOf(command.Argv) + jsonOf(command.Env) + fmt.Sprint(command.LoginShell)
	}, "", "/bin/x")
	made := harness.Harness{ID: "codex", DisplayName: "Codex"}
	ask("harness.accept", func(question string) string {
		var asked struct {
			Options harness.Options
			Request harness.Request
		}
		if err := json.Unmarshal([]byte(question), &asked); err != nil {
			t.Fatal(err)
		}
		return or("taken", made.Accept(harness.AdapterFacts{Options: asked.Options}, asked.Request))
	}, "{}", `{"Request":{"InitialPrompt":true,"Model":true}}`, `{"Request":{"Model":true}}`, `{"Request":{"Effort":true}}`, `{"Request":{"Yolo":true}}`, `{"Request":{"AutoApprove":true}}`, `{"Request":{"AutoApprove":true},"Options":{"AutoApproveUnreviewed":true}}`,
		`{"Request":{"ContextCap":true}}`, `{"Request":{"Advisor":true}}`, `{"Request":{"AutomationExecutable":true}}`, `{"Request":{"AutomationExecutable":true,"Model":true},"Options":{"AutomationExecutable":true,"ModelPin":true}}`)
	ask("harness.words", func(string) string {
		return strings.Join([]string{harness.NoCompaction("x").Error(), harness.NoChat("s").Error(), harness.NoShellMarksError{Shell: "fish"}.Error(), harness.ShellExitError{Code: 3}.Error(), harness.ErrTranscriptUnavailable.Error(),
			harness.OwnProgram("/d", "codex", harness.Chat, harness.Executable{Own: "bin/x"}), jsonOf(harness.ApprovedAgentTools)}, "\n")
	}, "")
	ask("harness.owes", func(question string) string {
		var asked [5]int64
		if err := json.Unmarshal([]byte(question), &asked); err != nil {
			t.Fatal(err)
		}
		when := func(second int64) time.Time {
			if second == 0 {
				return time.Time{}
			}
			return time.Unix(second, 0)
		}
		verdict := harness.VerdictAsk{At: when(asked[1])}
		if asked[2] != 0 {
			verdict.Unjudged = harness.UnjudgedReplies{After: when(asked[2]), Before: when(asked[3])}
		}
		return fmt.Sprint(verdict.Owes(when(asked[0]), time.Duration(asked[4])*time.Second))
	}, "[0,100,0,0,5]", "[95,100,0,0,5]", "[94,100,0,0,5]", "[120,100,0,0,5]", "[50,100,40,60,5]", "[40,100,40,60,5]", "[60,100,40,60,5]", "[97,100,40,60,5]", "[0,100,40,60,5]")
	stamped := filepath.Join(t.TempDir(), "program")
	ask("harness.executable_stamp", func(question string) string {
		seconds, _ := strconv.ParseInt(question, 10, 64)
		if err := os.WriteFile(stamped, []byte("program"), 0o600); err != nil {
			t.Fatal(err)
		}
		when := time.Unix(seconds, 0)
		if err := os.Chtimes(stamped, when, when); err != nil {
			t.Fatal(err)
		}
		link := filepath.Join(filepath.Dir(stamped), "link")
		_ = os.Symlink(stamped, link)
		whole, err := filepath.EvalSymlinks(stamped)
		if err != nil {
			t.Fatal(err)
		}
		return strings.ReplaceAll(harness.ExecutableStamp(link), whole, "PATH") + harness.ExecutableStamp("relative") + harness.ExecutableStamp("/no/such")
	}, "1700000000", "-5", "0")
}

func askHeadless(t *testing.T, ask func(string, func(string) string, ...string)) {
	ask("headless.switch", func(raw string) string {
		t.Setenv(headless.EnvVar, raw)
		value, ok := headless.ParseSwitch(raw)
		override, overrides := headless.Override()
		said := fmt.Sprintf("%v %v %q %v %s", value, ok, override, overrides, headless.Describe())
		headless.SetStoredEnabled(false)
		defer headless.SetStoredEnabled(true)
		return said + " " + headless.Describe()
	}, "", "on", " ON ", "1", "yes", "enabled", "off", "0", "False", "no", "disabled", "maybe")
	t.Setenv(headless.EnvVar, "")
	ask("headless.refusal", func(caller string) string { return headless.Refusal(caller).Error() }, "title")
	ask("headless.failed", func(question string) string {
		stdout, stderr := two(question)
		result, err := headless.Failed("", strings.ReplaceAll(stdout, "LONG", strings.Repeat("é", 3000)), stderr, errors.New("exit status 1"))
		return err.Error() + "\n" + result.Diagnostics + "\n" + result.FailureOutput
	}, "|", " out \n| err ", "LONG|", "aLONG|x", "|INPUT_TOO_LARGE", "|Connection refused", "|connection_failed", "|please run: Not logged in", "|authentication_failed", "|401 Unauthorized", "|bad API key", "|model x not found", "|Model is INVALID",
		"|model unavailable", "|model unsupported", "|model not supported", "|model does not exist", "|model", "|an MCP thing", "|tool server", "|server failed", "|other", "|model MCP")
	t.Setenv("ATTN_WRAPPER_PATH", "/bin/sh")
	ask("headless.environment", func(question string) string {
		env := headless.Env{Names: []string{"CLAUDE_X"}, Prefixes: []string{"ANTHROPIC_"}, Extra: func(filtered []string) []string { return []string{"EXTRA=" + strconv.Itoa(len(filtered))} }}
		return strings.Join(env.Environment(strings.Split(question, "|")), "|")
	}, "HOME=/h|LC_ALL=C|LC_=x|SECRET=1|CLAUDE_X=1|CLAUDE_XY=2|ANTHROPIC_=e|ANTHROPIC_KEY=a=b|NOEQUALS|http_proxy=p|Http_Proxy=q|LANGUAGE=en|LANG=en", "")
}
