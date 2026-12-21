package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestDaemonLintEnforcesGlobalBroadcastAllowanceAndProjectionScope(t *testing.T) {
	dir := t.TempDir()
	src := `package daemon

type hub struct{}
func (*hub) PublishGlobal(any) {}
func (*hub) PublishToProfile(string, any) {}
func (*hub) PublishPerProfile(func(string) (any, bool)) {}

type Daemon struct{ wsHub *hub }

func (d *Daemon) projectUnapprovedGlobal() {
	d.wsHub.PublishGlobal("leak")
}

func (d *Daemon) handleOutsideProjection() {
	d.wsHub.PublishToProfile("p1", "ok-if-in-project")
}

func (d *Daemon) projectProfileScoped() {
	d.wsHub.PublishToProfile("p1", "scoped")
	d.wsHub.PublishPerProfile(func(string) (any, bool) { return "scoped", true })
}
`
	if err := os.WriteFile(filepath.Join(dir, "sample.go"), []byte(src), 0o600); err != nil {
		t.Fatal(err)
	}
	violations, err := daemonViolations(dir)
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]string{
		"(*Daemon).projectUnapprovedGlobal": "uses wsHub.PublishGlobal without an explicit home/machine-global allowance",
		"(*Daemon).handleOutsideProjection": "broadcasts wire traffic outside a project* function",
	}
	for fn, rule := range want {
		found := false
		for _, v := range violations {
			if strings.Contains(v, " in "+fn+": ") && strings.Contains(v, rule) {
				found = true
			}
		}
		if !found {
			t.Errorf("%s: missing violation %q; got:\n%s", fn, rule, strings.Join(violations, "\n"))
		}
	}
	if len(violations) != len(want) {
		t.Errorf("got %d violations, want %d:\n%s", len(violations), len(want), strings.Join(violations, "\n"))
	}
}
