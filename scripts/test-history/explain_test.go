package main

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/testhistory"
)

type checkoutRepo struct {
	t        *testing.T
	dir      string
	spool    string
	config   string
	service  *fakeHistoryService
	uploaded map[string]bool
}

func newCheckout(t *testing.T) *checkoutRepo {
	repo := &checkoutRepo{t: t, dir: t.TempDir(), spool: t.TempDir(), config: t.TempDir(), service: newFakeHistoryService(t), uploaded: map[string]bool{}}
	if err := os.MkdirAll(filepath.Join(repo.config, "attn-test-history"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(repo.config, "attn-test-history", "token"), []byte(serviceToken), 0o600); err != nil {
		t.Fatal(err)
	}
	repo.git("init", "-q", "-b", "main")
	repo.write("go.mod", "module example.invalid/explain\n\ngo 1.22\n")
	return repo
}

func (r *checkoutRepo) write(path, content string) {
	r.t.Helper()
	full := filepath.Join(r.dir, path)
	if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
		r.t.Fatal(err)
	}
	if err := os.WriteFile(full, []byte(content), 0o644); err != nil {
		r.t.Fatal(err)
	}
}

func (r *checkoutRepo) git(args ...string) string {
	r.t.Helper()
	return r.gitAt(time.Now(), args...)
}

func (r *checkoutRepo) gitAt(when time.Time, args ...string) string {
	r.t.Helper()
	cmd := exec.Command("git", append([]string{"-c", "user.name=t", "-c", "user.email=t@example.invalid"}, args...)...)
	cmd.Dir = r.dir
	stamp := when.Format(time.RFC3339)
	cmd.Env = append(os.Environ(), "GIT_COMMITTER_DATE="+stamp, "GIT_AUTHOR_DATE="+stamp)
	out, err := cmd.CombinedOutput()
	if err != nil {
		r.t.Fatalf("git %v: %v\n%s", args, err, out)
	}
	return strings.TrimSpace(string(out))
}

func (r *checkoutRepo) commit(message string, when time.Time) string {
	r.t.Helper()
	r.gitAt(when, "add", "-A")
	r.gitAt(when, "commit", "-q", "-m", message)
	return r.git("rev-parse", "HEAD")
}

func (r *checkoutRepo) command(dir string, args ...string) *exec.Cmd {
	r.t.Helper()
	cmd := historyCommand(r.t, r.spool, dir, args...)
	cmd.Env = append(cmd.Env, "GOWORK=off", "GOFLAGS=", "ATTN_TEST_HISTORY_URL="+r.service.server.URL, "XDG_CONFIG_HOME="+r.config, "GITHUB_REPOSITORY="+checkoutRepository)
	return cmd
}

func (r *checkoutRepo) followMain() {
	r.t.Helper()
	commits, err := exec.Command("git", "-C", r.dir, "rev-list", "--first-parent", "--reverse", "main").Output()
	if err != nil {
		return
	}
	unix, _ := strconv.ParseInt(r.git("log", "-1", "--format=%ct", "main"), 10, 64)
	r.service.follow(strings.Fields(string(commits)), time.Unix(unix, 0))
}

func (r *checkoutRepo) history(args ...string) (string, int) {
	r.t.Helper()
	r.followMain()
	cmd := r.command(r.dir, args...)
	out, err := cmd.Output()
	if exitErr, ok := err.(*exec.ExitError); ok {
		r.t.Logf("%s stderr:\n%s", strings.Join(args, " "), exitErr.Stderr)
	}
	return string(out), exitCode(err)
}

func (r *checkoutRepo) runTests(packages ...string) {
	r.t.Helper()
	if out, code := r.history(append([]string{"capture", "go", "--", "-count=1"}, packages...)...); code != 0 {
		r.t.Fatalf("capture exited %d:\n%s", code, out)
	}
	r.sync()
}

func (r *checkoutRepo) sync() {
	r.t.Helper()
	paths, err := filepath.Glob(filepath.Join(r.spool, "receipts", "*.json"))
	if err != nil {
		r.t.Fatal(err)
	}
	for _, path := range paths {
		if r.uploaded[path] {
			continue
		}
		body, err := os.ReadFile(path)
		if err != nil {
			r.t.Fatal(err)
		}
		r.service.add("github.com/"+checkoutRepository, strings.TrimSuffix(filepath.Base(path), ".json"), body)
		r.uploaded[path] = true
	}
}

func (r *checkoutRepo) receive(receipt testhistory.Receipt) {
	r.t.Helper()
	receipt.Repo = "github.com/" + checkoutRepository
	data, err := json.Marshal(receipt)
	if err != nil {
		r.t.Fatal(err)
	}
	r.service.add(receipt.Repo, receipt.InvocationID, data)
}

func otherLane() testhistory.Lane {
	if runtime.GOOS == "linux" {
		return testhistory.Lane{OS: "darwin", Arch: "arm64"}
	}
	return testhistory.Lane{OS: "linux", Arch: "amd64"}
}

func hostLane() testhistory.Lane {
	return testhistory.Lane{OS: runtime.GOOS, Arch: runtime.GOARCH}
}

