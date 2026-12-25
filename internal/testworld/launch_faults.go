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

// SignOutOfClaude signs the world's stand-in claude out, as claude auth logout does.
func (w *World) SignOutOfClaude() { w.kit.SignOutOfClaude() }

// SignInToACP signs the world's scripted ACP agent in, as a run of its own sign-in does.
func (w *World) SignInToACP(agent string) { w.kit.SignInToACP(agent) }

// EndAttnxSignIn has OpenAI end the fake attnx's ChatGPT sign-in, as when the person disconnects attnx in ChatGPT's
// settings.
func (w *World) EndAttnxSignIn() { w.kit.EndAttnxSignIn() }

// HoldACPCompact holds the next /compact prompt on any fake ACP agent, and the next compaction on a fake attnx, until
// the returned opener is called.
func (w *World) HoldACPCompact() func() { return w.kit.HoldACPCompact() }

// HoldACPSessionNew holds the next session/new reply on any fake ACP agent until the returned opener is called.
func (w *World) HoldACPSessionNew() func() { return w.kit.HoldACPSessionNew() }

// OfferNoACPResume has every fake ACP agent that starts from then on say that it can neither resume nor load a session.
func (w *World) OfferNoACPResume() { w.kit.OfferNoACPResume() }

func (w *World) SetClaudeFolderTrust(dir string) {
	w.kit.SetClaudeFolderTrust(dir)
}

func (w *World) ClaudeFolderTrusted(dir string) bool {
	return w.kit.ClaudeFolderTrusted(dir)
}
