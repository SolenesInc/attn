package daemon_test

import (
	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/testworld"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func openCodeConversationText(root *fakeagent.OpenCodeSession) string {
	texts := make([]string, 0, len(root.Messages))
	for _, m := range root.Messages {
		texts = append(texts, m.Text)
	}
	return strings.Join(texts, "\n")
}

func TestAnOpenCodeRoleDelegatesIntoAWorktreeOnItsSavedModelEffortAndInstructions(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	roles := buildRole()
	roles.Roles[0].Choices[0].Selection = protocol.DelegationSelection{Harness: "opencode", Model: "fakeprov/fake-large", Effort: "high"}
	if saved := savePreferences(app, roles); !saved.Success {
		t.Fatalf("saving the build role: %s", protocol.Deref(saved.Error))
	}
	repo := newRepo(t, "shop")
	commitFile(t, repo, "web.txt", "shop\n")

	request := delegateCheckoutAt(repo, delegateNewWorktree("feature/coupon", "main"))
	request.Agent = nil
	request.Role = protocol.Ptr("build")
	result, err := cli.Delegate(request)
	if err != nil {
		t.Fatalf("delegating through the OpenCode role: %v", err)
	}
	if result.Checkout != "created" || !protocol.Deref(result.WorktreeCreated) {
		t.Errorf("the delegation reports checkout %q, created %v, want a new worktree", result.Checkout, result.WorktreeCreated)
	}
	app.AwaitTerminalScreen(app.Terminal(string(result.SessionID)), "opencode session ses_attn")
	root := openCodeRootOf(t, w, string(result.SessionID))
	if root.Location.Directory != result.Directory || !strings.Contains(string(root.Model), `"id":"fake-large"`) || !strings.Contains(string(root.Model), `"variant":"high"`) {
		t.Errorf("the delegate's conversation is in %q on %s, want the worktree %q on fake-large at high", root.Location.Directory, root.Model, result.Directory)
	}
	conversation := openCodeConversationText(root)
	for _, want := range []string{"Add a discount field", "Keep {{literal}} intact", seedPointer(result.SeedID, false)} {
		if !strings.Contains(conversation, want) {
			t.Errorf("the delegate's conversation lacks %q:\n%s", want, conversation)
		}
	}
	mark := len(app.Log())
	typeInto(app, app.Terminal(string(result.SessionID)), "prompt ask npm publish\r")
	testworld.AwaitSessionSince(app, mark, string(result.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })

	notes := w.Path("notes")
	if err := os.MkdirAll(notes, 0o755); err != nil {
		t.Fatal(err)
	}
	yolo := brief(notes, "Rename the module")
	yolo.Agent = protocol.Ptr("opencode")
	yolo.YoloMode = protocol.Ptr(true)
	unattended, err := cli.Delegate(yolo)
	if err != nil {
		t.Fatalf("delegating a yolo OpenCode session: %v", err)
	}
	app.AwaitTerminalScreen(app.Terminal(string(unattended.SessionID)), "opencode session ses_attn")
	typeInto(app, app.Terminal(string(unattended.SessionID)), "prompt ask npm publish\r")
	app.AwaitTerminalScreen(app.Terminal(string(unattended.SessionID)), "opencode said: once: npm publish")
	if unattended.Effort != "" {
		t.Errorf("a delegate that names no model runs at effort %q, want none: OpenCode's efforts belong to each model", unattended.Effort)
	}

	modelOnly := brief(notes, "Split the module")
	modelOnly.Agent = protocol.Ptr("opencode")
	modelOnly.Model = protocol.Ptr("fakeprov/fake-large")
	pinned, err := cli.Delegate(modelOnly)
	if err != nil {
		t.Fatalf("delegating to OpenCode on a model with no effort: %v", err)
	}
	app.AwaitTerminalScreen(app.Terminal(string(pinned.SessionID)), "opencode session ses_attn")
	if model := string(openCodeRootOf(t, w, string(pinned.SessionID)).Model); pinned.Effort != "" || strings.Contains(model, "variant") {
		t.Errorf("a delegate on fake-large, which has no medium, runs at effort %q on %s, want the model's own default", pinned.Effort, model)
	}
}

