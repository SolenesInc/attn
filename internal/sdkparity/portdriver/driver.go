// Package portdriver drives the Go port through a scenario as scripts/sdk-parity/node/driver.mjs drives the
// TypeScript SDK, and writes the same four channels under their TypeScript names: yielded, callbacks, calls, errors.
package portdriver

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"iter"
	"math"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/sdkparity"
)

// Host is where the port's queries run: the executable they start (the port's default when empty), the environment
// and cwd the CLI inherits, Spawn when the CLI runs in process, and the fake API whose holds a release step lifts,
// empty when no model answers the CLI, as under the player.
type Host struct {
	Executable string
	Cwd        string
	Env        []string
	Spawn      claudesdk.SpawnClaudeCodeProcess
	API        string
	// MCPServers is the mcpServers entry of each MCP server the scenario declares that the CLI starts or dials.
	MCPServers map[string]json.RawMessage
}

// Channels is what the driver saw, one JSON value per line of each channel file.
type Channels struct {
	Yielded, Callbacks, Calls, Errors []json.RawMessage
}

// Drive runs every query of sc in order and returns what the caller saw. An error means the scenario asked for
// something the driver cannot do, not that the port differed.
func Drive(sc sdkparity.Scenario, h Host) (Channels, error) {
	d := &driver{sc: sc, host: h}
	for i, q := range sc.Queries {
		if err := d.query(q); err != nil {
			return d.out, fmt.Errorf("query %d: %w", i, err)
		}
	}
	return d.out, nil
}

// WriteChannels writes each channel as <dir>/<channel>.jsonl, as the node driver does.
func WriteChannels(dir string, c Channels) error {
	for name, lines := range map[string][]json.RawMessage{
		"yielded": c.Yielded, "callbacks": c.Callbacks, "calls": c.Calls, "errors": c.Errors,
	} {
		var b strings.Builder
		for _, l := range lines {
			b.Write(l)
			b.WriteByte('\n')
		}
		if err := os.WriteFile(dir+"/"+name+".jsonl", []byte(b.String()), 0o644); err != nil {
			return err
		}
	}
	return nil
}

type driver struct {
	sc       sdkparity.Scenario
	host     Host
	mu       sync.Mutex
	out      Channels
	run      *run
	sessions []string
}

// QueryOptions is the Options the driver gives the query spec of sc on h, its callbacks those a scenario answers.
func QueryOptions(sc sdkparity.Scenario, spec sdkparity.QuerySpec, h Host, sessions []string) (claudesdk.Options, error) {
	d := &driver{sc: sc, host: h, sessions: sessions}
	return d.options(spec)
}

// QueryMarkers is what the markers of sc stand for in a query on h, after the queries that yielded sessions.
func QueryMarkers(sc sdkparity.Scenario, h Host, sessions []string) Markers {
	d := &driver{sc: sc, host: h, sessions: sessions}
	return d.markers()
}

func (d *driver) markers() Markers {
	return Markers{Env: d.host.Env, Sessions: d.sessions, MCP: d.mcpEntries()}
}

// mcpEntries is what each $mcp:<name> marker stands for: the host's entry for a server the CLI starts or dials, and
// {type: "sdk", name} for an in-process one, whose instance mcpCallbacks gives.
func (d *driver) mcpEntries() map[string]json.RawMessage {
	entries := map[string]json.RawMessage{}
	for name, e := range d.host.MCPServers {
		entries[name] = e
	}
	for name, spec := range d.sc.MCP {
		if spec.Transport == sdkparity.MCPSDK {
			entries[name], _ = json.Marshal(claudesdk.Record[string]{{Key: "type", Value: "sdk"}, {Key: "name", Value: name}})
		}
	}
	return entries
}

// ReplayMCPServers is each MCP server's entry as a recording holds it, for a replay whose CLI starts and dials no
// server.
func ReplayMCPServers(sc sdkparity.Scenario) map[string]json.RawMessage {
	entries := map[string]json.RawMessage{}
	for name, spec := range sc.MCP {
		var e any
		switch spec.Transport {
		case sdkparity.MCPStdio:
			e = map[string]any{"type": "stdio", "command": "<root>/bin/fake-mcp", "args": []string{name, "<root>/mcp/" + name + ".json"}}
		case sdkparity.MCPHTTP, sdkparity.MCPSSE:
			c := map[string]any{"type": string(spec.Transport), "url": "http://127.0.0.1:<port>/mcp/" + name}
			if len(spec.Headers) > 0 {
				c["headers"] = spec.Headers
			}
			e = c
		default:
			continue
		}
		entries[name], _ = json.Marshal(e)
	}
	return entries
}

