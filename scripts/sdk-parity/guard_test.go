package main

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
)

func TestTheGuardResolvesClaudeChatExecutableAsTheDaemonDoes(t *testing.T) {
	facts, ok := builtinfacts.Adapter(claudeHarness, harness.Chat)
	if !ok {
		t.Fatal("attn has no Claude chat adapter")
	}
	exe := facts.Executable
	bin, data := t.TempDir(), t.TempDir()
	executable := func(path string) string {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte("#!/bin/sh\n"), 0o755); err != nil {
			t.Fatal(err)
		}
		return path
	}
	configured := executable(filepath.Join(t.TempDir(), "configured-claude"))
	fromEnv := executable(filepath.Join(t.TempDir(), "env-claude"))
	onPath := filepath.Join(bin, exe.Default)
	own := harness.OwnProgram(data, claudeHarness, harness.Chat, exe)
	for name, c := range map[string]struct {
		configured, env string
		defaultOnPath   bool
		downloaded      bool
		want            string
	}{
		"the setting":                        {configured: configured, env: fromEnv, defaultOnPath: true, want: configured},
		"the environment, with no setting":   {env: fromEnv, defaultOnPath: true, want: fromEnv},
		"the default on PATH":                {defaultOnPath: true, downloaded: true, want: onPath},
		"attn's download, with none on PATH": {downloaded: exe.Own != "", want: map[bool]string{true: own}[exe.Own != ""]},
	} {
		t.Run(name, func(t *testing.T) {
			_ = os.Remove(onPath)
			_ = os.RemoveAll(filepath.Join(data, "programs"))
			if c.defaultOnPath {
				executable(onPath)
			}
			if c.downloaded {
				executable(own)
			}
			t.Setenv("PATH", bin)
			if exe.Env != "" {
				t.Setenv(exe.Env, c.env)
			}
			got, err := resolveChatExecutable(c.configured, data, exe)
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
