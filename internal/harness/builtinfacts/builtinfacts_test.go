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
	script := string(raw)

	for _, id := range builtinfacts.IDs() {
		for _, kind := range harness.Kinds {
			facts, ok := builtinfacts.Adapter(id, kind)
			if !ok || facts.Executable.Env == "" {
				continue
			}
			want := facts.Executable.Env + "="
			count := strings.Count(script, want)
			if count == 0 {
				t.Errorf("%s does not set %s for built-in %s (%s)", path, facts.Executable.Env, id, kind)
			}
			if count > 1 {
				t.Errorf("%s sets %s %d times; remove the duplicate override", path, facts.Executable.Env, count)
			}
		}
	}

	for _, caller := range builtinfacts.CallerEnvs() {
		for _, key := range []string{caller.Scope, caller.Conversation} {
			if !strings.Contains(script, key) {
				t.Errorf("%s does not unset server caller env %s", path, key)
			}
		}
	}
}
