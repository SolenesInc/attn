package main

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/testhistory"
)

func ciRun(id, commit, unit string, outcome testhistory.Outcome, finished time.Time) testhistory.Receipt {
	receipt := ciFailure(id, commit, unit, finished)
	receipt.Results[0].Outcome = outcome
	return receipt
}

func TestLandRunsTheNamedGroupsAndEachFailureUntilItClears(t *testing.T) {
	repo := newCheckout(t)
	start := time.Now().Add(-time.Hour).Truncate(time.Second)
	repo.write("scripts/landing-tests", "group go \\.go$\ngo ./p TestA\ngo ./p TestRenamed\n")
	repo.write("p/p_test.go", "package p\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {}\n")
	repo.write("q/q_test.go", "package q\n\nimport \"testing\"\n\nfunc TestRecent(t *testing.T) {}\n\nfunc TestCleared(t *testing.T) {}\n\nfunc TestStillRed(t *testing.T) {}\n\nfunc TestOtherPlatform(t *testing.T) {}\n")
	repo.write("q/elsewhere_plan9_test.go", "package q\n\nimport \"testing\"\n\nfunc TestElsewhere(t *testing.T) {}\n")
	repo.write("rust/attn-testworld/tests/wire/snooze.rs", "#[test]\nfn wakes() {\n    let wait = || {\n    };\n    wait();\n}\n\n#[test]\n#[ignore = \"slow\"]\nfn sleeps() {\n    let nights = 1;\n}\n")
	failedAt := repo.commit("tests", start)
	shareIn := func(lane testhistory.Lane, id, commit, unit string, outcome testhistory.Outcome) {
		run := ciRun(id, commit, unit, outcome, start.Add(time.Minute))
		run.Lane = lane
		repo.receive(run)
	}
	share := func(id, commit, unit string, outcome testhistory.Outcome) {
		shareIn(hostLane(), id, commit, unit, outcome)
	}
	linux := testhistory.Lane{OS: "linux", Arch: "amd64"}
	share("recent-fails", failedAt, "go ./q TestRecent", testhistory.Fail)
	share("testworld-fails", failedAt, "cargo attn-testworld --test wire snooze::wakes", testhistory.Fail)
	share("cleared-fails", failedAt, "go ./q TestCleared", testhistory.Fail)
	share("still-red-fails", failedAt, "go ./q TestStillRed", testhistory.Fail)
	share("elsewhere-fails", failedAt, "go ./q TestElsewhere", testhistory.Fail)
	shareIn(linux, "scenario-fails", failedAt, "native native-chief-slot", testhistory.Fail)
	shareIn(otherLane(), "other-platform-fails", failedAt, "go ./q TestOtherPlatform", testhistory.Fail)
	for i := range testhistory.ClearedAfter {
		repo.gitAt(start.Add(time.Duration(i+1)*time.Second), "commit", "-q", "--allow-empty", "-m", fmt.Sprintf("main %d", i))
		commit := repo.git("rev-parse", "HEAD")
		share(fmt.Sprintf("cleared-passes-%d", i), commit, "go ./q TestCleared", testhistory.Pass)
		if i == 0 {
			share("recent-passes", commit, "go ./q TestRecent", testhistory.Pass)
			share("testworld-passes", commit, "cargo attn-testworld --test wire snooze::wakes", testhistory.Pass)
			share("elsewhere-passes", commit, "go ./q TestElsewhere", testhistory.Pass)
			shareIn(linux, "scenario-passes", commit, "native native-chief-slot", testhistory.Pass)
		}
	}
	repo.git("checkout", "-q", "-b", "change")
	repo.write("README.md", "docs\n")
	repo.write("p/p_test.go", "package p\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {}\n\nfunc TestNew(t *testing.T) {}\n")
	repo.write("rust/attn-testworld/tests/wire/snooze.rs", "#[test]\nfn wakes() {\n    let wait = || {\n    };\n    wait();\n}\n\n#[test]\n#[ignore = \"slow\"]\nfn sleeps() {\n    let nights = 2;\n}\n")
	head := repo.commit("change the docs, add a test and edit another", start.Add(time.Hour))

	var landErr string
	land := func(groups ...string) (string, string, int) {
		t.Helper()
		unitsFile := filepath.Join(t.TempDir(), "units")
		args := []string{"land", "--main", "main", "--units-out", unitsFile}
		for _, group := range groups {
			args = append(args, "--group", group)
		}
		repo.followMain()
		cmd := repo.command(repo.dir, args...)
		var out, errOut bytes.Buffer
		cmd.Stdout, cmd.Stderr = &out, &errOut
		code := exitCode(cmd.Run())
		landErr = errOut.String()
		units, _ := os.ReadFile(unitsFile)
		chosen := strings.Split(strings.TrimSpace(string(units)), "\n")
		sort.Strings(chosen)
		return out.String(), strings.Join(chosen, ", "), code
	}

	repo.service.mu.Lock()
	repo.service.down = true
	repo.service.mu.Unlock()
	out, units, code := land("go")
	if code != 0 || units != "cargo attn-testworld --test wire snooze::sleeps, go ./p TestA, go ./p TestNew, go ./p TestRenamed" || !strings.Contains(out, "the baseline and the tests it changes; no shared history") || !strings.Contains(out, "ADDED       go ./p TestNew") {
		t.Fatalf("with the service down, land exited %d and chose %s:\n%s\nstderr: %s", code, units, out, landErr)
	}

	repo.service.mu.Lock()
	repo.service.down = false
	repo.service.mu.Unlock()
	out, units, code = land("go")
	if code != 0 || units != "cargo attn-testworld --test wire snooze::sleeps, cargo attn-testworld --test wire snooze::wakes, go ./p TestA, go ./p TestNew, go ./p TestRenamed, go ./q TestRecent" {
		t.Fatalf("land --group go exited %d and chose %s, want the go group's baseline, the test the change adds, and the uncleared failures on this host's platform:\n%s", code, units, out)
	}
	for _, want := range []string{
		"landing tests for " + short(head) + ":",
		"ADDED       go ./q TestRecent",
		fmt.Sprintf("failed on %s at %s; passed on 1 main revisions since, runs until %d more pass", hostLane(), short(failedAt), testhistory.ClearedAfter-1),
		"RED         go ./q TestStillRed",
		"still red on main: the sheriff owns it; landings run it once it passes on main",
		"UNAVAILABLE go ./q TestElsewhere",
		"its test file does not build on this platform",
		"MISSING     go ./p TestRenamed",
		"requested anyway, so the run fails until its baseline line names a test",
		"baseline: 1 units; 1 tests that failed on main have cleared",
	} {
		if !strings.Contains(out, want) {
			t.Fatalf("land output lacks %q:\n%s", want, out)
		}
	}

	if strings.Contains(out, "native-chief-slot") {
		t.Fatalf("land listed a scenario, which main runs after the landing:\n%s", out)
	}
	if strings.Contains(out, "TestOtherPlatform") {
		t.Fatalf("land listed a test that failed only on %s, which a landing on %s cannot clear:\n%s", otherLane(), hostLane(), out)
	}

	if _, _, code := land("missing"); code == 0 {
		t.Fatal("land with a group the list lacks must fail, so land-gate.sh runs its groups itself")
	}
}
