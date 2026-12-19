package query_test

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

type sweepCase struct {
	Case    string                           `json:"case"`
	Options map[string]json.RawMessage       `json:"options"`
	Spawns  []sdkparity.Spawn                `json:"spawns"`
	Stdin   []struct{ Line json.RawMessage } `json:"stdin"`
	Error   json.RawMessage                  `json:"error"`
}

// TestSweepCasesSpawnLikeTheSDK: for every case of the options sweep whose options the port has ported, the port
// starts the CLI with the reference's argv and env and writes its first stdin lines, or refuses as the reference did.
func TestSweepCasesSpawnLikeTheSDK(t *testing.T) {
	ported := portedOptions(t)
	data, err := os.ReadFile("../../sdkparity/corpus/sweep.jsonl")
	if err != nil {
		t.Fatal(err)
	}
	checked := 0
	lines := bufio.NewScanner(bytes.NewReader(data))
	lines.Buffer(nil, 64<<20)
	for lines.Scan() {
		var c sweepCase
		if err := json.Unmarshal(lines.Bytes(), &c); err != nil {
			t.Fatal(err)
		}
		if !allPorted(c.Options, ported) {
			continue
		}
		checked++
		t.Run(c.Case, func(t *testing.T) { sweep(t, c) })
	}
	if checked == 0 {
		t.Fatal("no sweep case has only ported options")
	}
}

func portedOptions(t *testing.T) []string {
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	files, err := corpus.ClassificationFiles()
	if err != nil {
		t.Fatal(err)
	}
	var fields []string
	for id, l := range sdkparity.Classify(m, files).Rows {
		if field, ok := strings.CutPrefix(id, "member:Options."); ok && l.Status == sdkparity.Ported {
			fields = append(fields, field)
		}
	}
	return fields
}

func allPorted(options map[string]json.RawMessage, ported []string) bool {
	for field := range options {
		if !slices.Contains(ported, field) {
			return false
		}
	}
	return true
}

