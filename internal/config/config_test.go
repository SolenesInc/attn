package config

import (
	"strings"
	"testing"
)

func TestValidateInstance_RejectsBadNames(t *testing.T) {
	cases := []string{
		"has space",
		"has/slash",
		"with.dot",
		"-leadingdash",
		"UPPER_CASE_UNDERSCORE",
		strings.Repeat("a", 17),
	}
	for _, bad := range cases {
		t.Run(bad, func(t *testing.T) {
			t.Setenv("ATTN_INSTANCE", bad)
			if err := ValidateInstance(); err == nil {
				t.Errorf("ValidateInstance() accepted %q, expected error", bad)
			}
			if got := Instance(); got != "" {
				t.Errorf("Instance() = %q for invalid input %q, want empty", got, bad)
			}
		})
	}
}
