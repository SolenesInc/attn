package daemon_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAClaudeChatSignsInThroughClaudeAuthLoginInATerminalAndThenSaysWhoItIs(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	w.SignOutOfClaude()

	claude := testworld.ChatProvider(app, "", string(fakeagent.Claude))
	if claude.Status != protocol.ChatProviderStatusSignedOut || !slices.Equal(claude.SignIn, []string{"terminal"}) || claude.Message != nil {
		t.Fatalf("a signed-out Claude chat lists as %+v %q; want signed_out, signing in in a terminal, with nothing wrong to say", claude, protocol.Deref(claude.Message))
	}

	started := testworld.StartChatSignIn(app, "", string(fakeagent.Claude))
	signIn := started.SignIn
	if !started.Success || signIn.Phase != protocol.ChatSignInPhaseWaiting || len(signIn.Command) == 0 || !slices.Equal(signIn.Command[1:], []string{"auth", "login"}) {
		t.Fatalf("starting the sign-in answered %+v %q; want it waiting on claude auth login", signIn, protocol.Deref(started.Error))
	}
	if out, err := exec.Command(signIn.Command[0], signIn.Command[1:]...).CombinedOutput(); err != nil {
		t.Fatalf("the person's terminal ran %q: %v: %s", signIn.Command, err, out)
	}
	ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: string(fakeagent.Claude), Flow: signIn.Flow, Exited: protocol.Ptr(true)})
	if !ended.Success || ended.SignIn.Phase != protocol.ChatSignInPhaseSucceeded || protocol.Deref(ended.SignIn.Message) != fakeagent.ClaudeAccount {
		t.Fatalf("the sign-in ended as %+v %q; want it succeeded as %q", ended.SignIn, protocol.Deref(ended.Error), fakeagent.ClaudeAccount)
	}

	claude = testworld.ChatProvider(app, "", string(fakeagent.Claude))
	if claude.Status != protocol.ChatProviderStatusReady || protocol.Deref(claude.Account) != fakeagent.ClaudeAccount || claude.Message != nil {
		t.Fatalf("after the sign-in Claude lists as %+v %q; want ready as %q, with nothing wrong to say", claude, protocol.Deref(claude.Message), fakeagent.ClaudeAccount)
	}
}

func TestASignedOutChatAgentThatRefusesItsSessionEndsTheRunSignedOutAndNamesItsHarness(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	w.SignOutOfACP(fakeagent.CodexACPAgentName)

	session := acpChat(t, w, app, fakeagent.Codex, "hello")
	if rows := idleRows(t, app, session, 0); rows[len(rows)-1].Tag != "end" || rows[len(rows)-1].failed().Kind != protocol.ChatFailureKindSignedOut || !rows[len(rows)-1].NotStarted {
		t.Fatalf("the chat's rows are %+v, want its run ended signed out, by an agent that did not start", rows)
	}
	named := chatModelShown(t, app, session, "screen-1").Harness
	if provider := testworld.ChatProvider(app, "", named); provider.Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("the chat's harness %q lists its account as %+v; want it signed out, so the app offers its sign-in", named, provider)
	}
}

func TestAgyAndOpenCodeMissingFromTheMachineOfferTheVersionsAttnPinned(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Agy, fakeagent.OpenCode)}
	w.LeaveOutAgent("ATTN_AGY_CHAT_EXECUTABLE")
	w.LeaveOutAgent("ATTN_OPENCODE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")

	for _, want := range []struct{ agent, provider, version string }{{"agy", "agy", "1.5.27"}, {"opencode", "opencode", "2.4.5"}} {
		listed := testworld.ChatProvider(app, "", want.agent)
		if listed.ID != want.provider || listed.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(listed.CanInstall) || protocol.Deref(listed.Version) != want.version {
			t.Errorf("%s with no program on the machine lists as %+v; want not_installed, which attn can download at %s", want.agent, listed, want.version)
		}
	}
}

