package fakeagent_test

import (
	"bufio"
	"encoding/json"
	"io"
	"slices"
	"strings"
	"syscall"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// TestThePlayerReplaysEveryRecordingInProcess drives the in-process player as the reference drove the real CLI: each
// recorded stdin line, stdin end and signal at its recorded position, with a synctest.Wait after each stdin line as a
// caller in a bubble may make. What the player saw and wrote must be the
// recording on every channel the stand-in touches.
func TestThePlayerReplaysEveryRecordingInProcess(t *testing.T) {
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		t.Run(e.Name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				want := *e.Recording
				cli := fakeagent.PlayClaude(e.Scenario, want)
				parent := parentOf(want)
				for proc := range want.Spawns {
					driveAsRecorded(t, cli, want, proc, parent)
				}
				got := cli.Recording(parent)
				got.Meta = want.Meta
				w, g := sdkparity.Normalize(want), sdkparity.Normalize(got)
				diffs := sdkparity.Diff(e.Name, w, g, sdkparity.ChatReplay, nil)
				stdout := func(c sdkparity.Channels) sdkparity.Channels {
					return sdkparity.Channels{sdkparity.ChannelStdout: c[sdkparity.ChannelStdout]}
				}
				diffs = append(diffs, sdkparity.Diff(e.Name, stdout(w), stdout(g), sdkparity.Live, nil)...)
				for _, d := range diffs {
					t.Error(d)
				}
			})
		})
	}
}

// TestThePlayerStopsAtTheFirstStdinLineOutOfPlace: a caller whose stdin differs from the recording's, in kind or in
// position, gets exit 1 at that line and no further output.
func TestThePlayerStopsAtTheFirstStdinLineOutOfPlace(t *testing.T) {
	cases := []struct {
		name      string
		recording string
		caller    func(t *testing.T, p sdkparity.Process, ins []json.RawMessage)
	}{
		{"a line of another kind", "turns/plain-turn", func(t *testing.T, p sdkparity.Process, ins []json.RawMessage) {
			writeLine(t, p, ins[1])
		}},
		{"stdin ended before the output the reference read first", "turns/plain-turn", func(t *testing.T, p sdkparity.Process, ins []json.RawMessage) {
			writeLine(t, p, ins[0])
			writeLine(t, p, ins[1])
			p.Stdin().Close()
		}},
		{"a line written before the output the reference read first", "permissions/allow-bash-then-set-model", func(t *testing.T, p sdkparity.Process, ins []json.RawMessage) {
			writeLine(t, p, ins[0])
			writeLine(t, p, ins[1])
			writeLine(t, p, ins[2])
		}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				e := entry(t, c.recording)
				p, err := fakeagent.PlayClaude(e.Scenario, *e.Recording).Start(argv(e.Recording.Spawns[0]), env(e.Recording.Spawns[0], nil), "work")
				if err != nil {
					t.Fatal(err)
				}
				go c.caller(t, p, e.Recording.Lines(sdkparity.DirIn))
				out, _ := io.ReadAll(p.Stdout())
				said, _ := io.ReadAll(p.Stderr())
				exit := p.Wait()
				if exit.Code == nil || *exit.Code != 1 || len(out) != 0 || !strings.Contains(string(said), "fake claude:") {
					t.Fatalf("the player went on: exit %+v, stdout %q, stderr %q", exit, out, said)
				}
			})
		})
	}
}

// TestThePlayerAnswersANanosecondOfBubbleTimeLaterThenAtTheRecordedGaps: in process the player writes the first line
// of each run of output lines one nanosecond of bubble time after the stdin line it answers, so a caller's
// synctest.Wait alone returns before the run, and each later line of the run at its recorded gap after the one before.
func TestThePlayerAnswersANanosecondOfBubbleTimeLaterThenAtTheRecordedGaps(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		e := entry(t, "turns/plain-turn")
		p, err := fakeagent.PlayClaude(e.Scenario, *e.Recording).Start(argv(e.Recording.Spawns[0]), env(e.Recording.Spawns[0], nil), "work")
		if err != nil {
			t.Fatal(err)
		}
		arrived := make(chan time.Time)
		go func() {
			stdout := bufio.NewReader(p.Stdout())
			for {
				if _, err := stdout.ReadBytes('\n'); err != nil {
					return
				}
				arrived <- time.Now()
			}
		}()
		var wrote, last time.Time
		var before *sdkparity.WireEvent
		gaps := 0
		for _, ev := range e.Recording.Wire {
			switch ev.Dir {
			case sdkparity.DirIn:
				writeLine(t, p, ev.Line)
				wrote = time.Now()
				synctest.Wait()
				select {
				case <-arrived:
					t.Fatalf("the caller read a line before the bubble's clock moved past in #%d", ev.Seq)
				default:
				}
				before = nil
			case sdkparity.DirOut:
				at := <-arrived
				want := wrote.Add(time.Nanosecond)
				if before != nil {
					want = last.Add(time.Duration((ev.T - before.T) * float64(time.Millisecond)))
					gaps++
				}
				if !at.Equal(want) {
					t.Errorf("out #%d came %v after the stdin line, want %v", ev.Seq, at.Sub(wrote), want.Sub(wrote))
				}
				last, before = at, &ev
			}
		}
		if gaps == 0 {
			t.Fatal("turns/plain-turn has no run of two output lines")
		}
		p.Stdin().Close()
		if exit := p.Wait(); exit.Code == nil || *exit.Code != 0 {
			t.Fatalf("the player ended with %+v, want exit 0", exit)
		}
	})
}

