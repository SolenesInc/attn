package rankkey

import (
	"testing"

	"pgregory.net/rapid"
)

func TestBetweenGrowsKeysByAtMostOneDigit(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		lo := rapid.StringOfN(rapid.SampledFrom([]rune(digits)), 0, 8, -1).Draw(t, "lo")
		hi := rapid.StringOfN(rapid.SampledFrom([]rune(digits)), 0, 8, -1).Draw(t, "hi")
		if lo != "" && hi != "" && lo >= hi {
			t.Skip("empty interval")
		}
		k, err := Between(lo, hi)
		if err != nil {
			t.Fatalf("Between(%q, %q): %v", lo, hi, err)
		}
		bound := max(len(lo), len(hi))
		if len(k) > bound+1 {
			t.Fatalf("Between(%q, %q) = %q is %d digits, more than one past its longest bound (%d)",
				lo, hi, k, len(k), bound)
		}
	})
}
