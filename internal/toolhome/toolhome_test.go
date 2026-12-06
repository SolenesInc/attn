package toolhome

import (
	"testing"
)

func TestDir_EnvVarUnset_PanicsUnderTest(t *testing.T) {
	t.Setenv(EnvVar, "")
	t.Setenv(ScratchEnvVar, "")

	defer func() {
		r := recover()
		if r == nil {
			t.Fatal("expected Dir() to panic when ATTN_TOOL_HOME is unset under go test, but it did not")
		}
	}()

	_, _ = Dir()
	t.Fatal("unreachable: Dir() should have panicked before returning")
}
