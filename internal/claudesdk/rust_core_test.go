package claudesdk_test

import (
	"bufio"
	"encoding/json"
	"errors"
	"io"
	"maps"
	"os"
	"os/exec"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// rustCoreEnv names a build of rust/attn-claude-sdk's parity_core example.
const rustCoreEnv = "ATTN_CLAUDESDK_CORE"

// TestInForceScenariosReplayOnTheRustKernel is the kernel replay over the Rust core, with the Go core stepped beside
// it: both must decide the same effects and store the same state after every step, and the Rust one must replay the
// reference's recording.
func TestInForceScenariosReplayOnTheRustKernel(t *testing.T) {
	bin := os.Getenv(rustCoreEnv)
	if bin == "" {
		t.Skipf("%s names no Rust core; make test-rust-claude-sdk builds one", rustCoreEnv)
	}
	for _, e := range corpus.InForce(t) {
		t.Run(e.Name, func(t *testing.T) {
			for _, q := range e.Scenario.Queries {
				if q.Aborted {
					t.Skip("a query aborted before it starts spawns no CLI for the core to step; the process replay runs it")
				}
			}
			want := withoutCallResults(withoutDriverEvents(*e.Recording))
			got := kernelReplay(t, e.Scenario, want, func(t *testing.T) kernelCore { return startRustCore(t, bin, e.Scenario) })
			sdkparity.Compare(t, want, withoutCallResults(got), sdkparity.Replay)
		})
	}
}

// rustCore drives one parity_core process, and a Go core beside it that it is checked against.
type rustCore struct {
	t       *testing.T
	in      io.Writer
	out     *bufio.Reader
	servers map[string]claudesdk.McpServerInstance
	shadow  goCore
	isReady bool
	dueAt   int64
}

func startRustCore(t *testing.T, bin string, sc sdkparity.Scenario) *rustCore {
	cmd := exec.Command(bin)
	cmd.Stderr = os.Stderr
	in, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		in.Close()
		if err := cmd.Wait(); err != nil {
			t.Errorf("the Rust core: %v", err)
		}
	})
	return &rustCore{t: t, in: in, out: bufio.NewReader(out), servers: map[string]claudesdk.McpServerInstance{}}
}

type rustReply struct {
	Failed  string
	Refused *rustFailure
	Launch  *struct {
		Command string
		Args    []string
		Env     []string
		Dir     string
	}
	Mcp *struct {
		Server  string
		Message string
	}
	Effects []json.RawMessage
	Ready   bool
	Due     int64
	State   string
	OK      *bool
}

func (c *rustCore) send(message any) {
	b, err := json.Marshal(message)
	if err != nil {
		c.t.Fatal(err)
	}
	if _, err := c.in.Write(append(b, '\n')); err != nil {
		c.t.Fatal(err)
	}
}

func (c *rustCore) ask(request any) rustReply {
	c.send(request)
	for {
		line, err := c.out.ReadBytes('\n')
		if err != nil {
			c.t.Fatalf("the Rust core ended: %v", err)
		}
		var reply rustReply
		if err := json.Unmarshal(line, &reply); err != nil {
			c.t.Fatalf("the Rust core wrote %s: %v", line, err)
		}
		if reply.Failed != "" {
			c.t.Fatalf("the Rust core: %s", reply.Failed)
		}
		if reply.Mcp == nil {
			return reply
		}
		answer, err := c.servers[reply.Mcp.Server].Answer(c.t.Context(), json.RawMessage(reply.Mcp.Message))
		if err != nil {
			c.send(map[string]any{"error": err.Error()})
			continue
		}
		c.send(map[string]any{"result": rawText(answer)})
	}
}

func rawText(raw json.RawMessage) any {
	if raw == nil {
		return nil
	}
	return string(raw)
}

