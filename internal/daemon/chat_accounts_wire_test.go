package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	chatAccount  = "you@example.com · Claude Max"
	agyAccount   = "you@example.com · Google AI Pro"
	codexAccount = "you@example.com · ChatGPT Plus"
)

func chatAccountsWorld(t *testing.T, agyStatus string) *testworld.Peer {
	return chatAccountsServer(t, agyStatus).App()
}

func chatAccountsServer(t *testing.T, agyStatus string) *world {
	w := newWorld(t, fakeagent.Sigma)
	w.ServeProvidersAtNextBoot(
		fakeagent.ServerProvider{ID: "claude", Name: "Claude", Status: "signed_out", Models: sigmaClaudeModels, SignIn: []string{"terminal"}, Account: chatAccount},
		fakeagent.ServerProvider{ID: "agy", Status: agyStatus, Models: sigmaChatGPTModels, SignIn: []string{"paste_code"}, Account: agyAccount, CanInstall: agyStatus == "not_installed"},
		fakeagent.ServerProvider{ID: "openai", Status: "signed_out", Models: sigmaChatGPTModels, SignIn: []string{"browser"}, Account: codexAccount},
	)
	return w
}

func startSignIn(app *testworld.Peer, provider string) protocol.ChatSignIn {
	app.T.Helper()
	started := testworld.StartChatSignIn(app, "", "sigma", provider)
	if !started.Success || started.SignIn == nil || started.SignIn.Phase != protocol.ChatSignInPhaseWaiting {
		app.T.Fatalf("starting %s's sign-in answered %+v (%s), want it waiting", provider, started.SignIn, protocol.Deref(started.Error))
	}
	return *started.SignIn
}

func answerSignIn(app *testworld.Peer, in protocol.ChatSignIn, answer protocol.ChatSignInAnswerMessage) protocol.ChatSignIn {
	app.T.Helper()
	answer.Agent, answer.Provider, answer.Flow = "sigma", in.Provider, in.Flow
	ended := testworld.AnswerChatSignIn(app, answer)
	if !ended.Success || ended.SignIn == nil {
		app.T.Fatalf("answering %s's sign-in: %s", in.Provider, protocol.Deref(ended.Error))
	}
	return *ended.SignIn
}

func requireSignedInAs(t *testing.T, app *testworld.Peer, ended protocol.ChatSignIn, account string) {
	t.Helper()
	if ended.Phase != protocol.ChatSignInPhaseSucceeded || protocol.Deref(ended.Message) != account {
		t.Fatalf("%s's sign-in ended %+v, want it succeeded as %q", ended.Provider, ended, account)
	}
	if p := testworld.ChatProviders(app, "", "sigma")[ended.Provider]; p.Status != protocol.ChatProviderStatusReady || protocol.Deref(p.Account) != account {
		t.Fatalf("%s after signing in = %+v, want ready as %q", ended.Provider, p, account)
	}
}

func TestAChatProviderSignsInThroughItsTerminalCommandAndSignsOut(t *testing.T) {
	app := chatAccountsWorld(t, "signed_out")
	if claude := testworld.ChatProviders(app, "", "sigma")["claude"]; claude.Name != "Claude" || claude.Status != protocol.ChatProviderStatusSignedOut || !slices.Equal(claude.SignIn, []string{"terminal"}) {
		t.Fatalf("claude before signing in = %+v, want signed out and signing in in a terminal", claude)
	}

	started := startSignIn(app, "claude")
	if !slices.Equal(started.Command, []string{"claude", "auth", "login"}) || started.URL != nil {
		t.Fatalf("claude's sign-in = %+v, want its terminal command and no link", started)
	}
	if again := startSignIn(app, "claude"); again.Flow != started.Flow {
		t.Fatalf("starting claude's sign-in again answered flow %s, want the one already running, %s", again.Flow, started.Flow)
	}
	requireSignedInAs(t, app, answerSignIn(app, started, protocol.ChatSignInAnswerMessage{Exited: protocol.Ptr(true)}), chatAccount)

	if after := testworld.ChatSignOut(app, "", "sigma", "claude"); after["claude"].Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("claude after signing out = %+v, want signed out", after["claude"])
	}
}

