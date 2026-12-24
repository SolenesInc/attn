package plugin

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math/rand/v2"
	"regexp"
	"slices"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

// rustCase is one thing that attn asks of an agent that a plugin registered, and what came of it. tests/plugin.rs asks
// the same of the Rust adapter. The bits of Caps are the places in rustCaps, and those of On are its request's.
type rustCase struct {
	Do     string `json:"do"`
	Caps   int    `json:"caps,omitempty"`
	On     int    `json:"on,omitempty"`
	Plugin string `json:"plugin,omitempty"`
	Owner  string `json:"owner,omitempty"`
	Name   string `json:"name,omitempty"`
	// Lost is a driver that its plugin no longer registers.
	Lost      bool   `json:"lost,omitempty"`
	Connected bool   `json:"connected,omitempty"`
	Status    string `json:"status,omitempty"`
	Detail    string `json:"detail,omitempty"`
	Answer    string `json:"answer,omitempty"`
	// Fails is the call's error, or "deadline" for a plugin that never answers.
	Fails string   `json:"fails,omitempty"`
	Err   string   `json:"err,omitempty"`
	Gives any      `json:"gives"`
	Calls []string `json:"calls,omitempty"`
	Said  []string `json:"said,omitempty"`
}

var rustCaps = []string{
	"resume", "yolo", "initial_prompt", "launch_instructions", "model_pin", "effort_pin", "model_efforts", "model_discovery",
	"agent_tools", "pull_request_reporting", "state_reporting", "message_delivery", "compaction", "safe_during_question",
	"attributed_input", "resume_availability",
}

const (
	rustEveryBit = 1<<16 - 1
	rustAgent    = "an-agent"
)

type rustHost struct {
	harness.Host
	clock *stepclock.Clock
	life  rustLife
	of    *rustCase
	mu    sync.Mutex
}

type rustLife struct {
	harness.Life
	running sync.WaitGroup
}

func (l *rustLife) Go(_ string, fn func()) bool {
	l.running.Go(fn)
	return true
}

type rustSessions struct {
	harness.HostSessions
	h *rustHost
}

func (s rustSessions) BeginLaunch(id harness.SessionID, owner, run, route string) {
	s.h.say("begin|%s|%s|%s|%s", id, owner, run, route)
}

func (h *rustHost) say(format string, args ...any) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.of.Said = append(h.of.Said, fmt.Sprintf(format, args...))
}

func (h *rustHost) Life() harness.Life              { return &h.life }
func (h *rustHost) Clock() harness.Clock            { return h.clock }
func (h *rustHost) Logf(format string, args ...any) { h.say("log|"+format, args...) }
func (h *rustHost) Sessions() harness.HostSessions  { return rustSessions{h: h} }
func (h *rustHost) Setting(*setting.Setting) string {
	if h.of.On&(1<<14) != 0 {
		return " /set "
	}
	return ""
}
func (h *rustHost) TerminalTools(harness.TerminalID) (harness.AgentTools, bool) {
	return harness.AgentTools{URL: "http://tools/<a>", Credential: "secret", Name: "attn", Description: "Tools"}, h.of.On&(1<<13) != 0
}

func (h *rustHost) registered() harness.PluginDriver {
	caps := map[string]bool{"unknown": true}
	for i, name := range rustCaps {
		caps[name] = h.of.Caps&(1<<i) != 0
	}
	return harness.PluginDriver{Plugin: h.of.Plugin, Agent: rustAgent, DisplayName: h.of.Name, Capabilities: caps}
}

type rustPlugins struct{ h *rustHost }

func (p rustPlugins) Drivers() []harness.PluginDriver {
	return []harness.PluginDriver{p.h.registered()}
}

func (p rustPlugins) Driver(agent harness.ID) (harness.PluginDriver, bool) {
	if agent != rustAgent || p.h.of.Lost {
		return harness.PluginDriver{}, false
	}
	return p.h.registered(), true
}

