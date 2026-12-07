package testworld

import (
	"fmt"
	"path/filepath"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/buildinfo"
)

var formatBinaries sync.Map

// AttnBinaryWithSnapshotFormat is this source built with snapshot format, under a source fingerprint of its own as
// every shipped build has, so attn daemon ensure replaces a daemon of any other build with it.
func AttnBinaryWithSnapshotFormat(t testing.TB, format string) string {
	t.Helper()
	build, _ := formatBinaries.LoadOrStore(format, sync.OnceValues(func() (string, error) {
		if processDir == "" {
			return "", fmt.Errorf("testworld.AttnBinaryWithSnapshotFormat builds into the process directory that testworld.Main creates; call it from TestMain")
		}
		o := buildinfo.DefaultOverride()
		o.SnapshotFormat = format
		o.SourceFingerprint = "git:snapshot-format-" + format
		return buildPair(filepath.Join(processDir, "bin", "attn-format-"+format), o)
	}))
	binary, err := build.(func() (string, error))()
	if err != nil {
		t.Fatal(err)
	}
	return binary
}

func (s *Stack) StartBinary(binary string, vars ...string) {
	s.T.Helper()
	s.binary = binary
	s.start(vars...)
}

func (s *Stack) StartBinaryHeldAt(binary string, p *Pause) {
	s.T.Helper()
	s.binary = binary
	s.launch()
	p.Await()
}

func (s *Stack) StartWith(vars ...string) {
	s.T.Helper()
	s.start(vars...)
}
