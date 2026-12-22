package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const declarativeViewV1 = `# Acme Status

:::data file="status.json" as="status"
:::

:::facts
Env | {status.env}
:::
`

const declarativeViewV2 = `# Acme Status v2

:::data file="status.json" as="status"
:::

:::facts
Env | {status.env}
Release | v2
:::
`

func writeDeclarativePlugin(t *testing.T, dir, manifest string, files map[string]string, execFiles ...string) string {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "attn-plugin.toml"), []byte(manifest), 0o644); err != nil {
		t.Fatal(err)
	}
	execSet := map[string]bool{}
	for _, rel := range execFiles {
		execSet[rel] = true
	}
	for rel, body := range files {
		full := filepath.Join(dir, filepath.FromSlash(rel))
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if execSet[rel] {
			if err := fakeagent.WriteExecutable(full, []byte(body), 0o755); err != nil {
				t.Fatal(err)
			}
		} else {
			if err := os.WriteFile(full, []byte(body), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
	return dir
}

func TestDeclarativePluginActivatesWithoutProcessAndManagesViewsAndOverrides(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")

	checkout := writeDeclarativePlugin(t, w.Path("checkouts", "acme-kit"), `name = "acme-kit"
version = "0.1.0"
attn_api_version = 7
description = "Acme declarative bundle"
skills = ["skills"]

[[views]]
name = "acme-status"
path = "views/status"

[[mcp_servers]]
name = "acme-api"
description = "Acme API"
url = "https://mcp.acme.example/v1"
`, map[string]string{
		"views/status/view.md":     declarativeViewV1,
		"views/status/status.json": `{"env":"staging"}`,
		"skills/acme-ops/SKILL.md": "---\nname: acme-ops\ndescription: Acme ops\n---\nCheck status.\n",
	})

	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "acme-kit")
	listed := pluginsListed(app, "acme-kit loaded without a process", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "acme-kit")
		return ok &&
			p.RuntimeState == "loaded" &&
			protocol.Deref(p.HealthStatus) == "healthy" &&
			!p.Running &&
			!p.Connected &&
			p.Disabled == nil &&
			slices.Equal(p.Surfaces, []string{"mcp", "skills", "views"})
	})
	if len(listed) != 1 {
		t.Fatalf("listed plugins = %+v, want only acme-kit", listed)
	}
	if entries, err := os.ReadDir(filepath.Join(w.Dir, "plugin-runtime")); err == nil && len(entries) > 0 {
		t.Fatalf("declarative-only plugin spawned runtime entries %v, want zero subprocesses", entries)
	}

	var viewList protocol.ViewListResult
	if err := cli.RunCommand("view list", "s1", command.ViewListArgs{}, &viewList); err != nil {
		t.Fatalf("view list: %v", err)
	}
	acmeIdx := slices.IndexFunc(viewList.Views, func(v protocol.ViewListing) bool { return v.Name == "acme-status" })
	if acmeIdx < 0 || viewList.Views[acmeIdx].BuiltIn || protocol.Deref(viewList.Views[acmeIdx].Plugin) != "acme-kit" || viewList.Views[acmeIdx].Version != nil {
		t.Fatalf("view list = %+v, want acme-status from plugin acme-kit with no override version", viewList.Views)
	}

	var readV1 protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &readV1); err != nil {
		t.Fatalf("view read acme-status: %v", err)
	}
	if !strings.Contains(readV1.Text, "# Acme Status") || !strings.Contains(fmt.Sprint(readV1.Values), "staging") {
		t.Fatalf("view read acme-status = text %q values %+v, want v1 view and staging data", readV1.Text, readV1.Values)
	}

	var showRes protocol.ViewShowResult
	if err := cli.RunCommand("view show", "s1", command.ViewShowArgs{View: "acme-status"}, &showRes); err != nil {
		t.Fatalf("view show acme-status: %v", err)
	}
	if !showRes.Added || showRes.View != "acme-status" {
		t.Fatalf("view show = %+v, want added tile", showRes)
	}

	if err := cli.RunCommand("view delete", "s1", command.ViewDeleteArgs{View: "acme-status"}, nil); err == nil || !strings.Contains(err.Error(), "provided by plugin acme-kit") {
		t.Fatalf("view delete on unedited plugin view = %v, want refusal naming plugin", err)
	}

	if err := os.WriteFile(filepath.Join(checkout, "views", "status", "view.md"), []byte(declarativeViewV2), 0o644); err != nil {
		t.Fatal(err)
	}
	pluginsAct(t, app, protocol.ReloadPluginMessage{Cmd: protocol.CmdReloadPlugin, Name: "acme-kit"}, "reload", "acme-kit")
	var readV2 protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &readV2); err != nil {
		t.Fatalf("view read after reload: %v", err)
	}
	if !strings.Contains(readV2.Text, "Release | v2") {
		t.Fatalf("view read after reload = %q, want updated v2 view", readV2.Text)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "acme-kit", Enabled: false}, "disable", "acme-kit")
	pluginsListed(app, "acme-kit disabled", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "acme-kit")
		return ok && protocol.Deref(p.Disabled) && p.RuntimeState == "stopped" && protocol.Deref(p.HealthStatus) == "disabled" && !p.Running
	})
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &protocol.ViewReadResult{}); err == nil {
		t.Fatalf("view read succeeded while plugin was disabled, want not found")
	}
	if _, err := os.Stat(filepath.Dir(readV2.Path)); !os.IsNotExist(err) {
		t.Errorf("unmodified plugin view folder %s remained after disable (%v)", filepath.Dir(readV2.Path), err)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "acme-kit", Enabled: true}, "enable", "acme-kit")
	pluginsListed(app, "acme-kit re-enabled", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "acme-kit")
		return ok && p.Disabled == nil && p.RuntimeState == "loaded" && protocol.Deref(p.HealthStatus) == "healthy"
	})

	var exported protocol.ViewExportResult
	if err := cli.RunCommand("view export", "s1", command.ViewExportArgs{View: "acme-status"}, &exported); err != nil {
		t.Fatalf("view export acme-status: %v", err)
	}
	exportedView, _ := exported.Files["view.md"].(string)
	stamp, _, _ := strings.Cut(exportedView, "\n")
	editDir := w.Path("edited-acme-status")
	writeViewFolder(t, editDir, map[string]string{
		"view.md":     stamp + "\n# Custom Acme Override\n\n:::facts\nOwner | User\n:::\n",
		"status.json": `{"env":"custom"}`,
	})
	var editRes protocol.ViewEditResult
	if err := cli.RunCommand("view edit", "s1", command.ViewEditArgs{View: "acme-status", From: editDir, Note: "user override"}, &editRes); err != nil {
		t.Fatalf("view edit acme-status: %v", err)
	}
	if editRes.Version != 2 {
		t.Fatalf("view edit version = %d, want 2", editRes.Version)
	}

	var readOverride protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &readOverride); err != nil {
		t.Fatalf("view read edited acme-status: %v", err)
	}
	if !strings.Contains(readOverride.Text, "Custom Acme Override") {
		t.Fatalf("view read = %q, want kept user override to win over plugin view", readOverride.Text)
	}

	pluginsRefused(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "../checkouts/acme-kit", Enabled: true}, "enable", "invalid plugin name")
	pluginsRefused(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "..", Enabled: false}, "disable", "invalid plugin name")

	var restored protocol.ViewRestoreResult
	if err := cli.RunCommand("view restore", "s1", command.ViewRestoreArgs{View: "acme-status", Original: true}, &restored); err != nil {
		t.Fatalf("view restore --original acme-status: %v", err)
	}
	if !protocol.Deref(restored.Original) || protocol.Deref(restored.Plugin) != "acme-kit" {
		t.Fatalf("view restore --original = %+v, want original=true plugin=acme-kit", restored)
	}
	var readRestored protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &readRestored); err != nil {
		t.Fatalf("view read after restore --original: %v", err)
	}
	if !strings.Contains(readRestored.Text, "Release | v2") {
		t.Fatalf("view read after restore --original = %q, want plugin v2 restored", readRestored.Text)
	}

	editDir2 := w.Path("edited-acme-status-2")
	writeViewFolder(t, editDir2, map[string]string{
		"view.md":     stamp + "\n# Custom Acme Override\n\n:::facts\nOwner | User\n:::\n",
		"status.json": `{"env":"custom"}`,
	})
	if err := cli.RunCommand("view edit", "s1", command.ViewEditArgs{View: "acme-status", From: editDir2, Note: "user override again"}, &editRes); err != nil {
		t.Fatalf("view edit acme-status again: %v", err)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "acme-kit", Enabled: false}, "disable", "acme-kit")
	var readAfterDisable protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &readAfterDisable); err != nil {
		t.Fatalf("kept override failed after plugin disable: %v", err)
	}
	if !strings.Contains(readAfterDisable.Text, "Custom Acme Override") {
		t.Fatalf("view read after disable = %q, want kept override preserved", readAfterDisable.Text)
	}

	pluginsAct(t, app, protocol.UninstallPluginMessage{Cmd: protocol.CmdUninstallPlugin, Name: "acme-kit"}, "uninstall", "acme-kit")
	var readAfterUninstall protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &readAfterUninstall); err != nil {
		t.Fatalf("kept override failed after plugin uninstall: %v", err)
	}
	if !strings.Contains(readAfterUninstall.Text, "Custom Acme Override") {
		t.Fatalf("view read after uninstall = %q, want kept override preserved", readAfterUninstall.Text)
	}
}

