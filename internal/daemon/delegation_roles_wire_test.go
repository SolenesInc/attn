package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func loadDelegationPreferences(app *testworld.Peer) protocol.DelegationPreferencesResultMessage {
	app.T.Helper()
	id := uuid.NewString()
	return preferencesRequest(app, protocol.DelegationPreferencesGetMessage{Cmd: protocol.CmdDelegationPreferencesGet, RequestID: id}, id)
}

func addAttnDelegationRoles(app *testworld.Peer, preferences protocol.DelegationPreferences) protocol.DelegationPreferencesResultMessage {
	app.T.Helper()
	id := uuid.NewString()
	return preferencesRequest(app, protocol.DelegationPreferencesSaveMessage{
		Cmd: protocol.CmdDelegationPreferencesSave, RequestID: id, Preferences: preferences, InstallWorkflowSkill: protocol.Ptr(true),
	}, id)
}

func delegationWorkflowSkillIn(toolHome, harnessDir string) string {
	return filepath.Join(toolHome, harnessDir, "skills", "attn-workflow")
}

func TestAddingAttnRolesInstallsTheWorkflowSkillBeforeSavingThem(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	toolHome := os.Getenv("ATTN_TOOL_HOME")
	loaded := loadDelegationPreferences(app)
	if !loaded.Success || loaded.Preferences.Enabled || len(loaded.Preferences.Roles) != 0 {
		t.Fatalf("fresh delegation preferences = %+v; want them off with no roles", loaded)
	}
	var templates []string
	for _, template := range loaded.Templates {
		templates = append(templates, template.ID)
	}
	for _, want := range []string{"pathfinder", "builder", "reviewer", "orchestrator", "prototyper"} {
		if !slices.Contains(templates, want) {
			t.Errorf("the offered templates %v lack %s", templates, want)
		}
	}
	withAttnRoles := *loaded.Preferences
	withAttnRoles.WorkflowSkillEnabled = true
	withAttnRoles.Roles = loaded.Templates

	blocked := delegationWorkflowSkillIn(toolHome, ".claude")
	if err := os.MkdirAll(filepath.Dir(blocked), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(blocked, []byte("in the way"), 0o644); err != nil {
		t.Fatal(err)
	}
	partial := addAttnDelegationRoles(app, withAttnRoles)
	if partial.Success || !slices.Contains(partial.WorkflowSkillPaths, delegationWorkflowSkillIn(toolHome, ".agents")) || !slices.Contains(partial.WorkflowSkillPaths, blocked) {
		t.Fatalf("adding attn roles past a blocked skill directory = %+v; want a refusal naming every path", partial)
	}
	if after := savedPreferences(app); after.WorkflowSkillEnabled || len(after.Roles) != 0 || after.Revision != 0 {
		t.Fatalf("the refused install saved %+v", after)
	}

	if err := os.Remove(blocked); err != nil {
		t.Fatal(err)
	}
	installed := addAttnDelegationRoles(app, withAttnRoles)
	if !installed.Success || !installed.Preferences.WorkflowSkillEnabled || len(installed.Preferences.Roles) != len(loaded.Templates) {
		t.Fatalf("adding attn roles = %+v", installed)
	}
	for _, path := range installed.WorkflowSkillPaths {
		if _, err := os.Stat(filepath.Join(path, "SKILL.md")); err != nil {
			t.Errorf("the reported skill at %s is not there: %v", path, err)
		}
	}
	if !slices.Contains(installed.WorkflowSkillPaths, blocked) {
		t.Errorf("the install reports %v; want the claude skill directory too", installed.WorkflowSkillPaths)
	}
	for _, role := range installed.Preferences.Roles {
		if role.Builtin == nil || role.Name != "" || role.Instructions != "" {
			t.Errorf("a saved attn role copied its maintained guidance: %+v", role)
		}
	}

	roles, err := offeredRoles(w.Client())
	if err != nil {
		t.Fatal(err)
	}
	for _, role := range roles.Roles {
		if role.Builtin == nil || role.Name == "" || role.Description == "" || role.Instructions == "" {
			t.Errorf("agents are offered attn role %+v without its maintained guidance", role)
		}
	}
}

func TestAnAppSeesEachRoleEditFromTheCLIAndARefusedOrStaleTableChangesNothing(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	run := func(name string, args map[string]any) error {
		var changed protocol.DelegateRolesChangeResult
		return cli.RunCommand("delegate roles "+name, "", args, &changed)
	}
	edited := func(name string, args map[string]any) protocol.DelegationPreferences {
		t.Helper()
		mark, revision := len(app.Log()), savedPreferences(app).Revision+1
		if err := run(name, args); err != nil {
			t.Fatalf("delegate roles %s: %v", name, err)
		}
		testworld.AwaitSince(app, mark, protocol.EventDelegationPreferencesChanged, func(m protocol.DelegationPreferencesChangedMessage) bool { return m.Revision == revision })
		return savedPreferences(app)
	}

	added := edited("add", map[string]any{"target": "build", "name": "Builder", "agent": "codex", "model": "gpt-5"})
	if len(added.Roles) != 1 || added.Roles[0].Choices[0].Selection.Model != "gpt-5" {
		t.Fatalf("after adding a role the app reads %+v; want the role on gpt-5", added)
	}
	set := edited("set", map[string]any{"target": "build", "model": "default"})
	if model := set.Roles[0].Choices[0].Selection.Model; model != "" {
		t.Errorf("a role set to the harness's default model keeps model %q", model)
	}

	misspelled := map[string]any{"revision": set.Revision, "roles": []any{map[string]any{"id": "build", "instruction": "x"}}}
	if err := run("apply", map[string]any{"table": misspelled}); err == nil || !strings.Contains(err.Error(), `unknown field "instruction"`) {
		t.Errorf("a table with a misspelled field answered %v; want a refusal naming it", err)
	}
	if err := run("apply", map[string]any{"table": added}); err == nil || !strings.Contains(err.Error(), "changed after revision 1") {
		t.Errorf("a table exported before the last edit answered %v; want a refusal naming its revision", err)
	}
	if after := savedPreferences(app); after.Revision != set.Revision || len(after.Roles) != 1 {
		t.Errorf("the refused tables left %+v; want revision %d untouched", after, set.Revision)
	}

	back := edited("rollback", map[string]any{})
	if model := back.Roles[0].Choices[0].Selection.Model; model != "gpt-5" {
		t.Errorf("rolling back the last edit reads model %q; want gpt-5 again", model)
	}
}

func TestADelegateLaunchedInARoleGetsOnlyThatRolesGuidance(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	toolHome := os.Getenv("ATTN_TOOL_HOME")
	everyday := []protocol.DelegationChoice{{ID: "default", Name: "Everyday", Selection: protocol.DelegationSelection{Harness: "codex"}}}
	preferences := protocol.DelegationPreferences{
		Enabled: true, WorkflowSkillEnabled: true,
		Roles: []protocol.DelegationRole{
			{ID: "build", Name: "Builder", Enabled: true, Instructions: "Check {{literal}} carefully\n\nStopping point: Stop once the tests pass",
				DefaultChoiceID: "default", Choices: everyday},
			{ID: "inspect", Name: "Inspector", Enabled: true, Instructions: "Inspect every corner",
				DefaultChoiceID: "default", Choices: everyday},
		},
		Fallback: protocol.DelegationFallback{Selection: protocol.DelegationSelection{Harness: "codex"}},
	}
	saved := addAttnDelegationRoles(app, preferences)
	if !saved.Success {
		t.Fatalf("saving the roles: %s", protocol.Deref(saved.Error))
	}
	if offered, err := offeredRoles(cli); err != nil || len(offered.Roles) != 2 || offered.Roles[0].Instructions != "Check {{literal}} carefully\n\nStopping point: Stop once the tests pass" {
		t.Fatalf("agents are offered %+v, %v; want the roles with their instructions verbatim", offered, err)
	}
	skills := delegationWorkflowSkillIn(toolHome, ".agents")
	if err := os.RemoveAll(skills); err != nil {
		t.Fatal(err)
	}

	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	request := brief(cwd, "# Discount field\n\nImplement the discount field")
	request.Role = protocol.Ptr("build")
	result, err := cli.Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	launched := w.Launched(string(result.SessionID))
	prompt := launched.Prompted()
	for _, want := range []string{"Role: Builder", "Check {{literal}} carefully", "Stop once the tests pass", `seed_show({seed: "` + result.SeedID + `"})`} {
		if !strings.Contains(prompt, want) {
			t.Errorf("the delegate's prompt lacks %q: %s", want, prompt)
		}
	}
	for _, leaked := range []string{"Implement the discount field", "--preferences-revision", "Inspector", "Inspect every corner"} {
		if strings.Contains(prompt, leaked) {
			t.Errorf("the delegate's prompt carries %q: %s", leaked, prompt)
		}
	}
	if model, _ := delegateLaunchFlag(launched.Argv, "--model"); model != "gpt-6.1-terra" {
		t.Errorf("a role without a model launched codex with --model %q, want the model Codex lists as its default", model)
	}
	if _, err := os.Stat(filepath.Join(skills, "references", "planning.md")); err != nil {
		t.Errorf("the workflow skill was not refreshed before the delegate started: %v", err)
	}

	off := *saved.Preferences
	off.Enabled = false
	if turnedOff := savePreferences(app, off); !turnedOff.Success || turnedOff.Preferences.Fallback.Selection.Harness != "codex" {
		t.Errorf("turning the roles off = %+v; want the fallback kept", turnedOff)
	}
	if offered, err := offeredRoles(cli); err != nil || len(offered.Roles) != 0 || offered.Fallback != nil || offered.Guidance != "" {
		t.Errorf("with the roles off agents are offered %+v, %v; want nothing", offered, err)
	}
}

func offeredRoles(cli *client.Client) (protocol.DelegationRolesResult, error) {
	var result protocol.DelegateRolesResult
	err := cli.RunCommand("delegate roles", "", map[string]any{}, &result)
	return protocol.DelegationRolesResult{Revision: result.Revision, Roles: result.Roles, Fallback: result.Fallback, Guidance: result.Guidance}, err
}
