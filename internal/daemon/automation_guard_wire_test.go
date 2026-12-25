package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func TestAGuardedScheduleOnlyRunsForNewOutput(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	cli := w.Client()
	dir := w.Path("guarded")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	write := func(value string) {
		t.Helper()
		if err := os.WriteFile(filepath.Join(dir, "state.txt"), []byte(value), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	write(" red \n")
	spec := fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: Guarded
trigger:
  type: scheduled
  schedule: {cron: "@every 3s", time_zone: UTC}
  guard: 'if [ -f fail ]; then echo broken-guard >&2; exit 17; fi; cat state.txt'
  continuity: singleton
  catch_up: latest
prompt: Inspect the guard output.
launch: {driver: claude}
location: {type: directory, path: %q}
`, dir)
	id := applyAutomation(t, cli, spec).ID
	await := func(outcome string, minChecks int) (found protocol.AutomationDefinitionSummary) {
		t.Helper()
		w.tickSchedulesUntil("guard check "+outcome, func() bool {
			result, err := cli.AutomationDefinitions()
			if err != nil {
				t.Fatal(err)
			}
			for _, def := range result.Definitions {
				if def.ID == id && def.GuardCheck != nil && def.GuardCheck.Outcome == outcome && def.GuardCheck.ChecksSinceRun >= minChecks && (outcome != "launched" || def.LastRun != nil && def.LastRun.State == "delivered") {
					found = def
					return true
				}
			}
			return false
		})
		return found
	}
	first := await("launched", 0)
	runs := automationRuns(t, cli, id)
	if len(runs) != 1 {
		t.Fatalf("first output made %d runs, want one", len(runs))
	}
	agent := w.Launched(string(protocol.Deref(first.LastRun.SessionID)))
	inputPath := filepath.Join(w.Dir, "automation", "occurrences", runs[0].ID+".json")
	if prompt := agent.Prompted(); !strings.Contains(prompt, inputPath) {
		t.Fatalf("opening %q does not name input %s", prompt, inputPath)
	}
	checkInput := func(run protocol.AutomationRunSummary, want string) {
		t.Helper()
		raw, err := os.ReadFile(filepath.Join(w.Dir, "automation", "occurrences", run.ID+".json"))
		if err != nil {
			t.Fatal(err)
		}
		var input struct {
			GuardOutput string `json:"guard_output"`
		}
		if err := json.Unmarshal(raw, &input); err != nil {
			t.Fatal(err)
		}
		if input.GuardOutput != want {
			t.Fatalf("guard_output=%q, want %q", input.GuardOutput, want)
		}
	}
	checkInput(runs[0], "red")
	agent.Reply("Handled. <!-- attn:state=done -->")
	unchanged := await("unchanged", 1)
	if len(automationRuns(t, cli, id)) != 1 {
		t.Fatal("unchanged guard created a run")
	}
	write(" \n")
	empty := await("empty", unchanged.GuardCheck.ChecksSinceRun+1)
	if len(automationRuns(t, cli, id)) != 1 {
		t.Fatal("empty guard created a run")
	}
	write("red")
	await("launched", 0)
	runs = automationRuns(t, cli, id)
	if len(runs) != 2 {
		t.Fatalf("same output after empty made %d total runs, want two", len(runs))
	}
	checkInput(runs[0], "red")
	if err := os.WriteFile(filepath.Join(dir, "fail"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	failed := await("failed", 1)
	if detail := protocol.Deref(failed.GuardCheck.Detail); !strings.Contains(detail, "exit 17") || !strings.Contains(detail, "broken-guard") {
		t.Fatalf("failed check detail=%q", detail)
	}
	if len(automationRuns(t, cli, id)) != 2 {
		t.Fatal("failed guard created a run")
	}
	if err := os.Remove(filepath.Join(dir, "fail")); err != nil {
		t.Fatal(err)
	}
	await("unchanged", 2)
	write("blue")
	await("launched", 0)
	runs = automationRuns(t, cli, id)
	if len(runs) != 3 {
		t.Fatalf("new output made %d total runs, want three", len(runs))
	}
	checkInput(runs[0], "blue")
	if *runs[0].SessionID != *runs[1].SessionID || *runs[0].SessionID != *runs[2].SessionID {
		t.Fatal("guarded singleton did not keep its session")
	}
	t.Logf("red launched once; unchanged=%+v; empty=%+v; red launched again; failed=%+v; failure preserved red; blue launched with guard_output", *unchanged.GuardCheck, *empty.GuardCheck, *failed.GuardCheck)
	setAutomationEnabled(t, cli, id, false)
}

func TestAGuardedScheduleRetriesOutputWhoseRunFailed(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	spec := fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: %s
trigger:
  type: scheduled
  schedule: {cron: "@every 3s", time_zone: UTC}
  guard: printf retry-me
  continuity: singleton
  catch_up: latest
prompt: Inspect.
launch: {driver: claude}
location: {type: directory, path: %q}
`, strings.Repeat("x", 401), w.Dir)
	id := applyAutomation(t, cli, spec).ID
	var runs []protocol.AutomationRunSummary
	w.tickSchedulesUntil("two settled runs", func() bool {
		runs = automationRuns(t, cli, id)
		return len(runs) >= 2 && runs[0].State != "pending"
	})
	if runs[0].State != "failed" || runs[1].State != "failed" || runs[0].ID == runs[1].ID {
		t.Fatalf("same output after failed launch = %+v, want two failed attempts", runs)
	}
	t.Logf("same output retried after failed run: %s and %s", runs[1].ID, runs[0].ID)
	setAutomationEnabled(t, cli, id, false)
}

func TestAGuardRunsInTheDaemonsEnvironmentWhenTheLoginShellFails(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	shell := filepath.Join(w.Dir, "failing-login-shell")
	if err := fakeagent.WriteExecutable(shell, []byte("#!/bin/sh\nexit 1\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("SHELL", shell)
	w.start()
	cli := w.Client()
	id := applyAutomation(t, cli, fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: Guarded
trigger:
  type: scheduled
  schedule: {cron: "@every 3s", time_zone: UTC}
  guard: 'test -n "$HOME" && echo found'
  continuity: singleton
  catch_up: latest
prompt: Inspect.
launch: {driver: claude}
location: {type: directory, path: %q}
`, w.Dir)).ID
	var check protocol.AutomationGuardCheck
	w.tickSchedulesUntil("the guard's first check", func() bool {
		result, err := cli.AutomationDefinitions()
		if err != nil {
			t.Fatal(err)
		}
		for _, def := range result.Definitions {
			if def.ID == id && def.GuardCheck != nil {
				check = *def.GuardCheck
				return true
			}
		}
		return false
	})
	if check.Outcome != "launched" {
		t.Fatalf("the guard that reads $HOME came to %s: %s, want a run", check.Outcome, protocol.Deref(check.Detail))
	}
	setAutomationEnabled(t, cli, id, false)
}

func TestARunStartedByHandLeavesTheScheduleAlone(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	dir := w.Path("guarded")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	write := func(value string) {
		t.Helper()
		if err := os.WriteFile(filepath.Join(dir, "state.txt"), []byte(value), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	write("red")
	id := applyAutomation(t, cli, fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: Guarded
trigger:
  type: scheduled
  schedule: {cron: "@every 3s", time_zone: UTC}
  guard: 'touch checked; cat state.txt'
  continuity: singleton
  catch_up: latest
prompt: Inspect the guard output.
launch: {driver: claude}
location: {type: directory, path: %q}
`, dir)).ID
	delivered := func(run protocol.AutomationRunSummary) bool { return run.State == "delivered" }
	runByHand := func(requestID string) protocol.AutomationRunSummary {
		t.Helper()
		started, err := cli.AutomationRun(id, requestID, "")
		if err != nil {
			t.Fatalf("run %s: %v", requestID, err)
		}
		return awaitRunState(t, w, app, started.ID, delivered)
	}
	awaitCheck := func(outcome string) protocol.AutomationDefinitionSummary {
		t.Helper()
		var found protocol.AutomationDefinitionSummary
		w.tickSchedulesUntil("guard check "+outcome, func() bool {
			result, err := cli.AutomationDefinitions()
			if err != nil {
				t.Fatal(err)
			}
			for _, def := range result.Definitions {
				if def.ID == id && def.GuardCheck != nil && def.GuardCheck.Outcome == outcome && (outcome != "launched" || def.LastRun != nil && def.LastRun.State == "delivered") {
					found = def
					return true
				}
			}
			return false
		})
		return found
	}

	before := runByHand("before the schedule")
	if _, err := os.Stat(filepath.Join(dir, "checked")); !os.IsNotExist(err) {
		t.Errorf("the run started by hand ran the guard (stat: %v)", err)
	}
	result, err := cli.AutomationDefinitions()
	if err != nil {
		t.Fatal(err)
	}
	if check := result.Definitions[0].GuardCheck; check != nil {
		t.Errorf("the run started by hand recorded guard check %+v", check)
	}
	if before.Automation == nil || protocol.Deref(before.Automation.Superseded) {
		t.Errorf("the run started by hand reads as a superseded singleton: %+v", before.Automation)
	}

	scheduled := awaitCheck("launched")
	session := protocol.Deref(scheduled.LastRun.SessionID)
	if session == protocol.Deref(before.SessionID) {
		t.Fatalf("the schedule's first run took over session %s of the run started by hand", session)
	}

	during := runByHand("during the schedule")
	if protocol.Deref(during.SessionID) == session || protocol.Deref(during.SeedID) == protocol.Deref(scheduled.LastRun.SeedID) {
		t.Errorf("the run started by hand joined the singleton: %+v", during)
	}

	awaitCheck("unchanged")
	write("blue")
	continued := awaitCheck("launched")
	if protocol.Deref(continued.LastRun.SessionID) != session {
		t.Errorf("after a run by hand the schedule ran on session %s, want its own %s", protocol.Deref(continued.LastRun.SessionID), session)
	}
}
