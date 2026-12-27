package main_test

import (
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemonctl"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestDaemonEnsureLeavesAPausedDaemonAndItsShellRunning(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_INSTANCE=ensure-paused", "SHELL=/bin/bash")
	s.Start()
	app := s.App()
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shell"))
	app.TypeLine(shell, "kept=before; printf '__ready_%s\\n' \"$kept\"")
	app.AwaitScreen(shell, "__ready_before")
	pidPath := filepath.Join(s.Dir, "attn.pid")
	pid, err := os.ReadFile(pidPath)
	if err != nil {
		t.Fatal(err)
	}
	s.Signal(syscall.SIGSTOP)
	t.Cleanup(func() { s.Signal(syscall.SIGCONT) })
	for _, args := range [][]string{{"daemon", "ensure"}, {"_bridge"}} {
		asking := s.Launch(testworld.Invocation{Args: args})
		s.AwaitTimer(daemonctl.HealthTimer)
		s.FirePending(daemonctl.HealthTimer)
		got := asking.Wait()
		limit := regexp.MustCompile(`health_timeout=([0-9.]+[a-z]+)`).FindStringSubmatch(got.Stderr)
		if got.Code != 1 || !strings.Contains(got.Stderr, "pid "+strings.TrimSpace(string(pid))) || len(limit) != 2 ||
			!strings.Contains(got.Stderr, "ATTN_INSTANCE=ensure-paused attn daemon stop") || !strings.Contains(got.Stderr, "attn daemon ensure") {
			t.Fatalf("attn %v over a paused daemon: %+v; want refusal naming its PID, health timeout, and instance restart commands", args, got)
		}
		if wait, err := time.ParseDuration(limit[1]); err != nil || wait <= 0 {
			t.Fatalf("health timeout %q must name a positive duration: %v", limit[1], err)
		}
		t.Logf("attn %v: %s", args, strings.TrimSpace(got.Stderr))
	}
	s.Signal(syscall.SIGCONT)
	if got := s.Attn("daemon", "ensure"); got.Code != 0 || !strings.Contains(got.Stdout, `"already_running"`) {
		t.Fatalf("ensure after SIGCONT: %+v", got)
	}
	if after, err := os.ReadFile(pidPath); err != nil || string(after) != string(pid) {
		t.Fatalf("daemon PID after SIGCONT = %q, %v; want %q", after, err, pid)
	}
	reconnected := s.App()
	reconnected.TypeLine(shell, "printf '__survived_%s\\n' \"$kept\"")
	reconnected.AwaitScreen(shell, "__survived_before")
	t.Logf("daemon pid %s and its shell survived both Ensure callers", strings.TrimSpace(string(pid)))
}

func TestADaemonThatStartsWhileEnsureLooksKeepsItsSocket(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	looked := s.PauseAt(pausepoint.EnsureFoundNoListener)
	ensured := make(chan testworld.Result, 1)
	go func() {
		defer close(ensured)
		ensured <- s.Run(testworld.Invocation{Args: []string{"daemon", "ensure"}, Env: s.PauseEnv()})
	}()
	resume := looked.Take()
	s.Start()
	resume()
	got := <-ensured
	if got.Code != 0 || !strings.Contains(got.Stdout, `"already_running"`) {
		t.Fatalf("attn daemon ensure while a daemon started: %+v; want already_running", got)
	}
	if again := s.Attn("daemon", "ensure"); again.Code != 0 || !strings.Contains(again.Stdout, `"already_running"`) {
		t.Fatalf("attn daemon ensure afterward: %+v; want the daemon still reachable on its socket", again)
	}
}

