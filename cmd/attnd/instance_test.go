package main

import (
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
)

func TestCleanPlan(t *testing.T) {
	tests := []struct {
		name      string
		args      []string
		wantName  string
		wantForce bool
		wantErr   bool
	}{
		{name: "named instance", args: []string{"agent7"}, wantName: "agent7"},
		{name: "named instance uppercase normalizes", args: []string{"Agent7"}, wantName: "agent7"},
		{name: "dev is a normal named instance", args: []string{"dev"}, wantName: "dev"},
		{name: "force flag captured", args: []string{"agent7", "--force"}, wantName: "agent7", wantForce: true},
		{name: "force short flag", args: []string{"-f", "agent7"}, wantName: "agent7", wantForce: true},

		{name: "no name", args: nil, wantErr: true},
		{name: "default refused without force", args: []string{"default"}, wantErr: true},
		{name: "default allowed with force", args: []string{"default", "--force"}, wantName: "", wantForce: true},

		{name: "unknown flag", args: []string{"--nope", "agent7"}, wantErr: true},
		{name: "two names", args: []string{"a", "b"}, wantErr: true},
		{name: "invalid name", args: []string{"bad name"}, wantErr: true},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			gotName, gotForce, err := cleanPlan(tc.args)
			if tc.wantErr {
				if err == nil {
					t.Fatalf("cleanPlan(%q) = (%q,%v,nil), want error", tc.args, gotName, gotForce)
				}
				return
			}
			if err != nil {
				t.Fatalf("cleanPlan(%q) unexpected error: %v", tc.args, err)
			}
			if gotName != tc.wantName || gotForce != tc.wantForce {
				t.Fatalf("cleanPlan(%q) = (%q,%v), want (%q,%v)", tc.args, gotName, gotForce, tc.wantName, tc.wantForce)
			}
		})
	}
}

func TestStopAppPlan(t *testing.T) {
	tests := []struct {
		name     string
		selected string
		args     []string
		wantName string
		wantErr  bool
	}{
		{name: "active named instance", selected: "agent7", wantName: "agent7"},
		{name: "named instance over the active production instance", args: []string{"--instance", "Agent7"}, wantName: "agent7"},

		{name: "no instance selected refused without force", wantErr: true},
		{name: "default selected by the environment refused without force", selected: "default", wantErr: true},
		{name: "default named refused without force", selected: "agent7", args: []string{"--instance", "default"}, wantErr: true},
		{name: "empty name refused without force", selected: "agent7", args: []string{"--instance", ""}, wantErr: true},

		{name: "no instance selected allowed with force", args: []string{"--force"}},
		{name: "default selected by the environment allowed with force", selected: "default", args: []string{"-f"}},
		{name: "empty name allowed with force", selected: "agent7", args: []string{"--instance", "", "--force"}},

		{name: "unknown flag", selected: "agent7", args: []string{"--nope"}, wantErr: true},
		{name: "instance flag without a value", selected: "agent7", args: []string{"--instance"}, wantErr: true},
		{name: "invalid name", args: []string{"--instance", "bad name"}, wantErr: true},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("ATTN_INSTANCE", tc.selected)
			t.Setenv("ATTN_HARNESS_INSTANCE", "agent8")
			got, err := stopAppPlan(tc.args)
			if tc.wantErr {
				if err == nil {
					t.Fatalf("stopAppPlan(%q) with ATTN_INSTANCE=%q = %q, want a refusal", tc.args, tc.selected, got)
				}
				return
			}
			if err != nil {
				t.Fatalf("stopAppPlan(%q) with ATTN_INSTANCE=%q unexpected error: %v", tc.args, tc.selected, err)
			}
			if got != tc.wantName {
				t.Fatalf("stopAppPlan(%q) with ATTN_INSTANCE=%q = %q, want %q", tc.args, tc.selected, got, tc.wantName)
			}
		})
	}
}

func TestRemoveAppLocalDataRemovesTheResolvedDir(t *testing.T) {
	dataHome := t.TempDir()
	t.Setenv("XDG_DATA_HOME", dataHome)

	r := resolveInstance("lx")
	if runtime.GOOS != "darwin" {
		if want := filepath.Join(dataHome, "com.attn.manager.lx"); r.AppLocalData != want {
			t.Fatalf("resolveInstance(lx).AppLocalData = %q, want %q", r.AppLocalData, want)
		}
	} else {
		r.AppLocalData = filepath.Join(dataHome, "com.attn.manager.lx")
	}

	if msg, err := removeAppLocalData(r); err != nil || !strings.HasPrefix(msg, "none (") {
		t.Fatalf("removeAppLocalData (absent) = (%q, %v), want a 'none' note", msg, err)
	}

	manifest := filepath.Join(r.AppLocalData, "debug", "ui-automation.json")
	if err := os.MkdirAll(filepath.Dir(manifest), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(manifest, []byte("{}"), 0o644); err != nil {
		t.Fatal(err)
	}

	msg, err := removeAppLocalData(r)
	if err != nil {
		t.Fatalf("removeAppLocalData: %v", err)
	}
	if !strings.HasPrefix(msg, "removed ") {
		t.Fatalf("removeAppLocalData = %q, want a 'removed' note", msg)
	}
	if _, err := os.Stat(r.AppLocalData); !os.IsNotExist(err) {
		t.Fatalf("stat %s after removal = %v, want it gone", r.AppLocalData, err)
	}
}

func TestStopInstanceDaemonStalePidNotSignaled(t *testing.T) {
	dir := t.TempDir()
	pidPath := filepath.Join(dir, "attn.pid")
	if err := os.WriteFile(pidPath, []byte(strconv.Itoa(1)), 0o644); err != nil {
		t.Fatal(err)
	}
	msg := stopInstanceDaemon(instanceResolved{DataDir: dir})
	if !strings.Contains(msg, "stale") {
		t.Fatalf("stopInstanceDaemon (unlocked pid file naming live pid 1) = %q, want a 'stale' skip (it must not signal pid 1)", msg)
	}
}

func TestSameExecutableAcceptsASymlinkedInstallRoot(t *testing.T) {
	realRoot := t.TempDir()
	linkRoot := filepath.Join(t.TempDir(), "share")
	if err := os.Symlink(realRoot, linkRoot); err != nil {
		t.Fatalf("symlink: %v", err)
	}
	t.Setenv("XDG_DATA_HOME", linkRoot)

	configured := config.AppExecutableInTree(filepath.Join(linkRoot, "attn-lx"))
	running := config.AppExecutableInTree(filepath.Join(realRoot, "attn-lx"))
	if err := os.MkdirAll(filepath.Dir(running), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := fakeagent.WriteExecutable(running, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}

	if !sameExecutable(running, configured) {
		t.Fatalf("sameExecutable(%s, %s) = false, want true", running, configured)
	}
	if sameExecutable(config.AppExecutableInTree(filepath.Join(realRoot, "attn-other")), configured) {
		t.Fatal("sameExecutable() matched another instance's install tree")
	}
}
