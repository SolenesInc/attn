package claude

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

func TestDiscoveryListsTheCatalogOfTheHeadlessDiscoveryRecording(t *testing.T) {
	cli := newStandIn(t)
	cli.play(t, discoveryAnsweringGetSettings(t))
	h := newClaudeHarness(cli.host("CLAUDECODE=1", "CLAUDE_CODE_ENTRYPOINT=cli", "CLAUDE_CODE_SESSION_ID=parent-session"))
	models, err := h.Models(context.Background(), "", false)
	if err != nil {
		t.Fatal(err)
	}
	type row struct {
		ID, Name, AliasOf, DefaultEffort string
		Default                          bool
		Support                          protocol.ModelCapabilitySupport
		Levels                           []string
	}
	every := []string{"low", "medium", "high", "xhigh", "max"}
	want := []row{
		{ID: "default", Name: "Default (recommended)", AliasOf: "opus", DefaultEffort: "medium", Support: protocol.ModelCapabilitySupportSupported, Levels: every},
		{ID: "opus", Name: "Opus", DefaultEffort: "medium", Default: true, Support: protocol.ModelCapabilitySupportSupported, Levels: every},
		{ID: "fable", Name: "Fable", DefaultEffort: "medium", Support: protocol.ModelCapabilitySupportSupported, Levels: every},
		{ID: "sonnet", Name: "Sonnet", DefaultEffort: "medium", Support: protocol.ModelCapabilitySupportSupported, Levels: every},
		{ID: "haiku", Name: "Haiku", DefaultEffort: "medium", Support: protocol.ModelCapabilitySupportSupported, Levels: every},
	}
	var got []row
	for _, m := range models.List {
		got = append(got, row{ID: m.ID, Name: m.Name, AliasOf: protocol.Deref(m.AliasOf), DefaultEffort: protocol.Deref(m.DefaultEffort), Default: protocol.Deref(m.Default), Support: m.EffortSupport, Levels: m.EffortLevels})
	}
	if !slices.EqualFunc(got, want, func(a, b row) bool {
		return a.ID == b.ID && a.Name == b.Name && a.AliasOf == b.AliasOf && a.DefaultEffort == b.DefaultEffort && a.Default == b.Default && a.Support == b.Support && slices.Equal(a.Levels, b.Levels)
	}) {
		t.Errorf("catalog = %+v\nwant %+v", got, want)
	}
	spawn, wire := cli.process(t)
	if slices.Contains(spawn.Argv, "--print") {
		t.Errorf("discovery passed --print: %q", spawn.Argv)
	}
	for _, kv := range []string{"CLAUDE_CODE_ENTRYPOINT=attn", "CLAUDE_CODE_ARTIFACT=0", "CLAUDE_AGENT_SDK_VERSION=" + claudesdk.Pinned.SDK} {
		if !slices.Contains(spawn.Env, kv) {
			t.Errorf("discovery's env lacks %s", kv)
		}
	}
	for _, kv := range spawn.Env {
		if name, _, _ := strings.Cut(kv, "="); slices.Contains([]string{"CLAUDECODE", "CLAUDE_CODE_SESSION_ID"}, name) {
			t.Errorf("discovery's env keeps the parent session's %s", kv)
		}
	}
	if exit := wire[len(wire)-1]; exit.Dir != sdkparity.DirExit || exit.Code == nil || *exit.Code != 0 {
		t.Errorf("the player ended with %+v, want exit 0 after the recorded initialize, get_settings and stdin end", exit)
	}
	if reason, want := h.Health(context.Background()).Reason, cli.verified(claudesdk.Pinned.CLI); reason != want {
		t.Errorf("Health reason = %q for the pinned CLI, want %q", reason, want)
	}
}

