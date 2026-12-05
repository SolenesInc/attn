package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

func TestSigmaIsOfferedOnlyWhileSigmaEnabledIsOn(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	initial := testworld.Await(app, protocol.EventHarnessCatalog, func(protocol.HarnessCatalogMessage) bool { return true })
	if got, ok := testworld.FindHarness(initial.Harnesses, "sigma"); !ok || got.Offered {
		t.Fatalf("with sigma_enabled off the catalog has sigma=%+v, want offered=false", got)
	}
	refused, _, _ := w.RequestSpawn(app, fakeagent.Sigma, w.Path("shop"))
	if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "not available") {
		t.Fatalf("a Sigma launch with sigma_enabled off = %+v, want it refused as not available", refused)
	}

	setSetting(t, app, "sigma_enabled", "true")
	sigma := awaitHarnessOffered(app, "sigma")
	if !sigma.Options.Discovery || !sigma.Options.LaunchInstructions {
		t.Errorf("Sigma's options = %+v, want discovery and launch_instructions offered", sigma.Options)
	}
	session := w.Spawn(app, fakeagent.Sigma, w.Path("shop"))
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	setSetting(t, app, "sigma_enabled", "false")
	refused, _, _ = w.RequestSpawn(app, fakeagent.Sigma, w.Path("shop"))
	if refused.Success {
		t.Fatal("a second Sigma launch after sigma_enabled was turned off started, want it refused")
	}
	if r := submitSessionAnnotationFeedbackAs(app, session, "after-off", "still there?"); !r.Success || r.Status != "delivered" {
		t.Fatalf("feedback to the open Sigma session after sigma_enabled was turned off = %+v, want it delivered", r)
	}
	if got := w.AppServer(fakeagent.Sigma).Prompted(session).Text; got != "still there?" {
		t.Fatalf("the open Sigma conversation took %q after sigma_enabled was turned off", got)
	}
}

func sigmaChat(t *testing.T, w *world, app *testworld.Peer, opts ...func(*protocol.SpawnSessionMessage)) (string, *fakeagent.AppServer) {
	t.Helper()
	setSetting(t, app, "sigma_enabled", "true")
	return w.Spawn(app, fakeagent.Sigma, w.Path("shop"), opts...), w.AppServer(fakeagent.Sigma)
}

func workingSigmaChat(t *testing.T, w *world, app *testworld.Peer, prompt string, opts ...func(*protocol.SpawnSessionMessage)) (string, *fakeagent.AppServer) {
	t.Helper()
	opts = append(opts, func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr(prompt) })
	session, server := sigmaChat(t, w, app, opts...)
	server.Prompted(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	return session, server
}

func TestASigmaSessionIsAChatWhoseLaunchStartsItsConversationOnTheServer(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	session := w.Spawn(app, fakeagent.Sigma, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Model = protocol.Ptr("openai/gpt-5.5")
		m.Effort = protocol.Ptr("high")
		m.YoloMode = protocol.Ptr(true)
		m.InitialPrompt = protocol.Ptr("find the flaky checkout test")
	})
	server := w.AppServer(fakeagent.Sigma)
	started := server.Started(session)
	if started.Cwd != w.Path("shop") || started.Provider != "openai" || started.Model != "gpt-5.5" || started.Effort != "high" || started.Approvals != "auto" || started.Instructions == "" {
		t.Fatalf("the launch started conversation %s as %+v, want it in the session's folder on openai/gpt-5.5 at high, approvals auto, with attn's instructions", session, started)
	}
	if got := server.Prompted(session).Text; got != "find the flaky checkout test" {
		t.Fatalf("the conversation took %q first, want the launch's prompt", got)
	}
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Fatalf("the session shows in pane %+v, want a chat pane with no terminal", pane)
	}
	for _, entry := range terminalDo[protocol.TerminalListResult](t, w.Client(), "terminal ls", protocol.SessionID(session), map[string]any{"all": true}).Terminals {
		if string(entry.SessionID) == session {
			t.Errorf("terminal ls lists %+v for the chat, want no terminal", entry)
		}
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	server.Reply(session, "The checkout test waits on a timer. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if usage := awaitServerFeed(app, session, session, server, 500); usage.TotalTokens != 500 {
		t.Errorf("the session counts %d tokens, want the server's 500", usage.TotalTokens)
	}

	if closed := closeFromApp(app, session); !closed.Accepted {
		t.Fatal(protocol.Deref(closed.Error))
	}
	if reopened := reopenOverTheWebSocket(app, session); !reopened.Success {
		t.Fatalf("reopening the closed chat: %s", protocol.Deref(reopened.Error))
	}
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat {
		t.Fatalf("the reopened session shows in pane %+v, want a chat pane", pane)
	}
	if r := submitSessionAnnotationFeedbackAs(app, session, "after-reopen", "and the tax test?"); !r.Success || r.Status != "delivered" {
		t.Fatalf("feedback to the reopened chat = %+v, want it delivered", r)
	}
	if got := server.Prompted(session).Text; got != "and the tax test?" {
		t.Errorf("the reopened chat's conversation took %q, want the feedback sent after the reopen", got)
	}
}