func (p rustPlugins) Health(string) (string, string, bool) {
	return p.h.of.Status, p.h.of.Detail, p.h.of.Connected
}

func (p rustPlugins) Call(ctx context.Context, plugin, method string, params, result any) error {
	asked, err := json.Marshal(params)
	if err != nil {
		return err
	}
	p.h.mu.Lock()
	p.h.of.Calls = append(p.h.of.Calls, plugin+"|"+method+"|"+string(asked))
	p.h.mu.Unlock()
	switch p.h.of.Fails {
	case "":
		return json.Unmarshal([]byte(p.h.of.Answer), result)
	case "deadline":
		<-ctx.Done()
		return ctx.Err()
	}
	return errors.New(p.h.of.Fails)
}

func TestTheRustDaemonsPluginsAnswerAsGos(t *testing.T) {
	var cases []rustCase
	base := rustCase{Plugin: "a-plugin", Owner: "a-plugin", Name: "An agent", Caps: rustEveryBit, Connected: true, Status: harness.HealthHealthy}
	add := func(do string, changes ...func(*rustCase)) {
		c := base
		c.Do = do
		for _, change := range changes {
			change(&c)
		}
		cases = append(cases, rustAsked(t, c))
	}
	caps := func(caps int) func(*rustCase) { return func(c *rustCase) { c.Caps = caps } }
	on := func(on int) func(*rustCase) { return func(c *rustCase) { c.On = on } }
	answer := func(answer string) func(*rustCase) { return func(c *rustCase) { c.Answer = answer } }
	fails := func(err string) func(*rustCase) { return func(c *rustCase) { c.Fails = err } }
	owner := func(owner string) func(*rustCase) { return func(c *rustCase) { c.Owner = owner } }
	lost := func(c *rustCase) { c.Lost = true }
	disconnected := func(c *rustCase) { c.Connected = false }
	random := rand.New(rand.NewPCG(9, 10))
	often := func() func(*rustCase) { return caps(random.IntN(1<<16) | random.IntN(1<<16)) }
	masks := []int{0, rustEveryBit}
	for i := range rustCaps {
		masks = append(masks, 1<<i, rustEveryBit&^(1<<i))
	}

	for _, mask := range masks {
		add("facts", caps(mask))
		add("facts", caps(mask), func(c *rustCase) { c.Plugin, c.Name = "", "" })
		for reason := range 3 {
			add("plan", caps(mask), on(reason<<1))
		}
	}

	spawned := answer(`{"argv":["run","--a","","é"],"env":{"B":"2","A":" 1=2 "},"cwd":" /x y "}`)
	for _, mask := range masks {
		add("launch", caps(mask), spawned)
		add("launch", caps(mask), on(rustEveryBit), spawned)
		add("launch", caps(mask), on(rustEveryBit&^(1<<1|1<<2|1<<4)), spawned)
	}
	for bit := range 16 {
		add("launch", on(1<<bit), spawned)
	}
	for range 100 {
		add("launch", often(), on(random.IntN(1<<16)), spawned)
	}
	for _, odd := range []string{
		"{}", "null", "[]", `{"argv":null}`, `{"argv":[]}`, `{"argv":[" "]}`, `{"argv":[null,"x"]}`, `{"argv":["x",null],"env":null,"cwd":null}`,
		`{"argv":["x"],"env":{"":"1"}}`, `{"argv":["x"],"env":{" ":"1"}}`, `{"argv":["x"],"env":{"A=B":"1"}}`, `{"argv":["x"],"env":{"A":null}}`,
		`{"argv":["x"],"env":{"A":"\u0000"}}`, `{"argv":["x"],"env":{"A\u0000":"é"}}`, `{"argv":["x"],"env":{"A":1}}`,
	} {
		add("launch", answer(odd))
	}
	add("launch", spawned, lost)
	add("launch", spawned, owner(`another "plugin"`))
	add("launch", spawned, fails("the plugin said no"))

	models := answer(`{"models":[{"id":"a","name":"A","efforts":["low"],"default":true},{"id":"b"}],"detail":"From <the> plugin."}`)
	add("models", models)
	for _, odd := range []string{"{}", "null", `{"models":null}`, `{"models":[null]}`, `{"models":{}}`, `{"models":[{"id":5}]}`} {
		add("models", answer(odd))
	}
	add("models", models, func(c *rustCase) { c.Plugin = "" })
	add("models", models, caps(0))
	add("models", models, fails("the plugin said no"))

	for _, status := range []string{harness.HealthHealthy, harness.HealthUnhealthy, "unknown", ""} {
		stated := func(c *rustCase) { c.Status, c.Detail = status, "why" }
		add("health", stated)
		add("health", stated, disconnected)
	}
	for _, change := range []func(*rustCase){caps(0), caps(rustEveryBit), owner("another"), lost, disconnected} {
		add("route", change)
	}

	delivered := []string{
		`{"ok":true}`, `{"ok":false}`, `{"ok":false,"reason":"busy"}`, `{"ok":false,"status":"rejected"}`,
		`{"ok":false,"status":"target_ended","reason":"gone"}`, `{"ok":false,"status":"later"}`, "null", `{"ok":"yes"}`,
	}
	for _, do := range []string{"deliver", "compact", "can_compact"} {
		for range 150 {
			changes := []func(*rustCase){often(), on(random.IntN(1 << 8)), answer(delivered[random.IntN(len(delivered))])}
			for _, rare := range []func(*rustCase){lost, disconnected, owner("another"), fails("the plugin said no")} {
				if random.IntN(10) == 0 {
					changes = append(changes, rare)
				}
			}
			add(do, changes...)
		}
		for _, given := range delivered {
			add(do, on(1<<2), answer(given))
		}
	}

	available := answer(`{"availability":[{"agent":"an-agent","cwd":"/w","resume_session_id":"c-1","available":true},{"agent":"an-agent","cwd":"/w","resume_session_id":"c-2","available":false,"reason":"deleted"},{"agent":"an-agent","cwd":"/v","resume_session_id":"c-1","available":false,"reason":" "}]}`)
	for _, mask := range masks {
		add("check", caps(mask), available)
	}
	for _, odd := range []string{
		"{}", "null", `{"availability":[null]}`, `{"availability":[{"agent":"an-agent","cwd":"/w","resume_session_id":"c-1"}]}`, `{"availability":{}}`,
		`{"availability":[{"agent":"an-agent","cwd":"/w","resume_session_id":"c-1","available":true},{"available":1}]}`,
	} {
		add("check", answer(odd))
	}
	add("check", available, fails("the plugin said no"))
	add("check", available, fails("deadline"))

	ok := answer(`{"ok":true}`)
	for bits := range 5 << 3 {
		add("run_ended", on(bits), ok)
	}
	add("run_ended", ok, disconnected)
	add("run_ended", ok, fails("the plugin said no"))
	add("run_ended", answer("null"))

	refused := func(c *rustCase) { c.On, c.Answer = 1<<2, `{"ok":false,"status":"rejected","reason":"no"}` }
	for _, do := range []string{"launch", "models", "deliver", "check"} {
		sound := base
		map[string]func(*rustCase){"launch": spawned, "models": models, "deliver": refused, "check": available}[do](&sound)
		for sent := 0; sent < 60; {
			if damaged := rustDamaged(random, sound.Answer); json.Valid([]byte(damaged)) {
				add(do, on(sound.On), answer(damaged))
				sent++
			}
		}
	}
	rustvalues.Matches(t, "plugin.json", map[string]any{"cases": cases, "texts": rustShared(cases)})
}

