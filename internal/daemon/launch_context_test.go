package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/daemon"
)

func TestInstructionsVersionTracksCrewPrimingAndNotebookRoot(t *testing.T) {
	daemon.VerifyInstructionsVersionTracksCrewPrimingAndNotebookRoot(t, t.TempDir())
}