func codeOf(o claudesdk.Options) map[string]any {
	code := map[string]any{
		"canUseTool":    o.CanUseTool != nil,
		"onElicitation": o.OnElicitation != nil,
		"onUserDialog":  o.OnUserDialog != nil,
	}
	if hooks, ok := o.Hooks.Get(); ok {
		events := []map[string]any{}
		for _, event := range hooks {
			matchers := []map[string]any{}
			for _, m := range event.Value {
				matcher := map[string]any{"hooks": len(m.Hooks)}
				if v, ok := m.Matcher.Get(); ok {
					matcher["matcher"] = v
				}
				if v, ok := m.Timeout.Get(); ok {
					matcher["timeout"] = v
				}
				if v, ok := m.OnFailure.Get(); ok {
					matcher["onFailure"] = v
				}
				matchers = append(matchers, matcher)
			}
			events = append(events, map[string]any{"event": event.Key, "matchers": matchers})
		}
		code["hooks"] = events
	}
	return code
}

func (c *rustCore) prepare(entry sdkparity.Entry, o claudesdk.Options, env []string) (claudesdk.Launch, error) {
	options, err := json.Marshal(o)
	if err != nil {
		c.t.Fatal(err)
	}
	code := codeOf(o)
	servers, _ := o.McpServers.Get()
	instances := []string{}
	for _, s := range servers {
		if s.Value.Instance != nil {
			c.servers[s.Key] = s.Value.Instance
			instances = append(instances, s.Key)
		}
	}
	code["instances"] = instances
	reply := c.ask(map[string]any{"op": "prepare", "entry": entry, "options": string(options), "env": o.Env, "hostEnv": env, "code": code})
	goLaunch, goErr := c.shadow.prepare(entry, o, env)
	if reply.Refused != nil {
		if goErr == nil {
			c.t.Fatalf("Rust refuses the options Go takes: %s", reply.Refused.Message)
		}
		return claudesdk.Launch{}, reply.Refused.error()
	}
	if goErr != nil {
		c.t.Fatalf("Rust takes the options Go refuses: %v", goErr)
	}
	l := reply.Launch
	if l.Command != goLaunch.Command || !slices.Equal(l.Args, goLaunch.Args) || !slices.Equal(l.Env, goLaunch.Env) || l.Dir != goLaunch.Dir {
		c.t.Fatalf("launch differs\nrust %+v\ngo   %+v", *l, goLaunch)
	}
	return claudesdk.Launch{Command: l.Command, Args: l.Args, Env: l.Env, Dir: l.Dir}, nil
}

func (c *rustCore) begin(b claudesdk.Beginning, to claudesdk.Effects) {
	beginning := map[string]any{"At": b.At, "Seed": b.Seed, "Startup": b.Startup, "StringPrompt": b.StringPrompt}
	if budget, ok := b.InitializeTimeout.Get(); ok {
		beginning["InitializeTimeout"] = budget
	}
	var shadow effectList
	c.shadow.begin(b, &shadow)
	c.apply("begin", c.ask(map[string]any{"op": "begin", "beginning": beginning}), shadow, to)
}

func (c *rustCore) step(ev claudesdk.Event, to claudesdk.Effects) {
	var shadow effectList
	c.shadow.step(ev, &shadow)
	event := eventJSON(c.t, ev)
	c.apply(event["kind"].(string), c.ask(map[string]any{"op": "step", "event": event}), shadow, to)
}

func (c *rustCore) call(method, ref string, args []json.RawMessage, to claudesdk.Effects) error {
	var shadow effectList
	texts := make([]string, len(args))
	for i, a := range args {
		texts[i] = string(a)
	}
	request := map[string]any{"op": "call", "method": method, "ref": ref, "args": texts}
	if err := c.shadow.call(method, ref, args, &shadow); err != nil {
		// Past "json:" each names what its own decoder found.
		ours, _, _ := strings.Cut(err.Error(), ": json: ")
		if refused := c.refusal(request); !strings.HasPrefix(refused, ours) {
			c.t.Fatalf("%s: Rust says %q, Go %q", method, refused, err)
		}
		return err
	}
	c.apply("call "+method, c.ask(request), shadow, to)
	return nil
}