// TestTheScriptedCLIRecordsAStubbornClose: a script that ignores stdin end and SIGTERM answers initialize with the
// caller's request id, and records stdin end, SIGTERM and, at SIGKILL, its death.
func TestTheScriptedCLIRecordsAStubbornClose(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		e := entry(t, "lifecycle/close-stubborn-cli")
		cli := fakeagent.ScriptClaude(e.Scenario)
		p, err := cli.Start([]string{"claude"}, nil, "work")
		if err != nil {
			t.Fatal(err)
		}
		stdout := bufio.NewReader(p.Stdout())
		writeLine(t, p, json.RawMessage(`{"type":"control_request","request_id":"caller-1","request":{"subtype":"initialize"}}`))
		var answer struct {
			Response struct {
				RequestID string `json:"request_id"`
			} `json:"response"`
		}
		if err := json.Unmarshal(readLine(t, stdout), &answer); err != nil || answer.Response.RequestID != "caller-1" {
			t.Fatalf("the initialize answer names request %q (%v), want caller-1", answer.Response.RequestID, err)
		}
		writeLine(t, p, json.RawMessage(`{"type":"user","message":{"role":"user","content":"say hello"},"parent_tool_use_id":null}`))
		readLine(t, stdout)
		p.Stdin().Close()
		if err := p.Signal(syscall.SIGTERM); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		if err := p.Signal(syscall.SIGKILL); err != nil {
			t.Fatalf("the stubborn CLI ended before SIGKILL: %v", err)
		}
		if exit := p.Wait(); exit.Signal != "SIGKILL" {
			t.Fatalf("the stubborn CLI ended with %+v, want SIGKILL", exit)
		}
		var lifecycle []string
		for _, ev := range cli.Recording(nil).Wire {
			if ev.Dir != sdkparity.DirIn && ev.Dir != sdkparity.DirOut {
				lifecycle = append(lifecycle, strings.TrimSpace(ev.Dir+" "+ev.Signal))
			}
		}
		if strings.Join(lifecycle, ", ") != "stdin_end, signal SIGTERM, death" {
			t.Fatalf("the stubborn CLI recorded %v", lifecycle)
		}
	})
}

// TestTheScriptedCLIWaitsForStdinEndThenSleepsOnTheBubblesClock: in process, an expect of stdin_end holds the asks
// after it until stdin ends, and a sleep takes its milliseconds of bubble time, as the executable takes them in real
// time when the reference records the scenario.
func TestTheScriptedCLIWaitsForStdinEndThenSleepsOnTheBubblesClock(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		e := entry(t, "lifecycle/ask-after-close")
		cli := fakeagent.ScriptClaude(e.Scenario)
		p, err := cli.Start([]string{"claude"}, nil, "work")
		if err != nil {
			t.Fatal(err)
		}
		stdout := bufio.NewReader(p.Stdout())
		writeLine(t, p, json.RawMessage(`{"type":"control_request","request_id":"caller-1","request":{"subtype":"initialize"}}`))
		readLine(t, stdout)
		writeLine(t, p, json.RawMessage(`{"type":"user","message":{"role":"user","content":"say hello"},"parent_tool_use_id":null}`))
		readLine(t, stdout)
		readLine(t, stdout)
		p.Stdin().Close()
		readLine(t, stdout)
		readLine(t, stdout)
		asked := time.Now()
		if exit := p.Wait(); exit.Code == nil || *exit.Code != 0 {
			t.Fatalf("the scripted CLI ended with %+v, want exit 0", exit)
		}
		if slept := time.Since(asked); slept != 500*time.Millisecond {
			t.Fatalf("the scripted CLI exited %v after its asks, want the script's 500ms sleep", slept)
		}
		var order []string
		for _, ev := range cli.Recording(nil).Wire {
			switch ev.Dir {
			case sdkparity.DirStdinEnd:
				order = append(order, ev.Dir)
			case sdkparity.DirOut:
				order = append(order, sdkparity.FrameKind(ev.Line))
			}
		}
		if want := "control_response/success, system/session_state_changed, assistant, stdin_end, control_request/can_use_tool, control_request/hook_callback"; strings.Join(order, ", ") != want {
			t.Fatalf("the scripted CLI wrote %q, want %q", strings.Join(order, ", "), want)
		}
	})
}