func TestAServerPluginThatDeclaresAccountsSignsItsProviderInThroughItsTerminalCommandAndOut(t *testing.T) {
	w := newWorld(t, fakeagent.SampleServer)
	app := w.App()
	w.ServeProvidersAtNextBoot(fakeagent.ServerProvider{ID: "claude", Name: "Claude", Status: "signed_out", Models: sigmaClaudeModels, SignIn: []string{"terminal"}, Account: chatAccount})
	declaration := serverDriverDeclaration(w)
	declaration["abilities"] = []string{"targets", "watch", "accounts"}
	registerSampleServerDriverDeclaring(t, w, app, declaration)
	agent := string(fakeagent.SampleServer)

	if claude := testworld.ChatProviders(app, "", agent)["claude"]; claude.Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("the plugin's claude before signing in = %+v, want signed out", claude)
	}
	started := testworld.StartChatSignIn(app, "", agent, "claude")
	if !started.Success || started.SignIn == nil || started.SignIn.Phase != protocol.ChatSignInPhaseWaiting || len(started.SignIn.Command) == 0 {
		t.Fatalf("starting the plugin's claude sign-in answered %+v (%s), want it waiting on a terminal command", started.SignIn, protocol.Deref(started.Error))
	}
	ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: agent, Provider: "claude", Flow: started.SignIn.Flow, Exited: protocol.Ptr(true)})
	if !ended.Success || ended.SignIn.Phase != protocol.ChatSignInPhaseSucceeded || protocol.Deref(ended.SignIn.Message) != chatAccount {
		t.Fatalf("the plugin's claude sign-in ended %+v (%s), want it succeeded as %q", ended.SignIn, protocol.Deref(ended.Error), chatAccount)
	}
	if after := testworld.ChatSignOut(app, "", agent, "claude"); after["claude"].Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("the plugin's claude after signing out = %+v, want signed out", after["claude"])
	}
}

func TestEachChatProviderComesWithItsOfficialMarkThatTheAppAsksForByHash(t *testing.T) {
	app := chatAccountsWorld(t, "signed_out")
	providers := testworld.ChatProviders(app, "", "sigma")
	marks := []struct {
		provider string
		view     float64
		drawn    string
	}{
		{"claude", 257, `fill="#D97757"`},
		{"openai", 411, `fill="currentColor"`},
		{"agy", 24, `<mask`},
	}
	for _, mark := range marks {
		hash := protocol.Deref(providers[mark.provider].Logo)
		if hash == "" {
			t.Fatalf("%s in chat_providers = %+v, want a logo hash", mark.provider, providers[mark.provider])
		}
		logo := requestLogo(app, hash)
		if !logo.Success || logo.Logo == nil || logo.Logo.View != mark.view || !strings.Contains(logo.Logo.Body, mark.drawn) {
			t.Fatalf("harness_logo for %s's hash = %+v, want its %v-unit official mark with %s", mark.provider, logo, mark.view, mark.drawn)
		}
	}
}

func TestASignOutThatLeavesTheProviderSignedInAnswersWhyAndTheProviderStaysReady(t *testing.T) {
	const why = "Claude is still signed in: its account comes from an Anthropic profile (ANTHROPIC_CONFIG_DIR, or ~/.config/anthropic), which `claude auth logout` does not clear"
	w := newWorld(t, fakeagent.Sigma)
	w.ServeProvidersAtNextBoot(fakeagent.ServerProvider{ID: "claude", Name: "Claude", Status: "ready", Models: sigmaClaudeModels, SignIn: []string{"terminal"}, Account: chatAccount, StaysSignedIn: why})
	app := w.App()

	request := uuid.NewString()
	answer := testworld.Request(app, protocol.ChatSignOutMessage{Cmd: protocol.CmdChatSignOut, RequestID: request, Agent: "sigma", Provider: "claude"},
		protocol.EventChatProvidersResult, func(r protocol.ChatProvidersResultMessage) bool { return r.RequestID == request })
	if answer.Success || protocol.Deref(answer.Error) != why {
		t.Fatalf("signing out answered success=%v error=%q, want refused with %q", answer.Success, protocol.Deref(answer.Error), why)
	}
	if claude := testworld.ChatProviders(app, "", "sigma")["claude"]; claude.Status != protocol.ChatProviderStatusReady {
		t.Fatalf("claude after the refused sign-out = %+v, want still ready", claude)
	}
}

