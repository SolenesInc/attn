package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

var attnStackLeaves = []string{"a-discuss", "a-align", "a-plan", "a-prototype", "a-debug", "a-correct", "a-reframe", "a-sharpen", "a-reflect"}

var harnessSkillRoots = []string{".claude", ".agents"}

var leavesAdaptedFromPstack = []string{"a-reframe", "a-sharpen", "a-reflect"}

func leafFiles(leaf string) []string {
	files := []string{"SKILL.md", filepath.Join("agents", "openai.yaml")}
	if slices.Contains(leavesAdaptedFromPstack, leaf) {
		files = append(files, "LICENSE")
	}
	return files
}

func skillIn(root, name string) string {
	return filepath.Join(os.Getenv("ATTN_TOOL_HOME"), root, "skills", name)
}

func requireAttnStackInstalled(t *testing.T, when string) {
	t.Helper()
	for _, root := range harnessSkillRoots {
		for _, leaf := range attnStackLeaves {
			skill, err := os.ReadFile(filepath.Join(skillIn(root, leaf), "SKILL.md"))
			if err != nil || !strings.Contains(string(skill), "name: "+leaf+"\n") {
				t.Errorf("%s: %s/%s/SKILL.md = %q, %v; want the installed leaf", when, root, leaf, skill, err)
			}
			if _, err := os.Stat(filepath.Join(skillIn(root, leaf), "agents", "openai.yaml")); err != nil {
				t.Errorf("%s: %s/%s lacks agents/openai.yaml: %v", when, root, leaf, err)
			}
			if slices.Contains(leavesAdaptedFromPstack, leaf) {
				license, err := os.ReadFile(filepath.Join(skillIn(root, leaf), "LICENSE"))
				if err != nil || !strings.Contains(string(license), "Copyright (c) 2026 Lauren Tan\n") {
					t.Errorf("%s: %s/%s/LICENSE = %q, %v; want pstack's MIT notice", when, root, leaf, license, err)
				}
			}
		}
	}
}