// refusal is why the Rust core refuses a request, and "" when it does not.
func (c *rustCore) refusal(request any) string {
	c.send(request)
	line, err := c.out.ReadBytes('\n')
	if err != nil {
		c.t.Fatalf("the Rust core ended: %v", err)
	}
	var reply rustReply
	if err := json.Unmarshal(line, &reply); err != nil {
		c.t.Fatalf("the Rust core wrote %s: %v", line, err)
	}
	return reply.Failed
}

func (c *rustCore) ready() bool { return c.isReady }
func (c *rustCore) due() int64  { return c.dueAt }

func (c *rustCore) checkClaim(o claudesdk.ClaimOptions) error {
	claim, err := json.Marshal(o)
	if err != nil {
		c.t.Fatal(err)
	}
	ok := *c.ask(map[string]any{"op": "checkClaim", "claim": string(claim)}).OK
	goErr := claudesdk.CheckClaim(o)
	if ok != (goErr == nil) {
		c.t.Fatalf("checkClaim: Rust accepts %v, Go says %v", ok, goErr)
	}
	return goErr
}

func eventJSON(t *testing.T, ev claudesdk.Event) map[string]any {
	switch ev := ev.(type) {
	case claudesdk.Line:
		text := make([]int, len(ev.Text))
		for i, b := range ev.Text {
			text[i] = int(b)
		}
		return map[string]any{"kind": "line", "at": ev.At, "text": text}
	case claudesdk.Exited:
		exited := map[string]any{"kind": "exited", "at": ev.At, "signal": ev.Signal, "stderr": ev.Stderr}
		if code, ok := ev.Code.Get(); ok {
			exited["code"] = code
		}
		return exited
	case claudesdk.Send:
		return map[string]any{"kind": "send", "at": ev.At, "message": string(ev.Message.Raw)}
	case claudesdk.Answer:
		return map[string]any{"kind": "answer", "at": ev.At, "id": ev.ID, "result": rawText(ev.Result), "error": ev.Err}
	case claudesdk.EndInput:
		return map[string]any{"kind": "endInput", "at": ev.At, "stringPrompt": ev.StringPrompt}
	case claudesdk.Tick:
		return map[string]any{"kind": "tick", "at": ev.At}
	case claudesdk.Close:
		return map[string]any{"kind": "close", "at": ev.At}
	case claudesdk.Abort:
		return map[string]any{"kind": "abort", "at": ev.At}
	case claudesdk.Claim:
		claim, err := json.Marshal(ev.Options)
		if err != nil {
			t.Fatal(err)
		}
		return map[string]any{"kind": "claim", "at": ev.At, "claim": string(claim)}
	}
	t.Fatalf("the Rust core takes no %T", ev)
	return nil
}

// apply checks what the Rust core decided against the Go core, then hands it to the replay.
func (c *rustCore) apply(what string, reply rustReply, shadow effectList, to claudesdk.Effects) {
	c.isReady, c.dueAt = reply.Ready, reply.Due
	if got, want := comparable(c.t, []byte(reply.State)), comparable(c.t, c.shadow.state.Encode()); !reflect.DeepEqual(got, want) {
		c.t.Fatalf("state differs after %s\nrust %s\ngo   %s", what, reply.State, c.shadow.state.Encode())
	}
	rust := make([]any, len(reply.Effects))
	for i, e := range reply.Effects {
		rust[i] = comparable(c.t, e)
	}
	golang := make([]any, len(shadow.effects))
	for i, e := range shadow.effects {
		b, err := json.Marshal(e)
		if err != nil {
			c.t.Fatal(err)
		}
		golang[i] = comparable(c.t, b)
	}
	if !reflect.DeepEqual(rust, golang) {
		r, _ := json.Marshal(rust)
		g, _ := json.Marshal(golang)
		c.t.Fatalf("effects differ after %s\nrust %s\ngo   %s", what, r, g)
	}
	for _, raw := range reply.Effects {
		deliver(c.t, raw, to)
	}
}