func TestRestoreOriginalKeepsAKeptViewThatSharesAPluginViewName(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")

	own := w.Path("own-status")
	writeViewFolder(t, own, map[string]string{"view.md": "# My Status\n\n:::facts\nOwner | Me\n:::\n"})
	if err := cli.RunCommand("view keep", "s1", command.ViewKeepArgs{Name: "acme-status", Path: own}, &protocol.ViewKeepResult{}); err != nil {
		t.Fatalf("view keep acme-status: %v", err)
	}
	checkout := writeDeclarativePlugin(t, w.Path("checkouts", "acme-kit"), `name = "acme-kit"
version = "0.1.0"
attn_api_version = 7

[[views]]
name = "acme-status"
path = "views/status"
`, map[string]string{
		"views/status/view.md":     declarativeViewV1,
		"views/status/status.json": `{"env":"staging"}`,
	})
	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "acme-kit")
	pluginsListed(app, "acme-kit loaded", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "acme-kit")
		return ok && p.RuntimeState == "loaded"
	})

	err := cli.RunCommand("view restore", "s1", command.ViewRestoreArgs{View: "acme-status", Original: true}, &protocol.ViewRestoreResult{})
	if err == nil || !strings.Contains(err.Error(), "has no original") {
		t.Fatalf("view restore --original on the profile's own view = %v, want a refusal", err)
	}
	var read protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "acme-status"}, &read); err != nil {
		t.Fatalf("view read after the refusal: %v", err)
	}
	if !strings.Contains(read.Text, "# My Status") || protocol.Deref(read.Version) != 1 {
		t.Fatalf("view read after the refusal = version %d text %q, want the kept view untouched", protocol.Deref(read.Version), read.Text)
	}
}