func TestTheAttnStackNeedsAttnWorkflowAndIsInstalledAndRemovedWithItsSetting(t *testing.T) {
	inPreparedBubble(t, prepareWorld(t, fakeagent.Claude, fakeagent.Codex), func(t *testing.T, w *world) {
		w.advance(0)
		app, cli := w.App(), w.Client()

		if _, err := cli.SetSetting(client.SettingsCaller{}, "attn_stack_enabled", "true"); err == nil || !strings.Contains(err.Error(), "attn workflow install") {
			t.Fatalf("turning the Attn Stack on without attn-workflow = %v; want a refusal naming attn workflow install", err)
		}
		if refused := trySetSetting(app, "attn_stack_enabled", "true"); protocol.Deref(refused.Success) || refused.Settings["attn_stack_enabled"] != "false" {
			t.Fatalf("the app turning the Attn Stack on without attn-workflow = %+v; want a refusal that leaves it off", refused)
		}
		for _, root := range harnessSkillRoots {
			if _, err := os.Stat(skillIn(root, "a-discuss")); !os.IsNotExist(err) {
				t.Fatalf("a refused Attn Stack left %s/a-discuss behind: %v", root, err)
			}
		}

		var installed protocol.DelegateRolesChangeResult
		if err := cli.RunCommand("workflow install", "", map[string]any{"message": "for the Attn Stack"}, &installed); err != nil {
			t.Fatal(err)
		}
		for _, root := range harnessSkillRoots {
			if !slices.Contains(installed.Installed, skillIn(root, "attn-workflow")) {
				t.Errorf("workflow install reports %v; want %s", installed.Installed, skillIn(root, "attn-workflow"))
			}
			if _, err := os.Stat(filepath.Join(skillIn(root, "attn-workflow"), "SKILL.md")); err != nil {
				t.Errorf("workflow install did not install attn-workflow under %s: %v", root, err)
			}
			if _, err := os.Stat(skillIn(root, "a-discuss")); !os.IsNotExist(err) {
				t.Errorf("workflow install installed the Attn Stack under %s while it is off: %v", root, err)
			}
		}
		if after := savedPreferences(app); !after.WorkflowSkillEnabled || after.Enabled || len(after.Roles) != 0 {
			t.Fatalf("after workflow install the table is enabled=%t with %d roles and attn-workflow=%t; want only attn-workflow on", after.Enabled, len(after.Roles), after.WorkflowSkillEnabled)
		}

		setSetting(t, app, "attn_stack_enabled", "true")
		requireAttnStackInstalled(t, "turning it on")

		long := time.Date(2020, 1, 2, 3, 4, 5, 0, time.UTC)
		var files []string
		for _, root := range harnessSkillRoots {
			for _, leaf := range attnStackLeaves {
				for _, name := range leafFiles(leaf) {
					file := filepath.Join(skillIn(root, leaf), name)
					if err := os.Chtimes(file, long, long); err != nil {
						t.Fatal(err)
					}
					files = append(files, file)
				}
			}
		}
		setSetting(t, app, "attn_stack_enabled", "true")
		w.restart()
		w.advance(0)
		for _, file := range files {
			if info, err := os.Stat(file); err != nil || !info.ModTime().Equal(long) {
				t.Errorf("a second sync rewrote %s: %v", file, err)
			}
		}
		if err := w.Client().RunCommand("workflow install", "", map[string]any{}, &protocol.DelegateRolesChangeResult{}); err != nil {
			t.Fatal(err)
		}
		for _, file := range files {
			if info, err := os.Stat(file); err != nil || !info.ModTime().Equal(long) {
				t.Errorf("installing attn-workflow while the Attn Stack is on changed %s: %v", file, err)
			}
		}

		yours := filepath.Join(skillIn(".claude", "a-discuss"), "notes.md")
		if err := os.WriteFile(yours, []byte("my notes"), 0o644); err != nil {
			t.Fatal(err)
		}
		edited := filepath.Join(skillIn(".agents", "a-align"), "SKILL.md")
		if err := os.WriteFile(edited, []byte("my own a-align"), 0o644); err != nil {
			t.Fatal(err)
		}
		app = w.App()
		setSetting(t, app, "attn_stack_enabled", "false")
		if kept, err := os.ReadFile(yours); err != nil || string(kept) != "my notes" {
			t.Errorf("turning the Attn Stack off took the user's %s: %q, %v", yours, kept, err)
		}
		if kept, err := os.ReadFile(edited); err != nil || string(kept) != "my own a-align" {
			t.Errorf("turning the Attn Stack off took the user's edited %s: %q, %v", edited, kept, err)
		}
		for _, root := range harnessSkillRoots {
			for _, leaf := range attnStackLeaves {
				for _, name := range leafFiles(leaf) {
					file := filepath.Join(skillIn(root, leaf), name)
					if _, err := os.Stat(file); file != edited && !os.IsNotExist(err) {
						t.Errorf("turning the Attn Stack off kept %s/%s/%s: %v", root, leaf, name, err)
					}
				}
				if filepath.Dir(yours) == skillIn(root, leaf) || filepath.Dir(edited) == skillIn(root, leaf) {
					continue
				}
				if _, err := os.Stat(skillIn(root, leaf)); !os.IsNotExist(err) {
					t.Errorf("turning the Attn Stack off kept the folder %s/%s: %v", root, leaf, err)
				}
			}
			if _, err := os.Stat(filepath.Join(skillIn(root, "attn-workflow"), "SKILL.md")); err != nil {
				t.Errorf("turning the Attn Stack off removed attn-workflow under %s: %v", root, err)
			}
		}
	})
}