func TestAChatAgentAttnDownloadsChatsFromAttnsOwnFolder(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.OpenCode)}
	download := w.ServeAgentDownload(string(fakeagent.OpenCode), fakeagent.OpenCodeACPAgentName)
	w.LeaveOutAgent("ATTN_OPENCODE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")

	opencode := testworld.ChatProvider(app, "", string(fakeagent.OpenCode))
	if opencode.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(opencode.CanInstall) || protocol.Deref(opencode.Version) != "1.0.0" {
		t.Fatalf("an OpenCode chat with no opencode on the machine lists as %+v; want not_installed, which attn can download at 1.0.0", opencode)
	}
	opencodeChatIs := func(installation protocol.HarnessInstallation) func(protocol.HarnessCatalogMessage) bool {
		return func(m protocol.HarnessCatalogMessage) bool {
			h, ok := testworld.FindHarness(m.Harnesses, string(fakeagent.OpenCode))
			return ok && h.Chat != nil && h.Chat.Installation == installation
		}
	}
	testworld.Await(app, protocol.EventHarnessCatalog, opencodeChatIs(protocol.HarnessInstallationMissing))

	mark := app.EventCount()
	ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", string(fakeagent.OpenCode), false))
	download.AwaitRequest()
	if !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded || ended.Provider.Status != protocol.ChatProviderStatusUnconfirmed {
		t.Fatalf("the download ended as %+v %+v %q; want it succeeded and OpenCode found, unconfirmed as OpenCode always is", ended.Install, ended.Provider, protocol.Deref(ended.Error))
	}
	testworld.AwaitSince(app, mark, protocol.EventHarnessCatalog, opencodeChatIs(protocol.HarnessInstallationInstalled))
	if _, err := os.Stat(filepath.Join(w.Dir, "programs", "opencode", "chat", fakeagent.OpenCodeACPAgentName)); err != nil {
		t.Fatalf("the download is not in programs/claude/chat: %v", err)
	}

	session := acpChat(t, w, app, fakeagent.OpenCode, "hello")
	if got, want := strings.Join(rowTexts(idleRows(t, app, session, 0)), " | "), "user: hello | assistant: you said: hello"; got != want {
		t.Fatalf("a chat on the downloaded agent shows %q, want %q", got, want)
	}
}

func TestAClaudeChatWithNoClaudeOnTheMachineOffersNoDownloadAndSaysHowAnthropicInstallsIt(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	w.LeaveOutAgent("ATTN_CLAUDE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Claude)

	claude := testworld.ChatProvider(app, "", agent)
	if claude.Status != protocol.ChatProviderStatusNotInstalled || claude.CanInstall != nil || !strings.Contains(protocol.Deref(claude.Message), "curl -fsSL https://claude.ai/install.sh | bash") {
		t.Fatalf("a Claude chat with no claude on the machine lists as %+v; want not_installed, with no download and Anthropic's install command", claude)
	}
	if refused := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false)); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "https://code.claude.com/docs/en/setup") {
		t.Fatalf("installing Claude answered %+v; want it refused with Anthropic's instructions", refused)
	}
}

func TestADownloadThatIsCancelledOrDoesNotMatchItsDigestLeavesTheChatAgentNotInstalled(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.OpenCode)}
	download := w.ServeAgentDownload(string(fakeagent.OpenCode), fakeagent.OpenCodeACPAgentName)
	w.LeaveOutAgent("ATTN_OPENCODE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.OpenCode)

	if idle := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, true)); idle.Success {
		t.Fatalf("cancelling with no download running answered %+v; want it refused", idle)
	}

	download.Hold()
	installing := testworld.SendChatInstall(app, "", agent, false)
	download.AwaitRequest()
	cancelled := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, true))
	for _, answer := range []protocol.ChatInstallResultMessage{cancelled, testworld.AwaitChatInstall(app, installing)} {
		if !answer.Success || answer.Install.Phase != protocol.ChatInstallPhaseCancelled || answer.Provider.Status != protocol.ChatProviderStatusNotInstalled {
			t.Fatalf("a cancelled download answered %+v %+v %q; want it cancelled and OpenCode not installed", answer.Install, answer.Provider, protocol.Deref(answer.Error))
		}
	}

	download.Corrupt()
	failed := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false))
	download.AwaitRequest()
	if !failed.Success || failed.Install.Phase != protocol.ChatInstallPhaseFailed || !strings.Contains(protocol.Deref(failed.Install.Message), "digest") || failed.Provider.Status != protocol.ChatProviderStatusNotInstalled {
		t.Fatalf("a download that does not match its digest answered %+v %+v; want it failed for its digest and OpenCode not installed", failed.Install, failed.Provider)
	}
}

