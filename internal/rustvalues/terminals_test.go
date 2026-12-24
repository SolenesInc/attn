package rustvalues

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
)

type launchAsked struct {
	Env             []string
	HostName        string
	ID              string
	CWD             string
	Agent           string
	AgentLoginShell bool
	AgentArgv       []string
	Shell           string
	AgentEnv        []string
	ExternalCWD     string
	DaemonEnv       []string
	LoginShellEnv   []string
}

type spawnAsked struct {
	CWD              string
	ExternalCWD      string
	Agent            string
	YoloMode         bool
	AutoApprove      bool
	ApprovalRoute    string
	Model            string
	Effort           string
	Executable       string
	UnattendedLaunch launchcontract.UnattendedLaunchSpec
}

func TestTheRustDaemonsTerminalPackagesAnswerAsGos(t *testing.T) {
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	must := func(err error) {
		if err != nil {
			t.Fatal(err)
		}
	}
	marshal := func(value any) string {
		text, err := json.Marshal(value)
		must(err)
		return string(text)
	}
	refused := func(err error) string { return "refused: " + err.Error() }

	launches := []launchAsked{}
	own := []string{"HOME=/home/u", "PATH=/usr/bin:/bin", "NO_COLOR=1", "ENV=/home/u/.env", "ZDOTDIR=/home/u/.zsh", "TERM_PROGRAM_VERSION=3", "ATTN_HOST=old", "ATTN_PAUSEPOINTS=x"}
	for _, shell := range []string{"zsh", "bash", "sh", "fish", "nu", "zsh.exe"} {
		launches = append(launches,
			launchAsked{ID: "t-1", CWD: "/work", Agent: "shell", Shell: "/opt/shells/" + shell, Env: own, HostName: "my box", DaemonEnv: []string{"ATTN_INSTANCE=dev", "ATTN_SOCKET_PATH=/s"}, LoginShellEnv: []string{"PATH=/login/bin:/bin", "LANG=C"}},
			launchAsked{ID: "t-2", CWD: "/work", Agent: " Shell ", Shell: "/opt/shells/" + shell, Env: []string{"HOME=/home/u", "PATH=/bin"}},
			launchAsked{ID: "t-3", CWD: "/work", ExternalCWD: "/else", Agent: "Pi", AgentLoginShell: true, Shell: "/opt/shells/" + shell, Env: own, AgentArgv: []string{"pi", "--say", "it's"}, AgentEnv: []string{"A=1 '2'", "PATH=/agent/bin", "bad-name=1", "9X=1", "EMPTY="}, LoginShellEnv: []string{"PATH=/login/bin:/bin"}})
	}
	launches = append(launches,
		launchAsked{ID: "t-4", CWD: "/work", ExternalCWD: "  ", Agent: "claude", Shell: "/opt/shells/zsh", Env: own, AgentArgv: []string{"sh", "-c", "true"}, HostName: "box", AgentEnv: []string{"ATTN_PAUSEPOINTS=y", "K=v"}},
		launchAsked{ID: "t-5", CWD: "/work", Agent: "claude", Shell: "/opt/shells/zsh", Env: own, AgentArgv: []string{"no-such-program"}},
		launchAsked{ID: "t-6", CWD: "/work", Agent: "claude", Shell: "/opt/shells/zsh", Env: own},
		launchAsked{ID: "t-7", CWD: "/work", Agent: "No Such \"Agent\"", Shell: "/opt/shells/zsh", Env: own},
	)
	launchQuestions := []string{}
	for _, launch := range launches {
		launchQuestions = append(launchQuestions, marshal(launch))
	}
	ask("launch", func(question string) string {
		var asked launchAsked
		must(json.Unmarshal([]byte(question), &asked))
		var prepared pty.PreparedLaunch
		var err error
		withEnvironment(asked.Env, func() {
			prepared, err = pty.PrepareLaunch(pty.SpawnOptions{
				HostName: asked.HostName, ID: asked.ID, CWD: asked.CWD, Agent: asked.Agent, AgentLoginShell: asked.AgentLoginShell,
				AgentArgv: asked.AgentArgv, Shell: asked.Shell, AgentEnv: asked.AgentEnv, ExternalCWD: asked.ExternalCWD,
				DaemonEnv: asked.DaemonEnv, LoginShellEnv: asked.LoginShellEnv,
			}, nil)
		})
		if err != nil {
			return refused(err)
		}
		defer prepared.CleanupExcept(-1)
		return marshal(prepared.Agent) + launchedWith(t, marshal, prepared.Attempts)
	}, launchQuestions...)

	path := "PATH=/no/such/folder::/bin"
	ask("command_path", func(command string) string {
		found, ok := pty.ResolveCommandPath(command, []string{"A=b", path, "PATH=/other"})
		return marshal([]any{found, ok})
	}, "sh", " sh ", "", "/bin/sh", "no-such-program")
	ask("shell_integration", func(shell string) string {
		return marshal([]bool{
			pty.ShellIntegrationExpected(shell, nil), pty.ShellIntegrationExpected(shell, []string{"ATTN_NO_SHELL_INTEGRATION="}),
			pty.ShellIntegrationExpected(shell, []string{"ATTN_NO_SHELL_INTEGRATION=1"}),
		})
	}, "/opt/zsh", "/opt/bash", "/opt/fish", "/opt/sh", "/opt/nu", "fish.exe", "")

	ask("login_shell_env", func(body string) string {
		shell := filepath.Join(t.TempDir(), "shell")
		must(fakeagent.WriteExecutable(shell, []byte("#!/bin/sh\n"+body+"\n"), 0o755))
		env, err := pty.ReadLoginShellEnv(context.Background(), shell)
		if err != nil {
			return refused(err)
		}
		return marshal(env)
	}, `printf 'A=1\0B=x=y z\0junk\0\0C=\0'`, `printf '%s=x\0' "$*"`, "exit 3", "exit 0", "echo nothing", "kill -9 $$",
		"sleep 1 & printf 'HELD=1\\0'", "printf 'A=1\\0'; exit 2")

	unattended := launchcontract.UnattendedLaunchSpec{Agent: "Claude", ApprovalProductMode: "auto", ApprovalDriverMode: "auto", DirectoryTrust: launchcontract.TrustConfiguredDirectory, Recovery: launchcontract.RecoveryAdoptOrRestartFresh}
	reviewed := unattended
	reviewed.ApprovalDriverMode = launchcontract.ApprovalAutoReview
	unsupported := unattended
	unsupported.Recovery = "never"
	spawns := []spawnAsked{
		{CWD: "/", Agent: "shell"}, {CWD: " \t", Agent: "shell"}, {CWD: "/no/such/folder", Agent: "shell"}, {CWD: "/bin/sh", Agent: "shell"},
		{CWD: "/no/such/folder", ExternalCWD: "/", Agent: "shell"}, {CWD: "/", ExternalCWD: "/no/such \"folder\"", Agent: "shell"},
		{CWD: "/", Agent: "claude", ApprovalRoute: "sideways"}, {CWD: "/", Agent: " claude", UnattendedLaunch: unattended},
		{CWD: "/", Agent: "codex", UnattendedLaunch: unattended}, {CWD: "/", Agent: "claude", Model: "m", UnattendedLaunch: unattended},
		{CWD: "/", Agent: "claude", AutoApprove: true, UnattendedLaunch: unattended}, {CWD: "/", Agent: "claude", UnattendedLaunch: unsupported},
		{CWD: "/", Agent: "claude", Executable: " ", UnattendedLaunch: unattended},
	}
	for _, route := range []launchcontract.ApprovalRoute{launchcontract.ApprovalRouteUser, launchcontract.ApprovalRouteReviewer, launchcontract.ApprovalRouteBypass} {
		spawns = append(spawns,
			spawnAsked{CWD: "/", Agent: "claude", ApprovalRoute: string(route)},
			spawnAsked{CWD: "/", Agent: "claude", ApprovalRoute: string(route), YoloMode: true},
			spawnAsked{CWD: "/", Agent: "claude", ApprovalRoute: string(route), AutoApprove: true},
			spawnAsked{CWD: "/", Agent: "claude", ApprovalRoute: string(route), UnattendedLaunch: reviewed})
	}
	spawnQuestions := []string{}
	for _, spawn := range spawns {
		spawnQuestions = append(spawnQuestions, marshal(spawn))
	}
	ask("spawn_options", func(question string) string {
		var asked spawnAsked
		must(json.Unmarshal([]byte(question), &asked))
		err := ptybackend.SpawnOptions{
			ID: harness.TerminalID("t"), CWD: asked.CWD, ExternalCWD: asked.ExternalCWD, Agent: asked.Agent, YoloMode: asked.YoloMode, AutoApprove: asked.AutoApprove,
			ApprovalRoute: launchcontract.ApprovalRoute(asked.ApprovalRoute), Model: asked.Model, Effort: asked.Effort, Executable: asked.Executable,
			UnattendedLaunch: asked.UnattendedLaunch,
		}.Validate()
		if err != nil {
			return refused(err)
		}
		return "accepted"
	}, spawnQuestions...)

	matches(t, "../../rust/attn-terminals/testdata/values.json", values)
}

// launchedWith is the attempts, and what their startup files hold.
func launchedWith(t *testing.T, marshal func(any) string, attempts []launchcontract.PreparedLaunchAttempt) string {
	t.Helper()
	said := ""
	for _, attempt := range attempts {
		overlay := attempt.CleanupDir
		text := marshal(attempt)
		if overlay != "" {
			text = strings.ReplaceAll(text, overlay, "OVERLAY")
		}
		said += "\n" + text
		if overlay == "" {
			continue
		}
		files, err := os.ReadDir(overlay)
		if err != nil {
			t.Fatal(err)
		}
		for _, file := range files {
			content, err := os.ReadFile(filepath.Join(overlay, file.Name()))
			if err != nil {
				t.Fatal(err)
			}
			said += "\n" + file.Name() + ": " + string(content)
		}
	}
	return said
}

func withEnvironment(env []string, do func()) {
	before := os.Environ()
	set := func(entries []string) {
		os.Clearenv()
		for _, entry := range entries {
			name, value, _ := strings.Cut(entry, "=")
			_ = os.Setenv(name, value)
		}
	}
	defer set(before)
	set(append([]string{"ATTN_WRAPPER_PATH=/bin/sh"}, env...))
	do()
}
