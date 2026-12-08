package pty

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/launchenv"
)

type PreparedLaunchAttempt struct {
	Executable string   `json:"executable"`
	Args       []string `json:"args"`
	Env        []string `json:"env"`
	CWD        string   `json:"cwd"`
	CleanupDir string   `json:"cleanup_dir,omitempty"`
	ShellPath  string   `json:"shell_path"`
}

type PreparedLaunch struct {
	Agent    string                  `json:"agent"`
	Attempts []PreparedLaunchAttempt `json:"attempts"`
}

func PrepareLaunch(opts SpawnOptions, logf LogFunc) (PreparedLaunch, error) {
	if logf == nil {
		logf = func(string, ...interface{}) {}
	}
	agent, err := launchAgent(opts.Agent, len(opts.AgentArgv) > 0)
	if err != nil {
		return PreparedLaunch{}, err
	}
	if agent != "shell" && len(opts.AgentArgv) == 0 {
		return PreparedLaunch{}, errors.New("missing prepared agent command")
	}
	attnPath := launchenv.ActiveAttnExecutable()
	loginShell := GetUserLoginShell()
	cmdEnv := buildSpawnEnv(opts, agent, attnPath)

	prepared := PreparedLaunch{Agent: agent}
	shellCandidates := preferredShellCandidates(loginShell)
	if opts.Shell != "" {
		shellCandidates = []string{opts.Shell}
	}
	if len(opts.AgentArgv) > 0 && !opts.AgentLoginShell && len(shellCandidates) > 1 {
		shellCandidates = shellCandidates[:1]
	}
	var preparationFailures []string
	for _, shellPath := range shellCandidates {
		attemptEnv := cmdEnv
		var (
			cmd        *exec.Cmd
			cleanupDir string
		)
		if agent == "shell" && len(opts.AgentArgv) == 0 {
			launch, err := prepareShellPaneLaunch(shellPath, cmdEnv, attnDirOf(attnPath))
			if err != nil {
				preparationFailures = append(preparationFailures, fmt.Sprintf("%s: %v", shellPath, err))
				logf("pty launch: could not prepare shell=%s: %v; trying fallback shell", shellPath, err)
				continue
			}
			cmd = launch.command
			attemptEnv = launch.env
			cleanupDir = launch.overlayDir
		} else {
			cmd = buildSpawnCommand(opts, shellPath, cmdEnv)
			attemptEnv = cmd.Env
		}

		prepared.Attempts = append(prepared.Attempts, PreparedLaunchAttempt{
			Executable: cmd.Path,
			Args:       append([]string(nil), cmd.Args...),
			Env:        append([]string(nil), attemptEnv...),
			CWD:        opts.WorkingDirectory(),
			CleanupDir: cleanupDir,
			ShellPath:  shellPath,
		})
	}
	if len(prepared.Attempts) == 0 {
		if len(preparationFailures) > 0 {
			return PreparedLaunch{}, fmt.Errorf("no terminal shell could be prepared: %s", strings.Join(preparationFailures, "; "))
		}
		return PreparedLaunch{}, errors.New("no shell candidates available")
	}
	return prepared, nil
}

func (p PreparedLaunch) CleanupExcept(keep int) {
	for i, attempt := range p.Attempts {
		if i == keep || attempt.CleanupDir == "" {
			continue
		}
		_ = os.RemoveAll(attempt.CleanupDir)
	}
}

func commandFromPrepared(attempt PreparedLaunchAttempt) *exec.Cmd {
	args := attempt.Args
	if len(args) > 0 {
		args = args[1:]
	}
	cmd := exec.Command(attempt.Executable, args...)
	cmd.Dir = attempt.CWD
	cmd.Env = attempt.Env
	return cmd
}

func attnDirOf(attnPath string) string {
	if dir := filepath.Dir(attnPath); dir != "." {
		return dir
	}
	return ""
}
