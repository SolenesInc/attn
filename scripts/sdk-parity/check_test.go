package main

import (
	"errors"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestDiffDeclarationsSeparatesAPISurfaceFindingsFromNestedChanges(t *testing.T) {
	committed := []sdkparity.ManifestRow{
		{ID: "member:Options.model", Kind: "property", Hash: "h1"},
		{ID: "member:Options.systemPrompt.append", Kind: "property", Hash: "h2"},
		{ID: "member:Query.interrupt", Kind: "method", Hash: "h3"},
		{ID: "export:query", Kind: "function", Hash: "h4"},
		{ID: "export:Options", Kind: "type", Hash: "h5"},
		{ID: "enum:HookEvent=Stop", Kind: "literal", Hash: "h6"},
		{ID: "wire.control_request:interrupt", Kind: "control_request", Hash: "h7"},
		{ID: "wire.stdout:assistant", Kind: "stdout", Hash: "h8"},
		{ID: "member:Settings.autoCompactEnabled", Kind: "property", Hash: "h9"},
		{ID: "meta:claudeCodeVersion", Kind: "meta", Hash: "m1"},
		{ID: "changelog:0.3.356#1", Kind: "changelog", Hash: "c1"},
	}
	candidate := []sdkparity.ManifestRow{
		{ID: "member:Options.model", Kind: "property", Hash: "h1-changed"},
		{ID: "member:Options.example", Kind: "property", Hash: "new1"},
		{ID: "member:Options.systemPrompt.append", Kind: "property", Hash: "h2"},
		{ID: "member:Options.systemPrompt.extra", Kind: "property", Hash: "new2"},
		{ID: "member:Query.interrupt", Kind: "method", Hash: "h3"},
		{ID: "member:Query.newMethod", Kind: "method", Hash: "new9"},
		{ID: "member:Query.interrupt.nested", Kind: "property", Hash: "new10"},
		{ID: "export:query", Kind: "function", Hash: "h4"},
		{ID: "export:newHelper", Kind: "function", Hash: "new3"},
		{ID: "export:Options", Kind: "type", Hash: "h5"},
		{ID: "export:SomeType", Kind: "type", Hash: "new4"},
		{ID: "enum:HookEvent=Stop", Kind: "literal", Hash: "h6"},
		{ID: "enum:HookEvent=NewHook", Kind: "literal", Hash: "new5"},
		{ID: "wire.control_request:new_req", Kind: "control_request", Hash: "new6"},
		{ID: "wire.stdout:assistant", Kind: "stdout", Hash: "h8"},
		{ID: "wire.stdout:system/new_msg", Kind: "stdout", Hash: "new7"},
		{ID: "member:Settings.autoCompactEnabled", Kind: "property", Hash: "h9"},
		{ID: "member:Settings.newSetting", Kind: "property", Hash: "new8"},
	}
	findings, other := diffDeclarations(committed, candidate)
	var keys []string
	for _, f := range findings {
		keys = append(keys, f.Key)
	}
	wantKeys := []string{
		"api:added:enum:HookEvent=NewHook",
		"api:added:export:newHelper",
		"api:added:member:Options.example",
		"api:added:member:Query.newMethod",
		"api:removed:wire.control_request:interrupt",
		"api:added:wire.control_request:new_req",
		"api:added:wire.stdout:system/new_msg",
	}
	slices.Sort(wantKeys)
	slices.Sort(keys)
	if !slices.Equal(keys, wantKeys) {
		t.Fatalf("findings = %v, want %v", keys, wantKeys)
	}
	wantOther := []string{
		"added export:SomeType",
		"changed member:Options.model",
		"added member:Options.systemPrompt.extra",
		"added member:Query.interrupt.nested",
		"added member:Settings.newSetting",
	}
	if !slices.Equal(other, wantOther) {
		t.Fatalf("other = %v, want %v", other, wantOther)
	}
}

func TestEvaluateCheckFindingsDeduplicatesAcrossRepeatedRuns(t *testing.T) {
	f1 := []checkFinding{{Key: "scenario:settings/sandbox-merge-ask"}}
	f12 := []checkFinding{{Key: "scenario:settings/sandbox-merge-ask"}, {Key: "api:added:member:Options.x"}}

	hasNew, keys := evaluateCheckFindings("0.3.356", nil, checkState{})
	if hasNew || len(keys) != 0 {
		t.Fatalf("empty findings: hasNew=%v keys=%v, want false []", hasNew, keys)
	}

	hasNew, keys = evaluateCheckFindings("0.3.356", f1, checkState{Pin: "0.3.356"})
	if !hasNew {
		t.Fatal("first finding should be new")
	}

	prior := checkState{Pin: "0.3.356", Findings: keys, OldestDesktopSDK: "0.3.280"}
	hasNew, _ = evaluateCheckFindings("0.3.356", f1, prior)
	if hasNew {
		t.Fatal("same findings on the same pin should not be new")
	}

	hasNew, _ = evaluateCheckFindings("0.3.356", f12, prior)
	if !hasNew {
		t.Fatal("an added finding should be new")
	}

	hasNew, _ = evaluateCheckFindings("0.3.358", f1, prior)
	if !hasNew {
		t.Fatal("findings after the pin moved should be new")
	}
}

func TestOldestSDKFindingsOnlyTriggerOnMoveOrPinBelow(t *testing.T) {
	cli := installedCLIVersion{CLI: "2.1.358", OldestDesktopSDK: "0.3.280"}
	if got := oldestSDKFindings("0.3.356", cli, ""); len(got) != 0 {
		t.Fatalf("first run with pin above oldest should have no finding, got %v", got)
	}
	if got := oldestSDKFindings("0.3.356", cli, "0.3.280"); len(got) != 0 {
		t.Fatalf("unchanged oldest should have no finding, got %v", got)
	}
	moved := oldestSDKFindings("0.3.356", installedCLIVersion{CLI: "2.1.365", OldestDesktopSDK: "0.3.300"}, "0.3.280")
	if len(moved) != 1 || moved[0].Key != "oldest-sdk:moved:0.3.300" {
		t.Fatalf("moved oldest = %v, want oldest-sdk:moved:0.3.300", moved)
	}
	below := oldestSDKFindings("0.3.279", cli, "0.3.280")
	if len(below) != 1 || below[0].Key != "oldest-sdk:pin-below:0.3.280" {
		t.Fatalf("pin below oldest = %v, want oldest-sdk:pin-below:0.3.280", below)
	}
}

func TestConfirmReplayFindingsFiltersOneOffDiffs(t *testing.T) {
	diff := []sdkparity.Difference{{Channel: sdkparity.ChannelArgv, Detail: "argv differs"}}
	first := []replayOutcome{
		{name: "turns/plain-turn"},
		{name: "settings/startup-settings-unconfirmed", diffs: diff},
		{name: "settings/sandbox-merge-ask", diffs: diff},
		{name: "lifecycle/broken", err: errors.New("boom")},
	}
	second := []replayOutcome{
		{name: "settings/startup-settings-unconfirmed"},
		{name: "settings/sandbox-merge-ask", diffs: diff},
		{name: "lifecycle/broken", err: errors.New("boom again")},
	}
	confirmed, transient := confirmReplayFindings(first, second)
	if !slices.Equal(transient, []string{"settings/startup-settings-unconfirmed"}) {
		t.Fatalf("transient = %v, want [settings/startup-settings-unconfirmed]", transient)
	}
	var names []string
	for _, o := range confirmed {
		names = append(names, o.name)
	}
	want := []string{"settings/sandbox-merge-ask", "lifecycle/broken"}
	if !slices.Equal(names, want) {
		t.Fatalf("confirmed = %v, want %v", names, want)
	}
	if confirmed[1].err == nil || confirmed[1].err.Error() != "boom again" {
		t.Fatalf("confirmed error = %v, want rerun error", confirmed[1].err)
	}
}