func TestAChatAgentAttnDownloadedAndItsSignInRunWithItsFolderFirstOnPATH(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Pi)}
	w.ServeNPM("pi-acp")
	w.LeaveOutAgent("ATTN_PI_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Pi)

	if ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false)); !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded {
		t.Fatalf("the download ended as %+v %q; want it succeeded", ended.Install, protocol.Deref(ended.Error))
	}
	started := testworld.StartChatSignIn(app, "", agent)
	if !started.Success || started.SignIn == nil || len(started.SignIn.Command) == 0 {
		t.Fatalf("starting Pi's sign-in answered %+v %q; want its own login", started.SignIn, protocol.Deref(started.Error))
	}
	own := filepath.Dir(started.SignIn.Command[0])
	path, _ := started.SignIn.Env["PATH"].(string)
	if first, _, _ := strings.Cut(path, string(os.PathListSeparator)); first != own {
		t.Fatalf("Pi's sign-in runs %q with PATH %q; want %s first, so pi-acp finds the pi installed beside it", started.SignIn.Command, started.SignIn.Env["PATH"], own)
	}

	w.SignInToACP(fakeagent.PiACPAgentName)
	session := acpChat(t, w, app, fakeagent.Pi, "run printenv PATH")
	rows := idleRows(t, app, session, 0)
	if first, _, _ := strings.Cut(rows[len(rows)-1].Text, string(os.PathListSeparator)); first != own {
		t.Fatalf("Pi's chat agent runs with PATH %q; want %s first, ahead of attn's own folder, so pi-acp finds the pi installed beside it", rows[len(rows)-1].Text, own)
	}
}

func TestACodexChatAttnDownloadsComesFromNPMAtItsVersionWithNoInstallScripts(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Codex)}
	installs := w.ServeNPM(fakeagent.CodexACPAgentName)
	w.LeaveOutAgent("ATTN_CODEX_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Codex)

	openai := testworld.ChatProvider(app, "", agent)
	if openai.ID != "openai" || openai.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(openai.CanInstall) || protocol.Deref(openai.Version) != "2.17.0" {
		t.Fatalf("a Codex chat with no codex-acp lists as %+v; want not_installed, which attn can download at 2.17.0", openai)
	}
	ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false))
	if !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded || ended.Provider.Status == protocol.ChatProviderStatusNotInstalled {
		t.Fatalf("the download ended as %+v %+v %q; want it succeeded and codex-acp found", ended.Install, ended.Provider, protocol.Deref(ended.Error))
	}
	args, err := os.ReadFile(installs)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"--ignore-scripts", "@agentclientprotocol/codex-acp@2.17.0"} {
		if !slices.Contains(strings.Split(string(args), "\n"), want) {
			t.Fatalf("npm ran with %q, want %s among its arguments", args, want)
		}
	}
}

func TestAClaudeChatSignsOutThroughClaudeAuthLogoutInATerminal(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Claude)

	if claude := testworld.ChatProvider(app, "", agent); claude.Status != protocol.ChatProviderStatusReady || !protocol.Deref(claude.CanSignOut) {
		t.Fatalf("a signed-in Claude chat lists as %+v; want ready, and able to sign out", claude)
	}
	started := testworld.StartChatSignOut(app, "", agent)
	out := started.SignOut
	if !started.Success || out == nil || out.Phase != protocol.ChatSignInPhaseWaiting || len(out.Command) == 0 || !slices.Equal(out.Command[1:], []string{"auth", "logout"}) {
		t.Fatalf("signing out answered %+v %q; want it waiting on claude auth logout in a terminal", out, protocol.Deref(started.Error))
	}
	if output, err := exec.Command(out.Command[0], out.Command[1:]...).CombinedOutput(); err != nil {
		t.Fatalf("the person's terminal ran %q: %v: %s", out.Command, err, output)
	}
	ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: agent, Flow: out.Flow, Exited: protocol.Ptr(true)})
	if !ended.Success || ended.SignIn.Phase != protocol.ChatSignInPhaseSignedOut {
		t.Fatalf("the sign-out ended as %+v %q; want it signed out", ended.SignIn, protocol.Deref(ended.Error))
	}
	if claude := testworld.ChatProvider(app, "", agent); claude.Status != protocol.ChatProviderStatusSignedOut || claude.CanSignOut != nil || !slices.Equal(claude.SignIn, []string{"terminal"}) {
		t.Fatalf("after the sign-out Claude lists as %+v; want signed out, offering its sign-in and no sign-out", claude)
	}
}