// comparable decodes JSON and drops empty lists, which Go writes for a slice it emptied and Rust leaves out.
func comparable(t *testing.T, b []byte) any {
	var v any
	if err := json.Unmarshal(b, &v); err != nil {
		t.Fatalf("not JSON: %s: %v", b, err)
	}
	return withoutEmptyLists(v)
}

func withoutEmptyLists(v any) any {
	switch v := v.(type) {
	case map[string]any:
		out := map[string]any{}
		for _, k := range slices.Sorted(maps.Keys(v)) {
			if list, ok := v[k].([]any); ok && len(list) == 0 {
				continue
			}
			out[k] = withoutEmptyLists(v[k])
		}
		return out
	case []any:
		out := make([]any, len(v))
		for i, x := range v {
			out[i] = withoutEmptyLists(x)
		}
		return out
	}
	return v
}

type rustFailure struct {
	Message    string
	Tag        string
	Unanswered bool
	Kind       *struct {
		Name       string
		InstanceOf string
		Fields     [][2]string
	}
}

func (f *rustFailure) error() error {
	if f == nil {
		return nil
	}
	plain := rustError{f}
	if f.Kind == nil {
		return plain
	}
	return rustKindError{plain}
}

type rustError struct{ f *rustFailure }

func (e rustError) Error() string { return e.f.Message }

func (e rustError) Is(target error) bool { return e.f.Tag == "closed" && target == claudesdk.ErrClosed }

func (e rustError) As(target any) bool {
	switch target := target.(type) {
	case **claudesdk.ExitError:
		if e.f.Tag == "exit" {
			*target = &claudesdk.ExitError{}
			return true
		}
	case **claudesdk.AbortError:
		if e.f.Tag == "aborted" {
			*target = &claudesdk.AbortError{}
			return true
		}
	}
	return false
}

type rustKindError struct{ rustError }

func (e rustKindError) Kind() claudesdk.ErrorKind {
	kind := claudesdk.ErrorKind{Name: e.f.Kind.Name, InstanceOf: e.f.Kind.InstanceOf}
	for _, field := range e.f.Kind.Fields {
		kind.Fields = append(kind.Fields, claudesdk.Field[any]{Key: field[0], Value: json.RawMessage(field[1])})
	}
	return kind
}

// effectList records a Go core's effects in the JSON parity_core writes its own in.
type effectList struct{ effects []map[string]any }

func (l *effectList) add(name string, v any) {
	l.effects = append(l.effects, map[string]any{name: v})
}

func errorJSON(err error) any {
	if err == nil {
		return nil
	}
	tag := "other"
	var exit *claudesdk.ExitError
	var aborted *claudesdk.AbortError
	switch {
	case errors.Is(err, claudesdk.ErrClosed):
		tag = "closed"
	case errors.As(err, &aborted):
		tag = "aborted"
	case errors.As(err, &exit):
		tag = "exit"
	}
	var kind any
	var kinded claudesdk.KindError
	if errors.As(err, &kinded) {
		k := kinded.Kind()
		fields := [][2]string{}
		for _, f := range k.Fields {
			b, _ := json.Marshal(f.Value)
			fields = append(fields, [2]string{f.Key, string(b)})
		}
		kind = map[string]any{"name": k.Name, "instanceOf": k.InstanceOf, "fields": fields}
	}
	return map[string]any{"message": err.Error(), "tag": tag, "unanswered": claudesdk.Unanswered(err), "kind": kind}
}

func (l *effectList) Write(w claudesdk.Write) { l.add("write", string(w.Line)) }

func (l *effectList) Yield(y claudesdk.Yield) {
	l.add("yield", map[string]any{"raw": string(y.Message.Raw), "type": y.Message.Type, "subtype": y.Message.Subtype})
}

