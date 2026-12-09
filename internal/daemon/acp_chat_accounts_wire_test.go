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

func TestAChatAgentSignsInThroughItsOwnLoginInATerminalAndThenSaysWhoItIs(t *testing.T) {
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	w.SignOutOfACP(fakeagent.ScriptedACPAgentName)

	claude := testworld.ChatProviders(app, "", string(fakeagent.ClaudeChat))["claude"]
	if claude.Status != protocol.ChatProviderStatusSignedOut || !slices.Equal(claude.SignIn, []string{"terminal"}) {
		t.Fatalf("a signed-out Claude chat lists as %+v; want signed_out, signing in in a terminal", claude)
	}

	started := testworld.StartChatSignIn(app, "", string(fakeagent.ClaudeChat), "claude")
	signIn := started.SignIn
	if !started.Success || signIn.Phase != protocol.ChatSignInPhaseWaiting || len(signIn.Command) == 0 || !slices.Equal(signIn.Command[1:], fakeagent.ACPLogin) {
		t.Fatalf("starting the sign-in answered %+v %q; want it waiting on the agent's own login %q", signIn, protocol.Deref(started.Error), fakeagent.ACPLogin)
	}
	if out, err := exec.Command(signIn.Command[0], signIn.Command[1:]...).CombinedOutput(); err != nil {
		t.Fatalf("the person's terminal ran %q: %v: %s", signIn.Command, err, out)
	}
	ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: string(fakeagent.ClaudeChat), Provider: "claude", Flow: signIn.Flow, Exited: protocol.Ptr(true)})
	if !ended.Success || ended.SignIn.Phase != protocol.ChatSignInPhaseSucceeded || protocol.Deref(ended.SignIn.Message) != fakeagent.ACPAccount {
		t.Fatalf("the sign-in ended as %+v %q; want it succeeded as %q", ended.SignIn, protocol.Deref(ended.Error), fakeagent.ACPAccount)
	}

	claude = testworld.ChatProviders(app, "", string(fakeagent.ClaudeChat))["claude"]
	if claude.Status != protocol.ChatProviderStatusReady || protocol.Deref(claude.Account) != fakeagent.ACPAccount {
		t.Fatalf("after the sign-in Claude lists as %+v; want ready as %q", claude, fakeagent.ACPAccount)
	}
}

func TestASignedOutChatAgentThatRefusesItsSessionEndsTheRunSignedOutAndNamesItsProvider(t *testing.T) {
	w := newWorld(t, fakeagent.CodexChat)
	app := w.App()
	w.SignOutOfACP(fakeagent.CodexACPAgentName)

	session := acpChat(t, w, app, fakeagent.CodexChat, "hello")
	if rows := idleRows(t, app, session, 0); rows[len(rows)-1].Tag != "end" || rows[len(rows)-1].Reason != "signed_out" {
		t.Fatalf("the chat's rows are %+v, want its run ended signed out", rows)
	}
	named := chatModelShown(t, app, session, "screen-1").Provider
	if provider, listed := testworld.ChatProviders(app, "", string(fakeagent.CodexChat))[named]; !listed || provider.Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("the chat names provider %q, listed as %+v; want the signed-out provider chat_providers lists, so the app offers its sign-in", named, provider)
	}
}

func TestAgyAndOpenCodeMissingFromTheMachineOfferTheVersionsAttnPinned(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Agy, fakeagent.OpenCode)}
	w.LeaveOutAgent("ATTN_AGY_EXECUTABLE")
	w.LeaveOutAgent("ATTN_OPENCODE_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")

	for _, want := range []struct{ agent, provider, version string }{{"agy", "agy", "1.5.27"}, {"opencode", "opencode", "2.4.5"}} {
		listed := testworld.ChatProviders(app, "", want.agent)[want.provider]
		if listed.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(listed.CanInstall) || protocol.Deref(listed.Version) != want.version {
			t.Errorf("%s with no program on the machine lists as %+v; want not_installed, which attn can download at %s", want.agent, listed, want.version)
		}
	}
}

func TestAChatAgentAttnDownloadsChatsFromAttnsOwnFolder(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.ClaudeChat)}
	download := w.ServeAgentDownload(string(fakeagent.ClaudeChat), fakeagent.ScriptedACPAgentName)
	w.LeaveOutAgent("ATTN_CLAUDE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")

	claude := testworld.ChatProviders(app, "", string(fakeagent.ClaudeChat))["claude"]
	if claude.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(claude.CanInstall) || protocol.Deref(claude.Version) != "1.0.0" {
		t.Fatalf("a Claude chat with no agent on the machine lists as %+v; want not_installed, which attn can download at 1.0.0", claude)
	}
	claudeChatIs := func(installation protocol.HarnessInstallation) func(protocol.HarnessCatalogMessage) bool {
		return func(m protocol.HarnessCatalogMessage) bool {
			h, ok := testworld.FindHarness(m.Harnesses, string(fakeagent.ClaudeChat))
			return ok && h.Installation == installation
		}
	}
	testworld.Await(app, protocol.EventHarnessCatalog, claudeChatIs(protocol.HarnessInstallationMissing))

	mark := app.EventCount()
	ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", string(fakeagent.ClaudeChat), "claude", false))
	download.AwaitRequest()
	if !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded || ended.Provider.Status != protocol.ChatProviderStatusReady {
		t.Fatalf("the download ended as %+v %+v %q; want it succeeded and Claude ready", ended.Install, ended.Provider, protocol.Deref(ended.Error))
	}
	testworld.AwaitSince(app, mark, protocol.EventHarnessCatalog, claudeChatIs(protocol.HarnessInstallationInstalled))

	session := acpChat(t, w, app, fakeagent.ClaudeChat, "hello")
	if got, want := strings.Join(rowTexts(idleRows(t, app, session, 0)), " | "), "user: hello | assistant: you said: hello"; got != want {
		t.Fatalf("a chat on the downloaded agent shows %q, want %q", got, want)
	}
}

