package main_test

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestOutpostSocketCommandsReachHome(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t)
	for _, stack := range []*testworld.Stack{home, outpost} {
		stack.Vars = append(stack.Vars, "SHELL=/bin/bash")
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	requireStdout(t, home.Attn("settings", "set", "analytics.enabled", "true"), "true")
	requireStdout(t, outpost.Attn("settings", "set", "analytics.enabled", "true"), "true")
	requireStdout(t, outpost.Attn("seed", "plant", "A seed planted from the outpost", "-m", "Forward this to the home"), "seed-planted-outpost")
	requireStdout(t, home.Attn("seed", "ls"), "A seed planted from the outpost")
	requireStdout(t, outpost.Attn("seed", "ls"), "A seed planted from the outpost")
	id := home.Spawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), outpost.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	pair.App.TypeLine(id, "attn seed plant 'A seed from the outpost shell' -m 'Home garden'; attn seed ls; printf '__garden_%s\\n' done")
	pair.App.AwaitScreen(id, "__garden_done")
	requireStdout(t, home.Attn("seed", "ls"), "A seed from the outpost shell")
	terminal := protocol.TerminalID(pair.App.Terminal(id))
	caller, err := outpost.Client().CallerSession(terminal)
	if err != nil || caller != protocol.SessionID(id) {
		t.Fatalf("outpost caller: %+v, %v", caller, err)
	}
	if err := outpost.Client().UpdateState(terminal, protocol.StateWorking); err != nil {
		t.Fatal(err)
	}
	if err := outpost.Client().OpenSentFilesFromTerminal(terminal, nil); err != nil {
		t.Fatal(err)
	}
	if err := outpost.Client().RecordPullRequestCreatedFromTerminal(terminal, "https://github.com/example/project/pull/1"); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSession(pair.App, id, func(s protocol.Session) bool {
		return len(s.PullRequests) == 1 && s.PullRequests[0].Number == 1
	})
	pair.Disconnect()
	if offline := outpost.Attn("seed", "ls"); offline.Code == 0 {
		t.Fatalf("seed ls from the outpost succeeded with the home unreachable: %+v", offline)
	}
	if err := outpost.Client().UpdateState(terminal, protocol.StateWaitingInput); err != nil {
		t.Fatalf("state hook with the home unreachable: %v; hooks run on the outpost", err)
	}
	if err := outpost.Client().OpenSentFilesFromTerminal(terminal, nil); err != nil {
		t.Fatalf("open_sent_files hook with the home unreachable: %v; hooks run on the outpost", err)
	}
	t.Log("plain shell and outpost shell use the home garden; the outpost names its own caller; hooks run on the outpost with the home unreachable; the monitor's PR report reaches the home through Call")
}

func TestOutpostForwardPreservesHalfCloseStreamsSubscriptionsAndReportsBridgeLoss(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	conn, err := outpost.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := conn.SetReadDeadline(time.Now().Add(fakeagent.HangGuard)); err != nil {
		t.Fatal(err)
	}
	if err := json.NewEncoder(conn).Encode(protocol.QueryMessage{Cmd: protocol.CmdQuery}); err != nil {
		t.Fatal(err)
	}
	if err := conn.(*net.UnixConn).CloseWrite(); err != nil {
		t.Fatal(err)
	}
	var response protocol.Response
	decoder := json.NewDecoder(conn)
	if err := decoder.Decode(&response); err != nil || !response.Ok {
		t.Fatalf("response after caller half-close: %+v, %v", response, err)
	}
	if err := decoder.Decode(&response); !errors.Is(err, io.EOF) {
		t.Fatalf("response after half-close did not end: ok=%v error=%q read=%v", response.Ok, protocol.Deref(response.Error), err)
	}
	requireStdout(t, home.Attn("doc", "define", "tests/router", "tasks", "title:string"), "tasks")
	watch := outpost.Launch(testworld.Invocation{Args: []string{"doc", "watch", "tests/router", "tasks", "--json"}})
	watch.AwaitStdout(`"documents": []`)
	requireStdout(t, home.Attn("doc", "put", "tests/router", "tasks", "one", `{"title":"streamed from home"}`), "wrote")
	watch.AwaitStdout("streamed from home")
	requireStdout(t, home.Attn("doc", "undefine", "tests/router", "tasks"), "removed")
	if result := watch.Wait(); result.Code == 0 || !strings.Contains(result.Stderr, "collection") {
		t.Fatalf("subscription must report its end: %+v", result)
	}
	t.Log("forward streamed the initial window, mutation and subscription end")
	requireStdout(t, home.Attn("doc", "define", "tests/router", "tasks", "title:string"), "tasks")
	watch = outpost.Launch(testworld.Invocation{Args: []string{"doc", "watch", "tests/router", "tasks", "--json"}})
	watch.AwaitStdout(`"documents": []`)
	pair.Disconnect()
	result := watch.Wait()
	name, err := os.Hostname()
	if err != nil {
		t.Fatal(err)
	}
	if result.Code == 0 || !strings.Contains(result.Stderr, "lost "+name+" during this call; it may have run") {
		t.Fatalf("lost bridge: %+v", result)
	}
	t.Log(strings.TrimSpace(result.Stderr))
}