func (d *driver) record(into *[]json.RawMessage, v any) {
	line, err := json.Marshal(v)
	if err != nil {
		panic("portdriver: encode a channel line: " + err.Error())
	}
	d.mu.Lock()
	*into = append(*into, line)
	d.mu.Unlock()
}

func (d *driver) options(q sdkparity.QuerySpec) (claudesdk.Options, error) {
	var o claudesdk.Options
	if len(q.Options) > 0 {
		raw, err := d.markers().Resolve(q.Options)
		if err != nil {
			return o, err
		}
		if err := json.Unmarshal(raw, &o); err != nil {
			return o, fmt.Errorf("options: %w", err)
		}
	}
	if d.host.Executable != "" {
		o.PathToClaudeCodeExecutable = claudesdk.Value(d.host.Executable)
	}
	if d.host.Cwd != "" {
		switch cwd, ok := o.Cwd.Get(); {
		case !ok:
			o.Cwd = claudesdk.Value(d.host.Cwd)
		case !filepath.IsAbs(cwd):
			o.Cwd = claudesdk.Value(filepath.Join(d.host.Cwd, cwd))
		}
	}
	for _, give := range callbackFamilies {
		give(&o, d.sc.Callbacks, d)
	}
	var hook struct {
		SpawnClaudeCodeProcess bool `json:"spawnClaudeCodeProcess"`
	}
	if len(q.Options) > 0 && json.Unmarshal(q.Options, &hook) == nil && hook.SpawnClaudeCodeProcess {
		o.SpawnClaudeCodeProcess = d.spawnHook
	}
	return o, nil
}

// spawnHook records what the spawn hook receives, as the reference's driver does, then starts the CLI as the host
// would without it.
func (d *driver) spawnHook(o claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) {
	keys := make([]string, 0, len(o.Env))
	for _, kv := range o.Env {
		k, _, _ := strings.Cut(kv, "=")
		keys = append(keys, k)
	}
	slices.Sort(keys)
	var cwd any
	if o.Cwd != "" {
		cwd = o.Cwd
	}
	d.record(&d.out.Callbacks, claudesdk.Record[any]{{Key: "callback", Value: "spawnClaudeCodeProcess"}, {Key: "input", Value: claudesdk.Record[any]{
		{Key: "command", Value: o.Command}, {Key: "args", Value: o.Args}, {Key: "cwd", Value: cwd}, {Key: "env", Value: keys},
		{Key: "signal", Value: o.Signal != nil},
	}}})
	if d.host.Spawn != nil {
		return d.host.Spawn(o)
	}
	return query.Exec(o)
}

func (d *driver) query(spec sdkparity.QuerySpec) error {
	if spec.Entry == sdkparity.EntryPrewarm {
		return fmt.Errorf("entry %s is not ported", spec.Entry)
	}
	o, err := d.options(spec)
	if err != nil {
		return err
	}
	ctx, abort := context.WithCancel(context.Background())
	defer abort()
	if spec.Aborted {
		abort()
	}
	r := &run{d: d, ctx: ctx, abort: abort, options: o, spec: spec, seen: map[string]int{}, changed: make(chan struct{}), waiting: map[string][]waiter{}, quit: make(chan struct{})}
	d.mu.Lock()
	d.run = r
	d.mu.Unlock()
	steps := spec.Steps
	if spec.Prompt == sdkparity.PromptString {
		if len(steps) == 0 || steps[0].Send == nil {
			return errors.New("a string prompt starts with a send step")
		}
		r.start(query.Text(steps[0].Send.Text))
		steps = steps[1:]
	} else {
		r.input = make(chan inputItem)
		r.start(query.Stream(r.stream))
	}
	if r.q == nil {
		r.finish()
		return nil
	}
	for _, step := range steps {
		if err := r.step(step); err != nil {
			r.abandon()
			return err
		}
	}
	r.finish()
	d.sessions = append(d.sessions, r.firstSession())
	return nil
}