func TestADownloadThatIsCancelledOrDoesNotMatchItsDigestLeavesTheChatAgentNotInstalled(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.ClaudeChat)}
	download := w.ServeAgentDownload(string(fakeagent.ClaudeChat), fakeagent.ScriptedACPAgentName)
	w.LeaveOutAgent("ATTN_CLAUDE_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.ClaudeChat)

	if idle := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, "claude", true)); idle.Success {
		t.Fatalf("cancelling with no download running answered %+v; want it refused", idle)
	}

	download.Hold()
	installing := testworld.SendChatInstall(app, "", agent, "claude", false)
	download.AwaitRequest()
	cancelled := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, "claude", true))
	for _, answer := range []protocol.ChatInstallResultMessage{cancelled, testworld.AwaitChatInstall(app, installing)} {
		if !answer.Success || answer.Install.Phase != protocol.ChatInstallPhaseCancelled || answer.Provider.Status != protocol.ChatProviderStatusNotInstalled {
			t.Fatalf("a cancelled download answered %+v %+v %q; want it cancelled and Claude not installed", answer.Install, answer.Provider, protocol.Deref(answer.Error))
		}
	}

	download.Corrupt()
	failed := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, "claude", false))
	download.AwaitRequest()
	if !failed.Success || failed.Install.Phase != protocol.ChatInstallPhaseFailed || !strings.Contains(protocol.Deref(failed.Install.Message), "digest") || failed.Provider.Status != protocol.ChatProviderStatusNotInstalled {
		t.Fatalf("a download that does not match its digest answered %+v %+v; want it failed for its digest and Claude not installed", failed.Install, failed.Provider)
	}
}

func TestASignInToAChatAgentAttnDownloadedRunsWithAttnsFolderFirstOnPATH(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Pi)}
	w.ServeNPM("pi-acp")
	w.LeaveOutAgent("ATTN_PI_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.Pi)

	if ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, "pi", false)); !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded {
		t.Fatalf("the download ended as %+v %q; want it succeeded", ended.Install, protocol.Deref(ended.Error))
	}
	started := testworld.StartChatSignIn(app, "", agent, "pi")
	if !started.Success || started.SignIn == nil || len(started.SignIn.Command) == 0 {
		t.Fatalf("starting Pi's sign-in answered %+v %q; want its own login", started.SignIn, protocol.Deref(started.Error))
	}
	own := filepath.Dir(started.SignIn.Command[0])
	path, _ := started.SignIn.Env["PATH"].(string)
	if first, _, _ := strings.Cut(path, string(os.PathListSeparator)); first != own {
		t.Fatalf("Pi's sign-in runs %q with PATH %q; want %s first, so pi-acp finds the pi installed beside it", started.SignIn.Command, started.SignIn.Env["PATH"], own)
	}
}

func TestACodexChatAttnDownloadsComesFromNPMAtItsVersionWithNoInstallScripts(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.CodexChat)}
	installs := w.ServeNPM(fakeagent.CodexACPAgentName)
	w.LeaveOutAgent("ATTN_CODEX_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	agent := string(fakeagent.CodexChat)

	openai := testworld.ChatProviders(app, "", agent)["openai"]
	if openai.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(openai.CanInstall) || protocol.Deref(openai.Version) != "2.13.0" {
		t.Fatalf("a Codex chat with no codex-acp lists as %+v; want not_installed, which attn can download at 2.13.0", openai)
	}
	ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", agent, "openai", false))
	if !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded || ended.Provider.Status == protocol.ChatProviderStatusNotInstalled {
		t.Fatalf("the download ended as %+v %+v %q; want it succeeded and codex-acp found", ended.Install, ended.Provider, protocol.Deref(ended.Error))
	}
	args, err := os.ReadFile(installs)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"--ignore-scripts", "@agentclientprotocol/codex-acp@2.13.0"} {
		if !slices.Contains(strings.Split(string(args), "\n"), want) {
			t.Fatalf("npm ran with %q, want %s among its arguments", args, want)
		}
	}
}