func TestDeclarativePluginSkillsSyncWithProvenanceAndPreserveUserSkills(t *testing.T) {
	t.Setenv("ATTN_INSTANCE", "")
	prepared := prepareWorld(t, fakeagent.Claude, fakeagent.Codex)
	toolHome := os.Getenv("ATTN_TOOL_HOME")

	userSkillDir := filepath.Join(toolHome, ".claude", "skills", "user-custom")
	plantFiles(t, userSkillDir, map[string]string{
		"SKILL.md": "---\nname: user-custom\ndescription: User skill\n---\nKeep me.\n",
	})
	collidingUserSkillDir := filepath.Join(toolHome, ".claude", "skills", "keep-mine")
	plantFiles(t, collidingUserSkillDir, map[string]string{
		"SKILL.md": "---\nname: keep-mine\ndescription: Pre-existing user skill\n---\nUser copy wins.\n",
	})

	inPreparedBubble(t, prepared, func(t *testing.T, w *world) {
		w.advance(0)
		app := w.App()
		testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
			c, okC := testworld.FindHarness(m.Harnesses, "claude")
			x, okX := testworld.FindHarness(m.Harnesses, "codex")
			return okC && okX && c.Terminal.Available() && c.Terminal.Installation == protocol.HarnessInstallationInstalled && x.Terminal.Available() && x.Terminal.Installation == protocol.HarnessInstallationInstalled
		})

		prefs := *loadDelegationPreferences(app).Preferences
		prefs.WorkflowSkillEnabled = true
		prefs.Enabled = true
		if added := addAttnDelegationRoles(app, prefs); !added.Success {
			t.Fatalf("add attn roles: %s", protocol.Deref(added.Error))
		}
		workflowFile := filepath.Join(toolHome, ".claude", "skills", "attn-workflow", "SKILL.md")
		workflowBefore, err := os.ReadFile(workflowFile)
		if err != nil {
			t.Fatalf("read attn-workflow before plugin install: %v", err)
		}

		src := writeDeclarativePlugin(t, w.Path("checkouts", "skill-kit"), `name = "skill-kit"
version = "0.1.0"
attn_api_version = 7
skills = ["skills"]
`, map[string]string{
			"skills/acme-deploy/SKILL.md":            "---\nname: acme-deploy\ndescription: Deploy\n---\nDeploy v1.\n",
			"skills/acme-deploy/references/guide.md": "Guide v1.\n",
			"skills/acme-deploy/scripts/deploy.sh":   "#!/bin/sh\necho deployed\n",
			"skills/acme-deploy/.DS_Store":           "hidden metadata\n",
			"skills/keep-mine/SKILL.md":              "---\nname: keep-mine\ndescription: Plugin copy\n---\nShould not overwrite user copy.\n",
		}, "skills/acme-deploy/scripts/deploy.sh")

		pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: src}, "install", "skill-kit")

		claudeSkill := filepath.Join(toolHome, ".claude", "skills", "acme-deploy")
		codexSkill := filepath.Join(toolHome, ".agents", "skills", "acme-deploy")
		for _, dir := range []string{claudeSkill, codexSkill} {
			got, err := os.ReadFile(filepath.Join(dir, "SKILL.md"))
			if err != nil || !strings.Contains(string(got), "Deploy v1.") {
				t.Fatalf("installed skill at %s = %q (%v), want Deploy v1", dir, got, err)
			}
			ref, err := os.ReadFile(filepath.Join(dir, "references", "guide.md"))
			if err != nil || string(ref) != "Guide v1.\n" {
				t.Fatalf("installed reference at %s = %q (%v), want Guide v1", dir, ref, err)
			}
			if _, err := os.Stat(filepath.Join(dir, ".DS_Store")); !os.IsNotExist(err) {
				t.Errorf("hidden dotfile .DS_Store was copied into %s (%v)", dir, err)
			}
		}

		checkSkillUnchanged(t, userSkillDir, map[string]string{
			"SKILL.md": "---\nname: user-custom\ndescription: User skill\n---\nKeep me.\n",
		})
		checkSkillUnchanged(t, collidingUserSkillDir, map[string]string{
			"SKILL.md": "---\nname: keep-mine\ndescription: Pre-existing user skill\n---\nUser copy wins.\n",
		})

		checkSkillScriptRuns := func(dir string) {
			t.Helper()
			script := filepath.Join(dir, "scripts", "deploy.sh")
			if out, err := exec.Command(script).Output(); err != nil || string(out) != "deployed\n" {
				t.Errorf("installed skill script %s ran as %q (%v), want deployed", script, out, err)
			}
		}
		checkSkillScriptRuns(claudeSkill)
		checkSkillScriptRuns(codexSkill)
		if err := os.Chmod(filepath.Join(claudeSkill, "scripts", "deploy.sh"), 0o644); err != nil {
			t.Fatal(err)
		}
		other := writeDeclarativePlugin(t, w.Path("checkouts", "other-kit"), `name = "other-kit"
version = "0.1.0"
attn_api_version = 7
skills = ["skills"]
`, map[string]string{"skills/other-skill/SKILL.md": "---\nname: other-skill\ndescription: Other\n---\nOther.\n"})
		pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: other}, "install", "other-kit")
		checkSkillScriptRuns(claudeSkill)

		userNote := filepath.Join(claudeSkill, "local-notes.md")
		if err := os.WriteFile(userNote, []byte("my local note\n"), 0o644); err != nil {
			t.Fatal(err)
		}
		editedCodexGuide := filepath.Join(codexSkill, "references", "guide.md")
		if err := os.WriteFile(editedCodexGuide, []byte("User edited guide.\n"), 0o644); err != nil {
			t.Fatal(err)
		}

		pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "skill-kit", Enabled: false}, "disable", "skill-kit")

		if _, err := os.Stat(filepath.Join(claudeSkill, "SKILL.md")); !os.IsNotExist(err) {
			t.Errorf("disabled plugin's unmodified SKILL.md stayed at %s (%v)", claudeSkill, err)
		}
		if _, err := os.Stat(filepath.Join(claudeSkill, "references", "guide.md")); !os.IsNotExist(err) {
			t.Errorf("disabled plugin's unmodified guide.md stayed at %s (%v)", claudeSkill, err)
		}
		if got, err := os.ReadFile(userNote); err != nil || string(got) != "my local note\n" {
			t.Errorf("user-added file %s was removed or changed: %q (%v)", userNote, got, err)
		}
		if _, err := os.Stat(filepath.Join(codexSkill, "SKILL.md")); !os.IsNotExist(err) {
			t.Errorf("disabled plugin's unmodified Codex SKILL.md stayed (%v)", err)
		}
		if got, err := os.ReadFile(editedCodexGuide); err != nil || string(got) != "User edited guide.\n" {
			t.Errorf("user-edited file %s was removed or changed: %q (%v)", editedCodexGuide, got, err)
		}
		checkSkillUnchanged(t, userSkillDir, map[string]string{
			"SKILL.md": "---\nname: user-custom\ndescription: User skill\n---\nKeep me.\n",
		})
		checkSkillUnchanged(t, collidingUserSkillDir, map[string]string{
			"SKILL.md": "---\nname: keep-mine\ndescription: Pre-existing user skill\n---\nUser copy wins.\n",
		})
		if workflowAfter, err := os.ReadFile(workflowFile); err != nil || string(workflowAfter) != string(workflowBefore) {
			t.Errorf("attn-workflow skill changed after disabling plugin: %v", err)
		}

		pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "skill-kit", Enabled: true}, "enable", "skill-kit")
		if _, err := os.Stat(filepath.Join(claudeSkill, "SKILL.md")); err != nil {
			t.Fatalf("re-enabled plugin did not restore SKILL.md: %v", err)
		}
		if got, err := os.ReadFile(editedCodexGuide); err != nil || string(got) != "User edited guide.\n" {
			t.Errorf("re-enabling plugin overwrote user-edited file %s: %q (%v)", editedCodexGuide, got, err)
		}

		pluginsAct(t, app, protocol.UninstallPluginMessage{Cmd: protocol.CmdUninstallPlugin, Name: "skill-kit"}, "uninstall", "skill-kit")
		if _, err := os.Stat(filepath.Join(claudeSkill, "SKILL.md")); !os.IsNotExist(err) {
			t.Errorf("uninstalled plugin's SKILL.md stayed (%v)", err)
		}
		if _, err := os.Stat(filepath.Join(toolHome, ".agents", "skills", "keep-mine")); !os.IsNotExist(err) {
			t.Errorf("uninstalled plugin's Codex keep-mine skill stayed (%v)", err)
		}
		checkSkillUnchanged(t, collidingUserSkillDir, map[string]string{
			"SKILL.md": "---\nname: keep-mine\ndescription: Pre-existing user skill\n---\nUser copy wins.\n",
		})
	})
}