// rustShared takes the long instructions out of the calls, and leaves each one's place in what it returns.
func rustShared(cases []rustCase) []string {
	var texts []string
	content := regexp.MustCompile(`"content":"((?:[^"\\]|\\.){200,})"`)
	for _, c := range cases {
		for i, call := range c.Calls {
			c.Calls[i] = content.ReplaceAllStringFunc(call, func(found string) string {
				at := slices.Index(texts, found)
				if at < 0 {
					at, texts = len(texts), append(texts, found)
				}
				return fmt.Sprintf(`"content":"TEXT %d"`, at)
			})
		}
	}
	return texts
}

// rustDamaged is JSON with one of its characters lost, doubled or replaced by another.
func rustDamaged(random *rand.Rand, text string) string {
	runes := []rune(text)
	at := random.IntN(len(runes))
	switch random.IntN(3) {
	case 0:
		runes = slices.Delete(runes, at, at+1)
	case 1:
		runes = slices.Insert(runes, at, runes[at])
	case 2:
		others := []rune("{}[]\",:n1 =-.")
		runes[at] = others[random.IntN(len(others))]
	}
	return string(runes)
}

func rustAsked(t *testing.T, c rustCase) rustCase {
	t.Helper()
	h := &rustHost{clock: stepclock.New(), of: &c}
	registered := New(h, rustPlugins{h}).Harnesses()[0]
	adapter := registered.Terminal.(Harness)
	on := func(bit int) bool { return c.On&(1<<bit) != 0 }
	fail := func(err error) {
		if err != nil {
			c.Err = err.Error()
		}
	}
	switch c.Do {
	case "facts":
		facts := adapter.Facts()
		o, s := facts.Options, facts.Signals
		c.Gives = []any{
			registered.ID, registered.DisplayName, registered.Owner, s.Heartbeat.Milliseconds(), s.ReviewerDwell.Milliseconds(),
			o.Resume, o.Yolo, o.AutoApprove, o.InitialPrompt, o.LaunchInstructions, o.ModelPin, o.EffortPin, o.ModelEfforts, o.ContextCap, o.Picker,
			s.ReportsTools, s.ReportsBackgroundTasks, s.ReportsSteps, s.StopsReadable, s.StopsClassified, s.StateAuthority == harness.StateByHarness, s.LaunchesWorking,
			facts.Recovery == harness.ByTerminal, facts.ModelDiscovery, facts.Activity, facts.AgentTools, facts.ToolImages,
		}
	case "plan":
		planned, err := adapter.Plan(rustRequest(c.On))
		fail(err)
		c.Gives = planned.Lifetime
	case "launch":
		req := rustRequest(c.On)
		req.Owner = c.Owner
		command, err := adapter.Launch(t.Context(), req)
		fail(err)
		c.Gives = []any{append([]string{}, command.Argv...), append([]string{}, command.Env...), command.Dir}
	case "models":
		models, err := adapter.Models(t.Context(), "", false)
		fail(err)
		for i := range models.List {
			models.List[i].EffortLevels = append([]string{}, models.List[i].EffortLevels...)
		}
		c.Gives = []any{append([]protocol.HarnessModel{}, models.List...), models.Detail}
	case "health":
		health := adapter.Health(t.Context())
		c.Gives = []any{health.Installation, health.Offered, health.Executable, health.Reason}
	case "route":
		route, known := adapter.Route(harness.SessionFacts{Harness: rustAgent, RunOwner: c.Owner})
		c.Gives = []any{route, known}
	case "deliver", "compact", "can_compact":
		facts := harness.SessionFacts{Session: "s-1", Harness: rustAgent, Terminal: "t-1", Run: "run-1", RunOwner: c.Owner, Route: "direct"}
		if on(7) && on(0) {
			facts.Run = ""
		}
		if on(7) && on(1) {
			facts.Route = "terminal"
		}
		if on(6) && on(1) {
			facts.Route = ""
		}
		if on(2) {
			facts.Conversation = "c-1"
		}
		in := harness.Input{ID: "in-1", Text: "do <it>", PendingApproval: on(3), AskedInTurn: on(4)}
		if on(5) {
			in.Voice = harness.VoiceUser
		}
		if on(6) && on(7) {
			in.Turn = harness.Steer
		}
		conversation := adapter.Conversation(facts)
		var custody harness.Custody
		switch c.Do {
		case "deliver":
			custody = conversation.Deliver(t.Context(), in)
		case "compact":
			custody = conversation.Compact(t.Context(), in)
		case "can_compact":
			fail(conversation.CanCompact())
		}
		c.Gives = []any{custody.Outcome, custody.At.IsZero(), custody.Uncertain, custody.Reason}
	case "check":
		refs := []harness.ConversationRef{
			{Harness: rustAgent, Dir: "/w", ID: "c-1"}, {Harness: rustAgent, Dir: "/w", ID: "c-2"}, {Harness: rustAgent, Dir: "/v", ID: "c-1"},
			{Harness: rustAgent, Dir: "/w", ID: "c-3"}, {Harness: rustAgent, Dir: "/gone", ID: "c-4", DirMissing: true}, {Harness: `an "other"`, Dir: "/w", ID: "c-1"},
		}
		checked := make(chan map[harness.ConversationRef]harness.Availability, 1)
		go func() { checked <- adapter.Conversations().Check(t.Context(), refs) }()
		if c.Fails == "deadline" {
			h.clock.AwaitArmed(t.Context(), resumeAvailabilityTimer)
			h.clock.Advance(resumeAvailabilityTimeout)
		}
		answers := <-checked
		gives := []any{len(answers)}
		for _, ref := range refs {
			answer := answers[ref]
			gives = append(gives, answer.Resumable, answer.CheckFailed, answer.OutpostLost, answer.Reason)
		}
		c.Gives = gives
	case "run_ended":
		reasons := []harness.RunEndReason{harness.RunKilled, harness.RunExited, harness.RunReloaded, harness.RunLaunchFailed, harness.RunReloadFailed}
		end := harness.RunEnd{Session: "s-1", Terminal: "t-1", Owner: c.Owner, Run: "run-1", Reason: reasons[c.On>>3]}
		if on(0) {
			code := c.On & 2
			end.ExitCode = &code
		}
		if on(2) {
			end.Signal = " SIGTERM "
		}
		adapter.RunEnded(end)
		h.life.running.Wait()
	default:
		t.Fatalf("no case %q", c.Do)
	}
	return c
}

