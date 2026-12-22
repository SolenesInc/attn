package fakeagent

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"testing"
	"unicode/utf16"

	"github.com/BurntSushi/toml"
)

// A commandHook with args runs command itself, and one without runs it as a line of /bin/sh, as Claude Code does.
type commandHook struct {
	Type    string   `json:"type"`
	Command string   `json:"command"`
	Args    []string `json:"args"`
}

type hookGroup struct {
	Matcher string        `json:"matcher"`
	Hooks   []commandHook `json:"hooks"`
}

type hookSet struct {
	groups map[string][]hookGroup
	env    []string
	cwd    string
}

func (s hookSet) run(event, target string, payload any) error {
	input, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	var failures []error
	for _, group := range s.groups[event] {
		if !matcherMatches(group.Matcher, target) {
			continue
		}
		for _, hook := range group.Hooks {
			if hook.Type != "command" {
				continue
			}
			if _, err := s.exec(hook, input); err != nil {
				failures = append(failures, fmt.Errorf("%s hook %q: %w", event, hook.Command, err))
			}
		}
	}
	if len(failures) > 0 {
		return hookFailure{errors.Join(failures...)}
	}
	return nil
}

func (s hookSet) exec(hook commandHook, input []byte) ([]byte, error) {
	cmd := exec.Command("/bin/sh", "-c", hook.Command)
	if hook.Args != nil {
		cmd = exec.Command(hook.Command, hook.Args...)
	}
	cmd.Dir = s.cwd
	cmd.Env = s.env
	cmd.Stdin = bytes.NewReader(input)
	out, err := cmd.CombinedOutput()
	if sig, ok := killedBySessionTeardown(err); ok {
		dieWithTheSessionBeingTornDown(sig)
	}
	if err != nil {
		return nil, fmt.Errorf("%v: %s", err, bytes.TrimSpace(out))
	}
	return out, nil
}

// Receipt (2.1.354): a hook's additionalContext of 10,000 UTF-16 units reaches the subagent whole, and one of 10,001
// reaches it as a preview of its start.
const claudeHookContextUnits = 10_000

// Receipt (2.1.354): ${CLAUDE_PROJECT_DIR} in a hook's args became the folder, and a hook with either of the others added
// nothing. ${HOME} and $CLAUDE_PROJECT_DIR arrived as written.
var claudePlaceholder = regexp.MustCompile(`\$\{CLAUDE_(PROJECT_DIR|PLUGIN_ROOT|PLUGIN_DATA)\}`)