func TestOutpostForwardReportsUnreachableWhenHomeDropsBeforeChannelOpens(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	opening := outpost.PauseAt(pausepoint.ForwardChannelOpening)
	pair.Start()

	call := outpost.Launch(testworld.Invocation{Args: []string{"seed", "ls"}})
	opening.Await()
	home.Stop()
	opening.Release()

	result := call.Wait()
	name, err := os.Hostname()
	if err != nil {
		t.Fatal(err)
	}
	want := name + " is unreachable; this needs it now"
	if result.Code == 0 || !strings.Contains(result.Stderr, want) || strings.Contains(result.Stderr, "lost "+name+" during this call") {
		t.Fatalf("forward while home dropped before channel open: %+v, want %q", result, want)
	}
}

func TestOutpostForwardCallerHangupCancelsTerminalWaitAtHome(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	waiting := outpost.PauseAt(pausepoint.PtyWaitBlock)
	outpost.Vars = append(outpost.Vars, "SHELL=/bin/bash")
	pair.Start()
	id := home.Spawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), outpost.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	fifo := makeFifo(t, outpost.Path("hold.fifo"))
	pair.App.TypeLine(id, "printf '__blocking_%s\\n' ready; read line < "+fifo)
	pair.App.AwaitScreen(id, "__blocking_ready")
	conn, err := outpost.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(protocol.RunCommandMessage{Cmd: protocol.CmdRunCommand, Command: "terminal wait", SessionID: protocol.Ptr(protocol.SessionID(id)), Args: json.RawMessage(`{"terminal":"` + pair.App.Terminal(id) + `","until":"prompt"}`)}); err != nil {
		t.Fatal(err)
	}
	waiting.Await()
	if err := conn.(*net.UnixConn).CloseWrite(); err != nil {
		t.Fatal(err)
	}
	waiting.Release()
	var response protocol.Response
	if err := json.NewDecoder(conn).Decode(&response); err != nil || response.CommandRefusal == nil || !strings.Contains(response.CommandRefusal.Message, "context canceled") {
		t.Fatalf("wait did not end when caller hung up: %+v, %v", response, err)
	}
	writeFifo(t, fifo, "done\n")
	t.Logf("wait at the home ended on caller EOF: %s", response.CommandRefusal.Message)
}

func TestTerminalTimeoutBoundsACallTheOutpostForwardHolds(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	home.Vars = append(home.Vars, "SHELL=/bin/bash")
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	forwarding := home.PauseEvery(pausepoint.ForwardSocketCreated)
	pair.Start()
	shell := fakeagent.Harness(protocol.SessionAgentShell)
	target := home.Spawn(pair.App, shell, home.Path("target"))
	caller := home.Spawn(pair.App, shell, outpost.Path("caller"), func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	pair.App.TypeLine(target, "printf '__blocking_%s\\n' ready; read line")
	pair.App.AwaitScreen(target, "__blocking_ready")
	for _, args := range [][]string{
		{"wait", pair.App.Terminal(target), "--until", "prompt", "--timeout", "0.2"},
		{"run", pair.App.Terminal(target), "true", "--wait", "--timeout", "0.2"},
	} {
		forwarded := outpost.Launch(testworld.Invocation{Terminal: pair.App.Terminal(caller), Args: append([]string{"terminal"}, args...)})
		forwarding.Await()
		result := forwarded.Wait()
		forwarding.Release()
		if result.Code != 124 || !strings.Contains(result.Stderr, "deadline exceeded") {
			t.Fatalf("terminal %s while the forward to the home is held: %+v, want exit 124 at its deadline", args[0], result)
		}
	}
}

func TestLaunchingLocalShellDoesNotKeepForwardedSocketOpen(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	created := home.PauseAt(pausepoint.ForwardSocketCreated)
	pair.Start()
	conn, err := outpost.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := conn.SetReadDeadline(time.Now().Add(fakeagent.HangGuard)); err != nil {
		t.Fatal(err)
	}
	if err := json.NewEncoder(conn).Encode(protocol.QueryMessage{Cmd: protocol.CmdQuery}); err != nil {
		t.Fatal(err)
	}
	created.Await()
	id := home.Spawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), home.Path("local-shell"))
	created.Release()
	decoder := json.NewDecoder(conn)
	var response protocol.Response
	if err := decoder.Decode(&response); err != nil || !response.Ok {
		t.Fatalf("forwarded response: %+v, %v", response, err)
	}
	if err := decoder.Decode(&response); !errors.Is(err, io.EOF) {
		t.Fatalf("forwarded connection stayed open after its response: ok=%v error=%q read=%v", response.Ok, protocol.Deref(response.Error), err)
	}
	pair.App.TypeLine(id, "printf '__still_%s\\n' live")
	pair.App.AwaitScreen(id, "__still_live")
	t.Log("forwarded connection ended while the shell launched during socket creation remained live")
}