func (l *effectList) Ask(a claudesdk.Ask) {
	l.add("ask", map[string]any{"id": a.ID, "subtype": a.Request.Subtype(), "callback": a.Request.Callback(), "input": string(a.Request.Input())})
}

func (l *effectList) Cancel(c claudesdk.Cancel) { l.add("cancel", c.ID) }

func (l *effectList) Resolve(r claudesdk.Resolve) {
	l.add("resolve", map[string]any{"ref": r.Ref, "value": rawText(r.Value), "error": errorJSON(r.Err)})
}

func (l *effectList) RunOpened(r claudesdk.RunOpened) {
	l.add("runOpened", map[string]any{"self": r.Self})
}

func (l *effectList) RunEnded(r claudesdk.RunEnded) {
	var result any
	if r.Result != nil {
		result = string(r.Result.Raw)
	}
	l.add("runEnded", map[string]any{"by": r.By, "result": result})
}

func (l *effectList) CloseInput()                 { l.add("closeInput", true) }
func (l *effectList) Refused(r claudesdk.Refused) { l.add("refused", r.Err.Error()) }

func (l *effectList) Ended(e claudesdk.Ended) {
	l.add("ended", map[string]any{"error": errorJSON(e.Err), "noGrace": e.NoGrace})
}

type rustRequest struct {
	subtype, callback string
	input             json.RawMessage
}

func (r rustRequest) Subtype() string        { return r.subtype }
func (r rustRequest) Callback() string       { return r.callback }
func (r rustRequest) Input() json.RawMessage { return r.input }

func (r rustRequest) Response(json.RawMessage) (json.RawMessage, error) {
	return nil, errors.New("the Rust core writes its own responses")
}

func deliver(t *testing.T, raw json.RawMessage, to claudesdk.Effects) {
	var e struct {
		Write   *string
		Yield   *struct{ Raw, Type, Subtype string }
		Ask     *struct{ ID, Subtype, Callback, Input string }
		Cancel  *string
		Resolve *struct {
			Ref   string
			Value *string
			Error *rustFailure
		}
		RunOpened  *struct{ Self bool }
		RunEnded   *struct{ By claudesdk.RunEnd }
		CloseInput bool
		Refused    *string
		Ended      *struct {
			Error   *rustFailure
			NoGrace bool
		}
	}
	if err := json.Unmarshal(raw, &e); err != nil {
		t.Fatalf("an effect %s: %v", raw, err)
	}
	switch {
	case e.Write != nil:
		to.Write(claudesdk.Write{Line: []byte(*e.Write)})
	case e.Yield != nil:
		to.Yield(claudesdk.Yield{Message: claudesdk.Message{Raw: json.RawMessage(e.Yield.Raw), Type: e.Yield.Type, Subtype: e.Yield.Subtype}})
	case e.Ask != nil:
		to.Ask(claudesdk.Ask{ID: e.Ask.ID, Request: rustRequest{e.Ask.Subtype, e.Ask.Callback, json.RawMessage(e.Ask.Input)}})
	case e.Cancel != nil:
		to.Cancel(claudesdk.Cancel{ID: *e.Cancel})
	case e.Resolve != nil:
		r := claudesdk.Resolve{Ref: e.Resolve.Ref, Err: e.Resolve.Error.error()}
		if e.Resolve.Value != nil {
			r.Value = json.RawMessage(*e.Resolve.Value)
		}
		to.Resolve(r)
	case e.RunOpened != nil:
		to.RunOpened(claudesdk.RunOpened{Self: e.RunOpened.Self})
	case e.RunEnded != nil:
		to.RunEnded(claudesdk.RunEnded{By: e.RunEnded.By})
	case e.CloseInput:
		to.CloseInput()
	case e.Refused != nil:
		to.Refused(claudesdk.Refused{Err: errors.New(*e.Refused)})
	case e.Ended != nil:
		to.Ended(claudesdk.Ended{Err: e.Ended.Error.error(), NoGrace: e.Ended.NoGrace})
	default:
		t.Fatalf("an effect of no kind: %s", raw)
	}
}
