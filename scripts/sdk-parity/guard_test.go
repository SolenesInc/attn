package main

import (
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
	"github.com/victorarias/attn/internal/setting"
)

func TestTheGuardResolvesClaudeChatExecutableAsTheDaemonDoes(t *testing.T) {
	facts, ok := builtinfacts.Adapter(claudeHarness, harness.Chat)
	if !ok {
		t.Fatal("attn has no Claude chat adapter")
	}
	exe := facts.Executable
	settingKey := setting.ChatExecutable.For(claudeHarness).Key
	bin := t.TempDir()
	executable := func(path, body string) string {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := fakeagent.WriteExecutable(path, []byte("#!/bin/sh\n"+body), 0o755); err != nil {
			t.Fatal(err)
		}
		return path
	}
	configured := executable(filepath.Join(t.TempDir(), "configured-claude"), "")
	fromEnv := executable(filepath.Join(t.TempDir(), "env-claude"), "")
	onPath := filepath.Join(bin, exe.Default)
	fakeAttn := filepath.Join(bin, "attn")
	for name, c := range map[string]struct {
		configured, env string
		defaultOnPath   bool
		want            string
	}{
		"the setting":                      {configured: configured, env: fromEnv, defaultOnPath: true, want: configured},
		"the environment, with no setting": {env: fromEnv, defaultOnPath: true, want: fromEnv},
		"the default on PATH":              {defaultOnPath: true, want: onPath},
		"nothing on PATH":                  {},
	} {
		t.Run(name, func(t *testing.T) {
			_ = os.Remove(onPath)
			if c.defaultOnPath {
				executable(onPath, "")
			}
			executable(fakeAttn, fmt.Sprintf("if [ \"$*\" != \"settings get %s\" ]; then echo \"unexpected args: $*\" >&2; exit 2; fi\nprintf '%%s\\n' %q\n", settingKey, c.configured))
			t.Setenv("PATH", bin)
			if exe.Env != "" {
				t.Setenv(exe.Env, c.env)
			}
			got, err := chatExecutable()
			if c.want == "" {
				if err == nil {
					t.Fatalf("resolved %s with nothing to run", got)
				}
				return
			}
			if err != nil || got != c.want {
				t.Fatalf("resolved %q (%v), want %q", got, err, c.want)
			}
		})
	}
}
