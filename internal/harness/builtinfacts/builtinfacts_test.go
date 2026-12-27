package builtinfacts_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
)

func TestDriveAttnWriteEnvCoversEveryBuiltinHarnessAndCallerVar(t *testing.T) {
	path := filepath.Join("..", "..", "..", ".agents", "skills", "drive-attn", "scripts", "write-env.sh")
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	exported := map[string]int{}
	unset := map[string]bool{}
	for _, line := range strings.Split(string(raw), "\n") {
		trimmed := strings.TrimSpace(line)
		switch {
		case strings.HasPrefix(trimmed, "export "):
			for _, field := range strings.Fields(strings.TrimPrefix(trimmed, "export ")) {
				if name, _, ok := strings.Cut(field, "="); ok {
					exported[name]++
				}
			}
		case strings.HasPrefix(trimmed, "unset "):
			for _, field := range strings.Fields(strings.TrimPrefix(trimmed, "unset ")) {
				unset[field] = true
			}
		}
	}

	for _, id := range builtinfacts.IDs() {
		for _, kind := range []harness.Kind{harness.Chat, harness.Terminal} {
			facts, ok := builtinfacts.Adapter(id, kind)
			if !ok || facts.Executable.Env == "" {
				continue
			}
			count := exported[facts.Executable.Env]
			if count == 0 {
				t.Errorf("%s does not export %s for built-in %s (%s)", path, facts.Executable.Env, id, kind)
			}
			if count > 1 {
				t.Errorf("%s exports %s %d times; remove the duplicate override", path, facts.Executable.Env, count)
			}
		}
	}

	for _, caller := range builtinfacts.CallerEnvs() {
		for _, key := range []string{caller.Scope, caller.Conversation} {
			if !unset[key] {
				t.Errorf("%s does not unset server caller env %s", path, key)
			}
		}
	}
}