func TestADelegateLaunchInstallsTheAttnStackWhereItRuns(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	everyday := []protocol.DelegationChoice{{ID: "default", Name: "Everyday", Selection: protocol.DelegationSelection{Harness: "codex"}}}
	preferences := protocol.DelegationPreferences{
		Enabled: true, WorkflowSkillEnabled: true,
		Roles:    []protocol.DelegationRole{{ID: "build", Name: "Builder", Enabled: true, Instructions: "Build it", DefaultChoiceID: "default", Choices: everyday}},
		Fallback: protocol.DelegationFallback{Selection: protocol.DelegationSelection{Harness: "codex"}},
	}
	if saved := addAttnDelegationRoles(app, preferences); !saved.Success {
		t.Fatalf("saving the roles: %s", protocol.Deref(saved.Error))
	}
	setSetting(t, app, "attn_stack_enabled", "true")
	for _, leaf := range attnStackLeaves {
		if err := os.RemoveAll(skillIn(".agents", leaf)); err != nil {
			t.Fatal(err)
		}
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
	w.Launched(string(result.SessionID))
	for _, leaf := range attnStackLeaves {
		if _, err := os.Stat(filepath.Join(skillIn(".agents", leaf), "SKILL.md")); err != nil {
			t.Errorf("the delegate started without %s installed for codex: %v", leaf, err)
		}
	}
}

func TestTheAttnStackTurnsOffWhileSigmaNamesARelativeProviderFolder(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Sigma)
	sigmaHome := os.Getenv("SIGMA_HOME")
	configureSigmaProvider := func(configDir string) {
		if err := os.MkdirAll(sigmaHome, 0o755); err != nil {
			t.Fatal(err)
		}
		config := "[providers.work]\ndriver = \"claude\"\nconfig_dir = \"" + configDir + "\"\n"
		if err := os.WriteFile(filepath.Join(sigmaHome, "config.toml"), []byte(config), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	configureSigmaProvider(filepath.Join(t.TempDir(), "claude-work"))
	app, cli := w.App(), w.Client()
	setSetting(t, app, "sigma_enabled", "true")
	awaitAgentAvailable(app, "sigma")
	if err := cli.RunCommand("workflow install", "", map[string]any{}, &protocol.DelegateRolesChangeResult{}); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "attn_stack_enabled", "true")
	installed := []string{filepath.Join(sigmaHome, "skills", "a-discuss"), skillIn(".claude", "a-discuss")}
	for _, leaf := range installed {
		if _, err := os.Stat(filepath.Join(leaf, "SKILL.md")); err != nil {
			t.Fatalf("turning the Attn Stack on with Sigma: %v", err)
		}
	}

	configureSigmaProvider("claude-work")
	setSetting(t, app, "attn_stack_enabled", "false")
	for _, leaf := range installed {
		if _, err := os.Stat(leaf); !os.IsNotExist(err) {
			t.Errorf("turning the Attn Stack off with a relative Sigma provider folder left %s: %v", leaf, err)
		}
	}
}

func TestTurningTheAttnStackOffRemovesItsLeavesFromAHarnessNoLongerAvailable(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Sigma)
	sigmaHome := os.Getenv("SIGMA_HOME")
	providerHome := filepath.Join(t.TempDir(), "claude-work")
	if err := os.MkdirAll(sigmaHome, 0o755); err != nil {
		t.Fatal(err)
	}
	config := "[providers.work]\ndriver = \"claude\"\nconfig_dir = \"" + providerHome + "\"\n"
	if err := os.WriteFile(filepath.Join(sigmaHome, "config.toml"), []byte(config), 0o644); err != nil {
		t.Fatal(err)
	}
	sigmaSkills := []string{filepath.Join(sigmaHome, "skills"), filepath.Join(providerHome, "skills")}
	app, cli := w.App(), w.Client()
	setSetting(t, app, "sigma_enabled", "true")
	awaitAgentAvailable(app, "sigma")
	if err := cli.RunCommand("workflow install", "", map[string]any{}, &protocol.DelegateRolesChangeResult{}); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "attn_stack_enabled", "true")
	for _, skills := range sigmaSkills {
		for _, leaf := range attnStackLeaves {
			if _, err := os.Stat(filepath.Join(skills, leaf, "SKILL.md")); err != nil {
				t.Fatalf("turning the Attn Stack on with Sigma: %v", err)
			}
		}
	}
	yours := filepath.Join(sigmaSkills[0], "a-discuss", "notes.md")
	if err := os.WriteFile(yours, []byte("my notes"), 0o644); err != nil {
		t.Fatal(err)
	}

	setSetting(t, app, "sigma_enabled", "false")
	setSetting(t, app, "attn_stack_enabled", "false")
	for _, skills := range sigmaSkills {
		for _, leaf := range attnStackLeaves {
			for _, name := range leafFiles(leaf) {
				if _, err := os.Stat(filepath.Join(skills, leaf, name)); !os.IsNotExist(err) {
					t.Errorf("turning the Attn Stack off while Sigma is off kept %s: %v", filepath.Join(skills, leaf, name), err)
				}
			}
		}
	}
	if kept, err := os.ReadFile(yours); err != nil || string(kept) != "my notes" {
		t.Errorf("turning the Attn Stack off took the user's %s: %q, %v", yours, kept, err)
	}
}

func TestInstallingAttnWorkflowWhileTheAttnStackIsOnInstallsAttnWorkflowAlone(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	if err := cli.RunCommand("workflow install", "", map[string]any{}, &protocol.DelegateRolesChangeResult{}); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "attn_stack_enabled", "true")
	for _, root := range harnessSkillRoots {
		if err := os.RemoveAll(skillIn(root, "attn-workflow")); err != nil {
			t.Fatal(err)
		}
	}
	stuck := skillIn(".claude", "a-discuss")
	if err := os.Remove(filepath.Join(stuck, "SKILL.md")); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(stuck, 0o555); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(stuck, 0o755) })

	var installed protocol.DelegateRolesChangeResult
	if err := cli.RunCommand("workflow install", "", map[string]any{}, &installed); err != nil {
		t.Fatalf("workflow install with an unwritable Attn Stack folder: %v", err)
	}
	var want []string
	for _, root := range harnessSkillRoots {
		want = append(want, skillIn(root, "attn-workflow"))
		if _, err := os.Stat(filepath.Join(skillIn(root, "attn-workflow"), "SKILL.md")); err != nil {
			t.Errorf("workflow install did not repair attn-workflow under %s: %v", root, err)
		}
	}
	got := slices.Sorted(slices.Values(installed.Installed))
	slices.Sort(want)
	if !slices.Equal(got, want) {
		t.Errorf("workflow install reports %v; want only attn-workflow's %v", got, want)
	}
}

