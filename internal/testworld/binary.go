package testworld

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
)

var (
	attnBinary = sync.OnceValues(func() (string, error) {
		return provideAttnBinaries()
	})
	attnBuild = sync.OnceValues(func() (bridge.Build, error) {
		return readAttnBuild()
	})
	fakeAgentBinary = sync.OnceValues(func() (string, error) {
		return provideBinary("ATTN_FAKEAGENT_BIN", "fakeagent", "github.com/victorarias/attn/scripts/fakeagent")
	})
)

func AttnBinary(t testing.TB) string {
	t.Helper()
	binary, err := attnBinary()
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

// AttnBuild is the build the daemon of AttnBinary reports, the one a home started from it checks each outpost's against.
func AttnBuild(t testing.TB) bridge.Build {
	t.Helper()
	build, err := attnBuild()
	if err != nil {
		t.Fatal(err)
	}
	return build
}

func readAttnBuild() (bridge.Build, error) {
	binary, err := attnBinary()
	if err != nil {
		return bridge.Build{}, err
	}
	daemon := filepath.Join(filepath.Dir(binary), "attnd")
	output, err := exec.Command(daemon, "--build-info-json").Output()
	if err != nil {
		return bridge.Build{}, fmt.Errorf("read the build of %s: %w", daemon, err)
	}
	var build struct {
		Version           string `json:"version"`
		SourceFingerprint string `json:"sourceFingerprint"`
		ProtocolVersion   string `json:"protocolVersion"`
	}
	if err := json.Unmarshal(output, &build); err != nil {
		return bridge.Build{}, fmt.Errorf("read the build of %s: %w", daemon, err)
	}
	return bridge.Build{Version: build.Version, SourceFingerprint: build.SourceFingerprint, ProtocolVersion: build.ProtocolVersion}, nil
}

func attnBinarySnapshotFormat() string {
	binary := os.Getenv("ATTN_E2E_BIN")
	if binary == "" {
		return ptyhosttest.DefaultSnapshotFormat
	}
	output, err := exec.Command(binary, "version", "--json").Output()
	if err != nil {
		panic(fmt.Sprintf("testworld.Main: read the snapshot format of %s: %v", binary, err))
	}
	var build struct {
		SnapshotFormat string `json:"snapshotFormat"`
	}
	if err := json.Unmarshal(output, &build); err != nil {
		panic(fmt.Sprintf("testworld.Main: read the snapshot format of %s: %v", binary, err))
	}
	return build.SnapshotFormat
}

// daemonBinary is the attn whose daemon the stack runs. ATTN_E2E_DAEMON_BIN names another one than the attn under test, so
// the commands of an attnd are tested beside the daemon of another before its own daemon can serve them. A test that
// runs a build of its own keeps that build's daemon.
func (s *Stack) daemonBinary() string {
	daemon := os.Getenv("ATTN_E2E_DAEMON_BIN")
	if tested, err := attnBinary(); daemon == "" || err != nil || s.binary != tested || s.switched {
		return s.binary
	}
	return daemon
}

// SwitchDaemon has the next start run the other daemon: the one of the attn under test after the one that
// ATTN_E2E_DAEMON_BIN names, and that one again after the next call. Without the variable both are one build.
func (s *Stack) SwitchDaemon() { s.switched = !s.switched }

func FakeAgentBinary(t testing.TB) string {
	t.Helper()
	binary, err := fakeAgentBinary()
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

func provideAttnBinaries() (string, error) {
	if os.Getenv("ATTN_E2E_BIN") != "" {
		return provideBinary("ATTN_E2E_BIN", "attn", "")
	}
	if _, err := provideBinary("ATTN_E2E_BIN", "attnd", "github.com/victorarias/attn/cmd/attnd", raceBuildFlags...); err != nil {
		return "", err
	}
	return stageCLI(filepath.Join(processDir, "bin"))
}

func stageCLI(dir string) (string, error) {
	root, err := exec.Command("go", "list", "-m", "-f", "{{.Dir}}").Output()
	if err != nil {
		return "", fmt.Errorf("find the repository to build the attn CLI: %w", err)
	}
	cli := filepath.Join(dir, "attn")
	script := filepath.Join(strings.TrimSpace(string(root)), "scripts", "rust-cli.sh")
	if output, err := exec.Command("bash", script, "build", "--out", cli).CombinedOutput(); err != nil {
		return "", fmt.Errorf("build the attn CLI: %w\n%s", err, output)
	}
	return cli, nil
}

var builtPairs sync.Map

func buildPair(dir string, override buildinfo.Override) (string, error) {
	once, _ := builtPairs.LoadOrStore(dir, sync.OnceValues(func() (string, error) {
		baseAttn, err := attnBinary()
		if err != nil {
			return "", err
		}
		return writePatchedPair(dir, baseAttn, override)
	}))
	return once.(func() (string, error))()
}

func writePatchedPair(dir, baseAttn string, override buildinfo.Override) (string, error) {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	baseDaemon := filepath.Join(filepath.Dir(baseAttn), "attnd")
	raw, err := os.ReadFile(baseDaemon)
	if err != nil {
		return "", fmt.Errorf("read base attnd %s: %w", baseDaemon, err)
	}
	patched, err := buildinfo.Patch(raw, override)
	if err != nil {
		return "", fmt.Errorf("patch attnd in %s: %w", dir, err)
	}
	daemonPath := filepath.Join(dir, "attnd")
	if runtime.GOOS == "darwin" {
		staged := daemonPath + ".new"
		if err := fakeagent.WriteExecutable(staged, patched, 0o755); err != nil {
			return "", fmt.Errorf("write patched attnd in %s: %w", dir, err)
		}
		if output, err := exec.Command("/usr/bin/codesign", "--force", "--sign", "-", staged).CombinedOutput(); err != nil {
			_ = os.Remove(staged)
			return "", fmt.Errorf("codesign patched attnd in %s: %w\n%s", dir, err, output)
		}
		if err := os.Rename(staged, daemonPath); err != nil {
			_ = os.Remove(staged)
			return "", err
		}
	} else if err := fakeagent.WriteExecutable(daemonPath, patched, 0o755); err != nil {
		return "", fmt.Errorf("write patched attnd in %s: %w", dir, err)
	}
	cliPath := filepath.Join(dir, "attn")
	if err := replaceFileErr(baseAttn, cliPath); err != nil {
		return "", fmt.Errorf("stage attn in %s: %w", dir, err)
	}
	return cliPath, nil
}

func provideBinary(envVar, name, pkg string, flags ...string) (string, error) {
	if binary := os.Getenv(envVar); binary != "" {
		info, err := os.Stat(binary)
		if err != nil {
			return "", fmt.Errorf("%s: %w", envVar, err)
		}
		if info.Mode()&0o111 == 0 {
			return "", fmt.Errorf("%s is not executable: %s", envVar, binary)
		}
		return binary, nil
	}
	if processDir == "" {
		return "", fmt.Errorf("testworld builds %s into the process directory that testworld.Main creates; call it from TestMain", name)
	}
	binary := filepath.Join(processDir, "bin", name)
	build := exec.Command("go", "build", "-ldflags", "-X github.com/victorarias/attn/internal/buildinfo.SnapshotFormat="+ptyhosttest.DefaultSnapshotFormat, "-o", binary, pkg)
	build.Args = slices.Insert(build.Args, 2, flags...)
	if output, err := build.CombinedOutput(); err != nil {
		return "", fmt.Errorf("build %s: %w\n%s", name, err, output)
	}
	return binary, nil
}