func TestASigmaChatWhoseServerRefusesItsConversationKeepsItsFailedLaunchUntilRetry(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	_, server := sigmaChat(t, w, app)
	server.RefuseNextStart("ProviderUnavailable")
	id := sendSpawn(t, app, fakeagent.Sigma, w.Path("tax"))
	if result := awaitSpawnResult(app, id); result.Success || !strings.Contains(protocol.Deref(result.Error), "ProviderUnavailable") {
		t.Fatalf("spawn_result = %+v, want the server's refusal", result)
	}
	failed := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.Contains(launchShape(s.Launch), "conversation:failed") && protocol.Deref(s.TurnOwed)
	})
	if pane := app.Pane(id); failed.State != protocol.SessionStateLaunching || pane.Kind != protocol.LayoutPaneKindChat {
		t.Errorf("the refused chat is %s in pane %+v, want it launching in its chat pane", failed.State, pane)
	}

	if retried := retryLaunch(app, id); !retried.Success {
		t.Fatalf("retry_launch = %+v, want the conversation started", retried)
	}
	retriedIdle := testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil && s.State == protocol.SessionStateIdle })
	if protocol.Deref(retriedIdle.TurnOpenedAt) == protocol.Deref(failed.TurnOpenedAt) {
		t.Errorf("the retried chat still owes the failed launch's turn, opened at %s", protocol.Deref(failed.TurnOpenedAt))
	}
	if started := server.Started(id); started.Cwd != w.Path("tax") {
		t.Errorf("the retried launch started %+v, want conversation %s in its folder", started, id)
	}
}

func TestASigmaChatOnAServerSpeakingAnOlderProtocolIsRefusedNamingTheProcessToStopAndRunsOnTheNewServerOnceItStops(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	w.AnswerProtocolAtNextBoot(2)
	id := sendSpawn(t, app, fakeagent.Sigma, w.Path("tax"))
	result := awaitSpawnResult(app, id)
	old := w.AppServer(fakeagent.Sigma)
	reason := protocol.Deref(result.Error)
	if result.Success {
		t.Fatal("a chat on a server answering protocol 2 launched, want it refused")
	}
	for _, want := range []string{"sigma initialize: ", "speaks attn-app-server protocol 2", "needs protocol 6", fmt.Sprintf("Stop pid %d", old.PID()), filepath.Join(w.Dir, "bin", "sigma") + " serve"} {
		if !strings.Contains(reason, want) {
			t.Errorf("the refusal %q does not say %q", reason, want)
		}
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return strings.Contains(launchShape(s.Launch), "conversation:failed") })
	if n := w.AppServers(fakeagent.Sigma); n != 1 {
		t.Errorf("attn started %d servers beside the old one, want none", n-1)
	}

	old.Crash()
	if retried := retryLaunch(app, id); !retried.Success {
		t.Fatalf("retry_launch once the old server stopped = %+v, want the chat started", retried)
	}
	current := w.AppServerAfter(fakeagent.Sigma, 1)
	if started := current.Started(id); started.Cwd != w.Path("tax") {
		t.Errorf("the new server started %+v, want the chat's conversation in its folder", started)
	}
	requireTalked(t, "a send to the chat on the new server", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(id), Text: "find the flaky checkout test"}))
	if got := current.Prompted(id).Text; got != "find the flaky checkout test" {
		t.Errorf("the chat's conversation took %q, want the words sent to it", got)
	}
}

