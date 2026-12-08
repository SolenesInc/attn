package ptybackend

import "github.com/victorarias/attn/internal/pty"

func (opts SpawnOptions) PTY() pty.SpawnOptions {
	return pty.SpawnOptions{
		ID:              string(opts.ID),
		HostName:        opts.HostName,
		CWD:             opts.CWD,
		Agent:           opts.Agent,
		Cols:            opts.Cols,
		Rows:            opts.Rows,
		Theme:           opts.Theme,
		AgentLoginShell: opts.AgentLoginShell,
		TitleSignals:    opts.TitleSignals,
		AgentArgv:       opts.AgentArgv,
		Shell:           opts.Shell,
		AgentEnv:        opts.AgentEnv,
		ExternalCWD:     opts.ExternalCWD,
		DaemonEnv:       opts.DaemonEnv,
		LifecycleID:     opts.LifecycleID,
		LoginShellEnv:   opts.LoginShellEnv,
	}
}