func TestASignOutThatFailsOrLeavesTheChatAgentSignedInSaysWhyAndTheAgentStaysReady(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Claude)

	for _, c := range []struct {
		exited bool
		why    string
	}{{false, "Claude Code's sign-out ended with an error"}, {true, "Claude Code still says you are signed in"}} {
		out := testworld.StartChatSignOut(app, "", agent).SignOut
		ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: agent, Flow: out.Flow, Exited: protocol.Ptr(c.exited)})
		if !ended.Success || ended.SignIn.Phase != protocol.ChatSignInPhaseFailed || protocol.Deref(ended.SignIn.Message) != c.why {
			t.Fatalf("a sign-out whose terminal exited %v with the agent still signed in ended as %+v; want it failed: %q", c.exited, ended.SignIn, c.why)
		}
	}
	if claude := testworld.ChatProvider(app, "", agent); claude.Status != protocol.ChatProviderStatusReady {
		t.Fatalf("after failed sign-outs Claude lists as %+v; want it still ready", claude)
	}
}

func TestAgyAndPiHaveNoSignOutAttnCanRun(t *testing.T) {
	for _, agent := range []fakeagent.Harness{fakeagent.Agy, fakeagent.Pi} {
		t.Run(string(agent), func(t *testing.T) {
			w := newWorld(t, agent)
			app := w.App()
			setSetting(t, app, "chat_agents_enabled", "true")

			if listed := testworld.ChatProvider(app, "", string(agent)); listed.CanSignOut != nil {
				t.Fatalf("%s lists %+v; want no sign-out, since it has no logout command", agent, listed)
			}
			if refused := testworld.StartChatSignOut(app, "", string(agent)); refused.Success || refused.SignOut != nil {
				t.Fatalf("signing out of %s answered %+v; want it refused", agent, refused)
			}
		})
	}
}

func TestOpenCodeOffersItsSignInBesideItsModelsAndSignsInAndOutInATerminal(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.OpenCode)

	opencode := testworld.ChatProvider(app, "", agent)
	if opencode.Status != protocol.ChatProviderStatusUnconfirmed || !slices.Equal(opencode.SignIn, []string{"terminal"}) || !protocol.Deref(opencode.CanSignOut) {
		t.Fatalf("OpenCode, which never says whether it is signed in, lists as %+v; want unconfirmed, offering its sign-in and sign-out", opencode)
	}
	if models := harnessCatalog(app, agent, protocol.SessionKindChat, true); !models.Success || len(models.Models) == 0 {
		t.Fatalf("OpenCode's models answered %+v; want the models it offers beside its sign-in", models)
	}

	for _, step := range []struct {
		start func() *protocol.ChatSignIn
		args  []string
		phase protocol.ChatSignInPhase
	}{
		{func() *protocol.ChatSignIn { return testworld.StartChatSignIn(app, "", agent).SignIn }, []string{"auth", "login"}, protocol.ChatSignInPhaseSucceeded},
		{func() *protocol.ChatSignIn { return testworld.StartChatSignOut(app, "", agent).SignOut }, []string{"auth", "logout"}, protocol.ChatSignInPhaseSignedOut},
	} {
		run := step.start()
		if run == nil || len(run.Command) == 0 || !slices.Equal(run.Command[1:], step.args) {
			t.Fatalf("OpenCode's terminal runs %+v; want opencode %q", run, step.args)
		}
		if output, err := exec.Command(run.Command[0], run.Command[1:]...).CombinedOutput(); err != nil {
			t.Fatalf("the person's terminal ran %q: %v: %s", run.Command, err, output)
		}
		ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: agent, Flow: run.Flow, Exited: protocol.Ptr(true)})
		if !ended.Success || ended.SignIn.Phase != step.phase {
			t.Fatalf("opencode %q ended as %+v %q; want %s", step.args, ended.SignIn, protocol.Deref(ended.Error), step.phase)
		}
	}
	if opencode := testworld.ChatProvider(app, "", agent); opencode.Status != protocol.ChatProviderStatusUnconfirmed || !slices.Equal(opencode.SignIn, []string{"terminal"}) {
		t.Fatalf("after signing out OpenCode lists as %+v; want unconfirmed, still offering its sign-in", opencode)
	}
}

func chatAgentIs(agent string, installation protocol.HarnessInstallation) func(protocol.HarnessCatalogMessage) bool {
	return func(m protocol.HarnessCatalogMessage) bool {
		h, ok := testworld.FindHarness(m.Harnesses, agent)
		return ok && h.Chat != nil && h.Chat.Installation == installation
	}
}

