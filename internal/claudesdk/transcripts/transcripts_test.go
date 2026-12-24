package transcripts_test

import (
	"bytes"
	"errors"
	"io"
	"os"
	"runtime"
	"strings"
	"testing"
	"testing/iotest"

	"github.com/victorarias/attn/internal/claudesdk/transcripts"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// TestEveryTranscriptCaseReplays: the port gives the reference's result, bytes, files and warnings for every committed
// transcript.
func TestEveryTranscriptCaseReplays(t *testing.T) {
	cases, err := corpus.TranscriptCases()
	if err != nil {
		t.Fatal(err)
	}
	if len(cases) == 0 {
		t.Fatal("the corpus holds no transcript case")
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			if len(c.Modes) > 0 && os.Geteuid() == 0 {
				t.Skip("root reads a file whatever its permissions")
			}
			// The default macOS file system takes two such names for one file.
			if runtime.GOOS == "darwin" && namesDifferOnlyInCase(c.Files) {
				t.Skip("two of its files differ only in case")
			}
			got, err := portdriver.Transcript(c, t.TempDir())
			if err != nil {
				t.Fatal(err)
			}
			if d := c.Want.Difference(got); d != "" {
				t.Error(d)
			}
		})
	}
}

func namesDifferOnlyInCase(files map[string]sdkparity.Lines) bool {
	folded := map[string]bool{}
	for name := range files {
		folded[strings.ToLower(name)] = true
	}
	return len(folded) < len(files)
}

type destination struct {
	bytes.Buffer
	fails  error
	closed int
}

func (d *destination) Write(p []byte) (int, error) {
	if d.fails != nil {
		return 0, d.fails
	}
	return d.Buffer.Write(p)
}

func (d *destination) Close() error {
	d.closed++
	return nil
}

func TestAFailedCopyReturnsTheErrorAndClosesTheFork(t *testing.T) {
	const line = `{"parentUuid":null,"type":"user","uuid":"u1","sessionId":"s"}` + "\n"
	failure := errors.New("disk gone")
	for name, tc := range map[string]struct {
		source  io.Reader
		fork    destination
		written string
	}{
		"source": {source: io.MultiReader(strings.NewReader(line), iotest.ErrReader(failure)), written: line},
		"fork":   {source: strings.NewReader(line), fork: destination{fails: failure}},
	} {
		t.Run(name, func(t *testing.T) {
			_, err := transcripts.CopyTranscriptForFork(tc.source, &tc.fork, transcripts.ForkCopyOptions{SessionID: "fork"})
			if !errors.Is(err, failure) {
				t.Errorf("got error %v, want %v", err, failure)
			}
			if tc.fork.closed != 1 {
				t.Errorf("the fork was closed %d times", tc.fork.closed)
			}
			if got := tc.fork.String(); got != tc.written {
				t.Errorf("the fork holds %q, want %q", got, tc.written)
			}
		})
	}
}