type inputItem struct {
	message claudesdk.UserMessage
	throw   bool
}

// run is one query and the reader of its messages.
type run struct {
	d       *driver
	ctx     context.Context
	abort   context.CancelFunc
	options claudesdk.Options
	spec    sdkparity.QuerySpec
	q       *query.Query
	input   chan inputItem
	ended   bool
	// lastAs ends once the last call made with "as" returned and recorded: such calls record in the order they were
	// made, which is the order the CLI answers them in every recording.
	lastAs chan struct{}

	mu       sync.Mutex
	seen     map[string]int
	awaited  map[string]int
	changed  chan struct{}
	paused   bool
	returned bool
	waiting  map[string][]waiter
	done     chan struct{}
	quit     chan struct{}
	session  string
	tasks    []string
	entered  int
	reading  bool
	parked   bool
	wake     func() bool
	pending  []waiter
}

func (r *run) stream(yield func(claudesdk.UserMessage, error) bool) {
	for item := range r.input {
		if item.throw {
			yield(claudesdk.UserMessage{}, errors.New("the prompt stream threw"))
			return
		}
		if !yield(item.message, nil) {
			return
		}
	}
}

func (r *run) start(p query.Prompt) {
	r.done = make(chan struct{})
	q, source, err := r.launch(p)
	if err != nil {
		r.d.record(&r.d.out.Errors, ErrorLine(source, err))
		r.event("error")
		close(r.done)
		return
	}
	r.q = q
	go r.read()
}

// read takes the query's messages as the reference's driver does: one at a time, each only once the steps wait and
// nothing paused the reader, and after a return step it returns from the loop instead of taking the next.
func (r *run) read() {
	defer close(r.done)
	defer func() {
		r.mu.Lock()
		r.reading = false
		r.notify()
		r.mu.Unlock()
	}()
	next, stop := iter.Pull2(r.q.Messages())
	defer stop()
	for {
		r.quiescent()
		if r.isReturned() {
			r.q.Close()
			break
		}
		m, err, ok := next()
		r.mu.Lock()
		r.reading = true
		r.mu.Unlock()
		if !ok {
			break
		}
		if err != nil {
			r.d.record(&r.d.out.Errors, ErrorLine("query", err))
			r.event("error")
			return
		}
		r.d.record(&r.d.out.Yielded, asJavaScriptReads(m.Raw))
		r.noteIDs(m)
		r.event("message:" + m.Type)
		if m.Subtype != "" {
			r.event("message:" + m.Type + "/" + m.Subtype)
		}
		if m.Type == "result" {
			r.event("result")
		}
	}
	r.event("end")
}

// launch starts the query as the scenario's entry does: query() itself, or startup() and then its warm query.
func (r *run) launch(p query.Prompt) (*query.Query, string, error) {
	if r.spec.Entry != sdkparity.EntryStartup {
		q, err := query.Start(r.ctx, query.Params{Prompt: p, Options: r.options, HostEnv: r.d.host.Env, Spawn: r.d.host.Spawn})
		return q, startSource(err), err
	}
	params := query.StartupParams{Options: r.options, HostEnv: r.d.host.Env, Spawn: r.d.host.Spawn}
	if r.spec.StartupTimeout != nil {
		params.InitializeTimeout = *r.spec.StartupTimeout
	}
	warm, err := query.Startup(r.ctx, params)
	if err != nil {
		return nil, "startup", err
	}
	return warm.Query(p), "", nil
}

func (r *run) noteIDs(m claudesdk.Message) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.session == "" {
		r.session = SessionID(m.Raw)
	}
	if id := TaskStarted(m); id != "" {
		r.tasks = append(r.tasks, id)
	}
}

func (r *run) firstSession() string {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.session
}

func (r *run) markers() Markers {
	r.mu.Lock()
	defer r.mu.Unlock()
	m := r.d.markers()
	m.Tasks = slices.Clone(r.tasks)
	return m
}

func (r *run) event(name string) {
	r.mu.Lock()
	r.seen[name]++
	if r.parked && r.wake != nil && r.wake() {
		r.parked, r.wake = false, nil
	}
	r.notify()
	r.mu.Unlock()
}