func sweep(t *testing.T, c sweepCase) {
	host := []string{"PATH=/usr/bin:/bin", "HOME=/sweep", "USER=sdk-parity", "CLAUDE_CODE_ENTRYPOINT=attn"}
	raw, err := json.Marshal(c.Options)
	if err != nil {
		t.Fatal(err)
	}
	work := filepath.Join(t.TempDir(), "work")
	for _, dir := range []string{"sub", "-dash"} {
		if err := os.MkdirAll(filepath.Join(work, dir), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	var started *sweepProcess
	spawn := func(o claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) {
		if o.Cwd != "" && !filepath.IsAbs(o.Cwd) {
			o.Cwd = filepath.Join(work, o.Cwd)
		}
		if _, err := os.Stat(o.Cwd); o.Cwd != "" && err != nil {
			return query.Exec(o)
		}
		started = newSweepProcess(o)
		return started, nil
	}
	raw = bytes.ReplaceAll(raw, []byte(`"$claude"`), []byte(`"claude"`))
	if bytes.Contains(raw, []byte(`"$missing"`)) {
		missing, _ := json.Marshal(filepath.Join(t.TempDir(), "missing", "claude"))
		raw = bytes.ReplaceAll(raw, []byte(`"$missing"`), missing)
		spawn = nil
	}
	if raw, err = portdriver.ResolveMarkers(raw, host); err != nil {
		t.Fatal(err)
	}
	var o claudesdk.Options
	if err := json.Unmarshal(raw, &o); err != nil {
		t.Fatal(err)
	}
	ctx := sweepFunctions(t, raw, &o, spawn)
	if o.PathToClaudeCodeExecutable.IsZero() {
		o.PathToClaudeCodeExecutable = claudesdk.Value("claude")
	}
	q, err := query.Start(ctx, query.Params{Prompt: query.Text("sweep"), Options: o, HostEnv: host, Spawn: spawn})
	if err == nil && len(c.Error) > 0 && string(c.Error) != "null" {
		for range q.Messages() {
		}
		err = q.Err()
	}
	if len(c.Error) > 0 && string(c.Error) != "null" {
		if err == nil {
			t.Fatalf("the port started a CLI; the reference failed with %s", c.Error)
		}
		source := "query"
		var refused *claudesdk.OptionError
		var aborted *claudesdk.AbortError
		if errors.As(err, &refused) || errors.As(err, &aborted) {
			source = "options"
		}
		sameJSON(t, "error", c.Error, sweepErrorLine(source, err))
		return
	}
	if err != nil {
		t.Fatalf("the port refused: %v", err)
	}
	for range q.Messages() {
	}
	if started == nil {
		t.Fatal("the port started no CLI")
	}
	root := t.TempDir()
	rec := sdkparity.Recording{Spawns: []sdkparity.Spawn{{Argv: started.args, Env: sdkparity.EnvDelta(host, started.env)}}}
	for _, line := range started.stdin {
		rec.Wire = append(rec.Wire, sdkparity.LineEvent(sdkparity.DirIn, line))
	}
	ch := sdkparity.Normalize(sdkparity.Scrub(sdkparity.Portable(rec, root)))
	wantArgv, _ := json.Marshal(c.Spawns[0].Argv)
	sameJSON(t, "argv", wantArgv, ch[sdkparity.ChannelArgv][0].Value)
	wantEnv := slices.Clone(c.Spawns[0].Env)
	slices.Sort(wantEnv)
	wantEnvJSON, _ := json.Marshal(wantEnv)
	sameJSON(t, "env", wantEnvJSON, ch[sdkparity.ChannelEnv][0].Value)
	stdin := ch[sdkparity.ChannelStdin]
	if len(stdin) != len(c.Stdin) {
		t.Fatalf("stdin %q, the reference wrote %d lines", started.stdin, len(c.Stdin))
	}
	for i, item := range stdin {
		want, _ := json.Marshal(map[string]json.RawMessage{"line": c.Stdin[i].Line})
		sameJSON(t, "stdin", want, item.Value)
	}
}

// sweepFunctions gives o what each $fn: marker of the case's options stands for in sweep.mjs, and returns the context
// the query runs under: already cancelled for an aborted controller.
func sweepFunctions(t *testing.T, raw json.RawMessage, o *claudesdk.Options, spawn claudesdk.SpawnClaudeCodeProcess) context.Context {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(raw, &fields); err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	for field, v := range fields {
		var marker string
		_ = json.Unmarshal(v, &marker)
		switch {
		case field == "hooks":
			o.Hooks = claudesdk.Value(sweepHooks(t, v))
		case marker == "$fn:canUseTool":
			o.CanUseTool = func(context.Context, string, json.RawMessage, claudesdk.ToolPermissionOptions) (*claudesdk.PermissionResult, error) {
				return nil, errors.New("the sweep answers no permission prompt")
			}
		case marker == "$fn:onElicitation":
			o.OnElicitation = func(context.Context, json.RawMessage) (json.RawMessage, error) {
				return claudesdk.ElicitationDecline, nil
			}
		case marker == "$fn:onUserDialog":
			o.OnUserDialog = func(context.Context, json.RawMessage) (json.RawMessage, error) {
				return json.RawMessage(`{"behavior":"cancelled"}`), nil
			}
		case marker == "$fn:stderr":
			o.Stderr = func(string) {}
		case marker == "$fn:abortController":
			o.AbortController = claudesdk.Value(claudesdk.AbortController{})
		case marker == "$fn:abortedController":
			o.AbortController = claudesdk.Value(claudesdk.AbortController{})
			aborted, cancel := context.WithCancel(ctx)
			cancel()
			ctx = aborted
		case marker == "$fn:spawn":
			o.SpawnClaudeCodeProcess = spawn
		case strings.HasPrefix(marker, "$fn:"):
			t.Fatalf("the sweep test gives no value for %s", marker)
		}
	}
	return ctx
}

// sweepHooks is a hooks option whose callbacks are $fn:hook markers, each a callback the sweep never calls.
func sweepHooks(t *testing.T, raw json.RawMessage) claudesdk.Record[[]claudesdk.HookCallbackMatcher] {
	var events claudesdk.Record[[]struct {
		Matcher   claudesdk.Opt[string]  `json:"matcher"`
		Hooks     []string               `json:"hooks"`
		Timeout   claudesdk.Opt[float64] `json:"timeout"`
		OnFailure claudesdk.Opt[string]  `json:"onFailure"`
	}]
	if err := json.Unmarshal(raw, &events); err != nil {
		t.Fatal(err)
	}
	hooks := claudesdk.Record[[]claudesdk.HookCallbackMatcher]{}
	for _, e := range events {
		groups := []claudesdk.HookCallbackMatcher{}
		for _, g := range e.Value {
			m := claudesdk.HookCallbackMatcher{Matcher: g.Matcher, Timeout: g.Timeout, OnFailure: g.OnFailure, Hooks: []claudesdk.HookCallback{}}
			for range g.Hooks {
				m.Hooks = append(m.Hooks, func(context.Context, claudesdk.HookInput, claudesdk.Opt[string]) (claudesdk.HookJSONOutput, error) {
					return nil, errors.New("the sweep runs no hook")
				})
			}
			groups = append(groups, m)
		}
		hooks = append(hooks, claudesdk.Field[[]claudesdk.HookCallbackMatcher]{Key: e.Key, Value: groups})
	}
	return hooks
}

// sweepCLIVersion is the pinned CLI's version, which the sweep's claude answers initialize with.
var sweepCLIVersion = func() string {
	var pin struct {
		CLI string `json:"cli"`
	}
	data, _ := os.ReadFile("../../sdkparity/corpus/pin.json")
	_ = json.Unmarshal(data, &pin)
	return pin.CLI
}()

// sweepProcess is the sweep's claude, as scripts/sdk-parity's sweep CLI: it keeps argv, env and stdin up to the first
// user line, answers initialize with the pinned CLI's version, capability fields and the confirmations of what the
// request carried, and every other control request with success, then exits 0.
type sweepProcess struct {
	args, env []string
	stdin     [][]byte
	in        *io.PipeWriter
	out       *io.PipeReader
	done      chan struct{}
}

func newSweepProcess(o claudesdk.SpawnOptions) *sweepProcess {
	inR, inW := io.Pipe()
	outR, outW := io.Pipe()
	p := &sweepProcess{args: o.Args, env: o.Env, in: inW, out: outR, done: make(chan struct{})}
	go func() {
		defer close(p.done)
		defer outW.Close()
		lines := bufio.NewReader(inR)
		for {
			line, err := lines.ReadBytes('\n')
			if err != nil {
				return
			}
			p.stdin = append(p.stdin, bytes.TrimSuffix(line, []byte("\n")))
			if bytes.Contains(line, []byte(`"type":"user"`)) {
				go io.Copy(io.Discard, inR)
				return
			}
			if reply := sweepAnswer(line); reply != nil {
				if _, err := outW.Write(append(reply, '\n')); err != nil {
					return
				}
			}
		}
	}()
	return p
}

func sweepAnswer(line []byte) []byte {
	var msg struct {
		Type      string                     `json:"type"`
		RequestID string                     `json:"request_id"`
		Request   map[string]json.RawMessage `json:"request"`
	}
	if json.Unmarshal(line, &msg) != nil || msg.Type != "control_request" {
		return nil
	}
	response := map[string]any{}
	if string(msg.Request["subtype"]) == `"initialize"` {
		response["claude_code_version"] = sweepCLIVersion
		response["capabilities"] = []any{}
		response["hook_on_failure_supported"] = true
		response["hooks_when_unanswered_kept"] = 0
		response["other_hook_ask_outranks_host"] = true
		for field, flag := range map[string]string{"mcpServers": "mcp_servers_applied", "settings": "settings_applied", "plugins": "plugins_applied"} {
			if _, ok := msg.Request[field]; ok {
				response[flag] = true
			}
		}
	}
	reply, _ := json.Marshal(map[string]any{"type": "control_response", "response": map[string]any{"subtype": "success", "request_id": msg.RequestID, "response": response}})
	return reply
}

func (p *sweepProcess) Stdin() io.WriteCloser           { return p.in }
func (p *sweepProcess) Stdout() io.ReadCloser           { return p.out }
func (p *sweepProcess) Stderr() io.ReadCloser           { return io.NopCloser(strings.NewReader("")) }
func (p *sweepProcess) Signal(sig syscall.Signal) error { return nil }
func (p *sweepProcess) Wait() (claudesdk.Opt[int], string) {
	<-p.done
	return claudesdk.Value(0), ""
}

// sweepErrorLine is the port's error as sweep.mjs records one: the driver's error line without instanceOf, which
// sweep.mjs does not record.
func sweepErrorLine(source string, err error) []byte {
	var line map[string]any
	b, _ := json.Marshal(portdriver.ErrorLine(source, err))
	_ = json.Unmarshal(b, &line)
	delete(line, "instanceOf")
	b, _ = json.Marshal(line)
	return b
}

func sameJSON(t *testing.T, what string, want, got []byte) {
	t.Helper()
	var w, g any
	if err := json.Unmarshal(want, &w); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(got, &g); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(w, g) {
		t.Errorf("%s %s, the reference %s", what, got, want)
	}
}