func driveAsRecorded(t *testing.T, cli *fakeagent.ClaudeCLI, rec sdkparity.Recording, proc int, parent []string) {
	t.Helper()
	p, err := cli.Start(argv(rec.Spawns[proc]), env(rec.Spawns[proc], parent), rec.Spawns[proc].Cwd)
	if err != nil {
		t.Fatal(err)
	}
	stdout := bufio.NewReader(p.Stdout())
	unterminated := false
	for _, ev := range rec.Wire {
		if ev.Proc != proc {
			continue
		}
		switch ev.Dir {
		case sdkparity.DirOut:
			if ev.Unterminated {
				unterminated = true
				continue
			}
			readLine(t, stdout)
		case sdkparity.DirIn:
			if ev.Raw != nil {
				writeLine(t, p, []byte(*ev.Raw))
			} else {
				writeLine(t, p, ev.Line)
			}
			synctest.Wait()
		case sdkparity.DirStdinEnd:
			p.Stdin().Close()
		case sdkparity.DirSignal:
			if err := p.Signal(signalNamed(ev.Signal)); err != nil {
				t.Fatal(err)
			}
		case sdkparity.DirDeath:
			if err := p.Signal(syscall.SIGKILL); err != nil {
				t.Fatal(err)
			}
		}
	}
	p.Wait()
	if unterminated {
		rest, err := io.ReadAll(stdout)
		if err != nil || len(rest) == 0 || rest[len(rest)-1] == '\n' {
			t.Errorf("stdout ends with %q (%v), want the recorded line with no newline after it", rest, err)
		}
	}
}

func entry(t *testing.T, name string) corpus.Entry {
	t.Helper()
	for _, e := range corpus.Load(t) {
		if e.Name == name && e.Recording != nil {
			return e
		}
	}
	t.Fatalf("the corpus has no recorded scenario %s", name)
	return corpus.Entry{}
}

func argv(s sdkparity.Spawn) []string {
	return append([]string{"claude"}, s.Argv...)
}

func parentOf(rec sdkparity.Recording) []string {
	var parent []string
	for _, s := range rec.Spawns {
		for _, e := range s.Env {
			if e[0] == '+' {
				continue
			}
			key, _, _ := strings.Cut(e[1:], "=")
			if !slices.Contains(parent, key+"=parent-value") {
				parent = append(parent, key+"=parent-value")
			}
		}
	}
	return parent
}

func env(s sdkparity.Spawn, parent []string) []string {
	var vars []string
	touched := map[string]bool{}
	for _, e := range s.Env {
		key, _, _ := strings.Cut(e[1:], "=")
		touched[key] = true
		if e[0] != '-' {
			vars = append(vars, e[1:])
		}
	}
	for _, kv := range parent {
		if key, _, _ := strings.Cut(kv, "="); !touched[key] {
			vars = append(vars, kv)
		}
	}
	return vars
}

func writeLine(t *testing.T, p sdkparity.Process, line []byte) {
	t.Helper()
	if _, err := p.Stdin().Write(append(append([]byte(nil), line...), '\n')); err != nil {
		t.Error(err)
	}
}

func readLine(t *testing.T, r *bufio.Reader) []byte {
	t.Helper()
	line, err := r.ReadBytes('\n')
	if err != nil {
		t.Fatalf("stdout ended early: %v", err)
	}
	return line
}

func signalNamed(name string) syscall.Signal {
	for _, sig := range []syscall.Signal{syscall.SIGTERM, syscall.SIGINT, syscall.SIGHUP} {
		if sdkparity.SignalName(sig) == name {
			return sig
		}
	}
	return 0
}