func TestAnOpenCodeAutomationSaysItRunsWithNoApprovalPromptsAndApprovesWhatItsRulesDoNotDeny(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	if offered := awaitTerminalOffered(app, "opencode").Options; !offered.AutoApprove || !offered.AutoApproveUnreviewed {
		t.Errorf("the app sees OpenCode take automations %v, unreviewed %v, want both so its automation form offers OpenCode", offered.AutoApprove, offered.AutoApproveUnreviewed)
	}
	folder := w.Path("check")
	writeOpenCodeProjectConfig(t, folder, `{"permissions":[{"action":"shell","resource":"git push*","effect":"deny"}]}`)

	applied := applyAutomation(t, cli, strings.Replace(manualCodexAutomationIn(folder), "driver: codex", "driver: opencode", 1))
	if got := protocol.Deref(applied.ApprovalNotice); !strings.Contains(got, "OpenCode runs this automation with no approval prompts") {
		t.Errorf("applying an OpenCode automation says %q about approvals, want that it runs with no approval prompts", got)
	}
	awaitAutomationChanged(app, 1)
	answered := runAutomationFromApp(app, "unprompted")
	if !answered.Success || answered.Run == nil || protocol.Deref(answered.Run.SessionID) == "" {
		t.Fatalf("the run answered %s, want it started", describeRunAnswer(answered))
	}
	run := string(protocol.Deref(answered.Run.SessionID))
	terminal := app.Terminal(run)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	typeInto(app, terminal, "prompt ask npm test\r")
	app.AwaitTerminalScreen(terminal, "opencode said: once: npm test")
	typeInto(app, terminal, "prompt ask git push\r")
	app.AwaitTerminalScreen(terminal, "opencode said: denied: git push")

	attended, attendedTerminal := spawnOpenCodeTUI(w, app, folder, attendedSpawn)
	mark := len(app.Log())
	typeInto(app, attendedTerminal, "prompt ask npm test\r")
	testworld.AwaitSessionSince(app, mark, attended, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
}

func TestACrewMemberMovedFromAutoApprovedClaudeToOpenCodeStillAsks(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("claude")})
	day := startCrew(t, cli, "keel", "")
	w.Launched(string(day.SessionID))
	switchCrewHarness(t, cli, "keel", "opencode")

	handed := crewHandoff(t, cli, string(day.SessionID), "Carry on in OpenCode.", false)
	successor := protocol.Deref(handed.SessionID)
	if handed.SuccessorError != nil || successor == "" {
		t.Fatalf("the handoff = %+v, want an OpenCode successor", handed)
	}
	terminal := app.Terminal(string(successor))
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	mark := len(app.Log())
	typeInto(app, terminal, "prompt ask npm publish\r")
	testworld.AwaitSessionSince(app, mark, string(successor), func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
}

func TestAnOpenCodeCrewMemberStartsWithItsOperatingModel(t *testing.T) {
	w := newCrewWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("opencode"), Model: protocol.Ptr("fakeprov/fake-large"), Effort: protocol.Ptr("low")})
	day := startCrew(t, cli, "keel", "")
	app.AwaitTerminalScreen(app.Terminal(string(day.SessionID)), "opencode session ses_attn")
	root := openCodeRootOf(t, w, string(day.SessionID))
	if !strings.Contains(string(root.Model), `"variant":"low"`) {
		t.Errorf("the crew member's conversation runs %s, want fake-large at low", root.Model)
	}
	if conversation := openCodeConversationText(root); !strings.Contains(conversation, "## How you work") {
		t.Errorf("the crew member's conversation lacks the operating model:\n%s", conversation)
	}
}

func TestAnOpenCodeTerminalOnAnOutpostRunsOnTheOutpostsServerWithItsModelAndEffort(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.OpenCode))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	setSetting(t, outpost.App(), "opencode_terminal_enabled", "true")
	awaitTerminalOffered(outpost.App(), "opencode")
	app := pair.App
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
	cwd := outpost.Path("shop")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(fakeagent.OpenCode), Cwd: cwd, Host: protocol.Ptr(pair.Host),
		ProfileID: protocol.ProfileID(app.SelectedProfile()), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
		Kind: protocol.Ptr(protocol.SessionKindTerminal), Model: protocol.Ptr("fakeprov/fake-large"), Effort: protocol.Ptr("low"),
		InitialPrompt: protocol.Ptr("ask add-coupon"), YoloMode: protocol.Ptr(true),
	})
	if result := awaitSpawnResult(app, id); !result.Success {
		t.Fatalf("starting OpenCode on the outpost: %s", protocol.Deref(result.Error))
	}
	terminal := app.Terminal(id)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	typeInto(app, terminal, "prompt say shipped\r")
	app.AwaitTerminalScreen(terminal, "opencode said: shipped")

	dbs := openCodeDBsIn(t, filepath.Dir(outpost.Socket))
	if len(dbs) != 1 {
		t.Fatalf("the outpost keeps %d OpenCode databases, want its profile's one", len(dbs))
	}
	var root *fakeagent.OpenCodeSession
	for _, db := range dbs {
		for _, s := range db.Sessions {
			if s.Metadata["attn"] == id {
				root = s
			}
		}
	}
	if root == nil {
		t.Fatalf("the outpost's server holds no conversation of session %s: %+v", id, dbs)
	}
	if root.Location.Directory != cwd || !strings.Contains(string(root.Model), `"variant":"low"`) {
		t.Errorf("the outpost conversation is in %q on %s, want %q on fake-large at low", root.Location.Directory, root.Model, cwd)
	}
	if conversation := openCodeConversationText(root); !strings.Contains(conversation, "once: add-coupon") {
		t.Errorf("the outpost's yolo conversation lacks its prompt's command approved once:\n%s", conversation)
	}
	if servers := openCodeDBsIn(t, filepath.Dir(home.Socket)); len(servers) != 0 {
		t.Errorf("the home started OpenCode servers for an outpost session: %+v", servers)
	}
}