const declarativeMCPManifest = `name = "mcp-kit"
version = "0.1.0"
attn_api_version = 7

[[mcp_servers]]
name = "acme-api"
description = "Acme incidents API"
url = "https://mcp.acme.example/v1"

[mcp_servers.headers]
Authorization = "Bearer ${ACME_API_TOKEN}"
X-Api-Key = "${ACME_CUSTOM_SECRET}"
X-Composite = "prefix-${ACME_CUSTOM_SECRET}"
X-Static = "static-val"

[[mcp_servers]]
name = "acme-local"
description = "Acme local stdio server"
command = "bin/acme-mcp"
args = ["--stdio"]

[mcp_servers.env]
ACME_STDIO_TOKEN = "${ACME_STDIO_TOKEN}"
STATIC_VAR = "hello"
`

func installMCPKit(t *testing.T, w *world, app *testworld.Peer) {
	t.Helper()
	src := writeDeclarativePlugin(t, w.Path("checkouts", "mcp-kit"), declarativeMCPManifest, map[string]string{
		"bin/acme-mcp": "#!/bin/sh\nexit 0\n",
	}, "bin/acme-mcp")
	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: src}, "install", "mcp-kit")
}

func TestDeclarativePluginMCPServersReachClaudeWithoutLeakingSecretsOrAffectingHeadless(t *testing.T) {
	const (
		apiSecret    = "super-secret-acme-token-99"
		customSecret = "custom-secret-val-88"
		stdioSecret  = "stdio-secret-val-77"
	)
	t.Setenv("ACME_API_TOKEN", apiSecret)
	t.Setenv("ACME_CUSTOM_SECRET", customSecret)
	t.Setenv("ACME_STDIO_TOKEN", stdioSecret)

	w := newTitlingWorld(t, fakeagent.Claude)
	app := w.App()
	installMCPKit(t, w, app)

	parseClaudeMCP := func(t *testing.T, argv []string) map[string]map[string]any {
		t.Helper()
		raw, ok := flagValue(argv, "--mcp-config")
		if !ok {
			t.Fatalf("claude launched without --mcp-config: %q", argv)
		}
		for _, secret := range []string{apiSecret, customSecret, stdioSecret} {
			for _, arg := range argv {
				if strings.Contains(arg, secret) {
					t.Fatalf("secret %q leaked into claude argv: %q", secret, arg)
				}
			}
		}
		var cfg struct {
			MCPServers map[string]map[string]any `json:"mcpServers"`
		}
		if err := json.Unmarshal([]byte(raw), &cfg); err != nil {
			t.Fatalf("parse --mcp-config %s: %v", raw, err)
		}
		return cfg.MCPServers
	}

	launched := w.Launched(w.Spawn(app, fakeagent.Claude, w.Path("shop")))
	servers := parseClaudeMCP(t, launched.Argv)
	if servers["attn"] == nil {
		t.Fatalf("claude --mcp-config = %+v, want attn beside the plugin servers", servers)
	}
	httpSrv := servers["acme-api"]
	if httpSrv == nil || httpSrv["type"] != "http" || httpSrv["url"] != "https://mcp.acme.example/v1" {
		t.Fatalf("acme-api in claude --mcp-config = %+v, want http server", httpSrv)
	}
	headers, _ := httpSrv["headers"].(map[string]any)
	if headers["Authorization"] != "Bearer ${ACME_API_TOKEN}" || headers["X-Api-Key"] != "${ACME_CUSTOM_SECRET}" {
		t.Errorf("acme-api headers = %+v, want unexpanded env refs", headers)
	}
	stdioSrv := servers["acme-local"]
	wantCmd := filepath.Join(w.Dir, "plugins", "mcp-kit", "bin", "acme-mcp")
	if stdioSrv == nil || stdioSrv["type"] != "stdio" || stdioSrv["command"] != wantCmd {
		t.Fatalf("acme-local in claude --mcp-config = %+v, want stdio command %q", stdioSrv, wantCmd)
	}

	headlessTask := titleTaskFor(t, w, fakeagent.Claude)
	if cfg, ok := flagValue(headlessTask.Argv, "--mcp-config"); ok {
		t.Errorf("headless claude task received --mcp-config %s, want none", cfg)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "mcp-kit", Enabled: false}, "disable", "mcp-kit")
	afterDisable := w.Launched(w.Spawn(app, fakeagent.Claude, w.Path("shop")))
	serversDisabled := parseClaudeMCP(t, afterDisable.Argv)
	if serversDisabled["attn"] == nil || serversDisabled["acme-api"] != nil || serversDisabled["acme-local"] != nil {
		t.Fatalf("after disabling mcp-kit, claude --mcp-config = %+v, want only attn", serversDisabled)
	}
}

