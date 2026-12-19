// Package portdriver drives the Go port through a scenario as scripts/sdk-parity/node/driver.mjs drives the
// TypeScript SDK, and writes the same four channels under their TypeScript names: yielded, callbacks, calls, errors.
package portdriver

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/sdkparity"
)

// Host is where the port's queries run: the executable they start (the port's default when empty), the environment
// and cwd the CLI inherits, and Spawn when the CLI runs in process.
type Host struct {
	Executable string
	Cwd        string
	Env        []string
	Spawn      claudesdk.SpawnClaudeCodeProcess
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
	sc   sdkparity.Scenario
	host Host
	mu   sync.Mutex
	out  Channels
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
		raw, err := resolveMarkers(q.Options, d.host.Env)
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
	if d.host.Cwd != "" && o.Cwd.IsZero() {
		o.Cwd = claudesdk.Value(d.host.Cwd)
	}
	for _, give := range callbackFamilies {
		give(&o, d.sc.Callbacks, d)
	}
	return o, nil
}

func (d *driver) query(spec sdkparity.QuerySpec) error {
	if spec.Entry != "" && spec.Entry != sdkparity.EntryQuery {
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
	r := &run{d: d, ctx: ctx, abort: abort, options: o, spec: spec, seen: map[string]int{}, changed: make(chan struct{})}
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
	for _, step := range steps {
		if err := r.step(step); err != nil {
			return err
		}
	}
	r.finish()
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

	mu       sync.Mutex
	seen     map[string]int
	awaited  map[string]int
	changed  chan struct{}
	paused   bool
	returned bool
	done     chan struct{}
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
	q, err := query.Start(r.ctx, query.Params{Prompt: p, Options: r.options, HostEnv: r.d.host.Env, Spawn: r.d.host.Spawn})
	if err != nil {
		r.d.record(&r.d.out.Errors, ErrorLine(startSource(err), err))
		r.event("error")
		close(r.done)
		return
	}
	r.q = q
	go r.read()
}

func (r *run) read() {
	defer close(r.done)
	for m, err := range r.q.Messages() {
		if err != nil {
			r.d.record(&r.d.out.Errors, ErrorLine("query", err))
			r.event("error")
			return
		}
		r.waitUnpaused()
		if r.isReturned() {
			return
		}
		r.d.record(&r.d.out.Yielded, asJavaScriptReads(m.Raw))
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

func (r *run) event(name string) {
	r.mu.Lock()
	r.seen[name]++
	close(r.changed)
	r.changed = make(chan struct{})
	r.mu.Unlock()
}

func (r *run) await(name string) {
	r.mu.Lock()
	if r.awaited == nil {
		r.awaited = map[string]int{}
	}
	r.awaited[name]++
	want := r.awaited[name]
	for r.seen[name] < want {
		changed := r.changed
		r.mu.Unlock()
		select {
		case <-changed:
		case <-r.done:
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

func (r *run) waitUnpaused() {
	r.mu.Lock()
	for r.paused {
		changed := r.changed
		r.mu.Unlock()
		<-changed
		r.mu.Lock()
	}
	r.mu.Unlock()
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
		r.input <- inputItem{message: userMessage(*s.Send)}
	case s.Await != "":
		r.await(s.Await)
	case s.Call != "":
		return r.call(s)
	case s.Pause:
		r.mu.Lock()
		r.paused = true
		r.mu.Unlock()
	case s.Resume:
		r.mu.Lock()
		r.paused = false
		close(r.changed)
		r.changed = make(chan struct{})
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
		if r.q != nil {
			r.q.Close()
		}
	}
	return nil
}

func (r *run) endInput() {
	if r.input != nil && !r.ended {
		r.ended = true
		close(r.input)
	}
}

func (r *run) finish() {
	r.endInput()
	<-r.done
	if r.q != nil {
		<-r.q.Done()
	}
}

// userMessage builds the stream message a send step gives: text as a user message the way the reference's driver
// builds it, or the message as given.
func userMessage(s sdkparity.Send) claudesdk.UserMessage {
	if len(s.Message) > 0 {
		return claudesdk.UserMessage{Raw: s.Message}
	}
	type message struct {
		Role    string `json:"role"`
		Content string `json:"content"`
	}
	line, _ := json.Marshal(struct {
		Type            string  `json:"type"`
		Message         message `json:"message"`
		ParentToolUseID *string `json:"parent_tool_use_id"`
	}{"user", message{"user", s.Text}, nil})
	return claudesdk.UserMessage{Raw: line}
}

// startSource is where the reference reports an error query.Start returns: query() throws only when it refuses its
// options; anything else fails the first read.
func startSource(err error) string {
	var refused *claudesdk.OptionError
	if errors.As(err, &refused) {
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

// asJavaScriptReads is a message as a TypeScript caller holds it: JSON.parse reads each number as a double and keeps
// the last of duplicate keys. The port's Message.Raw keeps the CLI's bytes.
func asJavaScriptReads(raw json.RawMessage) any {
	var v any
	if err := json.Unmarshal(raw, &v); err != nil {
		return raw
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