func TestDaemonEnsureStartsOneDaemonForRacingCallersAndSaysWhyOneCannotStart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	ensure := func() (status string, got testworld.Result) {
		t.Helper()
		got = s.Attn("daemon", "ensure")
		var result struct {
			Status string `json:"status"`
		}
		if got.Code == 0 {
			got.JSON(t, &result)
		}
		return result.Status, got
	}

	// Without fd inheritance, ensure must refuse the socket held by the stack.
	if got := s.Run(testworld.Invocation{Args: []string{"daemon", "ensure"}, Env: []string{"ATTN_HARNESS_WS_LISTENER_FD="}}); got.Code != 1 || !strings.Contains(got.Stderr, "daemon ensure error: daemon startup failed: refusing to start: cannot bind the WebSocket address "+s.WSAddr) {
		t.Errorf("attn daemon ensure with its port taken exited %d with stderr %q, want the daemon's own startup failure", got.Code, got.Stderr)
	}

	t.Cleanup(func() { s.Attn("daemon", "stop") })
	statuses := make([]string, 3)
	var wg sync.WaitGroup
	for i := range statuses {
		wg.Go(func() {
			var got testworld.Result
			if statuses[i], got = ensure(); got.Code != 0 {
				t.Errorf("a racing attn daemon ensure exited %d: %s", got.Code, got.Stderr)
			}
		})
	}
	wg.Wait()
	slices.Sort(statuses)
	if want := []string{"already_running", "already_running", "started"}; !slices.Equal(statuses, want) {
		t.Errorf("three racing attn daemon ensure calls reported %q, want %q", statuses, want)
	}
	if status, _ := ensure(); status != "already_running" {
		t.Errorf("attn daemon ensure over the running daemon reported %q, want already_running", status)
	}

	if err := os.Remove(s.Socket); err != nil {
		t.Fatal(err)
	}
	if _, got := ensure(); got.Code != 1 || !strings.Contains(got.Stderr, "missing its Unix listener") {
		t.Errorf("attn daemon ensure over a daemon that lost its socket exited %d with stderr %q, want a refusal naming the missing listener", got.Code, got.Stderr)
	}
}

func TestADaemonThatEnsureStartsCarriesNothingOfItsCallersSession(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_INSTANCE=born-clean")
	caller := []string{
		"ATTN_TERMINAL_ID=caller-terminal", "ATTN_SESSION_ID=caller-session", "ATTN_AGENT=claude", "ATTN_INSIDE_APP=1",
		"ATTN_AGENT_CREDENTIAL=caller-credential", "ATTN_CLAUDE_MOD_SOCKET=/caller/mod.sock", "ATTN_RUNTIME_LIFECYCLE=caller-run",
		"ATTN_SESSION_HOME=" + s.Path("caller-home"), "ATTN_SESSION_BINARY=/caller/attnd",
		"CLAUDECODE=1", "CLAUDE_CODE_SESSION_ID=caller-conversation", "CLAUDE_CODE_MESSAGING_SOCKET=/caller/messaging.sock",
		"CLAUDE_CODE_MESSAGING_TOKEN=caller-token", "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1", "CLAUDE_PID=4242",
		"CODEX_THREAD_ID=caller-thread", "CODEX_SANDBOX=seatbelt", "LOOM_AGENT_SESSION=caller-loom",
		"MAKEFLAGS=-j8", "MAKELEVEL=1", "WORKTREE=/caller/worktree", "INSTANCE=caller", "XDG_SESSION_ID=caller-login",
	}
	usersDisplay := []string{"DISPLAY=:42", "XAUTHORITY=" + s.Path("caller.Xauthority")}
	t.Cleanup(func() { s.Attn("daemon", "stop") })
	if got := s.Run(testworld.Invocation{Args: []string{"daemon", "ensure"}, Env: slices.Concat(caller, usersDisplay)}); got.Code != 0 || !strings.Contains(got.Stdout, `"started"`) {
		t.Fatalf("attn daemon ensure from a session's shell: %+v; want started", got)
	}
	pid, err := os.ReadFile(filepath.Join(s.Dir, "attn.pid"))
	if err != nil {
		t.Fatal(err)
	}
	daemonEnv := processEnvironment(t, strings.TrimSpace(string(pid)))
	for _, entry := range caller {
		name, _, _ := strings.Cut(entry, "=")
		if _, ok := daemonEnv[name]; ok {
			t.Errorf("the daemon inherited its caller's %s", name)
		}
	}
	for _, entry := range usersDisplay {
		name, value, _ := strings.Cut(entry, "=")
		if daemonEnv[name] != value {
			t.Errorf("the daemon has %s=%q, want the user's %q, so an app it relaunches opens its window", name, daemonEnv[name], value)
		}
	}
	if daemonEnv["ATTN_INSTANCE"] != "born-clean" || daemonEnv["ATTN_DATA_DIR"] != s.Dir {
		t.Errorf("the daemon runs instance %q in %q, want born-clean in %s", daemonEnv["ATTN_INSTANCE"], daemonEnv["ATTN_DATA_DIR"], s.Dir)
	}
	if again := s.Attn("daemon", "ensure"); again.Code != 0 || !strings.Contains(again.Stdout, `"already_running"`) {
		t.Fatalf("attn daemon ensure from the instance's own environment: %+v; want the started daemon", again)
	}

	app := s.App()
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shell"))
	written := s.Path("session.env")
	app.TypeLine(shell, "env > "+written+"; printf '__env_%s\\n' written")
	app.AwaitScreen(shell, "__env_written")
	raw, err := os.ReadFile(written)
	if err != nil {
		t.Fatal(err)
	}
	sessionEnv := map[string]string{}
	for _, line := range strings.Split(strings.TrimSpace(string(raw)), "\n") {
		if name, value, ok := strings.Cut(line, "="); ok {
			sessionEnv[name] = value
		}
	}
	for _, entry := range caller {
		name, value, _ := strings.Cut(entry, "=")
		if got, ok := sessionEnv[name]; ok && (got == value || !strings.HasPrefix(name, "ATTN_")) {
			t.Errorf("a session the daemon started has its caller's %s=%s", name, got)
		}
	}
	if sessionEnv["ATTN_INSTANCE"] != "born-clean" {
		t.Errorf("the session routes to instance %q, want born-clean", sessionEnv["ATTN_INSTANCE"])
	}
	t.Logf("daemon environment: %s", strings.Join(slices.Sorted(maps.Keys(daemonEnv)), " "))
	t.Logf("session environment: %s", strings.Join(slices.Sorted(maps.Keys(sessionEnv)), " "))
}

