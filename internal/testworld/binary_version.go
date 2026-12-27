package testworld

import (
	"crypto/sha256"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
)

var versionedBinaries sync.Map

func AttnBinaryAt(t testing.TB, version string) string {
	t.Helper()
	once, _ := versionedBinaries.LoadOrStore(version, sync.OnceValues(func() (string, error) { return buildAttnAt(version, "unknown", "", "") }))
	binary, err := once.(func() (string, error))()
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

func buildAttnAt(version, channel, releaseSource, snapshotFormat string) (string, error) {
	fingerprint := "unknown"
	if channel != "unknown" {
		fingerprint = "git:" + version
	}
	return buildAttnWith(version, channel, fingerprint, releaseSource, snapshotFormat)
}

// AttnWorktreeBinary is a source build of version made from a worktree with uncommitted changes.
func AttnWorktreeBinary(t testing.TB, version string) string {
	t.Helper()
	once, _ := versionedBinaries.LoadOrStore("tree-"+version, sync.OnceValues(func() (string, error) {
		return buildAttnWith(version, "source", "tree:"+version, "", "")
	}))
	binary, err := once.(func() (string, error))()
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

// AttnSourceBinaryIn is a source build of commit version that records repository as its checkout, so an outpost
// build for it runs that repository's make.
func AttnSourceBinaryIn(t testing.TB, version, repository string) string {
	t.Helper()
	o := buildinfo.DefaultOverride()
	o.Version = version
	o.Channel = "source"
	o.SourceFingerprint = "git:" + version
	o.ReleaseSource = ""
	o.RepositoryPath = repository
	binary, err := buildAttnOverride(o)
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

func buildAttnWith(version, channel, fingerprint, releaseSource, snapshotFormat string) (string, error) {
	o := buildinfo.DefaultOverride()
	o.Version = version
	o.Channel = channel
	o.SourceFingerprint = fingerprint
	o.ReleaseSource = releaseSource
	if snapshotFormat != "" {
		o.SnapshotFormat = snapshotFormat
	}
	return buildAttnOverride(o)
}

func buildAttnOverride(o buildinfo.Override) (string, error) {
	if processDir == "" {
		return "", fmt.Errorf("testworld.AttnBinaryAt builds into the process directory that testworld.Main creates; call it from TestMain")
	}
	key := fmt.Sprintf("%q|%q|%q|%q|%q|%q|%q|%q", o.Version, o.Channel, o.BuildTime, o.SourceFingerprint, o.GitCommit, o.SnapshotFormat, o.ReleaseSource, o.RepositoryPath)
	dir := filepath.Join(processDir, "bin", fmt.Sprintf("attn-%x", sha256.Sum256([]byte(key))))
	return buildPair(dir, o)
}

var anotherBuild sync.Map

func markAnotherBuild(attn string, another bool) {
	for _, path := range []string{attn, filepath.Join(filepath.Dir(attn), "attnd")} {
		if another {
			anotherBuild.Store(path, true)
		} else {
			anotherBuild.Delete(path)
		}
	}
}

func isAnotherBuild(binary string) bool {
	_, another := anotherBuild.Load(binary)
	return another
}

func (s *Stack) App() *Peer {
	s.T.Helper()
	if isAnotherBuild(s.binary) {
		return s.AppOfAnotherBuild()
	}
	return s.World.App()
}

func (s *Stack) InstallsOnOutposts(attn, host string) {
	s.T.Helper()
	if host == "" {
		host = filepath.Join(s.Dir, "outpost-host-that-cannot-run")
		if err := fakeagent.WriteExecutable(host, []byte("#!/bin/sh\nexit 1\n"), 0o755); err != nil {
			s.T.Fatal(err)
		}
	}
	s.Vars = append(s.Vars, "ATTN_HARNESS_OUTPOST_BINARY="+attn, "ATTN_HARNESS_OUTPOST_HOST_BINARY="+host)
}

func (s *Stack) RunFrom(binary string) {
	s.binary = binary
}

func AttnUpdateBinary(t testing.TB, version, channel, releaseSource string) string {
	t.Helper()
	return cachedUpdateBinary(t, version, channel, releaseSource, "")
}

func AttnUpdateBinaryWithSnapshotFormat(t testing.TB, version, snapshotFormat string) string {
	t.Helper()
	return cachedUpdateBinary(t, version, "source", "", snapshotFormat)
}

func cachedUpdateBinary(t testing.TB, version, channel, releaseSource, snapshotFormat string) string {
	t.Helper()
	key := version + "-" + channel + "-" + releaseSource + "-" + snapshotFormat
	once, _ := versionedBinaries.LoadOrStore(key, sync.OnceValues(func() (string, error) {
		return buildAttnAt(version, channel, releaseSource, snapshotFormat)
	}))
	binary, err := once.(func() (string, error))()
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

// InstallBuild puts a build where the user's update puts it: attn and its host side by side,
// each renamed over the previous file, so running processes keep the old image while every
// later exec, such as an agent's hook, runs the new one.
func (s *Stack) InstallBuild(attn, host string) {
	s.T.Helper()
	dir := filepath.Join(s.Dir, "install")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		s.T.Fatal(err)
	}
	installed := filepath.Join(dir, "attn")
	if daemon := filepath.Join(filepath.Dir(attn), "attnd"); isFile(daemon) {
		installDaemon(s.T, daemon, filepath.Join(dir, "attnd"))
	}
	ReplaceFile(s.T, attn, installed)
	firstRun(s.T, installed, s.env())
	if host != "" {
		ReplaceFile(s.T, host, filepath.Join(dir, ptyhost.BinaryName))
	}
	link := filepath.Join(s.Dir, "bin", "attn")
	if err := os.Remove(link); err != nil {
		s.T.Fatal(err)
	}
	if err := os.Symlink(installed, link); err != nil {
		s.T.Fatal(err)
	}
	markAnotherBuild(installed, isAnotherBuild(attn))
	s.binary = installed
}

// firstRun runs a fresh install of attn, and through it attnd, once. macOS scans a new executable on its first run,
// 5 to 9.5 s under a landing's load (2026-12-08), so the scan happens while the test installs and not inside a
// deadline of what the test runs next.
func firstRun(t testing.TB, attn string, env []string) {
	t.Helper()
	cmd := exec.Command(attn, "--version")
	cmd.Env = env
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("run %s --version: %v\n%s", attn, err, output)
	}
}

// installDaemon puts the attnd at from in the place of to, which may be running. On a Mac to becomes a symlink. macOS
// checks each new program before its first start, one at a time for the whole machine, and a copy of the 393 MB debug
// attnd takes 9 to 12 s of that. Behind six copies, a new program of 2 MB waited 62 s (2026-12-27), longer than a test
// waits for an outpost. A symlink to an attnd that has started before starts in 0.03 s. A hard link takes 5 s, and can
// kill a daemon that is starting from another link. An update renames its attnd over the symlink and never writes to
// from. Linux has no such check, and its attnd would look for the PTY host beside from.
func installDaemon(t testing.TB, from, to string) {
	t.Helper()
	if runtime.GOOS != "darwin" {
		ReplaceFile(t, from, to)
		return
	}
	staged := to + ".new"
	_ = os.Remove(staged)
	if err := os.Symlink(from, staged); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(staged, to); err != nil {
		t.Fatal(err)
	}
}

// ReplaceFile puts a copy of the program from in the place of to, which may be running.
func ReplaceFile(t testing.TB, from, to string) {
	t.Helper()
	if err := replaceFileErr(from, to); err != nil {
		t.Fatal(err)
	}
}

func copyFileToStaged(from, staged string) error {
	var cmd *exec.Cmd
	switch runtime.GOOS {
	case "linux":
		cmd = exec.Command("cp", "--reflink=auto", from, staged)
	case "darwin":
		if err := exec.Command("cp", "-c", from, staged).Run(); err == nil {
			cmd = nil
		} else {
			cmd = exec.Command("cp", from, staged)
		}
	default:
		cmd = exec.Command("cp", from, staged)
	}
	if cmd != nil {
		if output, err := cmd.CombinedOutput(); err != nil {
			return fmt.Errorf("copy %s: %w\n%s", from, err, output)
		}
	}
	if err := os.Chmod(staged, 0o755); err != nil {
		_ = os.Remove(staged)
		return err
	}
	return nil
}

func replaceFileErr(from, to string) error {
	staged := to + ".new"
	_ = os.Remove(staged)
	if err := copyFileToStaged(from, staged); err != nil {
		return err
	}
	if err := os.Rename(staged, to); err != nil {
		_ = os.Remove(staged)
		return err
	}
	return nil
}

// StartRelease runs the installed published build. It speaks an older protocol than this test
// binary, so talk to it through ReleaseApp.
func (s *Stack) StartRelease() {
	s.T.Helper()
	s.launch()
}

// ReleaseApp connects to a daemon of a published build, without App's check that the daemon
// speaks this test binary's protocol.
func (s *Stack) ReleaseApp() *Peer {
	s.T.Helper()
	p := s.ConnectApp()
	p.Initial = Await[protocol.InitialStateMessage](p, protocol.EventInitialState, nil)
	return p
}