func rustRequest(bits int) harness.LaunchRequest {
	on := func(bit int) bool { return bits&(1<<bit) != 0 }
	text := func(bit int, text string) string {
		if on(bit) {
			return text
		}
		return ""
	}
	req := harness.LaunchRequest{
		Reason: harness.Start, Session: "s-1", Terminal: "t-1", Lifecycle: "run-1", Conversation: text(0, " c-1 "), Executable: text(3, "/bin/x"),
		InitialPrompt: text(8, "fix <it>"), Dir: text(10, "/w d"), Label: text(11, "A label"), Profile: text(15, "p-1"),
		Options: harness.LaunchOptions{Yolo: on(5), Model: text(6, "a-model"), Effort: text(7, "high")},
	}
	if on(1) {
		req.Reason = harness.Resume
	}
	if on(2) {
		req.Reason = harness.Reload
	}
	if on(4) {
		req.Unattended = launchcontract.UnattendedLaunchSpec{Agent: rustAgent, Model: "m", Executable: "/opt/u"}
	}
	if on(9) {
		req.Note = json.RawMessage(`{"b":[1e2,"<é>"], "a":1.0}`)
	}
	if on(12) {
		req.Guidance = prompts.Launch{Garden: true, Asks: true, Crew: "captain"}
	}
	return req
}