func TestHealthShowsACLIBelowTheFloorUntilClaudeUpdates(t *testing.T) {
	cli := newStandIn(t)
	pinned := cli.installed(t)
	cli.update(t, copyOf(t, pinned))
	cli.script(t, `[
		{"expect": "control_request/initialize"},
		{"answer": {"type": "control_response", "response": {"subtype": "success", "request_id": "", "response": {"claude_code_version": "1.0.0", "models": []}}}},
		{"expect": "control_request/get_settings"},
		{"answer": {"type": "control_response", "response": {"subtype": "success", "request_id": "", "response": {"applied": {"model": "claude-opus-5-5", "effort": "medium"}}}}}
	]`)
	h := newClaudeHarness(cli.host())
	_, err := h.Models(context.Background(), "", false)
	var old *claudesdk.TooOldError
	if !errors.As(err, &old) || old.Found != "1.0.0" || old.Floor != claudesdk.Floor {
		t.Fatalf("discovery on Claude Code 1.0.0 failed with %v, want a TooOldError against the floor %s", err, claudesdk.Floor)
	}
	_, wire := cli.process(t)
	var sent []string
	for _, e := range wire {
		if e.Dir == sdkparity.DirIn {
			sent = append(sent, sdkparity.FrameKind(e.Line))
		}
	}
	if !slices.Equal(sent, []string{"control_request/initialize"}) {
		t.Errorf("discovery wrote %v to the refused CLI, want only initialize", sent)
	}
	health := h.Health(context.Background())
	if health.Installation != harness.Installed || health.Reason != old.Error() {
		t.Errorf("Health = %+v, want installed with %q", health, old.Error())
	}
	cli.update(t, pinned)
	if health := h.Health(context.Background()); health.Installation != harness.Installed || health.Reason != "" {
		t.Errorf("Health after claude update = %+v, want installed with no reason until discovery reads the new CLI", health)
	}
	cli.play(t, discoveryAnsweringGetSettings(t))
	if _, err := h.Models(context.Background(), "", false); err != nil {
		t.Fatal(err)
	}
	if reason, want := h.Health(context.Background()).Reason, cli.verified(claudesdk.Pinned.CLI); reason != want {
		t.Errorf("Health reason = %q after discovery found the pinned CLI, want %q", reason, want)
	}
}

// discoveryAnsweringGetSettings is the headless/discovery recording with the pinned CLI's answer to get_settings
// (fixture control/get-settings) placed before its stdin end: the reference never sends get_settings, and
// Query.Settings, the attn addition discovery calls, sends it there.
func discoveryAnsweringGetSettings(t *testing.T) sdkparity.Recording {
	t.Helper()
	rec, err := sdkparity.ReadRecording(corpus.FS, "recordings/headless/discovery")
	if err != nil {
		t.Fatal(err)
	}
	fixture, err := sdkparity.ReadRecording(corpus.FS, "fixtures/control/get-settings")
	if err != nil {
		t.Fatal(err)
	}
	settings := slices.IndexFunc(fixture.Wire, func(e sdkparity.WireEvent) bool {
		return e.Dir == sdkparity.DirIn && sdkparity.FrameKind(e.Line) == "control_request/get_settings"
	})
	end := slices.IndexFunc(rec.Wire, func(e sdkparity.WireEvent) bool { return e.Dir == sdkparity.DirStdinEnd })
	if settings < 0 || end < 0 {
		t.Fatal("the recordings lack the get_settings exchange or the stdin end")
	}
	rec.Wire = slices.Concat(rec.Wire[:end], fixture.Wire[settings:settings+2], rec.Wire[end:])
	for i := range rec.Wire {
		rec.Wire[i].Seq = i + 1
	}
	return rec
}

// standIn is claude in its own bin folder: this test binary run as the player or the scripted CLI, writing its
// process logs to tap.
type standIn struct {
	root, bin, tap string
}