func TestASigmaSessionTheTerminalLaunchMadeOpensItsConversationAsAChat(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	session := w.Spawn(app, fakeagent.Sigma, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.ResumeSessionID = protocol.Ptr("terminal-1")
	})
	if started := w.AppServer(fakeagent.Sigma).Started("terminal-1"); started.Cwd != w.Path("shop") {
		t.Fatalf("a session resuming the conversation its terminal named started %+v, want terminal-1 opened in its folder", started)
	}
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Fatalf("the session shows in pane %+v, want a chat pane with no terminal", pane)
	}
}

func TestMessagesAndTheCloseInterruptReachASigmaChatInTheUsersOrAttnsVoice(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, server := sigmaChat(t, w, app)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if r := submitSessionAnnotationFeedbackAs(app, session, "feedback-1", "check the total"); !r.Success || r.Status != "delivered" {
		t.Fatalf("feedback: %+v", r)
	}
	if got := server.Prompted(session); got.Author == "" || got.Author == "attn" || got.AuthorID == "" || got.AuthorID == "attn" {
		t.Fatalf("the user's feedback reached Sigma from %q (id %q), want the user", got.Author, got.AuthorID)
	}
	server.Reply(session, "Checked. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	source := w.Spawn(app, shellHarness, w.Path("peer"))
	if _, err := w.Client().AgentMsg(session, protocol.SessionID(source), "review complete"); err != nil {
		t.Fatal(err)
	}
	if got := server.Prompted(session); got.Author != "attn" || got.AuthorID != "attn" {
		t.Fatalf("an agent message reached Sigma from %q (id %q), want attn", got.Author, got.AuthorID)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if closed := closeFromApp(app, session); !closed.Accepted {
		t.Fatal(protocol.Deref(closed.Error))
	}
	server.AwaitInterrupted(session)
}

func TestSigmaIsUnavailableWhenItsExecutableIsMissing(t *testing.T) {
	prepared := prepareWorld(t, fakeagent.Sigma)
	t.Setenv("ATTN_SIGMA_EXECUTABLE", filepath.Join(prepared.Dir, "sigma-missing"))
	inPreparedBubble(t, prepared, func(t *testing.T, w *world) {
		w.advance(0)
		app := w.App()
		setSetting(t, app, "sigma_enabled", "true")
		updated := testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
			h, ok := testworld.FindHarness(m.Harnesses, "sigma")
			return ok && h.Offered
		})
		if got, _ := testworld.FindHarness(updated.Harnesses, "sigma"); got.Installation != protocol.HarnessInstallationMissing {
			t.Fatalf("sigma installation = %q with no sigma executable, want missing", got.Installation)
		}
	})
}

func TestAPluginCannotRegisterTheSigmaHarness(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	driver := dialDriver(t, w, "attn-sigma")
	err := driver.call("driver.register", map[string]any{"agent": "sigma", "capabilities": map[string]bool{"server_binding": true, "resume": true}, "server": serverDriverDeclaration(w)}, &driver.registered)
	if err == nil || !strings.Contains(err.Error(), "reserved") {
		t.Fatalf("a plugin registering sigma = %v, want it refused as reserved by attn", err)
	}
}

func TestAnOpenSigmaChatStillTakesFeedbackAfterARestartWithSigmaEnabledTurnedOff(t *testing.T) {
	t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
	w := newWorld(t, fakeagent.Sigma)
	t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
	app := w.App()
	session, server := sigmaChat(t, w, app)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	setSetting(t, app, "sigma_enabled", "false")

	w.restart()
	app = w.App()
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat {
		t.Fatalf("after the restart the session shows in pane %+v, want its chat pane", pane)
	}
	if r := submitSessionAnnotationFeedbackAs(app, session, "after-restart", "still there?"); !r.Success || r.Status != "delivered" {
		t.Fatalf("feedback to the open Sigma chat after a restart with sigma_enabled off = %+v, want it delivered", r)
	}
	if got := server.Prompted(session).Text; got != "still there?" {
		t.Fatalf("the open Sigma conversation took %q after the restart", got)
	}
}