func TestOutpostForwardRefusalsNameTheHostAndHome(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	if err := outpost.Client().OpenSentFiles("", nil); err == nil || !strings.Contains(err.Error(), "outpost") {
		t.Fatalf("id-form sent files must refuse outpost paths: %v", err)
	}
	for _, args := range [][]string{{"open", "/tmp/missing-on-the-outpost.md"}, {"browser", "open", "https://example.com"}} {
		result := outpost.Attn(args...)
		if result.Code == 0 || !strings.Contains(result.Stderr, "outpost") {
			t.Fatalf("refuse %v naming outpost: %+v", args, result)
		}
		t.Logf("%v: %s", args, strings.TrimSpace(result.Stderr))
	}
	conn, err := home.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(protocol.ClientHelloMessage{Cmd: protocol.CmdClientHello}); err != nil {
		t.Fatal(err)
	}
	var refusal protocol.Response
	if err := json.NewDecoder(conn).Decode(&refusal); err != nil {
		t.Fatal(err)
	}
	if protocol.Deref(refusal.Error) != "client_hello declares no placement" {
		t.Fatalf("undeclared placement: %+v", refusal)
	}
	t.Log(protocol.Deref(refusal.Error))
	home.Stop()
	var accept *testworld.Pause
	for _, restart := range []bool{false, true} {
		if restart {
			outpost.Stop()
			accept = outpost.PauseAt(pausepoint.OutpostBridgeAccept)
			outpost.Start()
		}
		name, err := os.Hostname()
		if err != nil {
			t.Fatal(err)
		}
		started := time.Now()
		result := outpost.Attn("seed", "ls")
		if result.Code == 0 || !strings.Contains(result.Stderr, name+" is unreachable") {
			t.Fatalf("offline home: %+v", result)
		}
		t.Logf("outpost restarted=%v: %s (%s)", restart, strings.TrimSpace(result.Stderr), time.Since(started))
	}
	home.Start()
	outpostStateOnConnect(home.App(), "outpost", protocol.OutpostStateConnected)
	accept.Await()
	if err := outpost.Client().OpenSentFiles("", nil); err == nil || !strings.Contains(err.Error(), "outpost") {
		t.Fatalf("id-form sent files while outpost bridge accept is held: %v", err)
	}
	accept.Release()
}

func TestOutpostRefusesAnotherInstanceBeforeEnrollment(t *testing.T) {
	t.Parallel()
	outpost := testworld.NewStack(t)
	agent := testworld.NewSSH(t)
	agent.Use(outpost.World)
	outpost.Start()
	address := bridgeAddress(t)
	agent.Route(address, outpost)
	cfg := bridge.DialConfig{
		Conn: bridgeSocket(t, outpost),
		Self: bridge.Identity{DaemonID: "d-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", Name: "another home", Instance: "another-instance", Build: bridge.Build{Version: buildinfo.Version, SourceFingerprint: buildinfo.SourceFingerprint, ProtocolVersion: protocol.ProtocolVersion}},
	}
	conn, _, refused := bridge.Dial(context.Background(), cfg)
	if conn != nil {
		_ = conn.Close()
	}
	if refused == nil || !strings.Contains(refused.Error(), "another-instance") || !strings.Contains(refused.Error(), "default") {
		t.Fatalf("instance refusal: %v", refused)
	}
	status, err := enrollment.Load(outpost.Dir)
	if err != nil || !status.IsHome() {
		t.Fatalf("refused instance enrolled the outpost: %+v %v", status, err)
	}
}
