package fakeagent

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/git"
)

const (
	PlugCapabilitiesEnv = "ATTN_FAKE_PLUG_CAPABILITIES"
	PlugAgentEnv        = "ATTN_FAKE_PLUG_AGENT"
	PlugModelsEnv       = "ATTN_FAKE_PLUG_MODELS"
	PlugSkillDirsEnv    = "ATTN_FAKE_PLUG_SKILL_DIRS"
	plugRefusalFile     = "refuse-launch"
	plugWorktreeHooks   = "worktree-hooks"
	plugWorktreeCalls   = "worktree-hook-calls"
	plugWorktreeFailure = "worktree-hook-failure-"
	plugWorktreeMaker   = "worktree-provider"
	plugWorktreeSetup   = "worktree-setup"
	plugAtGitPath       = "at-git-path"
	PlugHelloPause      = "plug-hello"
)

// PlugWorktreeHookCall is one call plug's worktree hooks answered.
type PlugWorktreeHookCall struct {
	Surface  string `json:"surface"`
	MainRepo string `json:"main_repo"`
	Path     string `json:"path,omitempty"`
	Branch   string `json:"branch"`
}

// HookWorktreesWithPlug makes plug, from its next start, handle worktree.before_create and
// worktree.after_create, answering each call at once.
func (k *Kit) HookWorktreesWithPlug() {
	k.t.Helper()
	if err := os.WriteFile(filepath.Join(k.plugDir(), plugWorktreeHooks), nil, 0o644); err != nil {
		k.t.Fatal(err)
	}
}

// FailPlugWorktreeHook makes plug's handler of surface answer each call with reason as its error,
// after recording the call, until fix is called.
func (k *Kit) FailPlugWorktreeHook(surface, reason string) (fix func()) {
	k.t.Helper()
	path := filepath.Join(k.plugDir(), plugWorktreeFailure+surface)
	if err := os.WriteFile(path, []byte(reason), 0o644); err != nil {
		k.t.Fatal(err)
	}
	return func() {
		if err := os.Remove(path); err != nil {
			k.t.Fatal(err)
		}
	}
}

// PlugWorktreeHookCalls lists the worktree hook calls plug answered, oldest first.
func (k *Kit) PlugWorktreeHookCalls() []PlugWorktreeHookCall {
	k.t.Helper()
	data, err := os.ReadFile(filepath.Join(k.plugDir(), plugWorktreeCalls))
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		k.t.Fatal(err)
	}
	var calls []PlugWorktreeHookCall
	for _, line := range strings.Split(strings.TrimSpace(string(data)), "\n") {
		var call PlugWorktreeHookCall
		if err := json.Unmarshal([]byte(line), &call); err != nil {
			k.t.Fatalf("plug's worktree hook call %q: %v", line, err)
		}
		calls = append(calls, call)
	}
	return calls
}

// ProvideWorktreesWithPlug makes plug, from its next start, handle worktree.create: it checks the
// branch out at plug-<branch> beside the repository, or answers the checkout already there.
func (k *Kit) ProvideWorktreesWithPlug() {
	k.t.Helper()
	if err := os.WriteFile(filepath.Join(k.plugDir(), plugWorktreeMaker), nil, 0o644); err != nil {
		k.t.Fatal(err)
	}
}

// ProvideWorktreesAtTheirGitPathWithPlug is ProvideWorktreesWithPlug, but plug checks the branch out
// where attn's own git checkout would go.
func (k *Kit) ProvideWorktreesAtTheirGitPathWithPlug() {
	k.t.Helper()
	if err := os.WriteFile(filepath.Join(k.plugDir(), plugWorktreeMaker), []byte(plugAtGitPath), 0o644); err != nil {
		k.t.Fatal(err)
	}
}

// RestoreWorktreesWithPlug makes plug, from its next start, handle worktree.capture and
// worktree.restore: capture saves {"by":"plug"} as its setup, and both record the call.
func (k *Kit) RestoreWorktreesWithPlug() {
	k.t.Helper()
	if err := os.WriteFile(filepath.Join(k.plugDir(), plugWorktreeSetup), nil, 0o644); err != nil {
		k.t.Fatal(err)
	}
}

func (k *Kit) plugDir() string {
	return filepath.Join(filepath.Dir(k.cfg.Bin), "plugins", plugPluginName)
}

func plugWorktreeSurfaces() []string {
	var surfaces []string
	if _, err := os.Stat(filepath.Join(programDir(), plugWorktreeHooks)); err == nil {
		surfaces = append(surfaces, "worktree.before_create", "worktree.after_create")
	}
	if _, err := os.Stat(filepath.Join(programDir(), plugWorktreeMaker)); err == nil {
		surfaces = append(surfaces, "worktree.create")
	}
	if _, err := os.Stat(filepath.Join(programDir(), plugWorktreeSetup)); err == nil {
		surfaces = append(surfaces, "worktree.capture", "worktree.restore")
	}
	return surfaces
}

