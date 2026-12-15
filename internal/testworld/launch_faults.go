package testworld

import "github.com/victorarias/attn/internal/fakeagent"

func (w *World) ExitAtNextBoot(code int, screen string) {
	w.kit.ExitAtNextBoot(code, screen)
}

func (w *World) RequireEnterAtNextBoot(screen string) {
	w.kit.RequireEnterAtNextBoot(screen)
}

func (w *World) RefusePlugLaunches(reason string) (allow func()) {
	w.T.Helper()
	return w.kit.RefusePlugLaunches(reason)
}

func (w *World) NamePlugPlugin(name string) {
	w.T.Helper()
	w.kit.NamePlugPlugin(name)
}

func (w *World) HookWorktreesWithPlug() {
	w.T.Helper()
	w.kit.HookWorktreesWithPlug()
}

func (w *World) FailPlugWorktreeHook(surface, reason string) (fix func()) {
	w.T.Helper()
	return w.kit.FailPlugWorktreeHook(surface, reason)
}

func (w *World) ProvideWorktreesWithPlug() {
	w.T.Helper()
	w.kit.ProvideWorktreesWithPlug()
}

func (w *World) ProvideWorktreesAtTheirGitPathWithPlug() {
	w.T.Helper()
	w.kit.ProvideWorktreesAtTheirGitPathWithPlug()
}

func (w *World) RestoreWorktreesWithPlug() {
	w.T.Helper()
	w.kit.RestoreWorktreesWithPlug()
}

func (w *World) PlugWorktreeHookCalls() []fakeagent.PlugWorktreeHookCall {
	w.T.Helper()
	return w.kit.PlugWorktreeHookCalls()
}

func (w *World) AskFolderTrustAtNextBoot() {
	w.kit.AskFolderTrustAtNextBoot()
}

// SignOutOfACP signs the world's scripted ACP agent out, as a person signed out of Claude Code.
func (w *World) SignOutOfACP(agent string) { w.kit.SignOutOfACP(agent) }

// SignInToACP signs the world's scripted ACP agent in, as a run of its own sign-in does.
func (w *World) SignInToACP(agent string) { w.kit.SignInToACP(agent) }

// PlayRecordedClaude makes the world's scripted claude-agent-acp answer as claude-agent-acp 0.115.1 did.
func (w *World) PlayRecordedClaude() { w.kit.PlayRecordedClaude() }

// StateClaudeEfforts makes the world's scripted claude-agent-acp state efforts, by model, to a client that declares
// JetBrains' AIR.
func (w *World) StateClaudeEfforts(efforts map[string][]string) { w.kit.StateClaudeEfforts(efforts) }

func (w *World) SetClaudeFolderTrust(dir string) {
	w.kit.SetClaudeFolderTrust(dir)
}

func (w *World) ClaudeFolderTrusted(dir string) bool {
	return w.kit.ClaudeFolderTrusted(dir)
}