func TestAttnRolesInstallTheWorkflowSkillWhereSigmaAndItsClaudeProvidersLook(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Sigma)
	sigmaHome := os.Getenv("SIGMA_HOME")
	providerHome := filepath.Join(t.TempDir(), "claude-work")
	configureSigmaProvider := func(configDir string) {
		if err := os.MkdirAll(sigmaHome, 0o755); err != nil {
			t.Fatal(err)
		}
		config := "[providers.work]\ndriver = \"claude\"\nconfig_dir = \"" + configDir + "\"\n"
		if err := os.WriteFile(filepath.Join(sigmaHome, "config.toml"), []byte(config), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	configureSigmaProvider(providerHome)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	awaitAgentAvailable(app, "sigma")
	preferences := *loadDelegationPreferences(app).Preferences
	preferences.WorkflowSkillEnabled = true
	preferences.Enabled = true
	claudeSkill := filepath.Join(delegationWorkflowSkillIn(os.Getenv("ATTN_TOOL_HOME"), ".claude"), "SKILL.md")

	added := addAttnDelegationRoles(app, preferences)
	if !added.Success {
		t.Fatalf("adding Attn roles: %s", protocol.Deref(added.Error))
	}
	for _, skill := range []string{
		filepath.Join(sigmaHome, "skills", "attn-workflow", "SKILL.md"),
		claudeSkill,
		filepath.Join(providerHome, "skills", "attn-workflow", "SKILL.md"),
	} {
		if _, err := os.Stat(skill); err != nil {
			t.Errorf("attn-workflow is missing where Sigma looks: %v", err)
		}
	}

	configureSigmaProvider("claude-work")
	if err := os.RemoveAll(filepath.Dir(claudeSkill)); err != nil {
		t.Fatal(err)
	}
	if again := addAttnDelegationRoles(app, *added.Preferences); again.Success || !strings.Contains(protocol.Deref(again.Error), "relative config_dir") {
		t.Errorf("adding Attn roles with a relative Sigma provider folder answered %q, want Sigma's refusal", protocol.Deref(again.Error))
	}
	if _, err := os.Stat(claudeSkill); err != nil {
		t.Errorf("Sigma's relative provider folder kept attn-workflow from Claude: %v", err)
	}
}

func TestASigmaAutomationThatNamesAnExecutableIsRefusedNamingTheSetting(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	setSetting(t, w.App(), "sigma_enabled", "true")
	folder := w.Path("check")
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	_, err := w.Client().AutomationApply(fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: Nightly check
trigger: {type: manual}
prompt: Report the flaky tests.
launch: {driver: sigma, executable: %q}
location: {type: directory, path: %q}
`, filepath.Join(w.Dir, "bin", "sigma"), folder))
	if err == nil || !strings.Contains(err.Error(), "launch.executable") || !strings.Contains(err.Error(), "sigma_executable") {
		t.Fatalf("apply answered %v, want a refusal naming launch.executable and sigma_executable", err)
	}
}

func TestASigmaAutomationStartsItsConversationWithApprovalsAuto(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "sigma_enabled", "true")
	folder := w.Path("check")
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	applyAutomation(t, cli, fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: Nightly check
trigger: {type: manual}
prompt: Report the flaky tests.
launch: {driver: sigma, model: openai/gpt-5.5, effort: high}
location: {type: directory, path: %q}
`, folder))
	awaitAutomationChanged(app, 1)
	run := testworld.Request(app, protocol.AutomationRunMessage{Cmd: protocol.CmdAutomationRun, DefinitionID: 1, RequestID: "now"},
		protocol.EventAutomationRunResult, automationAnswer[protocol.AutomationRunResultMessage]("now"))
	if !run.Success || protocol.Deref(run.Run.SessionID) == "" {
		t.Fatalf("automation_run = %+v, want a delivered run with a session", run)
	}
	session := string(protocol.Deref(run.Run.SessionID))
	server := w.AppServer(fakeagent.Sigma)
	if got := server.Prompted(session).Text; !strings.Contains(got, "Report the flaky tests.") {
		t.Errorf("sigma received %q, want the automation's prompt", got)
	}
	started := server.Started(session)
	if started.Approvals != "auto" || started.Provider != "openai" || started.Model != "gpt-5.5" || started.Effort != "high" {
		t.Errorf("the automation's conversation started with approvals %q and %s/%s at %s, want approvals auto and openai/gpt-5.5 at high", started.Approvals, started.Provider, started.Model, started.Effort)
	}
	if delivered := awaitRunState(t, w, app, run.Run.ID, func(r protocol.AutomationRunSummary) bool { return r.State != "pending" }); delivered.State != "delivered" {
		t.Errorf("after Sigma's server reported the run working the run is %s with %q, want delivered", delivered.State, protocol.Deref(delivered.LastError))
	}
}