// ClaudeSubagentContext runs the SubagentStart hooks in settings, the value of a claude's --settings, for a subagent of
// agentType, and returns what each adds to the subagent's first request.
func ClaudeSubagentContext(t testing.TB, settings, agentType string) []string {
	t.Helper()
	set, err := claudeHooks(settings, t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	var added []string
	for _, group := range set.groups["SubagentStart"] {
		if !matcherMatches(group.Matcher, agentType) {
			continue
		}
		for _, hook := range group.Hooks {
			if slices.ContainsFunc(hook.Args, claudePlaceholder.MatchString) {
				t.Fatalf("SubagentStart hook args %q hold a placeholder, which Claude Code expands or drops the hook for", hook.Args)
			}
			out, err := set.exec(hook, []byte(`{"hook_event_name":"SubagentStart"}`))
			if err != nil {
				t.Fatalf("SubagentStart hook %q: %v", hook.Command, err)
			}
			var answer struct {
				Output struct {
					Event   string `json:"hookEventName"`
					Context string `json:"additionalContext"`
				} `json:"hookSpecificOutput"`
			}
			if err := json.Unmarshal(out, &answer); err != nil || answer.Output.Event != "SubagentStart" {
				t.Fatalf("SubagentStart hook %q answered %s (%v), want a SubagentStart output", hook.Command, out, err)
			}
			if units := len(utf16.Encode([]rune(answer.Output.Context))); units > claudeHookContextUnits {
				t.Fatalf("a SubagentStart hook adds %d UTF-16 units, and Claude Code passes on %d whole", units, claudeHookContextUnits)
			}
			added = append(added, answer.Output.Context)
		}
	}
	return added
}

func killedBySessionTeardown(err error) (syscall.Signal, bool) {
	var exit *exec.ExitError
	if !errors.As(err, &exit) {
		return 0, false
	}
	status, ok := exit.Sys().(syscall.WaitStatus)
	if !ok || !status.Signaled() {
		return 0, false
	}
	switch sig := status.Signal(); sig {
	case syscall.SIGTERM, syscall.SIGKILL:
		return sig, true
	default:
		return 0, false
	}
}

func dieWithTheSessionBeingTornDown(sig syscall.Signal) {
	os.Exit(signalExitBase + int(sig))
}

var matcherOfAllButOne = regexp.MustCompile(`^\^\(\?!(\w+)\$\)$`)

func matcherMatches(matcher, target string) bool {
	matcher = strings.TrimSpace(matcher)
	if but := matcherOfAllButOne.FindStringSubmatch(matcher); but != nil {
		return target != but[1]
	}
	if matcher == "" || matcher == "*" || target == "" {
		return true
	}
	pattern, err := regexp.Compile("^(?:" + matcher + ")$")
	return err == nil && pattern.MatchString(target)
}

type claudeSettings struct {
	Hooks map[string][]hookGroup `json:"hooks"`
	Env   map[string]string      `json:"env"`
}

func claudeHooks(raw, cwd string) (hookSet, error) {
	if strings.TrimSpace(raw) == "" {
		return hookSet{}, errors.New("claude launched without --settings")
	}
	var settings claudeSettings
	if err := json.Unmarshal([]byte(raw), &settings); err != nil {
		return hookSet{}, fmt.Errorf("decode --settings: %w", err)
	}
	env := os.Environ()
	for key, value := range settings.Env {
		env = withEnv(env, key, value)
	}
	return hookSet{groups: settings.Hooks, env: env, cwd: cwd}, nil
}

var codexHookEnvFromPolicyOnly = []string{"ATTN_TERMINAL_ID", "ATTN_SESSION_ID", "ATTN_SOCKET_PATH"}

type codexConfig struct {
	Features struct {
		Hooks bool `json:"hooks"`
	} `json:"features"`
	ShellEnvironmentPolicy struct {
		Set map[string]string `json:"set"`
	} `json:"shell_environment_policy"`
	Hooks map[string]json.RawMessage `json:"hooks"`
}

func codexHooks(overrides []string, cwd string) (hookSet, error) {
	merged := map[string]any{}
	for _, override := range overrides {
		key, value, ok := strings.Cut(override, "=")
		if !ok {
			return hookSet{}, fmt.Errorf("-c %q is not key=value", override)
		}
		var doc map[string]any
		if _, err := toml.Decode(key+" = "+value, &doc); err != nil {
			doc = map[string]any{}
			if _, err := toml.Decode(key+" = "+tomlString(value), &doc); err != nil {
				return hookSet{}, fmt.Errorf("-c %q: %w", override, err)
			}
		}
		mergeTables(merged, doc)
	}
	raw, err := json.Marshal(merged)
	if err != nil {
		return hookSet{}, err
	}
	var cfg codexConfig
	if err := json.Unmarshal(raw, &cfg); err != nil {
		return hookSet{}, fmt.Errorf("decode -c overrides: %w", err)
	}
	env := os.Environ()
	for _, key := range codexHookEnvFromPolicyOnly {
		env = withoutEnv(env, key)
	}
	for key, value := range cfg.ShellEnvironmentPolicy.Set {
		env = withEnv(env, key, value)
	}
	set := hookSet{groups: map[string][]hookGroup{}, env: env, cwd: cwd}
	if !cfg.Features.Hooks {
		return set, nil
	}
	for event, groups := range cfg.Hooks {
		var decoded []hookGroup
		if json.Unmarshal(groups, &decoded) == nil {
			set.groups[event] = decoded
		}
	}
	return set, nil
}

func tomlString(value string) string {
	encoded, _ := json.Marshal(value)
	return string(encoded)
}

func mergeTables(dst, src map[string]any) {
	for key, value := range src {
		if table, ok := value.(map[string]any); ok {
			if existing, ok := dst[key].(map[string]any); ok {
				mergeTables(existing, table)
				continue
			}
		}
		dst[key] = value
	}
}

func withEnv(env []string, key, value string) []string {
	return append(withoutEnv(env, key), key+"="+value)
}

func withoutEnv(env []string, key string) []string {
	return slices.DeleteFunc(slices.Clone(env), func(entry string) bool { return strings.HasPrefix(entry, key+"=") })
}