func providePlugWorktree(params json.RawMessage) (any, error) {
	var asked struct {
		MainRepo     string `json:"main_repo"`
		Branch       string `json:"branch"`
		StartingFrom string `json:"starting_from"`
	}
	if err := json.Unmarshal(params, &asked); err != nil {
		return nil, err
	}
	path := filepath.Join(filepath.Dir(asked.MainRepo), "plug-"+asked.Branch)
	if at, _ := os.ReadFile(filepath.Join(programDir(), plugWorktreeMaker)); string(at) == plugAtGitPath {
		path = git.GenerateWorktreePath(asked.MainRepo, asked.Branch)
	}
	if _, err := os.Stat(path); os.IsNotExist(err) {
		args := []string{"-C", asked.MainRepo, "worktree", "add", "-q", "-b", asked.Branch, path}
		if asked.StartingFrom != "" {
			args = append(args, asked.StartingFrom)
		}
		if out, err := exec.Command("git", args...).CombinedOutput(); err != nil {
			return nil, fmt.Errorf("git worktree add: %v: %s", err, out)
		}
	}
	if err := recordPlugWorktreeHook("worktree.create", params); err != nil {
		return nil, err
	}
	return map[string]string{"status": "handled", "path": path, "branch": asked.Branch}, nil
}

func recordPlugWorktreeHook(surface string, params json.RawMessage) error {
	call := PlugWorktreeHookCall{Surface: surface}
	if err := json.Unmarshal(params, &call); err != nil {
		return err
	}
	call.Surface = surface
	if err := appendLines(filepath.Join(programDir(), plugWorktreeCalls), call); err != nil {
		return err
	}
	if reason, err := os.ReadFile(filepath.Join(programDir(), plugWorktreeFailure+surface)); err == nil {
		return errors.New(string(reason))
	}
	return nil
}

func plugAgentName() string {
	if agent := strings.TrimSpace(os.Getenv(PlugAgentEnv)); agent != "" {
		return agent
	}
	return "plug"
}

func withPlugCapabilityOverrides(capabilities map[string]bool) map[string]bool {
	for _, field := range strings.Split(os.Getenv(PlugCapabilitiesEnv), ",") {
		name, value, _ := strings.Cut(strings.TrimSpace(field), "=")
		if name != "" {
			capabilities[name] = value != "false"
		}
	}
	return capabilities
}

func plugSkillDirs() json.RawMessage {
	if declared := strings.TrimSpace(os.Getenv(PlugSkillDirsEnv)); declared != "" {
		return json.RawMessage(declared)
	}
	return nil
}

type plugLaunchChoices struct {
	Model        string `json:"model"`
	Effort       string `json:"effort"`
	Instructions *struct {
		Content string `json:"content"`
	} `json:"instructions"`
}

func plugLaunchFlags(raw json.RawMessage) []string {
	var choices plugLaunchChoices
	if json.Unmarshal(raw, &choices) != nil {
		return nil
	}
	var flags []string
	if choices.Model != "" {
		flags = append(flags, "--model", choices.Model)
	}
	if choices.Effort != "" {
		flags = append(flags, "--effort", choices.Effort)
	}
	if choices.Instructions != nil && choices.Instructions.Content != "" {
		flags = append(flags, "--append-system-prompt", choices.Instructions.Content)
	}
	return flags
}

func plugLaunchRefusal() string {
	reason, err := os.ReadFile(filepath.Join(programDir(), plugRefusalFile))
	if err != nil {
		return ""
	}
	return string(reason)
}

func (k *Kit) NamePlugPlugin(name string) {
	k.t.Helper()
	path := filepath.Join(filepath.Dir(k.cfg.Bin), "plugins", plugPluginName, "attn-plugin.toml")
	manifest := strings.Replace(plugManifest, fmt.Sprintf("name = %q", plugPluginName), fmt.Sprintf("name = %q", name), 1)
	if err := os.WriteFile(path, []byte(manifest), 0o644); err != nil {
		k.t.Fatal(err)
	}
}

func (k *Kit) RefusePlugLaunches(reason string) (allow func()) {
	k.t.Helper()
	path := filepath.Join(filepath.Dir(k.cfg.Bin), "plugins", plugPluginName, plugRefusalFile)
	if err := os.WriteFile(path, []byte(reason), 0o644); err != nil {
		k.t.Fatal(err)
	}
	return func() {
		if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
			k.t.Fatal(err)
		}
	}
}
