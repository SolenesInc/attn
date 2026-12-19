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
	var started *sweepProcess
	spawn := func(o claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) {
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
	if o.PathToClaudeCodeExecutable.IsZero() {
		o.PathToClaudeCodeExecutable = claudesdk.Value("claude")
	}
	q, err := query.Start(context.Background(), query.Params{Prompt: query.Text("sweep"), Options: o, HostEnv: host, Spawn: spawn})
	if len(c.Error) > 0 && string(c.Error) != "null" {
		if err == nil {
			t.Fatalf("the port started a CLI; the reference failed with %s", c.Error)
		}
		source := "query"
		var refused *claudesdk.OptionError
		if errors.As(err, &refused) {
			source = "options"
		}
		got, _ := json.Marshal(portdriver.ErrorLine(source, err))
		sameJSON(t, "error", c.Error, got)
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
	if !slices.Equal(started.args, c.Spawns[0].Argv) {
		t.Errorf("argv %q, the reference %q", started.args, c.Spawns[0].Argv)
	}
	env := sdkparity.EnvDelta(host, started.env)
	want := slices.Clone(c.Spawns[0].Env)
	slices.Sort(env)
	slices.Sort(want)
	if !slices.Equal(env, want) {
		t.Errorf("env %q, the reference %q", env, want)
	}
	if len(started.stdin) != len(c.Stdin) {
		t.Fatalf("stdin %q, the reference wrote %d lines", started.stdin, len(c.Stdin))
	}
	for i, line := range started.stdin {
		sameJSON(t, "stdin", c.Stdin[i].Line, withRequestOrdinals(line))
	}
}

// sweepProcess is the sweep's claude: it keeps argv, env and stdin up to the first user line, then exits 0.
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
		}
	}()
	return p
}

func (p *sweepProcess) Stdin() io.WriteCloser           { return p.in }
func (p *sweepProcess) Stdout() io.ReadCloser           { return p.out }
func (p *sweepProcess) Stderr() io.ReadCloser           { return io.NopCloser(strings.NewReader("")) }
func (p *sweepProcess) Signal(sig syscall.Signal) error { return nil }
func (p *sweepProcess) Wait() (claudesdk.Opt[int], string) {
	<-p.done
	return claudesdk.Value(0), ""
}

func withRequestOrdinals(line []byte) []byte {
	var frame map[string]any
	if json.Unmarshal(line, &frame) != nil {
		return line
	}
	if _, ok := frame["request_id"]; ok {
		frame["request_id"] = "<req:1>"
	}
	out, _ := json.Marshal(frame)
	return out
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
