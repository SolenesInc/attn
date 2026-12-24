package claudesdk_test

import (
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// TestInForceScenariosReplayOnTheKernel is the kernel replay tier: the contract core alone, stepped over each
// recording in force, writes the reference's stdin and yields what the reference yielded. Signals are the driver's
// timers and the stderr callback is the driver's read of stderr, not the core's, and what a method call returns is the
// driver's typed method, not the core's, so both sides leave them out (withoutCallResults says which errors stay), as
// they leave out the spawn hook's call. The order in which the calls settle is the core's: the driver of the process
// replay writes overlapping calls in the order they were made, so only this tier compares it. A callback answers where
// the recording's stdin shows the reference wrote its answer, with the answer the recording's callbacks channel gives it.
func TestInForceScenariosReplayOnTheKernel(t *testing.T) {
	for _, e := range corpus.InForce(t) {
		t.Run(e.Name, func(t *testing.T) {
			for _, q := range e.Scenario.Queries {
				if q.Aborted {
					t.Skip("a query aborted before it starts spawns no CLI for the core to step; the process replay runs it")
				}
			}
			want := withoutCallResults(withoutDriverEvents(*e.Recording))
			sdkparity.Compare(t, want, withoutCallResults(kernelReplay(t, e.Scenario, want, newGoCore)), sdkparity.Replay)
		})
	}
}

func withoutDriverEvents(r sdkparity.Recording) sdkparity.Recording {
	r.Wire = slices.DeleteFunc(slices.Clone(r.Wire), func(e sdkparity.WireEvent) bool { return e.Dir == sdkparity.DirSignal })
	r.Callbacks = slices.DeleteFunc(slices.Clone(r.Callbacks), isDriverCallback)
	return r
}

// withoutCallResults leaves out what a method call returned, which the driver's typed method decides. It keeps the error
// of a call that rejected before the query's error, whose order is the core's: a CLI's refusal is the method's to read,
// and a call that fails later never reaches the core.
func withoutCallResults(r sdkparity.Recording) sdkparity.Recording {
	r.Calls = callOrder(r.Calls)
	var kept []json.RawMessage
	queryFails := false
	for _, line := range slices.Backward(r.Errors) {
		var e struct {
			Source     string `json:"source"`
			ErrorClass string `json:"errorClass"`
		}
		_ = json.Unmarshal(line, &e)
		queryFails = queryFails || e.Source == "query"
		call := strings.HasPrefix(e.Source, "call:")
		if e.Source == "claim" || call && (!queryFails || e.ErrorClass == "control_request_failed") {
			continue
		}
		kept = append(kept, line)
	}
	slices.Reverse(kept)
	r.Errors = kept
	return r
}

// callOrder is the order in which the calls settled, by name: what each returned is the driver's typed method, and a
// claim() that throws never reaches the core.
func callOrder(calls []json.RawMessage) []json.RawMessage {
	var order []json.RawMessage
	for _, line := range calls {
		var c struct {
			Call string `json:"call"`
		}
		if json.Unmarshal(line, &c) == nil && c.Call != "claim" {
			name, _ := json.Marshal(c)
			order = append(order, name)
		}
	}
	return order
}

// isDriverCallback is a callback the driver's I/O runs, not the core: the stderr reader and the spawn hook.
func isDriverCallback(line json.RawMessage) bool {
	var c struct {
		Callback string `json:"callback"`
	}
	return json.Unmarshal(line, &c) == nil && (c.Callback == "stderr" || c.Callback == "spawnClaudeCodeProcess")
}

// kernelCore is the contract core a kernel replay steps, one query's worth: prepare, then begin, then the rest.
type kernelCore interface {
	prepare(entry sdkparity.Entry, o claudesdk.Options, env []string) (claudesdk.Launch, error)
	begin(b claudesdk.Beginning, to claudesdk.Effects)
	step(ev claudesdk.Event, to claudesdk.Effects)
	call(method, ref string, args []json.RawMessage, to claudesdk.Effects) error
	ready() bool
	due() int64
	checkClaim(o claudesdk.ClaimOptions) error
}

type goCore struct {
	launch claudesdk.Launch
	state  claudesdk.State
}

func newGoCore(*testing.T) kernelCore { return &goCore{} }

func (c *goCore) prepare(entry sdkparity.Entry, o claudesdk.Options, env []string) (claudesdk.Launch, error) {
	prepare := claudesdk.Prepare
	switch entry {
	case sdkparity.EntryStartup:
		prepare = claudesdk.PrepareStartup
	case sdkparity.EntryPrewarm:
		prepare = claudesdk.PreparePrewarm
	}
	var err error
	c.launch, err = prepare(o, env)
	return c.launch, err
}

func (c *goCore) begin(b claudesdk.Beginning, to claudesdk.Effects) {
	c.state = claudesdk.Begin(c.launch, b, to)
}

func (c *goCore) step(ev claudesdk.Event, to claudesdk.Effects) {
	c.state = claudesdk.Step(c.state, ev, to)
}

func (c *goCore) call(method, ref string, args []json.RawMessage, to claudesdk.Effects) error {
	m, ok := claudesdk.Method(method)
	if !ok {
		return fmt.Errorf("the core has no method %s", method)
	}
	state, err := claudesdk.CallMethod(c.state, m, ref, args, to)
	if err == nil {
		c.state = state
	}
	return err
}

func (c *goCore) ready() bool { return c.state.Ready() }
func (c *goCore) due() int64  { return c.state.Due() }

func (c *goCore) checkClaim(o claudesdk.ClaimOptions) error { return claudesdk.CheckClaim(o) }

// kernel steps one query's core over the recorded CLI and records what the core did as a recording.
type kernel struct {
	t       *testing.T
	core    kernelCore
	proc    int
	pending []sdkparity.WireEvent
	at      int64
	got     *sdkparity.Recording
	seen    map[string]int
	// recordedIn and writes are the reference's stdin lines and the core's, so the n-th response answers the
	// request the core wrote n-th, as the player maps it.
	recordedIn []json.RawMessage
	writes     []json.RawMessage
	// callbacks are the recording's callbacks lines, used marks the ones an answer took, and asks the open asks.
	callbacks []json.RawMessage
	used      []bool
	asks      map[string]claudesdk.Ask
	askOrder  map[string]int
	later     []claudesdk.Event
	session   string
	tasks     []string
	// source is where an error that ends the query goes: startup() until the CLI answers initialize, then the query.
	// While holding, yields wait in held until startup() returns its query.
	source    string
	holding   bool
	held      []claudesdk.Yield
	returning bool
	// reading says the reference's reader is inside the iterator's next(), and yieldedNow that the last thing fed made
	// the core yield.
	reading    bool
	yieldedNow bool
	// initErr is the error that answered initialize: startup() rejects with it and the driver closes the CLI.
	initErr error
	// parked says a prewarmed spare has no claim yet: it has no query, so its yields wait in held and its end fails
	// no one.
	parked bool
	// afterQueryError holds a claimed error the reference writes behind the query's.
	afterQueryError []json.RawMessage
	// methods names the Query method behind each call's Ref.
	methods map[string]string
	// open holds the methods with a call the core has not settled.
	open map[string]bool
}

func kernelReplay(t *testing.T, sc sdkparity.Scenario, rec sdkparity.Recording, newCore func(*testing.T) kernelCore) sdkparity.Recording {
	t.Helper()
	got := sdkparity.Recording{Meta: rec.Meta}
	host := portdriver.Host{Env: portdriver.HostEnv(sc), MCPServers: portdriver.ReplayMCPServers(sc)}
	used := make([]bool, len(rec.Callbacks))
	var sessions []string
	proc := 0
	for _, spec := range sc.Queries {
		o, err := portdriver.QueryOptions(sc, spec, host, sessions)
		if err != nil {
			t.Fatal(err)
		}
		core := newCore(t)
		l, err := core.prepare(spec.Entry, o, host.Env)
		if err != nil {
			line, _ := json.Marshal(portdriver.ErrorLine("options", err))
			got.Errors = append(got.Errors, line)
			sessions = append(sessions, "")
			continue
		}
		if proc >= len(rec.Spawns) {
			t.Fatalf("the core starts CLI process %d for query %d, the reference started %d", proc+1, len(sessions), len(rec.Spawns))
		}
		got.Spawns = append(got.Spawns, sdkparity.Spawn{Argv: l.Args, Env: sdkparity.EnvDelta(host.Env, l.Env), Cwd: rec.Spawns[proc].Cwd})
		k := &kernel{t: t, core: core, proc: proc, got: &got, seen: map[string]int{}, callbacks: rec.Callbacks, used: used, asks: map[string]claudesdk.Ask{}, askOrder: map[string]int{}, source: "query", methods: map[string]string{}, open: map[string]bool{}}
		for _, ev := range rec.Wire {
			if ev.Proc == proc {
				k.pending = append(k.pending, ev)
				if ev.Dir == sdkparity.DirIn {
					k.recordedIn = append(k.recordedIn, ev.Line)
				}
			}
		}
		proc++
		startup := spec.Entry == sdkparity.EntryStartup || spec.Entry == sdkparity.EntryPrewarm
		begin := claudesdk.Beginning{Seed: uint64(k.proc), StringPrompt: spec.Prompt == sdkparity.PromptString, Startup: startup}
		if spec.StartupTimeout != nil {
			begin.InitializeTimeout = claudesdk.Value(int64(*spec.StartupTimeout))
		}
		k.core.begin(begin, k)
		k.drain()
		k.parked = spec.Entry == sdkparity.EntryPrewarm
		if startup && !k.started(spec, string(spec.Entry)) {
			k.answerTheRest()
			sessions = append(sessions, k.session)
			continue
		}
		steps := spec.Steps
		var prompt []claudesdk.Event
		if spec.Prompt == sdkparity.PromptString {
			prompt = []claudesdk.Event{claudesdk.Send{Message: claudesdk.StringPrompt(steps[0].Send.Text)}, claudesdk.EndInput{}}
			steps = steps[1:]
		}
		var spare *kernelSpare
		if spec.Entry == sdkparity.EntryPrewarm {
			claim, err := portdriver.ClaimOptions(sc, spec, host, sessions)
			if err != nil {
				t.Fatal(err)
			}
			spare = &kernelSpare{claim: claim, prompt: prompt}
			if !slices.ContainsFunc(steps, func(s sdkparity.StepSpec) bool { return s.Spare != "" }) {
				spare.take(k)
			}
		} else {
			for _, ev := range prompt {
				k.step(ev)
			}
		}
		awaited := map[string]int{}
		for i, s := range steps {
			switch {
			case s.Call != "":
				ref := s.As
				if ref == "" {
					ref = "#" + strconv.Itoa(i)
				}
				k.call(s, ref, portdriver.QueryMarkers(sc, host, sessions))
				if s.As == "" {
					k.until("call:"+ref, 1)
				}
			case s.Send != nil:
				k.step(claudesdk.Send{Message: portdriver.UserMessage(*s.Send)})
			case s.Await != "":
				awaited[s.Await]++
				k.until(s.Await, awaited[s.Await])
			case s.Spare == sdkparity.SpareClaim:
				spare.take(k)
			case s.Spare == sdkparity.SpareClose:
				k.step(claudesdk.Close{At: k.at})
			case s.Resolve != "", s.Release != "", s.Pause, s.Resume, s.Kill != "":
			case s.End == sdkparity.EndInput:
				k.step(claudesdk.EndInput{})
			case s.End == sdkparity.EndThrow || s.End == sdkparity.EndAbort:
				k.step(claudesdk.Abort{})
			case s.End == sdkparity.EndClose:
				k.step(claudesdk.Close{})
			case s.End == sdkparity.EndReturn:
				if k.reading {
					k.returning = true
				} else {
					k.step(claudesdk.Close{})
				}
			default:
				t.Fatalf("kernel replay has no step %+v", s)
			}
		}
		k.reading = true
		for k.feed() {
		}
		k.answerTheRest()
		sessions = append(sessions, k.session)
	}
	return sdkparity.Portable(got, portdriver.InProcessRoot)
}

// until waits for the n-th event of that name, feeding the core what the recorded CLI did meanwhile. As the
// reference's driver, the reader asks for the next message only while the steps wait, so a message that ends the wait
// leaves the reader idle until the steps wait again.
func (k *kernel) until(name string, n int) {
	for k.seen[name] < n {
		k.reading = true
		k.yieldedNow = false
		if !k.feed() {
			return
		}
		if k.seen[name] >= n && k.yieldedNow {
			k.reading = false
		}
	}
}

// started runs startup() until the CLI answers initialize, as query.Startup does: when the CLI ends first, or its
// budget passes and the driver closes it, the error is startup()'s and the caller never gets a query, so what the core
// yielded meanwhile reaches no one.
func (k *kernel) started(spec sdkparity.QuerySpec, source string) bool {
	k.source = source
	k.holding = true
	defer func() { k.source, k.holding = "query", false }()
	k.initErr = nil
	for !k.core.ready() && k.initErr == nil && k.seen["end"] == 0 && len(k.pending) > 0 {
		k.feed()
	}
	if k.initErr != nil {
		if k.seen["end"] == 0 {
			line, _ := json.Marshal(portdriver.ErrorLine(source, k.initErr))
			k.got.Errors = append(k.got.Errors, line)
		}
		k.step(claudesdk.Close{At: k.at})
		k.held = nil
		for k.feed() {
		}
		return false
	}
	if !k.core.ready() {
		k.held = nil
		return false
	}
	held := k.held
	k.holding, k.held = false, nil
	for _, y := range held {
		k.Yield(y)
	}
	return true
}

// step applies ev, then each answer the effects of a step decided on, in order. A close or an abort stops every
// callback still answering, as the driver's does.
func (k *kernel) step(ev claudesdk.Event) {
	k.core.step(ev, k)
	k.drain()
	switch ev.(type) {
	case claudesdk.Close, claudesdk.Abort:
		k.stopCallbacks()
	}
}

// stopCallbacks takes the abort the recording's callbacks channel holds for each ask still open, in the order they
// came.
func (k *kernel) stopCallbacks() {
	open := slices.SortedFunc(maps.Values(k.asks), func(a, b claudesdk.Ask) int { return k.askOrder[a.ID] - k.askOrder[b.ID] })
	for _, a := range open {
		k.takeAbort(callbackName(a))
	}
}

func (k *kernel) takeAbort(name string) bool {
	for i, raw := range k.callbacks {
		var line callbackLine
		if !k.used[i] && json.Unmarshal(raw, &line) == nil && line.Callback == name && line.Event == "abort" {
			k.used[i] = true
			k.got.Callbacks = append(k.got.Callbacks, raw)
			k.event("abort:" + name)
			return true
		}
	}
	return false
}

func (k *kernel) drain() {
	for len(k.later) > 0 {
		ev := k.later[0]
		k.later = k.later[1:]
		k.core.step(ev, k)
		if _, closed := ev.(claudesdk.Close); closed {
			k.stopCallbacks()
		}
	}
}

// call starts a Query method on the core; the Resolve that answers ref marks the step's call:<as> event. A call that
// throws on its argument or comes after the query ended settles in package query, before it reaches the core.
func (k *kernel) call(s sdkparity.StepSpec, ref string, markers portdriver.Markers) {
	markers.Tasks = k.tasks
	if slices.ContainsFunc(s.Args, portdriver.IsThrows) || k.seen["end"] > 0 {
		k.settled(s.Call)
		k.event("call:" + ref)
		return
	}
	args := make([]json.RawMessage, len(s.Args))
	for i, raw := range s.Args {
		resolved, err := markers.Resolve(raw)
		if err != nil {
			k.t.Fatalf("call %s: %v", s.Call, err)
		}
		args[i] = resolved
	}
	if k.open[s.Call] {
		k.t.Fatalf("two %s calls overlap: calls.jsonl names a call by its method, so it cannot show which settled first", s.Call)
	}
	k.methods[ref], k.open[s.Call] = s.Call, true
	if err := k.core.call(s.Call, ref, args, k); err != nil {
		k.t.Fatalf("call %s: %v", s.Call, err)
	}
	k.drain()
}

// feed gives the core the next thing the recorded CLI did, or the answer the reference wrote, and reports whether
// there was one.
func (k *kernel) feed() bool {
	if len(k.pending) == 0 {
		return false
	}
	ev := k.pending[0]
	k.pending = k.pending[1:]
	k.at = int64(ev.T * 1e6)
	if due := k.core.due(); due != 0 && due <= k.at {
		k.step(claudesdk.Tick{At: due})
	}
	switch ev.Dir {
	case sdkparity.DirOut:
		k.got.Wire = append(k.got.Wire, ev)
		if ev.Unterminated {
			return true
		}
		text := []byte(k.mapped(ev.Line))
		if ev.Raw != nil {
			text = []byte(*ev.Raw)
		}
		k.step(claudesdk.Line{At: k.at, Text: text})
	case sdkparity.DirIn:
		k.answerAsRecorded(ev.Line)
	case sdkparity.DirStderr:
		k.got.Wire = append(k.got.Wire, ev)
	case sdkparity.DirExit:
		k.got.Wire = append(k.got.Wire, ev)
		exit := claudesdk.Exited{At: k.at}
		if ev.Code != nil {
			exit.Code = claudesdk.Value(*ev.Code)
		}
		k.step(exit)
		k.event("spare:exited")
	case sdkparity.DirDeath:
		k.got.Wire = append(k.got.Wire, ev)
		k.step(claudesdk.Exited{At: k.at, Signal: "SIGKILL"})
		k.event("spare:exited")
	}
	return true
}

func (k *kernel) event(name string) { k.seen[name]++ }

// mapped is a recorded control_response with the request id of the core's line in the place the reference's
// request had.
func (k *kernel) mapped(line json.RawMessage) json.RawMessage {
	var frame map[string]json.RawMessage
	if json.Unmarshal(line, &frame) != nil || string(frame["type"]) != `"control_response"` {
		return line
	}
	var response map[string]json.RawMessage
	if json.Unmarshal(frame["response"], &response) != nil {
		return line
	}
	recorded := jsonText(response["request_id"])
	for i, in := range k.recordedIn {
		if i >= len(k.writes) || requestIDOf(in) != recorded || recorded == "" {
			continue
		}
		response["request_id"], _ = json.Marshal(requestIDOf(k.writes[i]))
		frame["response"], _ = json.Marshal(response)
		out, _ := json.Marshal(frame)
		return out
	}
	return line
}

func requestIDOf(line json.RawMessage) string {
	var frame struct {
		RequestID string `json:"request_id"`
	}
	_ = json.Unmarshal(line, &frame)
	return frame.RequestID
}

func jsonText(raw json.RawMessage) string {
	var s string
	_ = json.Unmarshal(raw, &s)
	return s
}

// recordedResponse is a recorded stdin line read as a control_response: the request it answers and, for a refusal,
// its error.
type recordedResponse struct {
	Type     string `json:"type"`
	Response struct {
		Subtype   string `json:"subtype"`
		RequestID string `json:"request_id"`
		Error     string `json:"error"`
	} `json:"response"`
}

// answerAsRecorded steps the answer to an open ask where the recording's stdin shows the reference wrote it.
func (k *kernel) answerAsRecorded(line json.RawMessage) {
	var r recordedResponse
	if json.Unmarshal(line, &r) != nil || r.Type != "control_response" {
		return
	}
	a, ok := k.asks[r.Response.RequestID]
	if !ok {
		return
	}
	delete(k.asks, a.ID)
	if a.Request.Callback() == "mcpMessage" {
		k.step(claudesdk.Answer{At: k.at, ID: a.ID, Result: mcpResponse(line)})
		if name, ok := mcpHandled(a.Request.Input()); ok {
			k.event(name)
		}
		return
	}
	if ev, ok := k.recordedAnswer(a); ok {
		k.step(ev)
		return
	}
	if r.Response.Subtype == "error" {
		k.step(claudesdk.Answer{At: k.at, ID: a.ID, Err: r.Response.Error})
		return
	}
	k.t.Fatalf("the recording's callbacks hold no %s answer for %s", callbackName(a), a.Request.Input())
}

// answerTheRest answers each ask still open once the recorded CLI is done, in the order they came: the reference's
// callback answered, but its answer reached no stdin.
func (k *kernel) answerTheRest() {
	open := slices.SortedFunc(maps.Values(k.asks), func(a, b claudesdk.Ask) int { return k.askOrder[a.ID] - k.askOrder[b.ID] })
	for _, a := range open {
		delete(k.asks, a.ID)
		if ev, ok := k.recordedAnswer(a); ok {
			k.step(ev)
		}
	}
}

// mcpResponse is the in-process server's answer in a recorded mcp_message response; the server is the scenario's
// fake, the driver's as a callback is.
func mcpResponse(line json.RawMessage) json.RawMessage {
	var r struct {
		Response struct {
			Response struct {
				McpResponse json.RawMessage `json:"mcp_response"`
			} `json:"response"`
		} `json:"response"`
	}
	_ = json.Unmarshal(line, &r)
	return r.Response.Response.McpResponse
}

// mcpHandled is the mcp:<server>/<method> event the scenario's in-process server marks once it answered a message the
// CLI sent it; a response the CLI sent marks none.
func mcpHandled(input json.RawMessage) (string, bool) {
	var in struct {
		ServerName string `json:"serverName"`
		Message    struct {
			Method *string `json:"method"`
		} `json:"message"`
	}
	if json.Unmarshal(input, &in) != nil || in.Message.Method == nil {
		return "", false
	}
	return "mcp:" + in.ServerName + "/" + *in.Message.Method, true
}

// recordedAnswer takes the first callbacks line not yet taken that answers a's callback.
func (k *kernel) recordedAnswer(a claudesdk.Ask) (claudesdk.Answer, bool) {
	i, line := k.nextCallback(callbackName(a))
	if i < 0 {
		return claudesdk.Answer{}, false
	}
	k.used[i] = true
	k.got.Callbacks = append(k.got.Callbacks, k.callbacks[i])
	return recordedResult(k.at, a.ID, line.Answer), true
}

// recordedResult is the Answer a recorded answer gives: an error for {"throw": …}, an undefined Result for
// {"undefined": true}, and the answer itself otherwise.
func recordedResult(at int64, id string, answer json.RawMessage) claudesdk.Answer {
	var special struct {
		Throw     *string `json:"throw"`
		Undefined bool    `json:"undefined"`
	}
	_ = json.Unmarshal(answer, &special)
	switch {
	case special.Throw != nil:
		return claudesdk.Answer{At: at, ID: id, Err: *special.Throw}
	case special.Undefined || len(answer) == 0:
		return claudesdk.Answer{At: at, ID: id}
	}
	return claudesdk.Answer{At: at, ID: id, Result: answer}
}

type callbackLine struct {
	Callback string          `json:"callback"`
	Event    string          `json:"event"`
	Answer   json.RawMessage `json:"answer"`
}

func (k *kernel) nextCallback(name string) (int, callbackLine) {
	for i, raw := range k.callbacks {
		var c callbackLine
		if k.used[i] || json.Unmarshal(raw, &c) != nil || c.Callback != name || c.Event != "" {
			continue
		}
		return i, c
	}
	return -1, callbackLine{}
}

func isEmpty(raw json.RawMessage) bool {
	a := recordedResult(0, "", raw)
	return a.Err == "" && (a.Result == nil || string(a.Result) == "null")
}

// callbackName is the name the callbacks channel and a callback:<name> await give an ask: the hook event for a hook
// callback, the Options callback for any other.
func callbackName(a claudesdk.Ask) string {
	if a.Request.Callback() != "hooks" {
		return a.Request.Callback()
	}
	var call struct {
		Input struct {
			HookEventName string `json:"hook_event_name"`
		} `json:"input"`
	}
	_ = json.Unmarshal(a.Request.Input(), &call)
	return call.Input.HookEventName
}

func (k *kernel) Write(w claudesdk.Write) {
	k.writes = append(k.writes, w.Line)
	k.got.Wire = append(k.got.Wire, sdkparity.WireEvent{Proc: k.proc, Dir: sdkparity.DirIn, Line: w.Line})
}

func (k *kernel) Yield(y claudesdk.Yield) {
	if k.holding || k.parked {
		k.held = append(k.held, y)
		return
	}
	k.yieldedNow = true
	k.got.Yielded = append(k.got.Yielded, portdriver.YieldedLine(y.Message))
	if k.session == "" {
		k.session = portdriver.SessionID(y.Message.Raw)
	}
	if id := portdriver.TaskStarted(y.Message); id != "" {
		k.tasks = append(k.tasks, id)
	}
	k.event("message:" + y.Message.Type)
	if y.Message.Subtype != "" {
		k.event("message:" + y.Message.Type + "/" + y.Message.Subtype)
	}
	if y.Message.Type == "result" {
		k.event("result")
	}
	if k.returning {
		k.returning = false
		k.later = append(k.later, claudesdk.Close{At: k.at})
	}
}

// Ask opens an ask; a callback whose next recorded answer is null or undefined answers at once, as it returns.
func (k *kernel) Ask(a claudesdk.Ask) {
	name := callbackName(a)
	k.event("callback:" + name)
	if i, line := k.nextCallback(name); i >= 0 && isEmpty(line.Answer) {
		k.used[i] = true
		k.got.Callbacks = append(k.got.Callbacks, k.callbacks[i])
		k.later = append(k.later, recordedResult(k.at, a.ID, line.Answer))
		return
	}
	k.asks[a.ID] = a
	k.askOrder[a.ID] = len(k.askOrder)
}

// Cancel aborts the ask's callback, which the callbacks channel records as the reference's driver does.
func (k *kernel) Cancel(c claudesdk.Cancel) {
	a, ok := k.asks[c.ID]
	if !ok {
		return
	}
	k.takeAbort(callbackName(a))
}

func (k *kernel) Resolve(r claudesdk.Resolve) {
	if r.Ref == claudesdk.InitializeRef && r.Err != nil && !claudesdk.Unanswered(r.Err) {
		k.initErr = r.Err
	}
	if r.Ref == claudesdk.ClaimedRef && r.Err != nil {
		line, _ := json.Marshal(portdriver.ErrorLine("claimed", r.Err))
		if portdriver.ClaimedFollowsQueryError(r.Err) {
			k.afterQueryError = append(k.afterQueryError, line)
		} else {
			k.got.Errors = append(k.got.Errors, line)
		}
	}
	if r.Ref == claudesdk.ClaimedRef {
		k.settled("claimed")
	}
	if method, ok := k.methods[r.Ref]; ok {
		delete(k.open, method)
		k.settled(method)
		if r.Err != nil {
			line, _ := json.Marshal(portdriver.ErrorLine("call:"+method, r.Err))
			k.got.Errors = append(k.got.Errors, line)
		}
	}
	k.event("call:" + r.Ref)
}

func (k *kernel) settled(call string) {
	line, _ := json.Marshal(map[string]string{"call": call})
	k.got.Calls = append(k.got.Calls, line)
}

func (k *kernel) RunOpened(claudesdk.RunOpened) {}
func (k *kernel) RunEnded(claudesdk.RunEnded)   {}

func (k *kernel) CloseInput() {
	k.got.Wire = append(k.got.Wire, sdkparity.WireEvent{Proc: k.proc, Dir: sdkparity.DirStdinEnd})
}

func (k *kernel) exitsBeforeStdinEnd() bool {
	for _, ev := range k.pending {
		switch ev.Dir {
		case sdkparity.DirStdinEnd:
			return false
		case sdkparity.DirExit, sdkparity.DirDeath:
			return true
		}
	}
	return false
}

func (k *kernel) Refused(r claudesdk.Refused) { k.t.Fatalf("the core refused a step: %v", r.Err) }

// Ended keeps the stdin end of a refusal only where the recorded CLI did not exit first: the SDK ends stdin a few
// milliseconds after it refuses, so a CLI that exits right after its answer sees no stdin end
// (lifecycle/mcp-servers-unconfirmed beside lifecycle/mcp-servers-unconfirmed-stubborn-cli).
func (k *kernel) Ended(e claudesdk.Ended) {
	if last := len(k.got.Wire) - 1; e.Err != nil && last >= 0 && k.got.Wire[last].Dir == sdkparity.DirStdinEnd && k.exitsBeforeStdinEnd() {
		k.got.Wire = k.got.Wire[:last]
	}
	if e.Err != nil && !(k.parked && k.core.ready()) {
		line, _ := json.Marshal(portdriver.ErrorLine(k.source, e.Err))
		k.got.Errors = append(append(k.got.Errors, line), k.afterQueryError...)
		k.event("error")
	}
	k.event("end")
}

// kernelSpare is a prewarm entry's spare: the first claim it takes binds the core and sends the prompt; a claim()
// that throws, a second one or one after the exit, writes nothing, as query.Spare.Claim refuses it.
type kernelSpare struct {
	claim   claudesdk.ClaimOptions
	prompt  []claudesdk.Event
	claimed bool
}

func (s *kernelSpare) take(k *kernel) {
	if s.claimed || k.seen["spare:exited"] > 0 || k.core.checkClaim(s.claim) != nil {
		return
	}
	s.claimed = true
	k.parked = false
	held := k.held
	k.held = nil
	for _, y := range held {
		k.Yield(y)
	}
	k.step(claudesdk.Claim{At: k.at, Options: s.claim})
	for _, ev := range s.prompt {
		k.step(ev)
	}
}