func TestTurningTheAttnStackOffNamesEachSkillsFolderItCannotReachAndCleansItOnceReachable(t *testing.T) {
	inPreparedBubble(t, prepareWorld(t, fakeagent.Claude, fakeagent.Sigma), func(t *testing.T, w *world) {
		w.advance(0)
		sigmaHome := os.Getenv("SIGMA_HOME")
		work, play := filepath.Join(t.TempDir(), "claude-work"), filepath.Join(t.TempDir(), "claude-play")
		if err := os.MkdirAll(sigmaHome, 0o755); err != nil {
			t.Fatal(err)
		}
		config := "[providers.work]\ndriver = \"claude\"\nconfig_dir = \"" + work + "\"\n[providers.play]\ndriver = \"claude\"\nconfig_dir = \"" + play + "\"\n"
		if err := os.WriteFile(filepath.Join(sigmaHome, "config.toml"), []byte(config), 0o644); err != nil {
			t.Fatal(err)
		}
		workSkills, playSkills := filepath.Join(work, "skills"), filepath.Join(play, "skills")
		reachable := []string{filepath.Join(sigmaHome, "skills"), skillIn(".claude", "")}
		requireLeaves := func(when string, dirs []string, want bool) {
			t.Helper()
			for _, dir := range dirs {
				for _, leaf := range attnStackLeaves {
					_, err := os.Stat(filepath.Join(dir, leaf, "SKILL.md"))
					if want && err != nil || !want && !os.IsNotExist(err) {
						t.Errorf("%s: %s/%s: %v; want installed=%t", when, dir, leaf, err, want)
					}
				}
			}
		}
		block := func(home string, mode os.FileMode) {
			t.Helper()
			if err := os.Chmod(home, mode); err != nil {
				t.Fatal(err)
			}
		}
		app, cli := w.App(), w.Client()
		setSetting(t, app, "sigma_enabled", "true")
		awaitAgentAvailable(app, "sigma")
		if err := cli.RunCommand("workflow install", "", map[string]any{}, &protocol.DelegateRolesChangeResult{}); err != nil {
			t.Fatal(err)
		}
		setSetting(t, app, "attn_stack_enabled", "true")
		requireLeaves("turning it on with Sigma", append([]string{workSkills, playSkills}, reachable...), true)

		setSetting(t, app, "sigma_enabled", "false")
		block(work, 0)
		block(play, 0)
		t.Cleanup(func() { block(work, 0o755); block(play, 0o755) })

		off, err := cli.SetSetting(client.SettingsCaller{}, "attn_stack_enabled", "false")
		if err != nil {
			t.Fatalf("turning the Attn Stack off from the CLI with unreadable Sigma provider folders: %v", err)
		}
		if notice := protocol.Deref(off.Notice); protocol.Deref(off.Value) != "false" || !strings.Contains(notice, workSkills) || !strings.Contains(notice, playSkills) {
			t.Fatalf("the CLI's answer = %s with notice %q; want false and a notice naming %s and %s", protocol.Deref(off.Value), notice, workSkills, playSkills)
		}
		requireLeaves("turning it off from the CLI", reachable, false)

		setSetting(t, app, "attn_stack_enabled", "true")
		fromSettings := trySetSetting(app, "attn_stack_enabled", "false")
		if !protocol.Deref(fromSettings.Success) || !strings.Contains(protocol.Deref(fromSettings.Notice), workSkills) {
			t.Fatalf("turning it off in Settings = success %t, notice %q, error %q; want success and a notice naming %s", protocol.Deref(fromSettings.Success), protocol.Deref(fromSettings.Notice), protocol.Deref(fromSettings.Error), workSkills)
		}
		if list, err := cli.Settings(client.SettingsCaller{}, "attn_stack_enabled", false); err != nil || len(list.Entries) != 1 || protocol.Deref(list.Entries[0].Value) != "false" {
			t.Fatalf("after turning it off in Settings the setting reads %+v, %v; want false", list, err)
		}
		requireLeaves("turning it off in Settings", reachable, false)

		block(work, 0o755)
		again, err := cli.SetSetting(client.SettingsCaller{}, "attn_stack_enabled", "false")
		if notice := protocol.Deref(again.Notice); err != nil || strings.Contains(notice, workSkills) || !strings.Contains(notice, playSkills) {
			t.Fatalf("turning it off again once %s is readable = notice %q, %v; want a notice naming only %s", work, notice, err, playSkills)
		}
		requireLeaves("turning it off again once the folder is readable", []string{workSkills}, false)

		block(play, 0o755)
		requireLeaves("while Sigma is off", []string{playSkills}, true)
		setSetting(t, app, "sigma_enabled", "true")
		w.restart()
		w.advance(0)
		requireLeaves("the sync at start once attn can read the folder", []string{playSkills}, false)
	})
}
