package textdiff

import (
	"slices"
	"testing"

	"pgregory.net/rapid"
)

func TestChangedKeepsALongestCommonSubsequence(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		token := rapid.SampledFrom([]string{"a", "b", "c", "d", "}", ""})
		a := rapid.SliceOfN(token, 0, 40).Draw(t, "a")
		b := rapid.SliceOfN(token, 0, 40).Draw(t, "b")
		aChanged, bChanged, _ := Changed(a, b, 1<<30)
		var aKept, bKept []string
		for i, changed := range aChanged {
			if !changed {
				aKept = append(aKept, a[i])
			}
		}
		for j, changed := range bChanged {
			if !changed {
				bKept = append(bKept, b[j])
			}
		}
		if !slices.Equal(aKept, bKept) {
			t.Fatalf("unchanged tokens differ:\n%q\n%q", aKept, bKept)
		}
		if want := lcsLength(a, b); len(aKept) != want {
			t.Fatalf("kept %d tokens; the longest common subsequence has %d", len(aKept), want)
		}
	})
}

func lcsLength(a, b []string) int {
	table := make([][]int, len(a)+1)
	for i := range table {
		table[i] = make([]int, len(b)+1)
	}
	for i := len(a) - 1; i >= 0; i-- {
		for j := len(b) - 1; j >= 0; j-- {
			if a[i] == b[j] {
				table[i][j] = table[i+1][j+1] + 1
			} else {
				table[i][j] = max(table[i+1][j], table[i][j+1])
			}
		}
	}
	return table[0][0]
}
