package main

import (
	"bufio"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/testhistory"
)

func cargoProject(t *testing.T) string {
	project := t.TempDir()
	if err := os.CopyFS(project, os.DirFS("../../testhistory/testdata/projects/cargo")); err != nil {
		t.Fatal(err)
	}
	return project
}

func cargoCapture(t *testing.T, spool, project string, args ...string) *exec.Cmd {
	cmd := historyCommand(t, spool, project, append([]string{"capture", "cargo"}, args...)...)
	cmd.Env = append(cmd.Env, "FIXTURE_WAIT=")
	return cmd
}

func outcomes(receipt testhistory.Receipt) []string {
	var all []string
	for _, result := range receipt.Results {
		if result.Unit == "cargo good --test crash" && result.Case != "" {
			continue
		}
		all = append(all, strings.Join([]string{result.Unit, result.Case, string(result.Outcome), result.Detail}, " | "))
	}
	sort.Strings(all)
	return all
}

func TestCargoProgramsRunSideBySideReportWhatCargoTestReports(t *testing.T) {
	t.Parallel()
	project := cargoProject(t)
	for _, args := range [][]string{
		{"--no-fail-fast", "--workspace", "--exclude", "broken"},
		{"--no-fail-fast", "--workspace"},
	} {
		inTurn, beside := t.TempDir(), t.TempDir()
		_, wantErr := cargoCapture(t, inTurn, project, append([]string{"--"}, args...)...).CombinedOutput()
		out, gotErr := cargoCapture(t, beside, project, append([]string{"--side-by-side", "--"}, args...)...).CombinedOutput()
		want, got := onlyReceipt(t, inTurn), onlyReceipt(t, beside)
		if exitCode(gotErr) != exitCode(wantErr) || exitCode(wantErr) == 0 {
			t.Fatalf("%v: exited %d side by side and %d in turn, want the same failure\n%s", args, exitCode(gotErr), exitCode(wantErr), out)
		}
		if len(want.Results) == 0 || !reflect.DeepEqual(outcomes(got), outcomes(want)) || got.Complete != want.Complete {
			t.Fatalf("%v: side by side reported complete=%v\n%s\nin turn complete=%v\n%s", args, got.Complete, strings.Join(outcomes(got), "\n"), want.Complete, strings.Join(outcomes(want), "\n"))
		}
	}
}

