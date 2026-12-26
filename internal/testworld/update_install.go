package testworld

import (
	"crypto/sha256"
	"fmt"
	"net/http"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/buildinfo"
)

// AttnSourceBinaryFrom builds a source-channel attn that records repository as where it came from.
func AttnSourceBinaryFrom(t testing.TB, version, repository string) string {
	t.Helper()
	dir := filepath.Join(processDir, "bin", fmt.Sprintf("attn-source-%x", sha256.Sum256([]byte(version+repository))))
	binary, err := buildPair(dir, sourceBuild(version, repository))
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

// AttnSourceBuildOf is the attn at attn, with the attnd beside it, as a source-channel build of version.
func AttnSourceBuildOf(t testing.TB, attn, version, repository string) string {
	t.Helper()
	binary, err := writePatchedPair(t.TempDir(), attn, sourceBuild(version, repository))
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

func sourceBuild(version, repository string) buildinfo.Override {
	o := buildinfo.DefaultOverride()
	o.Version = version
	o.Channel = "source"
	o.SourceFingerprint = "git:" + version
	o.RepositoryPath = repository
	return o
}

// FreeWSPort stops the harness holding the WebSocket port, so a daemon attn starts by itself can bind it.
func (s *Stack) FreeWSPort() {
	_ = s.wsListener.Close()
}

// ServeWS answers the CLI's requests to the daemon's port with handler, in place of a daemon.
func (s *Stack) ServeWS(handler http.Handler) {
	server := &http.Server{Handler: handler}
	go func() { _ = server.Serve(s.wsListener) }()
	s.T.Cleanup(func() { _ = server.Close() })
}

// AwaitDaemonReplaced waits for the daemon the harness started to exit after attn replaced it.
// From then on the replacement is stopped through the CLI.
func (s *Stack) AwaitDaemonReplaced() {
	s.T.Helper()
	s.failOnRace(<-s.exited)
	s.daemon, s.exited = nil, nil
	s.T.Cleanup(func() { s.Attn("daemon", "stop") })
}