func TestDeclarativePluginMCPServersReachCodexInItsConversationConfigUntilThePluginIsDisabled(t *testing.T) {
	inProcess(t, needsTrace)
	const (
		apiSecret    = "codex-api-secret-99"
		customSecret = "codex-custom-secret-88"
		stdioSecret  = "codex-stdio-secret-77"
	)
	t.Setenv("ACME_API_TOKEN", apiSecret)
	t.Setenv("ACME_CUSTOM_SECRET", customSecret)
	t.Setenv("ACME_STDIO_TOKEN", stdioSecret)

	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	installMCPKit(t, w, app)

	_, codex, _ := sharedCodexWaiting(t, w, app)
	cfg := w.CodexServer().MemoryConfig(codex.ConversationID)
	if cfg["mcp_servers.attn.url"] == nil {
		t.Errorf("shared codex config = %+v, want attn beside the plugin servers", cfg)
	}
	if cfg["mcp_servers.acme-api.url"] != "https://mcp.acme.example/v1" ||
		cfg["mcp_servers.acme-api.bearer_token_env_var"] != "ACME_API_TOKEN" ||
		cfg["mcp_servers.acme-api.env_http_headers.X-Api-Key"] != "ACME_CUSTOM_SECRET" ||
		cfg["mcp_servers.acme-api.http_headers.X-Static"] != "static-val" ||
		cfg["mcp_servers.acme-api.http_headers.X-Composite"] != "prefix-"+customSecret {
		t.Fatalf("shared codex HTTP plugin MCP config = %+v", cfg)
	}
	wantCmd := filepath.Join(w.Dir, "plugins", "mcp-kit", "bin", "acme-mcp")
	if cfg["mcp_servers.acme-local.command"] != wantCmd || cfg["mcp_servers.acme-local.env.STATIC_VAR"] != "hello" {
		t.Fatalf("shared codex stdio plugin MCP config = %+v", cfg)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "mcp-kit", Enabled: false}, "disable", "mcp-kit")
	_, codexDisabled, _ := sharedCodexWaiting(t, w, app)
	cfgDisabled := w.CodexServer().MemoryConfig(codexDisabled.ConversationID)
	if cfgDisabled["mcp_servers.acme-api.url"] != nil || cfgDisabled["mcp_servers.acme-local.command"] != nil {
		t.Fatalf("after disabling mcp-kit, shared codex config still held plugin servers: %+v", cfgDisabled)
	}
}

func TestSharedCodexKeepsTheUsersMCPServerOverAPluginServerOfTheSameName(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	installMCPKit(t, w, app)
	shop := w.Path("shop")
	plantFiles(t, filepath.Join(w.Dir, "toolhome", ".codex"), map[string]string{
		"config.toml": fmt.Sprintf(`[mcp_servers.acme-api]
url = "https://mine.example/mcp"
bearer_token_env_var = "MY_TOKEN"

[projects.%q]
trust_level = "trusted"
`, shop),
	})
	plantFiles(t, shop, map[string]string{".codex/config.toml": "[mcp_servers.acme-local]\nurl = \"https://mine.example/local\"\n"})

	pluginSettings := func(config map[string]any, server string) []string {
		var keys []string
		for key := range config {
			if strings.HasPrefix(key, "mcp_servers."+server+".") {
				keys = append(keys, key)
			}
		}
		slices.Sort(keys)
		return keys
	}
	_, inShop, _ := sharedCodexWaiting(t, w, app)
	config := w.CodexServer().MemoryConfig(inShop.ConversationID)
	for _, server := range []string{"acme-api", "acme-local"} {
		if got := pluginSettings(config, server); len(got) > 0 {
			t.Errorf("shared codex was given %q over the user's server of that name", got)
		}
	}
}

func TestMixedRPCAndDeclarativePluginRunsProcessAndExposesDeclarativeSurfaces(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")

	checkout := writeDeclarativePlugin(t, w.Path("checkouts", "hybrid-kit"), `name = "hybrid-kit"
version = "0.1.0"
attn_api_version = 7

[plugin]
kind = "executable"
path = "run"

[[views]]
name = "hybrid-view"
path = "view.md"

[[mcp_servers]]
name = "hybrid-api"
url = "https://mcp.hybrid.example/v1"
`, map[string]string{
		"run":          pluginsIdle,
		"package.json": `{"name":"hybrid-kit","private":true}`,
		"view.md":      "# Hybrid\n\n:::facts\nMode | mixed\n:::\n",
	}, "run")

	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "hybrid-kit")
	pluginsListed(app, "hybrid-kit running with declarative surfaces", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "hybrid-kit")
		return ok && p.Running && slices.Equal(p.Surfaces, []string{"mcp", "views"})
	})
	var readRes protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "hybrid-view"}, &readRes); err != nil {
		t.Fatalf("view read hybrid-view: %v", err)
	}
	if !strings.Contains(readRes.Text, "Mode | mixed") {
		t.Fatalf("view read hybrid-view = %q, want Mode | mixed", readRes.Text)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "hybrid-kit", Enabled: false}, "disable", "hybrid-kit")
	pluginsListed(app, "hybrid-kit stopped when disabled", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "hybrid-kit")
		return ok && !p.Running && protocol.Deref(p.Disabled)
	})
}

func TestDeclarativePluginMCPServersReachOpenCodesServerAsReferencesToItsEnvironment(t *testing.T) {
	const (
		apiSecret    = "opencode-api-secret-99"
		customSecret = "opencode-custom-secret-88"
		stdioSecret  = "opencode-stdio-secret-77"
	)
	t.Setenv("ACME_API_TOKEN", apiSecret)
	t.Setenv("ACME_CUSTOM_SECRET", customSecret)
	t.Setenv("ACME_STDIO_TOKEN", stdioSecret)

	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	installMCPKit(t, w, app)
	app.AwaitTerminalScreen(app.Terminal(spawnOpenCode(w, app, w.Path("shop"))), "opencode follows the server")

	content := onlyOpenCodeDB(t, w).Config
	for _, secret := range []string{apiSecret, customSecret, stdioSecret} {
		if strings.Contains(content, secret) {
			t.Errorf("the OpenCode server's config holds the secret %q: %s", secret, content)
		}
	}
	var config struct {
		MCP struct {
			Servers map[string]struct {
				Type        string
				URL         string
				Headers     map[string]string
				Command     []string
				Environment map[string]string
			}
		}
	}
	if err := json.Unmarshal([]byte(content), &config); err != nil {
		t.Fatal(err)
	}
	api, local := config.MCP.Servers["acme-api"], config.MCP.Servers["acme-local"]
	if _, ok := config.MCP.Servers["attn"]; !ok {
		t.Errorf("the OpenCode server's MCP servers = %+v, want attn beside the plugin servers", config.MCP.Servers)
	}
	if api.Type != "remote" || api.URL != "https://mcp.acme.example/v1" || api.Headers["Authorization"] != "Bearer {env:ACME_API_TOKEN}" ||
		api.Headers["X-Composite"] != "prefix-{env:ACME_CUSTOM_SECRET}" || api.Headers["X-Static"] != "static-val" {
		t.Errorf("acme-api in OpenCode's config = %+v", api)
	}
	wantCmd := filepath.Join(w.Dir, "plugins", "mcp-kit", "bin", "acme-mcp")
	if local.Type != "local" || !slices.Equal(local.Command, []string{wantCmd, "--stdio"}) || local.Environment["ACME_STDIO_TOKEN"] != "{env:ACME_STDIO_TOKEN}" || local.Environment["STATIC_VAR"] != "hello" {
		t.Errorf("acme-local in OpenCode's config = %+v", local)
	}
}