func TestAnAddressPastedFromAnEarlierSignInIsRefusedAndTheSignInWaitsForItsOwn(t *testing.T) {
	app := chatAccountsWorld(t, "signed_out")
	earlier := startSignIn(app, "openai")
	if protocol.Deref(earlier.URL) == "" || protocol.Deref(earlier.Paste) != protocol.ChatSignInPasteAddress {
		t.Fatalf("openai's sign-in = %+v, want a link to open and the address it lands on pasted back", earlier)
	}
	answerSignIn(app, earlier, protocol.ChatSignInAnswerMessage{Cancel: protocol.Ptr(true)})
	started := startSignIn(app, "openai")
	refused := answerSignIn(app, started, protocol.ChatSignInAnswerMessage{Pasted: protocol.Ptr(fakeagent.LandedAddress(*earlier.URL))})
	if refused.Phase != protocol.ChatSignInPhaseWaiting || refused.Flow != started.Flow || protocol.Deref(refused.URL) != *started.URL || protocol.Deref(refused.Message) == "" {
		t.Fatalf("pasting an earlier sign-in's address answered %+v, want the sign-in still waiting on its link with why", refused)
	}
	requireSignedInAs(t, app, answerSignIn(app, started, protocol.ChatSignInAnswerMessage{Pasted: protocol.Ptr(fakeagent.LandedAddress(*started.URL))}), codexAccount)
}

func TestACancelledFailedOrWronglyAnsweredSignInLeavesTheProviderSignedOut(t *testing.T) {
	app := chatAccountsWorld(t, "signed_out")
	cancelled := startSignIn(app, "claude")
	if ended := answerSignIn(app, cancelled, protocol.ChatSignInAnswerMessage{Cancel: protocol.Ptr(true)}); ended.Phase != protocol.ChatSignInPhaseCancelled {
		t.Fatalf("a cancelled sign-in ended %+v, want cancelled", ended)
	}
	failed := startSignIn(app, "claude")
	if failed.Flow == cancelled.Flow {
		t.Fatal("a sign-in after a cancelled one answered the cancelled flow")
	}
	if ended := answerSignIn(app, failed, protocol.ChatSignInAnswerMessage{Exited: protocol.Ptr(false)}); ended.Phase != protocol.ChatSignInPhaseFailed {
		t.Fatalf("a sign-in whose terminal failed ended %+v, want failed", ended)
	}
	if ended := answerSignIn(app, startSignIn(app, "agy"), protocol.ChatSignInAnswerMessage{Pasted: protocol.Ptr("not the code")}); ended.Phase != protocol.ChatSignInPhaseFailed || protocol.Deref(ended.Message) == "" {
		t.Fatalf("a sign-in given the wrong code ended %+v, want failed with why", ended)
	}
	providers := testworld.ChatProviders(app, "", "sigma")
	for _, id := range []string{"claude", "agy"} {
		if providers[id].Status != protocol.ChatProviderStatusSignedOut {
			t.Fatalf("%s after a cancelled or failed sign-in = %+v, want still signed out", id, providers[id])
		}
	}
	stale := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: "sigma", Provider: "claude", Flow: cancelled.Flow, Pasted: protocol.Ptr(fakeagent.SignInCode)})
	if stale.Success {
		t.Fatalf("answering a sign-in that already ended answered %+v, want it refused", stale.SignIn)
	}
}

func TestAMissingProviderInstallsAndWaitsToSignIn(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	w.ServeProvidersAtNextBoot(
		fakeagent.ServerProvider{ID: "agy", Status: "not_installed", Models: sigmaChatGPTModels, SignIn: []string{"paste_code"}, CanInstall: true},
		fakeagent.ServerProvider{ID: "claude", Status: "ready", Models: sigmaChatGPTModels, SignIn: []string{"terminal"}},
	)
	app := w.App()
	if agy := testworld.ChatProviders(app, "", "sigma")["agy"]; agy.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(agy.CanInstall) {
		t.Fatalf("agy before installing = %+v, want not installed and installable", agy)
	}

	request := testworld.SendChatInstall(app, "", "sigma", "agy", false)
	server := w.AppServer(fakeagent.Sigma)
	server.AwaitInstall("agy")
	server.FinishInstall("agy", "succeeded")
	ended := testworld.AwaitChatInstall(app, request)
	if !ended.Success || ended.Install.Phase != protocol.ChatInstallPhaseSucceeded || ended.Provider.Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("installing agy answered install %+v provider %+v (%s), want succeeded and agy signed out", ended.Install, ended.Provider, protocol.Deref(ended.Error))
	}
	if protocol.Deref(ended.Provider.CanInstall) || protocol.Deref(ended.Provider.Logo) != protocol.Deref(testworld.ChatProviders(app, "", "sigma")["agy"].Logo) {
		t.Fatalf("agy after installing = %+v, want no longer installable and drawn with its mark", ended.Provider)
	}
}