// await waits for the scenario's next event of that name, or for the query's messages to end first; a call's event
// always comes, so its await outlasts the messages, as the reference's driver settles the call.
func (r *run) await(name string) {
	ended := r.done
	if strings.HasPrefix(name, "call:") {
		ended = nil
	}
	r.mu.Lock()
	if r.awaited == nil {
		r.awaited = map[string]int{}
	}
	r.awaited[name]++
	want := r.awaited[name]
	if r.seen[name] >= want {
		r.mu.Unlock()
		return
	}
	r.mu.Unlock()
	r.park(func() bool { return r.seen[name] >= want })
	defer r.unpark()
	r.mu.Lock()
	for r.seen[name] < want {
		changed := r.changed
		r.mu.Unlock()
		select {
		case <-changed:
		case <-ended:
			r.mu.Lock()
			if r.seen[name] < want {
				r.mu.Unlock()
				return
			}
			r.mu.Unlock()
		}
		r.mu.Lock()
	}
	r.mu.Unlock()
}

// quiescent waits until the steps wait and the reader is not paused. The reader is idle from here until it takes
// its next message.
func (r *run) quiescent() {
	r.mu.Lock()
	r.reading = false
	r.notify()
	for r.paused || !r.parked {
		changed := r.changed
		r.mu.Unlock()
		<-changed
		r.mu.Lock()
	}
	r.mu.Unlock()
}

// park says the steps wait until wake holds, as the reference's runner parks: the callbacks resolve steps released
// continue first, in the order they were released, each until the query took its answer, and then the reader may take
// a message. The event that makes wake hold unparks the steps at once, before the reader can take another.
func (r *run) park(wake func() bool) {
	for {
		r.mu.Lock()
		if len(r.pending) == 0 {
			if wake == nil || !wake() {
				r.parked, r.wake = true, wake
				r.notify()
			}
			r.mu.Unlock()
			return
		}
		w := r.pending[0]
		r.pending = r.pending[1:]
		r.mu.Unlock()
		close(w.release)
		<-w.taken
	}
}

func (r *run) unpark() {
	r.mu.Lock()
	r.parked, r.wake = false, nil
	r.mu.Unlock()
}

func (r *run) notify() {
	close(r.changed)
	r.changed = make(chan struct{})
}

func (r *run) isReturned() bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.returned
}

func (r *run) step(s sdkparity.StepSpec) error {
	switch {
	case s.Send != nil:
		if r.input == nil || r.ended {
			return errors.New("a send step after the prompt stream ended")
		}
		r.input <- inputItem{message: UserMessage(*s.Send)}
	case s.Await != "":
		r.await(s.Await)
	case s.Call != "":
		return r.call(s)
	case s.Release != "":
		return r.d.release(s.Release)
	case s.Resolve != "":
		r.await("wait:" + s.Resolve)
		return r.resolve(s.Resolve)
	case s.Pause:
		r.mu.Lock()
		r.paused = true
		r.mu.Unlock()
	case s.Resume:
		r.mu.Lock()
		r.paused = false
		r.notify()
		r.mu.Unlock()
	case s.End != "":
		return r.end(s.End)
	default:
		return fmt.Errorf("step %+v is not ported", s)
	}
	return nil
}

func (r *run) end(kind sdkparity.EndKind) error {
	switch kind {
	case sdkparity.EndInput:
		r.endInput()
	case sdkparity.EndThrow:
		r.ended = true
		r.input <- inputItem{throw: true}
		close(r.input)
	case sdkparity.EndClose:
		if r.q != nil {
			r.q.Close()
		}
	case sdkparity.EndAbort:
		r.abort()
	case sdkparity.EndReturn:
		r.mu.Lock()
		r.returned = true
		r.mu.Unlock()
	}
	return nil
}

func (r *run) endInput() {
	if r.input != nil && !r.ended {
		r.ended = true
		close(r.input)
	}
}

// finish ends the prompt stream, reads the query to its end and then lets go of every callback still waiting.
func (r *run) finish() {
	r.endInput()
	r.park(nil)
	<-r.done
	close(r.quit)
	if r.q != nil {
		<-r.q.Done()
	}
}

// abandon ends a query the scenario cannot drive further, so none of its goroutines outlive the driver.
func (r *run) abandon() {
	r.mu.Lock()
	r.paused, r.returned = false, true
	r.notify()
	r.mu.Unlock()
	if r.q != nil {
		r.q.Close()
	}
	r.finish()
}