func TestAnOpenCodeServerStartedBeforeAPluginsMCPServersIsReplacedOnceNoSessionUsesIt(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	first := spawnOpenCode(w, app, w.Path("shop"))
	app.AwaitTerminalScreen(app.Terminal(first), "opencode follows the server")
	installMCPKit(t, w, app)

	second := spawnOpenCode(w, app, w.Path("shop"))
	app.AwaitTerminalScreen(app.Terminal(second), "opencode follows the server")
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != 1 || strings.Contains(db.Config, "acme-api") {
		t.Fatalf("while another session used it, the server booted %d times with %s; want it kept as it was", len(db.Boots), db.Config)
	}

	closeSessions(t, app, first, second)
	third := spawnOpenCode(w, app, w.Path("shop"))
	app.AwaitTerminalScreen(app.Terminal(third), "opencode follows the server")
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != 2 || !strings.Contains(db.Config, "acme-api") {
		t.Errorf("once no session used it, the server booted %d times with %s; want it started again with the plugin's MCP servers", len(db.Boots), db.Config)
	}
}

func TestDeclarativePluginManagesModulesOverridesAndGating(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")

	manifestV1 := `name = "acme-status"
title = "Acme Status v1"

[data.status]
allow = ["person", "agent"]

[data.temp]
allow = ["person", "agent"]

[screen.status]
surface = "status"
place = "tile"
`
	manifestV2 := `name = "acme-status"
title = "Acme Status v2"

[data.status]
allow = ["person", "agent"]

[data.notes]
allow = ["person", "agent"]

[screen.status]
surface = "status"
place = "tile"
`
	checkout := writeDeclarativePlugin(t, w.Path("checkouts", "acme-mod-kit"), `name = "acme-mod-kit"
version = "0.1.0"
attn_api_version = 7
description = "Acme module plugin"

[[modules]]
name = "acme-status"
path = "modules/acme-status"
`, map[string]string{
		"modules/acme-status/module.toml": manifestV1,
	})

	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "acme-mod-kit")
	pluginsListed(app, "acme-mod-kit loaded with modules surface", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "acme-mod-kit")
		return ok && p.RuntimeState == "loaded" && !p.Running && slices.Equal(p.Surfaces, []string{"modules"})
	})

	if _, ok := listedModule(t, cli, "acme-status"); ok {
		t.Fatal("acme-status is listed while surfaces_enabled is off")
	}

	mark := len(app.Log())
	setSetting(t, app, "surfaces_enabled", "true")
	src := awaitLoadedModule(app, mark, "acme-status", 0)
	if protocol.Deref(src.BuiltIn) || src.Title != "Acme Status v1" {
		t.Fatalf("plugin module source = %+v, want built_in=false Acme Status v1", src)
	}
	listed, ok := listedModule(t, cli, "acme-status")
	if !ok || listed.BuiltIn || protocol.Deref(listed.Plugin) != "acme-mod-kit" {
		t.Fatalf("listed module = %+v (ok=%v), want plugin acme-mod-kit", listed, ok)
	}

	runModule[protocol.ModuleDataResult](t, cli, "module data put", command.ModuleDataPutArgs{
		Module: "acme-status", Path: json.RawMessage(`["temp","note"]`), Value: `"ephemeral"`,
	})
	gotTemp := runModule[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{
		Module: "acme-status", Path: json.RawMessage(`["temp","note"]`),
	})
	if gotTemp.Value != "ephemeral" {
		t.Fatalf("temp/note before disable = %+v, want ephemeral", gotTemp)
	}

	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "acme-status"}).Module.Folder)
	overrideManifest := strings.ReplaceAll(manifestV1, "Acme Status v1", "Acme Override")
	if err := os.WriteFile(filepath.Join(folder, "module.toml"), []byte(overrideManifest), 0o644); err != nil {
		t.Fatal(err)
	}
	mark = len(app.Log())
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "acme-status"})
	overrideSrc := awaitModuleSource(app, mark, "acme-status", 1)
	if overrideSrc.Title != "Acme Override" {
		t.Fatalf("applied override = %+v, want Acme Override", overrideSrc)
	}

	mark = len(app.Log())
	runModule[protocol.ModuleUndoResult](t, cli, "module restore", command.ModuleRestoreArgs{Module: "acme-status"})
	restoredSrc := awaitModuleSource(app, mark, "acme-status", 0)
	if restoredSrc.Title != "Acme Status v1" {
		t.Fatalf("restored source = %+v, want Acme Status v1", restoredSrc)
	}

	if err := os.WriteFile(filepath.Join(checkout, "modules", "acme-status", "module.toml"), []byte(manifestV2), 0o644); err != nil {
		t.Fatal(err)
	}
	mark = len(app.Log())
	pluginsAct(t, app, protocol.ReloadPluginMessage{Cmd: protocol.CmdReloadPlugin, Name: "acme-mod-kit"}, "reload", "acme-mod-kit")
	reloadedSrc := awaitModuleSource(app, mark, "acme-status", 0)
	if reloadedSrc.Title != "Acme Status v2" {
		t.Fatalf("reloaded source = %+v, want Acme Status v2", reloadedSrc)
	}
	var afterDrop protocol.ModuleDataResult
	if err := cli.RunCommand("module data get", "s1", command.ModuleDataGetArgs{
		Module: "acme-status", Path: json.RawMessage(`["temp","note"]`),
	}, &afterDrop); err == nil && afterDrop.Value != nil {
		t.Fatalf("temp/note survived reload after [data.temp] was dropped: %+v", afterDrop)
	}

	runModule[protocol.ModuleDataResult](t, cli, "module data put", command.ModuleDataPutArgs{
		Module: "acme-status", Path: json.RawMessage(`["notes","banner"]`), Value: `"live"`,
	})
	mark = len(app.Log())
	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "acme-mod-kit", Enabled: false}, "disable", "acme-mod-kit")
	testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool {
		return m.Module == "acme-status"
	})
	if listed, _ := listedModule(t, cli, "acme-status"); listed.Running != 0 || listed.Title != nil || listed.Plugin != nil {
		t.Fatalf("after its plugin is disabled acme-status is listed as %+v, want nothing of it running", listed)
	}

	mark = len(app.Log())
	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "acme-mod-kit", Enabled: true}, "enable", "acme-mod-kit")
	awaitModuleSource(app, mark, "acme-status", 0)
	afterDisable := runModule[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{
		Module: "acme-status", Path: json.RawMessage(`["notes","banner"]`),
	})
	if afterDisable.Value != nil {
		t.Fatalf("non-kept notes/banner survived plugin disable/re-enable: %+v", afterDisable)
	}

	mark = len(app.Log())
	setSetting(t, app, "surfaces_enabled", "false")
	testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool {
		return m.Module == "acme-status"
	})
}