func TestADaemonStartedInASessionOfItsOwnHomeHasTheShellAndPathOfTheUsersLogin(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name   string
		home   func(*testworld.Stack) string
		agents bool
	}{
		{"the session's own home", func(s *testworld.Stack) string { return s.Dir }, false},
		{"an instance that an agent tests", func(s *testworld.Stack) string { return s.Path("the-agents-home") }, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t)
			s.Vars = append(s.Vars, "ATTN_INSTANCE=in-a-session")
			agentsTools := s.Path("agents-tools")
			s.PutOnPath(agentsTools)
			if err := fakeagent.WriteExecutable(filepath.Join(s.Dir, "bin", "dscl"), []byte("#!/bin/sh\nprintf 'UserShell: /bin/bash\\n'\n"), 0o755); err != nil {
				t.Fatal(err)
			}
			agent := []string{
				"SHELL=" + filepath.Join(agentsTools, "zsh"),
				"ATTN_SESSION_HOME=" + tc.home(s), "ATTN_SESSION_BINARY=" + canonicalPath(t, testworld.AttnBinary(t)),
			}
			t.Cleanup(func() { s.Attn("daemon", "stop") })
			if got := s.Run(testworld.Invocation{Args: []string{"daemon", "ensure"}, Env: agent}); got.Code != 0 || !strings.Contains(got.Stdout, `"started"`) {
				t.Fatalf("attn daemon ensure from an agent's shell: %+v; want started", got)
			}
			pid, err := os.ReadFile(filepath.Join(s.Dir, "attn.pid"))
			if err != nil {
				t.Fatal(err)
			}
			env := processEnvironment(t, strings.TrimSpace(string(pid)))
			for _, name := range []string{"SHELL", "PATH"} {
				if value := env[name]; value == "" || strings.Contains(value, agentsTools) != tc.agents {
					t.Errorf("the daemon has %s=%q; want the agent's own: %v", name, value, tc.agents)
				}
			}
		})
	}
}

func processEnvironment(t *testing.T, pid string) map[string]string {
	t.Helper()
	env := map[string]string{}
	if runtime.GOOS == "linux" {
		raw, err := os.ReadFile("/proc/" + pid + "/environ")
		if err != nil {
			t.Fatal(err)
		}
		for _, entry := range strings.Split(string(raw), "\x00") {
			if name, value, ok := strings.Cut(entry, "="); ok {
				env[name] = value
			}
		}
		return env
	}
	out, err := exec.Command("ps", "eww", "-o", "command=", "-p", pid).Output()
	if err != nil {
		t.Fatalf("ps eww %s: %v", pid, err)
	}
	for _, word := range strings.Fields(string(out)) {
		if name, value, ok := strings.Cut(word, "="); ok && name != "" && strings.ToUpper(name[:1]) == name[:1] {
			env[name] = value
		}
	}
	return env
}