// Callback is what each family's scenario callback calls before it answers, as the reference's driver does: the
// run sees callback:<name>, and an entry with a wait label holds its answer until a resolve step names the label,
// letting the next callback in first. It returns an error when the query ends first, which leaves the answer unsent.
func (d *driver) Callback(ctx context.Context, name, wait string, release func()) error {
	r := d.current()
	if r == nil {
		return fmt.Errorf("%s ran outside a query", name)
	}
	if wait == "" {
		r.event("callback:" + name)
		return nil
	}
	w := r.waiter(wait)
	context.AfterFunc(ctx, func() { close(w.taken) })
	r.event("callback:" + name)
	release()
	return r.waitFor(wait, w)
}

// enter holds a callback until the callbacks of earlier asks let it in and the reader finished the message it took,
// and returns what lets the next one in: the callback calls it before it waits on a resolve step, and it runs on its
// own once the query took the callback's answer and ended its ctx. So callbacks take their scenario entries, record
// and answer in the order the CLI asked, after the reader came back for more, as the reference's callbacks do on one
// thread.
func (d *driver) enter(ctx context.Context) func() {
	order, ok := query.AskOrder(ctx)
	r := d.current()
	if !ok || r == nil {
		return func() {}
	}
	r.mu.Lock()
	for r.entered < order-1 || r.reading {
		changed := r.changed
		r.mu.Unlock()
		<-changed
		r.mu.Lock()
	}
	r.mu.Unlock()
	var once sync.Once
	release := func() {
		once.Do(func() {
			r.mu.Lock()
			r.entered = max(r.entered, order)
			r.notify()
			r.mu.Unlock()
		})
	}
	context.AfterFunc(ctx, release)
	return release
}

// abortWatch records a callback's abort line once its ctx ends, as the reference's callbacks do on their signal.
type abortWatch struct {
	stop     func() bool
	recorded chan struct{}
}

func (d *driver) watchAbort(ctx context.Context, name string, input any) abortWatch {
	w := abortWatch{recorded: make(chan struct{})}
	w.stop = context.AfterFunc(ctx, func() {
		d.Aborted(name, input)
		close(w.recorded)
	})
	return w
}

// settle waits for the abort line of a ctx that already ended, so an answer that follows the abort records after it.
func (w abortWatch) settle(ctx context.Context) {
	if ctx.Err() != nil && !w.stop() {
		<-w.recorded
	}
}

// Aborted is what each family's scenario callback calls when the SDK aborts its call: the callbacks channel records
// the abort and the run sees abort:<name>.
func (d *driver) Aborted(name string, input any) {
	d.record(&d.out.Callbacks, claudesdk.Record[any]{
		{Key: "callback", Value: name}, {Key: "event", Value: "abort"}, {Key: "input", Value: input},
	})
	if r := d.current(); r != nil {
		r.event("abort:" + name)
	}
}

func (d *driver) current() *run {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.run
}

// waiter is a callback held on a label: once a resolve step names the label and the steps next wait, release closes,
// and taken closes once the query took the callback's answer.
type waiter struct{ release, taken chan struct{} }

// waiter queues a callback on label before the run sees the callback, so a resolve step that follows it finds it.
func (r *run) waiter(label string) waiter {
	w := waiter{make(chan struct{}), make(chan struct{})}
	r.mu.Lock()
	r.waiting[label] = append(r.waiting[label], w)
	r.mu.Unlock()
	return w
}

// waitFor holds a callback until a resolve step releases label, as the reference's callbacks wait on their promise
// whatever their abort signal says; the end of the query lets it go.
func (r *run) waitFor(label string, w waiter) error {
	r.event("wait:" + label)
	select {
	case <-w.release:
		return nil
	case <-r.quit:
		return errors.New("the query ended before a resolve step released " + label)
	}
}

// resolve releases the first callback waiting on label, as the reference's driver resolves the first promise: the
// callback goes on once the steps next wait.
func (r *run) resolve(label string) error {
	r.mu.Lock()
	queue := r.waiting[label]
	if len(queue) == 0 {
		r.mu.Unlock()
		return fmt.Errorf("resolve %s: no callback waits on it", label)
	}
	r.waiting[label] = queue[1:]
	r.pending = append(r.pending, queue[0])
	r.mu.Unlock()
	return nil
}

