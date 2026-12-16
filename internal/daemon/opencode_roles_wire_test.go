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
	if string(root.Permissions) != "[]" {
		t.Errorf("an attended delegate's conversation has the rules %s, want none, so OpenCode asks", root.Permissions)
	}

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
	if got := string(openCodeRootOf(t, w, string(unattended.SessionID)).Permissions); got != `[{"action":"*","resource":"*","effect":"allow"}]` {
		t.Errorf("a yolo delegate's conversation has the rules %s, want everything allowed", got)
	}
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

func TestAnOpenCodeAutomationSaysItRunsWithNoApprovalPromptsAndItsConversationAllowsEveryToolCall(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	if offered := awaitTerminalOffered(app, "opencode").Options; !offered.AutoApprove || !offered.AutoApproveUnreviewed {
		t.Errorf("the app sees OpenCode take automations %v, unreviewed %v, want both so its automation form offers OpenCode", offered.AutoApprove, offered.AutoApproveUnreviewed)
	}
	folder := w.Path("check")
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}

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
	app.AwaitTerminalScreen(app.Terminal(run), "opencode follows the server")
	if got := string(openCodeRootOf(t, w, run).Permissions); got != allowEverything {
		t.Errorf("the automation's conversation has the rules %s, want %s", got, allowEverything)
	}

	attended := w.Spawn(app, fakeagent.OpenCode, folder, func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
	app.AwaitTerminalScreen(app.Terminal(attended), "opencode follows the server")
	if got := string(openCodeRootOf(t, w, attended).Permissions); got == allowEverything {
		t.Errorf("a session the user starts beside it has the rules %s, want it to ask", got)
	}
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
	app.AwaitTerminalScreen(app.Terminal(string(successor)), "opencode session ses_attn")
	if got := string(openCodeRootOf(t, w, string(successor)).Permissions); got == allowEverything {
		t.Errorf("the successor's conversation has the rules %s, want it to ask", got)
	}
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
		ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
		Kind: protocol.Ptr(protocol.SessionKindTerminal), Model: protocol.Ptr("fakeprov/fake-large"), Effort: protocol.Ptr("low"),
		InitialPrompt: protocol.Ptr("add a coupon field"), YoloMode: protocol.Ptr(true),
	})
	if result := awaitSpawnResult(app, id); !result.Success {
		t.Fatalf("starting OpenCode on the outpost: %s", protocol.Deref(result.Error))
	}
	app.AwaitTerminalScreen(app.Terminal(id), "opencode session ses_attn")

	paths, err := filepath.Glob(filepath.Join(filepath.Dir(outpost.Socket), "opencode", "*", "opencode.db"))
	if err != nil || len(paths) != 1 {
		t.Fatalf("the outpost keeps OpenCode databases %q (%v), want its profile's one", paths, err)
	}
	db, err := fakeagent.ReadOpenCodeDB(paths[0])
	if err != nil {
		t.Fatal(err)
	}
	var root *fakeagent.OpenCodeSession
	for _, s := range db.Sessions {
		if s.Metadata["attn"] == id {
			root = s
		}
	}
	if root == nil {
		t.Fatalf("the outpost's server holds no conversation of session %s: %+v", id, db.Sessions)
	}
	if root.Location.Directory != cwd || !strings.Contains(string(root.Model), `"variant":"low"`) || string(root.Permissions) != `[{"action":"*","resource":"*","effect":"allow"}]` {
		t.Errorf("the outpost conversation is in %q on %s with rules %s, want %q on fake-large at low with everything allowed", root.Location.Directory, root.Model, root.Permissions, cwd)
	}
	if !strings.Contains(openCodeConversationText(root), "add a coupon field") {
		t.Errorf("the outpost conversation lacks its prompt: %+v", root.Messages)
	}
	if home, _ := filepath.Glob(filepath.Join(filepath.Dir(home.Socket), "opencode", "*", "opencode.db")); len(home) != 0 {
		t.Errorf("the home started OpenCode servers %q for an outpost session", home)
	}
}
