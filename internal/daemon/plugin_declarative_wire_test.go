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

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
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
	setSetting(t, app, "views_enabled", "true")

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
	setSetting(t, app, "views_enabled", "true")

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
			return okC && okX && c.Installation == protocol.HarnessInstallationInstalled && x.Installation == protocol.HarnessInstallationInstalled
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

func TestDeclarativePluginMCPServersReachCodexSharedAndPlainWithoutLeakingSecretsInArgv(t *testing.T) {
	const (
		apiSecret    = "codex-api-secret-99"
		customSecret = "codex-custom-secret-88"
		stdioSecret  = "codex-stdio-secret-77"
	)
	t.Setenv("ACME_API_TOKEN", apiSecret)
	t.Setenv("ACME_CUSTOM_SECRET", customSecret)
	t.Setenv("ACME_STDIO_TOKEN", stdioSecret)

	t.Run("shared", func(t *testing.T) {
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
	})

	t.Run("plain", func(t *testing.T) {
		inBubbleWithAgents(t, func(t *testing.T, w *world) {
			app := w.App()
			installMCPKit(t, w, app)
			session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
			opts := w.terms.Terminal(app.Terminal(session)).Options
			for _, secret := range []string{apiSecret, customSecret, stdioSecret} {
				for _, arg := range opts.AgentArgv {
					if strings.Contains(arg, secret) {
						t.Fatalf("secret %q leaked into plain codex argv: %q", secret, arg)
					}
				}
			}
			overrides := map[string]string{}
			for _, arg := range opts.AgentArgv {
				if key, value, ok := strings.Cut(arg, "="); ok {
					overrides[key] = value
				}
			}
			if overrides["mcp_servers.acme-api.bearer_token_env_var"] != `"ACME_API_TOKEN"` ||
				overrides["mcp_servers.acme-api.env_http_headers.X-Api-Key"] != `"ACME_CUSTOM_SECRET"` ||
				overrides["mcp_servers.acme-api.http_headers.X-Static"] != `"static-val"` ||
				overrides["mcp_servers.acme-local.env_vars"] != `["ACME_STDIO_TOKEN"]` {
				t.Fatalf("plain codex overrides = %+v", overrides)
			}
			compositeVar := strings.Trim(overrides["mcp_servers.acme-api.env_http_headers.X-Composite"], `"`)
			if compositeVar == "" {
				t.Fatalf("plain codex missing env_http_headers.X-Composite: %+v", overrides)
			}
			gotComposite, ok := envEntry(opts.AgentEnv, compositeVar)
			if !ok || gotComposite != "prefix-"+customSecret {
				t.Fatalf("plain codex env %s = %q (%v), want %q", compositeVar, gotComposite, ok, "prefix-"+customSecret)
			}
		})
	})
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

func TestDeclarativePluginMCPServersReachSigmaAndReconcileOnDisableAndEnable(t *testing.T) {
	const (
		apiSecret    = "sigma-api-secret-99"
		customSecret = "sigma-custom-secret-88"
	)
	t.Setenv("ACME_API_TOKEN", apiSecret)
	t.Setenv("ACME_CUSTOM_SECRET", customSecret)

	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	installMCPKit(t, w, app)

	session1, server := sigmaChat(t, w, app)
	registered := server.MCPRegistered()
	if _, hasAttn := registered["attn"]; !hasAttn {
		t.Errorf("sigma MCPRegistered = %+v, want attn beside the plugin servers", registered)
	}
	if _, hasStdio := registered["acme-local"]; hasStdio {
		t.Errorf("sigma registered stdio server acme-local, want HTTP only: %+v", registered)
	}
	acmeReg, ok := registered["acme-api"]
	if !ok || acmeReg.URL != "https://mcp.acme.example/v1" {
		t.Fatalf("sigma MCPRegistered = %+v, want acme-api", registered)
	}
	if got := server.MCPHeader("acme-api", "Authorization"); got != "Bearer "+apiSecret {
		t.Errorf("sigma acme-api Authorization header = %q, want Bearer %s", got, apiSecret)
	}
	if got := server.MCPHeader("acme-api", "X-Composite"); got != "prefix-"+customSecret {
		t.Errorf("sigma acme-api X-Composite header = %q, want prefix-%s", got, customSecret)
	}
	var names []string
	for _, srv := range server.Started(session1).MCPServers {
		names = append(names, srv.Name)
		if srv.Name == "acme-api" && srv.Description != "Acme incidents API" {
			t.Errorf("sigma conversation/start describes acme-api as %q, want the manifest's description", srv.Description)
		}
	}
	slices.Sort(names)
	if !slices.Equal(names, []string{"acme-api", "attn"}) {
		t.Fatalf("sigma conversation/start MCPServers = %v, want [acme-api attn]", names)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "mcp-kit", Enabled: false}, "disable", "mcp-kit")
	server.AwaitMCPRegistration("acme-api", false)
	if _, stillHasAttn := server.MCPRegistered()["attn"]; !stillHasAttn {
		t.Errorf("disabling mcp-kit dropped attn MCP registration")
	}
	session3 := w.Spawn(app, fakeagent.Sigma, w.Path("shop"))
	started3 := server.Started(session3)
	if len(started3.MCPServers) != 1 || started3.MCPServers[0].Name != "attn" {
		t.Fatalf("sigma conversation/start after disable = %+v, want only attn", started3.MCPServers)
	}

	pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "mcp-kit", Enabled: true}, "enable", "mcp-kit")
	server.AwaitMCPRegistration("acme-api", true)
}

func TestMixedRPCAndDeclarativePluginRunsProcessAndExposesDeclarativeSurfaces(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "views_enabled", "true")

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