// UserMessage builds the stream message a send step gives, as the reference's driver builds it: the step's item as it
// is, or a user message whose content is the step's text or content, with the step's other keys, such as uuid and
// priority, beside it.
func UserMessage(s sdkparity.Send) claudesdk.UserMessage {
	if len(s.Item) > 0 {
		return claudesdk.UserMessage{Raw: s.Item}
	}
	content, _ := json.Marshal(s.Text)
	var rest claudesdk.Record[json.RawMessage]
	if len(s.Message) > 0 {
		_ = json.Unmarshal(s.Message, &rest)
		for _, f := range rest {
			if f.Key == "text" || f.Key == "content" {
				content = f.Value
			}
		}
		rest = slices.DeleteFunc(rest, func(f claudesdk.Field[json.RawMessage]) bool { return f.Key == "text" || f.Key == "content" })
	}
	message, _ := json.Marshal(claudesdk.Record[json.RawMessage]{{Key: "role", Value: json.RawMessage(`"user"`)}, {Key: "content", Value: content}})
	line, _ := json.Marshal(append(claudesdk.Record[json.RawMessage]{
		{Key: "type", Value: json.RawMessage(`"user"`)},
		{Key: "message", Value: message},
		{Key: "parent_tool_use_id", Value: json.RawMessage("null")},
	}, rest...))
	return claudesdk.UserMessage{Raw: line}
}

// release lifts the fake API's hold the scenario names, as the reference's driver does.
func (d *driver) release(name string) error {
	if d.host.API == "" {
		return nil
	}
	body, _ := json.Marshal(map[string]string{"release": name})
	resp, err := http.Post(d.host.API+"/control", "application/json", bytes.NewReader(body))
	if err != nil {
		return fmt.Errorf("release %s: %w", name, err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("the fake API refused release %s: %s", name, resp.Status)
	}
	return nil
}

// startSource is where the reference reports an error query.Start returns: query() throws when it refuses its
// options, and with a string prompt when its abortController was already aborted; anything else fails the first read.
func startSource(err error) string {
	var refused *claudesdk.OptionError
	var aborted *claudesdk.AbortError
	if errors.As(err, &refused) || errors.As(err, &aborted) {
		return "options"
	}
	return "query"
}

// YieldedLine is the yielded channel's line for a message the port yielded.
func YieldedLine(m claudesdk.Message) json.RawMessage {
	line, err := json.Marshal(asJavaScriptReads(m.Raw))
	if err != nil {
		panic("portdriver: encode a yielded line: " + err.Error())
	}
	return line
}

// asJavaScriptReads is a message as a TypeScript caller holds it and its driver's JSON writes it: JSON.parse reads
// each number as a double, a number out of range as Infinity, which JSON writes as null, and -0 as negative zero,
// which JSON writes as 0, and it keeps the last of duplicate keys. The port's Message.Raw keeps the CLI's bytes.
func asJavaScriptReads(raw json.RawMessage) any {
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	var v any
	if err := dec.Decode(&v); err != nil {
		return raw
	}
	return asJavaScriptValue(v)
}

func asJavaScriptValue(v any) any {
	switch v := v.(type) {
	case json.Number:
		f, _ := strconv.ParseFloat(v.String(), 64)
		switch {
		case math.IsInf(f, 0):
			return nil
		case f == 0:
			return 0.0
		}
		return f
	case map[string]any:
		for k, x := range v {
			v[k] = asJavaScriptValue(x)
		}
	case []any:
		for i, x := range v {
			v[i] = asJavaScriptValue(x)
		}
	}
	return v
}

// errorLine is the errors channel's line for err: its kind's name, instanceOf and data fields.
func ErrorLine(source string, err error) claudesdk.Record[any] {
	line := claudesdk.Record[any]{{Key: "source", Value: source}}
	var kinded claudesdk.KindError
	if !errors.As(err, &kinded) {
		return append(line, claudesdk.Field[any]{Key: "name", Value: "Error"})
	}
	k := kinded.Kind()
	line = append(line, claudesdk.Field[any]{Key: "name", Value: k.Name})
	if k.InstanceOf != "" {
		line = append(line, claudesdk.Field[any]{Key: "instanceOf", Value: k.InstanceOf})
	}
	return append(line, k.Fields...)
}