func newStandIn(t *testing.T) *standIn {
	t.Helper()
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	root := t.TempDir()
	s := &standIn{root: root, bin: filepath.Join(root, "bin")}
	if err := os.MkdirAll(s.bin, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(self, filepath.Join(s.bin, "claude")); err != nil {
		t.Fatal(err)
	}
	return s
}

func (s *standIn) installed(t *testing.T) string {
	t.Helper()
	target, err := os.Readlink(filepath.Join(s.bin, "claude"))
	if err != nil {
		t.Fatal(err)
	}
	return target
}

// update points claude at target, as an install's update swaps its link.
func (s *standIn) update(t *testing.T, target string) {
	t.Helper()
	link := filepath.Join(s.bin, "claude")
	if err := os.Symlink(target, link+".next"); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(link+".next", link); err != nil {
		t.Fatal(err)
	}
}

func (s *standIn) verified(version string) string {
	return filepath.Join(s.bin, "claude") + " is Claude Code " + version + "; attn drives Claude Code " + claudesdk.Floor + " or newer and verified Claude Code " + claudesdk.Pinned.CLI + " with Agent SDK " + claudesdk.Pinned.SDK
}

func copyOf(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	copied := filepath.Join(t.TempDir(), filepath.Base(path))
	if err := fakeagent.WriteExecutable(copied, data, 0o755); err != nil {
		t.Fatal(err)
	}
	return copied
}

func (s *standIn) play(t *testing.T, rec sdkparity.Recording) {
	t.Helper()
	dir := filepath.Join(s.root, "recording")
	if err := rec.Write(dir); err != nil {
		t.Fatal(err)
	}
	scenario, err := filepath.Abs("../../../sdkparity/corpus/scenarios/headless/discovery.json")
	if err != nil {
		t.Fatal(err)
	}
	s.configure(t, fakeagent.ClaudeStream{Scenario: scenario, Recording: dir})
}

func (s *standIn) script(t *testing.T, steps string) {
	t.Helper()
	scenario := filepath.Join(s.root, "headless", "scripted.json")
	if err := os.MkdirAll(filepath.Dir(scenario), 0o755); err != nil {
		t.Fatal(err)
	}
	content := `{"queries": [{"entry": "startup", "prompt": "stream", "steps": [{"end": "close"}]}], "cli": ` + steps + `}`
	if err := os.WriteFile(scenario, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	s.configure(t, fakeagent.ClaudeStream{Scenario: scenario})
}

func (s *standIn) configure(t *testing.T, stream fakeagent.ClaudeStream) {
	t.Helper()
	s.tap = filepath.Join(t.TempDir(), "tap")
	if err := os.MkdirAll(s.tap, 0o755); err != nil {
		t.Fatal(err)
	}
	stream.Out = s.tap
	if err := fakeagent.WriteClaudeStream(s.bin, stream); err != nil {
		t.Fatal(err)
	}
}

func (s *standIn) process(t *testing.T) (sdkparity.ProcessSpawn, []sdkparity.WireEvent) {
	t.Helper()
	spawns, wires, err := sdkparity.ReadProcessLogs(s.tap)
	if err != nil {
		t.Fatal(err)
	}
	if len(spawns) != 1 {
		t.Fatalf("discovery started claude %d times, want once", len(spawns))
	}
	return spawns[0], wires[0]
}

func (s *standIn) host(loginEnv ...string) harness.Host {
	return standInHost{executable: filepath.Join(s.bin, "claude"), loginEnv: loginEnv}
}

type standInHost struct {
	harness.Host
	executable string
	loginEnv   []string
}

func (h standInHost) LoginEnv() []string { return h.loginEnv }

func (h standInHost) Executable(harness.ID, harness.Kind, harness.Executable, string) (string, error) {
	return h.executable, nil
}

func (h standInHost) ExecutableHealth(_ harness.ID, _ harness.Kind, _ harness.Executable, offered bool) harness.Health {
	return harness.Health{Installation: harness.Installed, Offered: offered, Executable: h.executable}
}
