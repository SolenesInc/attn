package surface

import (
	"encoding/json"
	"math/rand/v2"
	"slices"
	"strings"
	"testing"
)

func TestPositionsSortWhereTheyArePutAndStayShort(t *testing.T) {
	rng := rand.New(rand.NewPCG(1, 2))
	var keys []string
	for range 5000 {
		i := rng.IntN(len(keys) + 1)
		switch rng.IntN(3) {
		case 0:
			i = len(keys)
		case 1:
			i = 0
		}
		lo, hi := "", ""
		if i > 0 {
			lo = keys[i-1]
		}
		if i < len(keys) {
			hi = keys[i]
		}
		key, err := Between(lo, hi)
		if err != nil {
			t.Fatalf("Between(%q, %q): %v", lo, hi, err)
		}
		if (lo != "" && key <= lo) || (hi != "" && key >= hi) || !validPosition(key) {
			t.Fatalf("Between(%q, %q) = %q, which does not sort between them", lo, hi, key)
		}
		keys = slices.Insert(keys, i, key)
	}
	var appended []string
	at := ""
	for range 4000 {
		next, err := Between(at, "")
		if err != nil {
			t.Fatal(err)
		}
		appended, at = append(appended, next), next
	}
	if len(at) > 4 {
		t.Fatalf("the 4,000th card put at the end has position %q, want 4 characters or fewer", at)
	}
	spread, err := Spread("a0", "a1", 4000)
	if err != nil {
		t.Fatal(err)
	}
	if !slices.IsSorted(spread) || len(slices.Compact(slices.Clone(spread))) != 4000 {
		t.Fatalf("Spread gave positions out of order or repeated")
	}
	longest := slices.MaxFunc(spread, func(a, b string) int { return len(a) - len(b) })
	if len(longest) > 6 {
		t.Fatalf("4,000 positions spread between neighbours reach %q, want 6 characters or fewer", longest)
	}
}

func board(cards ...string) json.RawMessage {
	var lane strings.Builder
	for i, card := range cards {
		if i > 0 {
			lane.WriteString(",")
		}
		lane.WriteString(`{"id": "` + card + `", "k": "card", "c": [{"id": "` + card + `.t", "k": "text", "p": {"text": "` + card + `"}}]}`)
	}
	return json.RawMessage(`[{"id": "todo", "k": "col", "p": {"head": "Todo"}, "c": [` + lane.String() + `]}]`)
}

func TestAWholeSurfaceSentAgainWritesOnlyWhatChanged(t *testing.T) {
	s := Load(nil)
	if refused := s.Replace(board("c1", "c2", "c3")); refused != nil {
		t.Fatalf("first board refused: %+v", refused)
	}
	first := s.Changes("board")
	if len(first) != 7 {
		t.Fatalf("the first board wrote %d paths, want its 7 nodes", len(first))
	}
	tree := map[string]any{}
	for _, change := range first {
		tree[change.Path[2]] = change.Value
	}

	cases := []struct {
		name  string
		cards []string
		want  []string
	}{
		{"the same board", []string{"c1", "c2", "c3"}, nil},
		{"one new card at the end", []string{"c1", "c2", "c3", "c4"}, []string{"c4", "c4.t"}},
		{"one new card in the middle", []string{"c1", "c4", "c2", "c3"}, []string{"c4", "c4.t"}},
		{"a card moved to the top", []string{"c3", "c1", "c2"}, []string{"c3/at"}},
		{"a card removed", []string{"c1", "c3"}, []string{"c2", "c2.t"}},
	}
	for _, tc := range cases {
		s := Load(tree)
		if refused := s.Replace(board(tc.cards...)); refused != nil {
			t.Fatalf("%s: refused %+v", tc.name, refused)
		}
		var got []string
		for _, change := range s.Changes("board") {
			got = append(got, strings.Join(change.Path[2:], "/"))
		}
		slices.Sort(got)
		if !slices.Equal(got, tc.want) {
			t.Errorf("%s wrote %v, want %v", tc.name, got, tc.want)
		}
		var order []string
		for _, id := range s.Children("todo") {
			order = append(order, id)
		}
		if !slices.Equal(order, tc.cards) {
			t.Errorf("%s: the lane holds %v, want %v", tc.name, order, tc.cards)
		}
	}
}
