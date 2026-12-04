package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestHomePathFixIncludesProfileFlagOnlyWhenMultipleProfilesExist(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()

	gone := filepath.Join(w.Path("missing-cwd"))
	if err := os.MkdirAll(gone, 0o755); err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "Keel", protocol.CrewSetMessage{Cwd: protocol.Ptr(gone)})
	autoDir := filepath.Join(w.Path("missing-auto"))
	if err := os.MkdirAll(autoDir, 0o755); err != nil {
		t.Fatal(err)
	}
	def := "api_version: attn.dev/automations/v1alpha1\nname: Nightly\ntrigger: {type: manual}\nprompt: check\nlaunch: {driver: claude}\nlocation: {type: directory, path: " + autoDir + "}\n"
	applyAutomation(t, cli, def)
	if err := os.RemoveAll(gone); err != nil {
		t.Fatal(err)
	}
	if err := os.RemoveAll(autoDir); err != nil {
		t.Fatal(err)
	}

	single := testworld.Request(app, protocol.HomePathsMessage{Cmd: protocol.CmdHomePaths, RequestID: protocol.Ptr("single")},
		protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool { return protocol.Deref(m.RequestID) == "single" })
	var crewSingle, autoSingle string
	for _, p := range single.Paths {
		if p.Record == "crew" && p.Name == "Keel" && p.Field == "cwd" {
			crewSingle = p.Fix
		}
		if p.Record == "automation" && p.Name == "Nightly" && p.Field == "location.path" {
			autoSingle = p.Fix
		}
	}
	if crewSingle != "attn crew set Keel --cwd <folder>" {
		t.Fatalf("single-profile crew fix = %q, want %q", crewSingle, "attn crew set Keel --cwd <folder>")
	}
	if strings.Contains(autoSingle, "--profile") || !strings.HasPrefix(autoSingle, "attn automation set ") || !strings.HasSuffix(autoSingle, " --path location.path=<folder>") {
		t.Fatalf("single-profile automation fix = %q, want no --profile flag", autoSingle)
	}

	created := mustProfileRequest(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "second", Name: "Personal"}, "second")
	if created.Profile == nil {
		t.Fatalf("create second profile: %+v", created)
	}

	multi := testworld.Request(app, protocol.HomePathsMessage{Cmd: protocol.CmdHomePaths, RequestID: protocol.Ptr("multi")},
		protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool { return protocol.Deref(m.RequestID) == "multi" })
	var crewMulti, autoMulti string
	for _, p := range multi.Paths {
		if p.Record == "crew" && p.Name == "Keel" && p.Field == "cwd" {
			crewMulti = p.Fix
		}
		if p.Record == "automation" && p.Name == "Nightly" && p.Field == "location.path" {
			autoMulti = p.Fix
		}
	}
	if !strings.Contains(crewMulti, "attn crew set Keel --profile ") || !strings.HasSuffix(crewMulti, " --cwd <folder>") {
		t.Fatalf("multi-profile crew fix = %q, want --profile flag on attn crew set", crewMulti)
	}
	if !strings.Contains(autoMulti, " --profile ") || !strings.HasSuffix(autoMulti, " --path location.path=<folder>") {
		t.Fatalf("multi-profile automation fix = %q, want --profile flag on attn automation set", autoMulti)
	}
}

func TestHomeMoveRefusesConcurrentMoveAndRollback(t *testing.T) {
	w := newWorld(t)
	app := w.App()

	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "box", Destination: "box.example"})
	updated := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) > 0 })
	target := updated.Outposts[0].ID

	checking := w.PauseAt(pausepoint.HomeMoveChecking)
	app.Send(protocol.HomeMoveMessage{Cmd: protocol.CmdHomeMove, Machine: target, RequestID: protocol.Ptr("m1")})
	checking.Await()

	second := testworld.Request(app, protocol.HomeMoveMessage{Cmd: protocol.CmdHomeMove, Machine: target, RequestID: protocol.Ptr("m2")},
		protocol.EventHomeMoveResult, func(m protocol.HomeMoveResultMessage) bool { return m.RequestID == "m2" })
	if second.Success || !strings.Contains(protocol.Deref(second.Error), "already in progress") {
		t.Fatalf("concurrent move = %+v, want refusal while move is in flight", second)
	}

	rollback := testworld.Request(app, protocol.HomeMoveRollbackMessage{Cmd: protocol.CmdHomeMoveRollback, RequestID: protocol.Ptr("rb1")},
		protocol.EventHomeMoveResult, func(m protocol.HomeMoveResultMessage) bool { return m.RequestID == "rb1" })
	if rollback.Success || !strings.Contains(protocol.Deref(rollback.Error), "already in progress") {
		t.Fatalf("concurrent rollback = %+v, want refusal while move is in flight", rollback)
	}

	checking.Release()
	first := testworld.Await(app, protocol.EventHomeMoveResult, func(m protocol.HomeMoveResultMessage) bool { return m.RequestID == "m1" })
	if !first.Success || first.HomeMove == nil || first.HomeMove.Step != "refused" {
		t.Fatalf("first move after release = %+v, want refused (disconnected outpost)", first)
	}
}
