package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/testworld"
)

func TestTheCLIPrintsTheModuleGuideAndItsTypes(t *testing.T) {
	s := testworld.NewStack(t)
	s.Start()
	setSetting(t, s.App(), "modules_enabled", "true")
	for args, want := range map[string]string{"module guide": "# Modules", "module guide board": "# Draw on the user's Board", "module guide types": "export type Session = {"} {
		read := s.Attn(strings.Fields(args)...)
		if read.Code != 0 || !strings.Contains(read.Stdout, want) {
			t.Errorf("attn %s = %d, stdout %.200q, stderr %q; want %q", args, read.Code, read.Stdout, read.Stderr, want)
		}
	}
}