func TestDeclarativePluginMCPServersReachChatHarnessesAndReconcileOnDisable(t *testing.T) {
	const (
		apiSecret    = "chat-api-secret-99"
		customSecret = "chat-custom-secret-88"
		stdioSecret  = "chat-stdio-secret-77"
	)
	t.Setenv("ACME_API_TOKEN", apiSecret)
	t.Setenv("ACME_CUSTOM_SECRET", customSecret)
	t.Setenv("ACME_STDIO_TOKEN", stdioSecret)

	t.Run("claude", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		installMCPKit(t, w, app)
		session := claudeChatFake().idle(t, w, app)

		mark := sendToChat(t, app, session, "words-1", "hello")
		first := w.HeadlessTask()
		for _, secret := range []string{apiSecret, customSecret, stdioSecret} {
			if strings.Contains(string(first.MCPServers), secret) {
				t.Fatalf("secret %q leaked into claude chat initialize mcpServers: %s", secret, first.MCPServers)
			}
		}
		var servers map[string]map[string]any
		if err := json.Unmarshal(first.MCPServers, &servers); err != nil {
			t.Fatalf("parse claude chat mcpServers %s: %v", first.MCPServers, err)
		}
		if servers["attn"] == nil || servers["acme-api"] == nil || servers["acme-local"] == nil {
			t.Fatalf("claude chat mcpServers = %+v, want attn, acme-api, and acme-local", servers)
		}
		first.Answer("hi")
		turnEnded(app, session, mark)

		pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "mcp-kit", Enabled: false}, "disable", "mcp-kit")
		first.AwaitExited()

		mark = sendToChat(t, app, session, "words-2", "again")
		second := w.HeadlessTask()
		var after map[string]map[string]any
		if err := json.Unmarshal(second.MCPServers, &after); err != nil {
			t.Fatalf("parse claude chat mcpServers after disable %s: %v", second.MCPServers, err)
		}
		if after["attn"] == nil || after["acme-api"] != nil || after["acme-local"] != nil {
			t.Fatalf("after disabling mcp-kit, claude chat mcpServers = %+v, want only attn", after)
		}
		second.Answer("ok")
		turnEnded(app, session, mark)
	})

	t.Run("codex-acp", func(t *testing.T) {
		w := newWorld(t, fakeagent.Codex)
		app := w.App()
		installMCPKit(t, w, app)
		session := acpChat(t, w, app, fakeagent.Codex, "hello")
		newSess := w.AwaitACPRead("session/new")
		w.AwaitACPRead(acpPrompt)
		idleRows(t, app, session, 0)

		byName := map[string]fakeagent.ACPServer{}
		for _, srv := range newSess.Servers {
			byName[srv.Name] = srv
		}
		if byName["attn"].URL == "" || byName["acme-api"].URL != "https://mcp.acme.example/v1" || !strings.HasSuffix(byName["acme-local"].Command, "bin/acme-mcp") {
			t.Fatalf("codex chat session/new mcpServers = %+v, want attn, acme-api, and acme-local", newSess.Servers)
		}

		pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "mcp-kit", Enabled: false}, "disable", "mcp-kit")
		mark := sendToChat(t, app, session, "words-2", "again")
		resumed := w.AwaitACPRead("session/resume")
		w.AwaitACPRead(acpPrompt)
		turnEnded(app, session, mark)

		afterByName := map[string]fakeagent.ACPServer{}
		for _, srv := range resumed.Servers {
			afterByName[srv.Name] = srv
		}
		if afterByName["attn"].URL == "" || afterByName["acme-api"].Name != "" || afterByName["acme-local"].Name != "" {
			t.Fatalf("after disabling mcp-kit, codex chat session/resume mcpServers = %+v, want only attn", resumed.Servers)
		}
	})
}

func TestPluginDriftReconcilesChatsAndServersWithoutConnectedWSClients(t *testing.T) {
	t.Run("claude-chat", func(t *testing.T) {
		inProcess(t, needsDaemonHook)
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		installMCPKit(t, w, app)
		session := claudeChatFake().idle(t, w, app)

		mark := sendToChat(t, app, session, "words-1", "hello")
		first := w.HeadlessTask()
		var servers map[string]map[string]any
		if err := json.Unmarshal(first.MCPServers, &servers); err != nil {
			t.Fatalf("parse claude chat mcpServers %s: %v", first.MCPServers, err)
		}
		if servers["acme-api"] == nil || servers["acme-local"] == nil {
			t.Fatalf("claude chat mcpServers = %+v, want acme-api and acme-local", servers)
		}
		first.Answer("hi")
		turnEnded(app, session, mark)

		app.Close()
		w.restart()

		if err := w.daemon.SetPluginEnabledWithoutWSClients("mcp-kit", false); err != nil {
			t.Fatalf("disable mcp-kit without WS clients: %v", err)
		}
		first.AwaitExited()

		app = w.App()
		testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		mark = sendToChat(t, app, session, "words-2", "again")
		second := w.HeadlessTask()
		var after map[string]map[string]any
		if err := json.Unmarshal(second.MCPServers, &after); err != nil {
			t.Fatalf("parse claude chat mcpServers after disable %s: %v", second.MCPServers, err)
		}
		if after["attn"] == nil || after["acme-api"] != nil || after["acme-local"] != nil {
			t.Fatalf("after headless disable, claude chat mcpServers = %+v, want only attn", after)
		}
		second.Answer("ok")
		turnEnded(app, session, mark)
	})

	t.Run("opencode-server", func(t *testing.T) {
		inProcess(t, needsDaemonHook)
		w := newWorld(t, fakeagent.OpenCode)
		app := w.App()
		setSetting(t, app, "opencode_terminal_enabled", "true")
		installMCPKit(t, w, app)
		first := spawnOpenCode(w, app, w.Path("shop"))
		app.AwaitTerminalScreen(app.Terminal(first), "opencode follows the server")
		closeSessions(t, app, first)

		app.Close()
		w.restart()

		cli := w.Client()
		reopened, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(first)})
		if err != nil {
			t.Fatalf("reopen opencode session without WS clients: %v", err)
		}
		if db := onlyOpenCodeDB(t, w); len(db.Boots) != 2 || !strings.Contains(db.Config, "acme-api") {
			t.Fatalf("reopened opencode server boots=%d config=%s, want 2 boots with acme-api", len(db.Boots), db.Config)
		}
		if err := cli.Unregister(reopened.SessionID); err != nil {
			t.Fatalf("close reopened opencode session: %v", err)
		}

		if err := w.daemon.SetPluginEnabledWithoutWSClients("mcp-kit", false); err != nil {
			t.Fatalf("disable mcp-kit without WS clients: %v", err)
		}

		app = w.App()
		second := spawnOpenCode(w, app, w.Path("shop"))
		app.AwaitTerminalScreen(app.Terminal(second), "opencode follows the server")
		if db := onlyOpenCodeDB(t, w); len(db.Boots) != 3 || strings.Contains(db.Config, "acme-api") {
			t.Fatalf("after headless disable, opencode server boots=%d config=%s, want fresh boot without acme-api", len(db.Boots), db.Config)
		}
	})
}