func TestCargoProgramsRunSideBySideStartAsCargoStartsThem(t *testing.T) {
	t.Parallel()
	project, spool := t.TempDir(), t.TempDir()
	for path, text := range map[string]string{
		"Cargo.toml":         "[workspace]\nresolver = \"3\"\nmembers = [\"member\"]\n",
		".cargo/config.toml": "[env]\nFROM_CARGO_CONFIG = \"told\"\n",
		"member/Cargo.toml":  "[package]\nname = \"member\"\nversion = \"1.2.3\"\nedition = \"2024\"\n",
		"member/src/lib.rs":  "pub fn two() -> u32 { 2 }\n",
		"member/src/main.rs": "fn main() { println!(\"from bin\"); }\n",
		"member/tests/env.rs": `#[test]
fn starts_as_cargo_starts_it() {
    let var = |name| std::env::var(name).unwrap_or_default();
    assert_eq!(var("FROM_CARGO_CONFIG"), "told");
    assert_eq!(var("CARGO_PKG_VERSION"), "1.2.3");
    assert_eq!(std::env::current_dir().unwrap(), std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
    let exe = std::env::var("CARGO_BIN_EXE_member").expect("CARGO_BIN_EXE_member");
    assert!(std::path::Path::new(&exe).is_file());
}
`,
	} {
		if err := os.MkdirAll(filepath.Dir(filepath.Join(project, path)), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(project, path), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	realCargo, err := exec.LookPath("cargo")
	if err != nil {
		t.Fatal(err)
	}
	binDir := t.TempDir()
	logPath := filepath.Join(binDir, "cargo.log")
	wrapper := "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"" + logPath + "\"\nPATH=\"" + os.Getenv("PATH") + "\" exec \"" + realCargo + "\" \"$@\"\n"
	if err := fakeagent.WriteExecutable(filepath.Join(binDir, "cargo"), []byte(wrapper), 0o755); err != nil {
		t.Fatal(err)
	}
	cmd := historyCommand(t, spool, project, "capture", "cargo", "--side-by-side", "--", "--workspace")
	cmd.Env = append(cmd.Env, "PATH="+binDir+":"+os.Getenv("PATH"))
	out, err := cmd.CombinedOutput()
	if err != nil || outcomeOf(onlyReceipt(t, spool), "cargo member --test env") != testhistory.Pass {
		t.Fatalf("%v\n%s", err, out)
	}
	logged, err := os.ReadFile(logPath)
	if err != nil {
		t.Fatal(err)
	}
	testCalls := 0
	for line := range strings.SplitSeq(strings.TrimSpace(string(logged)), "\n") {
		if line == "" {
			continue
		}
		if strings.Contains(line, "--config") || strings.Contains(line, "--doc") {
			t.Fatalf("side-by-side invoked cargo with %q; want only --no-run build and metadata", line)
		}
		if strings.HasPrefix(line, "test ") {
			testCalls++
			if !strings.Contains(line, "--no-run") {
				t.Fatalf("side-by-side invoked cargo test without --no-run: %q", line)
			}
		}
	}
	if testCalls != 1 {
		t.Fatalf("side-by-side invoked cargo test %d times, want 1:\n%s", testCalls, logged)
	}
}

func TestAProgramWithoutALibraryRunsSideBySide(t *testing.T) {
	t.Parallel()
	project, spool := t.TempDir(), t.TempDir()
	if err := os.Mkdir(filepath.Join(project, "src"), 0o755); err != nil {
		t.Fatal(err)
	}
	for path, text := range map[string]string{
		"Cargo.toml":  "[package]\nname = \"program\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
		"src/main.rs": "fn main() {}\n\n#[test]\nfn holds() {}\n",
	} {
		if err := os.WriteFile(filepath.Join(project, path), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	out, err := historyCommand(t, spool, project, "capture", "cargo", "--side-by-side", "--", "-p", "program").CombinedOutput()
	if err != nil || outcomeOf(onlyReceipt(t, spool), "cargo program --bin program") != testhistory.Pass {
		t.Fatalf("%v\n%s", err, out)
	}
}

func TestDocTestsOfALibraryWithoutTestProgramsOfItsOwnAreReportedSideBySide(t *testing.T) {
	t.Parallel()
	project, spool := t.TempDir(), t.TempDir()
	if err := os.Mkdir(filepath.Join(project, "src"), 0o755); err != nil {
		t.Fatal(err)
	}
	for path, text := range map[string]string{
		"Cargo.toml": "[package]\nname = \"documented\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
		"src/lib.rs": "/// ```\n/// assert_eq!(documented::two(), 3);\n/// ```\npub fn two() -> u32 {\n    2\n}\n",
	} {
		if err := os.WriteFile(filepath.Join(project, path), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	out, err := historyCommand(t, spool, project, "capture", "cargo", "--side-by-side", "--", "-p", "documented").CombinedOutput()
	if err == nil || outcomeOf(onlyReceipt(t, spool), "cargo documented --doc") != testhistory.Fail {
		t.Fatalf("%v\n%s", err, out)
	}
}

func TestStoppedCargoProgramsAreNotReportedAsFailed(t *testing.T) {
	t.Parallel()
	project, spool := t.TempDir(), t.TempDir()
	if err := os.Mkdir(filepath.Join(project, "src"), 0o755); err != nil {
		t.Fatal(err)
	}
	for path, text := range map[string]string{
		"Cargo.toml": "[package]\nname = \"stopped\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
		"src/lib.rs": "/// ```\n/// assert_eq!(stopped::two(), 3);\n/// ```\npub fn two() -> u32 {\n    2\n}\n\n#[test]\nfn runs_until_stopped() {\n    loop {\n        std::thread::park();\n    }\n}\n",
	} {
		if err := os.WriteFile(filepath.Join(project, path), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	capture := historyCommand(t, spool, project, "capture", "cargo", "--side-by-side", "--", "--no-fail-fast", "-p", "stopped")
	stdout, err := capture.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := capture.Start(); err != nil {
		t.Fatal(err)
	}
	lines := bufio.NewScanner(stdout)
	for lines.Scan() && !strings.HasPrefix(lines.Text(), "error: a doc test failed") {
	}
	if err := capture.Process.Signal(syscall.SIGTERM); err != nil {
		t.Fatal(err)
	}
	_, _ = io.Copy(io.Discard, stdout)
	if got, want := exitCode(capture.Wait()), 128+int(syscall.SIGTERM); got != want {
		t.Fatalf("a stopped run exited %d, want %d", got, want)
	}
	receipt := onlyReceipt(t, spool)
	if outcomeOf(receipt, "cargo stopped --doc") != testhistory.Fail {
		t.Fatalf("a stopped run lost the program that had failed before:\n%s", strings.Join(outcomes(receipt), "\n"))
	}
	if got := outcomeOf(receipt, "cargo stopped --lib"); got != testhistory.Interrupted {
		t.Fatalf("the program the stop interrupted was reported as %q", got)
	}
}

func TestProgramsAtOnceFollowCoresAndFreeMemory(t *testing.T) {
	t.Parallel()
	const gigabyte = 1 << 30
	for _, tc := range []struct {
		cores     int
		available uint64
		atOnce    int
	}{
		{cores: 22, available: 50 * gigabyte, atOnce: 5},
		{cores: 8, available: 50 * gigabyte, atOnce: 2},
		{cores: 22, available: 7 * gigabyte, atOnce: 2},
		{cores: 22, available: 2 * gigabyte, atOnce: 1},
		{cores: 4, available: 50 * gigabyte, atOnce: 1},
	} {
		running := 1
		for roomForAnother(running, tc.cores, tc.available) {
			running++
		}
		if running != tc.atOnce {
			t.Errorf("%d cores with %d GB free run %d programs at once, want %d", tc.cores, tc.available/gigabyte, running, tc.atOnce)
		}
	}
}