func ciFailure(id, commit, unit string, finished time.Time) testhistory.Receipt {
	exit := testhistory.Exit{Code: 1}
	return testhistory.Receipt{
		Schema: testhistory.Schema, InvocationID: id, Runner: testhistory.RunnerGo,
		Source:      testhistory.Source{Kind: "ci", RunID: "1", Attempt: "1", Job: "daemon"},
		Revision:    testhistory.Revision{Commit: commit},
		Lane:        hostLane(),
		Diagnostics: testhistory.Diagnostics{MachineClass: "github-hosted 4cpu/16GB"},
		Command:     testhistory.Command{StartedAt: finished.Add(-time.Minute), FinishedAt: &finished, Exit: &exit},
		Results:     []testhistory.Result{{Unit: unit, Attempt: 1, Outcome: testhistory.Fail}},
		Complete:    true,
	}
}

func decode[T any](t *testing.T, out string) T {
	t.Helper()
	var value T
	if err := json.Unmarshal([]byte(out), &value); err != nil {
		t.Fatalf("%v:\n%s", err, out)
	}
	return value
}

func TestExplainShowsMainFailuresAcrossLanesCostAndRerunCommand(t *testing.T) {
	repo := newCheckout(t)
	start := time.Now().Add(-time.Hour).Truncate(time.Second)
	repo.write("q/q_test.go", "package q\n\nimport \"testing\"\n\nfunc TestC(t *testing.T) {}\n")
	repo.write("rust/attnd/Cargo.toml", "[package]\nname = \"attnd\"\nversion = \"0.0.0\"\nedition = \"2024\"\n")
	firstMain := repo.commit("tests", start)
	repo.runTests("./q")
	repo.receive(ciFailure("ci-c-fails", firstMain, "go ./q TestC", start.Add(time.Minute)))
	elsewhere := ciFailure("ci-c-other-lane", firstMain, "go ./q TestC", start.Add(time.Minute))
	elsewhere.Lane = otherLane()
	repo.receive(elsewhere)
	nativeFails := ciFailure("ci-native-fails", firstMain, "native agent-reload", start.Add(time.Minute))
	nativeFails.Lane = testhistory.Lane{OS: "linux", Arch: "amd64"}
	repo.receive(nativeFails)

	repo.write("q/q_test.go", "package q\n\nimport \"testing\"\n\nfunc TestC(t *testing.T) { t.Log(\"ok\") }\n")
	repo.commit("pass on main", time.Now().Add(time.Hour))
	repo.runTests("./q")
	if out, code := repo.history("capture", "go", "--unit", "go ./q TestC", "--", "-count=1", "-run", "^TestC$", "./q"); code != 0 {
		t.Fatalf("TestC run exited %d:\n%s", code, out)
	}
	repo.sync()

	out, code := repo.history("explain", "--test", "go ./q TestC", "--json")
	explained := decode[explanation](t, out)
	if code != 0 || len(explained.Lanes) != 2 || explained.CostMS == nil || explained.CostSamples != 3 {
		t.Fatalf("explain exited %d: %+v", code, explained)
	}
	if explained.Command != "./scripts/test-go.sh --packages -count=1 -run '^TestC$' ./q" {
		t.Fatalf("rerun command = %q", explained.Command)
	}

	text, code := repo.history("explain", "--test", "go ./q TestC")
	if code != 0 {
		t.Fatalf("explain text exited %d:\n%s", code, text)
	}
	for _, want := range []string{
		hostLane().String() + ":",
		otherLane().String() + ":",
		"failure receipts: ci-c-fails",
		"rerun: ./scripts/test-go.sh --packages -count=1 -run '^TestC$' ./q",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("explain text lacks %q:\n%s", want, text)
		}
	}
	if strings.Contains(text, "landings run it") || strings.Contains(text, "cleared:") {
		t.Fatalf("explain still claims landings choose tests from history:\n%s", text)
	}

	out, _ = repo.history("explain", "--test", "native agent-reload")
	if !strings.Contains(out, "failure receipts: ci-native-fails") {
		t.Fatalf("explain hides the failure of a scenario:\n%s", out)
	}

	out, _ = repo.history("explain", "--test", "cargo attnd --lib")
	for _, want := range []string{"no failure on main in the history window", "rerun: (cd rust && cargo test -p attnd --lib)"} {
		if !strings.Contains(out, want) {
			t.Fatalf("explain for cargo crate lacks %q:\n%s", want, out)
		}
	}

	out, _ = repo.history("explain", "--test", "cargo attn-testworld --test wire snooze::wakes")
	if !strings.Contains(out, "rerun: scripts/testworld.sh --exact snooze::wakes") {
		t.Fatalf("explain for testworld lacks rerun command:\n%s", out)
	}

	if _, code := repo.history("land"); code != 2 {
		t.Fatalf("removed subcommand land exited %d, want 2", code)
	}
	if _, code := repo.history("select"); code != 2 {
		t.Fatalf("removed subcommand select exited %d, want 2", code)
	}
}