func TestDeclarativePluginModuleStartsProgramsKeepsExecBitsAndStopsOnUpdateOrDisable(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		setSetting(t, app, "surfaces_enabled", "true")

		ctl := w.Path("plugin-adapter-control")
		if err := os.MkdirAll(ctl, 0o755); err != nil {
			t.Fatal(err)
		}
		moduleManifest := `name = "acme-feed"
title = "Acme Feed"

[data.state]

[screen.status]
script = "status.luau"
place = "tile"

[program.adapter]
run = ["./adapter"]
when = "always"
`
		adapterV1 := fmt.Sprintf(`#!/bin/sh
echo "v1:$$" >> %q/pids
printf '{"put":["state","ver"],"value":"v1"}\n'
while IFS= read -r line; do :; done
exit 0
`, ctl)
		adapterV2 := fmt.Sprintf(`#!/bin/sh
echo "v2:$$" >> %q/pids
printf '{"put":["state","ver"],"value":"v2"}\n'
while IFS= read -r line; do :; done
exit 0
`, ctl)

		checkout := writeDeclarativePlugin(t, w.Path("checkouts", "acme-prog-kit"), `name = "acme-prog-kit"
version = "0.1.0"
attn_api_version = 7
description = "Plugin with module program"

[[modules]]
name = "acme-feed"
path = "modules/acme-feed"
`, map[string]string{
			"modules/acme-feed/module.toml": moduleManifest,
			"modules/acme-feed/status.luau": "return function() return {} end\n",
			"modules/acme-feed/adapter":     adapterV1,
		}, "modules/acme-feed/adapter")

		mark := len(app.Log())
		pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "acme-prog-kit")
		awaitModuleSource(app, mark, "acme-feed", 0)

		edited := runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "acme-feed"})
		editFolder := protocol.Deref(edited.Module.Folder)
		info, err := os.Stat(filepath.Join(editFolder, "adapter"))
		if err != nil {
			t.Fatalf("stat edited adapter: %v", err)
		}
		if info.Mode().Perm()&0o111 == 0 {
			t.Fatalf("module edit at version 0 dropped executable bits on plugin adapter: mode=%v", info.Mode())
		}

		awaitStatusVer := func(mark int, want string) {
			t.Helper()
			testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
				for _, ch := range m.Changes {
					if m.Module == "acme-feed" && strings.Join(ch.Path, "/") == "state/ver" && ch.Value == want {
						return true
					}
				}
				return false
			})
		}

		mark = len(app.Log())
		var started protocol.ModuleProgramsResult
		if err := cli.RunCommand("module start", "", command.ModuleStartArgs{Module: "acme-feed", Program: "adapter"}, &started); err != nil {
			t.Fatalf("module start plugin program at version 0: %v", err)
		}
		awaitStatusVer(mark, "v1")

		if err := os.WriteFile(filepath.Join(checkout, "modules", "acme-feed", "adapter"), []byte(adapterV2), 0o755); err != nil {
			t.Fatal(err)
		}
		ended := w.PauseEvery(pausepoint.ModuleProgramEnded)
		mark = len(app.Log())
		pluginsAct(t, app, protocol.ReloadPluginMessage{Cmd: protocol.CmdReloadPlugin, Name: "acme-prog-kit"}, "reload", "acme-prog-kit")
		ended.Await()
		ended.Release()
		testworld.AwaitSince(app, mark, protocol.EventModulePrograms, func(m protocol.ModuleProgramsEvent) bool {
			return m.Module == "acme-feed" && len(m.Programs) == 1 && m.Programs[0].State == protocol.ModuleProgramStatusChanged
		})

		mark = len(app.Log())
		if err := cli.RunCommand("module start", "", command.ModuleStartArgs{Module: "acme-feed", Program: "adapter"}, &started); err != nil {
			t.Fatalf("restart updated plugin program: %v", err)
		}
		awaitStatusVer(mark, "v2")

		mark = len(app.Log())
		setSetting(t, app, "surfaces_enabled", "false")
		ended.Await()
		ended.Release()
		testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool {
			return m.Module == "acme-feed"
		})

		mark = len(app.Log())
		setSetting(t, app, "surfaces_enabled", "true")
		loaded := awaitLoadedModule(app, mark, "acme-feed", 0)
		if len(loaded.Programs) != 1 {
			t.Fatalf("the module came back with programs %+v, want its adapter", loaded.Programs)
		}
		if loaded.Programs[0].State != protocol.ModuleProgramStatusStarted {
			testworld.AwaitSince(app, mark, protocol.EventModulePrograms, func(m protocol.ModuleProgramsEvent) bool {
				return m.Module == "acme-feed" && len(m.Programs) == 1 && m.Programs[0].State == protocol.ModuleProgramStatusStarted
			})
		}

		pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "acme-prog-kit", Enabled: false}, "disable", "acme-prog-kit")
		ended.Await()
		ended.Release()
	})
}
