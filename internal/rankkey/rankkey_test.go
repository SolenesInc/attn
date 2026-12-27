package rankkey

import (
	"testing"
)

func less(a, b string) bool { return a < b }

func noTrailingMinDigit(t *testing.T, k string) {
	t.Helper()
	if k == "" {
		t.Fatalf("generated key is empty")
	}
	if k[len(k)-1] == digits[0] {
		t.Fatalf("key %q ends in the minimum digit %q (loses subdivision room)", k, string(digits[0]))
	}
}

func TestBruteForceBetweenAllShortPairs(t *testing.T) {
	alpha := []byte{digits[0], digits[1], digits[base/2], digits[base-1]}
	var corpus []string
	corpus = append(corpus, "")
	for _, c0 := range alpha {
		if c0 == digits[0] {
			continue
		}
		corpus = append(corpus, string(c0))
	}
	for _, c0 := range alpha {
		for _, c1 := range alpha {
			if c1 == digits[0] {
				continue
			}
			corpus = append(corpus, string([]byte{c0, c1}))
		}
	}

	for _, a := range corpus {
		for _, b := range corpus {
			k, err := Between(a, b)
			emptyInterval := a != "" && b != "" && a >= b
			if emptyInterval {
				if err == nil {
					t.Fatalf("Between(%q,%q): expected error for empty interval", a, b)
				}
				continue
			}
			if err != nil {
				t.Fatalf("Between(%q,%q): unexpected error: %v", a, b, err)
			}
			if a != "" && !less(a, k) {
				t.Fatalf("Between(%q,%q)=%q: not a < k", a, b, k)
			}
			if b != "" && !less(k, b) {
				t.Fatalf("Between(%q,%q)=%q: not k < b", a, b, k)
			}
			noTrailingMinDigit(t, k)
		}
	}
}