func TestACancelledOrFailedInstallLeavesTheProviderNotInstalled(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	w.ServeProvidersAtNextBoot(fakeagent.ServerProvider{ID: "agy", Status: "not_installed", Models: sigmaChatGPTModels, SignIn: []string{"paste_code"}, CanInstall: true})
	app := w.App()
	if idle := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", "sigma", "agy", true)); idle.Success {
		t.Fatalf("cancelling agy's install with none running answered %+v, want it refused", idle)
	}

	installing := testworld.SendChatInstall(app, "", "sigma", "agy", false)
	server := w.AppServer(fakeagent.Sigma)
	server.AwaitInstall("agy")
	cancelled := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", "sigma", "agy", true))
	for _, answer := range []protocol.ChatInstallResultMessage{cancelled, testworld.AwaitChatInstall(app, installing)} {
		if !answer.Success || answer.Install.Phase != protocol.ChatInstallPhaseCancelled || answer.Provider.Status != protocol.ChatProviderStatusNotInstalled {
			t.Fatalf("a cancelled install answered install %+v provider %+v (%s), want cancelled and agy not installed", answer.Install, answer.Provider, protocol.Deref(answer.Error))
		}
	}

	failing := testworld.SendChatInstall(app, "", "sigma", "agy", false)
	server.AwaitInstall("agy")
	server.FinishInstall("agy", "failed")
	if failed := testworld.AwaitChatInstall(app, failing); !failed.Success || failed.Install.Phase != protocol.ChatInstallPhaseFailed || protocol.Deref(failed.Install.Message) == "" || failed.Provider.Status != protocol.ChatProviderStatusNotInstalled {
		t.Fatalf("a failed install answered install %+v provider %+v, want failed with why and agy not installed", failed.Install, failed.Provider)
	}
}

func TestASignInIsCancelledOnceEveryClientThatStartedOrJoinedItHasLeftOrSwitchedProfile(t *testing.T) {
	w := chatAccountsServer(t, "signed_out")
	app := w.App()
	started := startSignIn(app, "agy")
	if protocol.Deref(started.URL) == "" || started.Command != nil || protocol.Deref(started.Paste) != protocol.ChatSignInPasteCode {
		t.Fatalf("agy's sign-in = %+v, want a link to open, the code its page shows pasted back, and no terminal command", started)
	}
	joiner := w.App()
	if joined := startSignIn(joiner, "agy"); joined.Flow != started.Flow {
		t.Fatalf("a second client signing in to agy got sign-in %s, want the running %s", joined.Flow, started.Flow)
	}
	joiner.Close()
	requireSignedInAs(t, app, answerSignIn(app, started, protocol.ChatSignInAnswerMessage{Pasted: protocol.Ptr(fakeagent.SignInCode)}), agyAccount)

	started = startSignIn(app, "openai")
	other := w.App()
	app.Close()
	if ended := answerSignIn(other, started, protocol.ChatSignInAnswerMessage{}); ended.Phase != protocol.ChatSignInPhaseCancelled {
		t.Fatalf("openai's sign-in after the app that started it left ended %+v, want it cancelled", ended)
	}

	started = startSignIn(other, "claude")
	selectProfile(other, createProfile(other, "work").ID)
	if ended := answerSignIn(other, started, protocol.ChatSignInAnswerMessage{}); ended.Phase != protocol.ChatSignInPhaseCancelled {
		t.Fatalf("claude's sign-in after the app that started it switched profile ended %+v, want it cancelled", ended)
	}
}