func TestTheCatalogSaysWhatSigmaTakesBesideTheOtherBuiltInHarnesses(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex, fakeagent.Sigma)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	catalog := testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
		h, ok := testworld.FindHarness(m.Harnesses, "sigma")
		return ok && h.Offered && h.Installation == protocol.HarnessInstallationInstalled
	})
	for _, tc := range []struct {
		id         string
		contextCap bool
	}{
		{"claude", true},
		{"codex", true},
		{"sigma", false},
	} {
		h, ok := testworld.FindHarness(catalog.Harnesses, tc.id)
		if !ok {
			t.Fatalf("catalog missing %s", tc.id)
		}
		if !h.Options.ExecutableSetting || !h.Options.ModelPin || !h.Options.EffortPin || !h.Options.LaunchInstructions || h.Options.ContextCap != tc.contextCap || !h.Options.AutoApprove {
			t.Errorf("%s options = %+v, want executable_setting, model_pin, effort_pin, launch_instructions, auto_approve true and context_cap %v", tc.id, h.Options, tc.contextCap)
		}
	}

	session := w.Spawn(app, fakeagent.Sigma, w.Path("shop"))
	capped := testworld.Request(app, protocol.SetSessionContextWindowCapMessage{Cmd: protocol.CmdSetSessionContextWindowCap, SessionID: protocol.SessionID(session), Cap: 200000},
		protocol.EventSessionContextWindowCapResult, func(r protocol.SessionContextWindowCapResultMessage) bool { return string(r.SessionID) == session })
	if capped.Success {
		t.Errorf("a Sigma session accepted a context window cap Sigma cannot apply: %+v", capped)
	}
}

func TestASigmaSessionStartsWithAttnsToolsOnlyWhileItsServerHoldsThem(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	seed := plantForTools(t, w)

	session := w.Spawn(app, fakeagent.Sigma, w.Path("shop"))
	server := w.AppServer(fakeagent.Sigma)
	started := server.Started(session)
	if len(started.MCPServers) != 1 || started.MCPServers[0].Name != "attn" || started.MCPServers[0].Description == "" {
		t.Fatalf("Sigma started the conversation with MCP servers %+v, want attn with its description", started.MCPServers)
	}
	credential := strings.TrimPrefix(server.MCPHeader("attn", "Authorization"), "Bearer ")
	initialized, err := agentToolsCaller{w: w, bearer: credential, headers: map[string]string{"Sigma-Root-Conversation": session}}.connect(t)
	if err != nil {
		t.Fatal(err)
	}
	intentMap := initialized.InitializeResult().Instructions
	if intentMap == "" || !strings.HasSuffix(started.Instructions, "\n\n"+strings.TrimSpace(intentMap)) {
		t.Errorf("Sigma started the conversation with instructions %q, want them to end with attn's intent map %q", started.Instructions, intentMap)
	}
	called := server.CallTool(session, "attn_do", noteScript(seed, "From the Sigma session."))
	if called.Refused != "" || called.IsError {
		t.Fatalf("the Sigma conversation calling seed_note: refused %q, %s", called.Refused, called.Text())
	}
	if author, _ := newestNoteAuthor(t, w, seed); author != session {
		t.Errorf("the Sigma conversation's note is by %s, want its session %s", author, session)
	}

	server.RefuseMCPRegistration("McpServerUnreachable")
	if closed := closeFromApp(app, session); !closed.Accepted {
		t.Fatal(protocol.Deref(closed.Error))
	}
	awaitClosed(app, session)
	server.AwaitMCPRegistration("attn", false)
	refused := server.Started(w.Spawn(app, fakeagent.Sigma, w.Path("shop")))
	if len(refused.MCPServers) != 0 {
		t.Errorf("a server that refused attn's MCP server started the conversation with MCP servers %+v, want none", refused.MCPServers)
	}
	if taught := strings.Contains(refused.Instructions, seedCLITeaching); !taught || strings.Contains(started.Instructions, seedCLITeaching) {
		t.Errorf("the garden's CLI teaching was in Sigma's launch without the tools %t and with them %t, want only without", taught, strings.Contains(started.Instructions, seedCLITeaching))
	}
}