func TestRemoveDeletesTheChatAgentAttnDownloaded(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.OpenCode)}
	download := w.ServeAgentDownload(string(fakeagent.OpenCode), fakeagent.OpenCodeACPAgentName)
	w.LeaveOutAgent("ATTN_OPENCODE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.OpenCode)

	if ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false)); !ended.Success || !protocol.Deref(ended.Provider.CanRemove) {
		t.Fatalf("the download ended with OpenCode as %+v %q; want it removable", ended.Provider, protocol.Deref(ended.Error))
	}
	download.AwaitRequest()
	mark := app.EventCount()
	removed := testworld.ChatRemove(app, "", agent)
	if removed.Provider == nil {
		t.Fatalf("removing OpenCode answered %+v; want OpenCode as it is after", removed)
	}
	if opencode := *removed.Provider; !removed.Success || opencode.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(opencode.CanInstall) || opencode.CanRemove != nil {
		t.Fatalf("after removing it OpenCode lists as %+v %q; want not installed, which attn can download again", opencode, protocol.Deref(removed.Error))
	}
	testworld.AwaitSince(app, mark, protocol.EventHarnessCatalog, chatAgentIs(agent, protocol.HarnessInstallationMissing))
	if again := testworld.ChatRemove(app, "", agent); again.Success {
		t.Fatalf("removing OpenCode twice answered %+v; want the second refused", again)
	}
}

func TestAChatAgentInstalledOtherwiseIsNeverRemoved(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Claude)

	if claude := testworld.ChatProvider(app, "", agent); claude.CanRemove != nil || claude.Update != nil {
		t.Fatalf("a Claude chat on the machine's own agent lists as %+v; want neither Remove nor Update", claude)
	}
	if removed := testworld.ChatRemove(app, "", agent); removed.Success {
		t.Fatalf("removing the machine's own Claude answered %+v; want it refused", removed)
	}
	if claude := testworld.ChatProvider(app, "", agent); claude.Status != protocol.ChatProviderStatusReady {
		t.Fatalf("after a refused remove Claude lists as %+v; want it still ready", claude)
	}
}

func TestUpdateDownloadsAttnsPinnedVersionInPlaceOfTheOneAttnDownloadedBefore(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.OpenCode)}
	download := w.ServeAgentDownload(string(fakeagent.OpenCode), fakeagent.OpenCodeACPAgentName)
	w.LeaveOutAgent("ATTN_OPENCODE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.OpenCode)

	if ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false)); !ended.Success || ended.Provider.Update != nil {
		t.Fatalf("the download of 1.0.0 ended with OpenCode as %+v %q; want no update while attn pins 1.0.0", ended.Provider, protocol.Deref(ended.Error))
	}
	download.AwaitRequest()

	download.Publish("1.1.0")
	if opencode := testworld.ChatProvider(app, "", agent); protocol.Deref(opencode.Update) != "1.1.0" || !protocol.Deref(opencode.CanRemove) {
		t.Fatalf("with attn pinning 1.1.0 over its 1.0.0, OpenCode lists as %+v; want Update 1.1.0", opencode)
	}
	updated := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false))
	download.AwaitRequest()
	if !updated.Success || updated.Install.Phase != protocol.ChatInstallPhaseSucceeded || updated.Provider.Update != nil || updated.Provider.Status != protocol.ChatProviderStatusUnconfirmed {
		t.Fatalf("the update ended as %+v %+v %q; want it succeeded and OpenCode found at 1.1.0", updated.Install, updated.Provider, protocol.Deref(updated.Error))
	}

	session := acpChat(t, w, app, fakeagent.OpenCode, "hello")
	if got, want := strings.Join(rowTexts(idleRows(t, app, session, 0)), " | "), "user: hello | assistant: you said: hello"; got != want {
		t.Fatalf("a chat on the updated agent shows %q, want %q", got, want)
	}
}

func TestAgyAttnDownloadedNeverOffersAnUpdateSinceItUpdatesItself(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Agy)}
	download := w.ServeAgentDownload(string(fakeagent.Agy), "antigravity")
	w.LeaveOutAgent("ATTN_AGY_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Agy)

	if ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, false)); !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded {
		t.Fatalf("the download of agy ended as %+v %q; want it succeeded", ended.Install, protocol.Deref(ended.Error))
	}
	download.AwaitRequest()
	download.Publish("1.1.0")
	if agy := testworld.ChatProvider(app, "", agent); agy.Update != nil || !protocol.Deref(agy.CanRemove) {
		t.Fatalf("an agy attn downloaded lists as %+v with a newer version pinned; want it removable and never updated by attn", agy)
	}
}
