package portdriver_test

import (
	"os"
	"runtime"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// transcriptsEnv names a build of the port's transcript_call example.
const transcriptsEnv = "ATTN_CLAUDESDK_TRANSCRIPTS"

// TestEveryTranscriptCaseReplays: the port gives the reference's result, bytes, files and warnings for every committed
// transcript.
func TestEveryTranscriptCaseReplays(t *testing.T) {
	bin := os.Getenv(transcriptsEnv)
	if bin == "" {
		t.Skipf("%s names no build of the port's transcript_call example; make test-rust-claude-sdk builds one", transcriptsEnv)
	}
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
			got, err := portdriver.Transcript(bin, c, t.TempDir())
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
