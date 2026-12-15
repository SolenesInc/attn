package main

import (
	"path/filepath"
	"strings"
	"testing"
)

func TestTheLintRefusesEachDirectoryDecisionMadeOutsideTheCheckoutPackage(t *testing.T) {
	root, err := filepath.Abs(filepath.Join("testdata", "fixture"))
	if err != nil {
		t.Fatal(err)
	}
	violations, err := remotePathViolations(root, nil)
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]string{
		"refuseMissingInspection":      "decides from protocol.CheckoutInspection.Exists",
		"refuseFileInspection":         "decides from protocol.CheckoutInspection.IsDirectory",
		"refuseThroughAlias":           "aliases os.Stat",
		"refuseStatOfSessionDirectory": "passes protocol.Session.Directory to os.Stat",
		"guessMissing":                 "sets ConversationRef.DirMissing without a checkout.Verdict",
		"reuseCallerCwd":               "sets SpawnOptions.CWD from a path no checkout.Ready verified",
		"statLaunchCwd":                "passes ptybackend.SpawnOptions.CWD to os.Stat",
		"statInspectedCwd":             "passes protocol.CheckoutInspection.Cwd to os.Stat",
		"statConversationDir":          "passes harness.ConversationRef.Dir to os.Stat",
		"statSpawnCwd":                 "passes protocol.SpawnSessionMessage.Cwd to os.Stat",
		"spawnInCallerCwd":             "sets SpawnOptions.CWD from a path no checkout.Ready verified",
		"admitUnchecked":               "takes a directory through checkout.AdmitRecorded, which checks nothing",
		"readyUnchecked":               "takes a directory through checkout.ChatDirectory, which checks nothing",
	}
	for fn, rule := range want {
		found := false
		for _, v := range violations {
			if strings.Contains(v, " in "+fn+": ") && strings.Contains(v, rule) {
				found = true
			}
		}
		if !found {
			t.Errorf("%s: no violation %q; got:\n%s", fn, rule, strings.Join(violations, "\n"))
		}
	}
	for _, v := range violations {
		if !strings.Contains(v, filepath.Join("internal", "daemon", "bad.go")) {
			t.Errorf("violation outside bad.go: %s", v)
		}
	}
	if len(violations) != len(want) {
		t.Errorf("got %d violations, want %d:\n%s", len(violations), len(want), strings.Join(violations, "\n"))
	}
}
