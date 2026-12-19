package portdriver

import (
	"encoding/json"
	"io"
	"slices"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
)

// Run drives the port through sc against an in-process stand-in, inside the caller's synctest bubble, and returns
// what the stand-in saw and the caller got, each spawn's env as its delta against the driver's own environment.
func Run(t testing.TB, sc sdkparity.Scenario, cli *fakeagent.ClaudeCLI) sdkparity.Recording {
	t.Helper()
	env := HostEnv(sc)
	out, err := Drive(sc, Host{
		Env:        env,
		MCPServers: ReplayMCPServers(sc),
		Spawn: func(o claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) {
			p, err := cli.Start(append([]string{o.Command}, o.Args...), o.Env, o.Cwd)
			if err != nil {
				return nil, err
			}
			return process{p, new(atomic.Bool)}, nil
		},
	})
	if err != nil {
		t.Fatalf("drive %s: %v", sc.Name, err)
	}
	rec := cli.Recording(env)
	rec.Yielded, rec.Callbacks, rec.Calls, rec.Errors = out.Yielded, out.Callbacks, out.Calls, out.Errors
	return sdkparity.Scrub(sdkparity.Portable(rec, InProcessRoot))
}

// WithoutSpawnHook is r without the spawn hook's calls, whose input is the host's command line and environment,
// which only a live run shares with the reference.
func WithoutSpawnHook(r sdkparity.Recording) sdkparity.Recording {
	r.Callbacks = slices.DeleteFunc(slices.Clone(r.Callbacks), func(line json.RawMessage) bool {
		var c struct {
			Callback string `json:"callback"`
		}
		return json.Unmarshal(line, &c) == nil && c.Callback == "spawnClaudeCodeProcess"
	})
	return r
}

// InProcessRoot stands for the run root in a run with no folder of its own, as HostEnv's HOME sits under it, so a
// recording's placeholders, such as a loopback port, compare.
const InProcessRoot = "/sdk-parity"

// HostEnv is the environment an in-process run gives the port: a fixed stand-in for the base environment with the
// scenario's parent variables on top.
func HostEnv(sc sdkparity.Scenario) []string {
	env := []string{
		"PATH=/usr/bin:/bin", "HOME=/sdk-parity/home", "USER=sdk-parity", "CLAUDE_CODE_ENTRYPOINT=attn",
	}
	for k, v := range sc.ParentEnv {
		env = slices.DeleteFunc(env, func(kv string) bool { return len(kv) > len(k) && kv[:len(k)+1] == k+"=" })
		env = append(env, k+"="+v)
	}
	slices.Sort(env)
	return env
}

type process struct {
	p     sdkparity.Process
	wrote *atomic.Bool
}

// settled hands the port the stand-in's first output after the port wrote to it only once the bubble settled, as
// the reference's CLI takes real time to answer what it reads: what the port does meanwhile without waiting on the
// CLI, such as taking the next item of its prompt stream, comes first (turns/control-item-in-prompt-stream). Output
// the port did not write before, such as a second line of the same answer, comes at once (lifecycle/duplicate-request-id).
type settled struct {
	io.ReadCloser
	wrote *atomic.Bool
}

// settleStep is the least the bubble's clock moves.
const settleStep = time.Nanosecond

func (s settled) Read(b []byte) (int, error) {
	n, err := s.ReadCloser.Read(b)
	if s.wrote.Swap(false) {
		time.Sleep(settleStep)
	}
	return n, err
}

type written struct {
	io.WriteCloser
	wrote *atomic.Bool
}

func (w written) Write(b []byte) (int, error) {
	w.wrote.Store(true)
	return w.WriteCloser.Write(b)
}

func (p process) Stdin() io.WriteCloser           { return written{p.p.Stdin(), p.wrote} }
func (p process) Stdout() io.ReadCloser           { return settled{p.p.Stdout(), p.wrote} }
func (p process) Stderr() io.ReadCloser           { return p.p.Stderr() }
func (p process) Signal(sig syscall.Signal) error { return p.p.Signal(sig) }

func (p process) Wait() (claudesdk.Opt[int], string) {
	exit := p.p.Wait()
	if exit.Code != nil {
		return claudesdk.Value(*exit.Code), ""
	}
	return claudesdk.Opt[int]{}, exit.Signal
}
