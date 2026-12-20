package surface

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"
)

func stored(nodes ...[3]string) map[string]any {
	out := map[string]any{}
	for _, n := range nodes {
		out[n[0]] = map[string]any{"k": "col", "parent": n[1], "at": n[2]}
	}
	return out
}

func ops(t *testing.T, list ...string) []json.RawMessage {
	t.Helper()
	var out []json.RawMessage
	for _, op := range list {
		out = append(out, json.RawMessage(op))
	}
	return out
}

func written(s *Surface) []string {
	var paths []string
	for _, change := range s.Changes("board") {
		paths = append(paths, strings.Join(change.Path[2:], "/"))
	}
	slices.Sort(paths)
	return paths
}

func TestKeptNodesWhoseParentsDoNotLeadToTheTopAreRefusedAndASurfaceSentWholeRemovesThem(t *testing.T) {
	cases := []struct {
		name   string
		broken [][3]string
		under  string
	}{
		{"under a missing node", [][3]string{{"b", "gone", "a0"}}, "b"},
		{"in a loop of two", [][3]string{{"x", "y", "a0"}, {"y", "x", "a0"}}, "x"},
		{"its own parent", [][3]string{{"s", "s", "a0"}}, "s"},
		{"with an empty id", [][3]string{{"", "", "a1"}}, ""},
	}
	for _, tc := range cases {
		kept := stored(append([][3]string{{"main", "", "a0"}, {"c1", "main", "a0"}}, tc.broken...)...)
		s := Load(kept)
		refused := s.Apply(ops(t, `["move", "c1", "`+tc.under+`", null]`))
		if tc.under != "" && len(refused) != 1 {
			t.Errorf("%s: moving c1 under %s was refused %+v, want one refusal", tc.name, tc.under, refused)
		}
		if got := written(s); len(got) != 0 && tc.under != "" {
			t.Errorf("%s: the refused move wrote %v", tc.name, got)
		}

		s = Load(kept)
		if refused := s.Replace(json.RawMessage(`[{"id": "main", "k": "col", "c": [{"id": "c1", "k": "col"}]}]`)); refused != nil {
			t.Fatalf("%s: the whole surface was refused %+v", tc.name, refused)
		}
		var want []string
		for _, n := range tc.broken {
			want = append(want, n[0])
		}
		slices.Sort(want)
		if got := written(s); !slices.Equal(got, want) {
			t.Errorf("%s: the whole surface sent again wrote %v, want only the strays %v removed", tc.name, got, want)
		}
	}
}

func TestAWholeSurfaceWithNoRoomForANodeChangesNothing(t *testing.T) {
	s := Load(stored([3]string{"main", "", "a0"}, [3]string{"k1", "main", "!"}, [3]string{"old", "", "a1"}))
	refused := s.Replace(json.RawMessage(`[{"id": "main", "k": "col", "c": [{"id": "new", "k": "col"}, {"id": "k1", "k": "col"}]}]`))
	if len(refused) != 1 || !strings.Contains(refused[0].Reason, "not changed") {
		t.Fatalf("a surface whose new node fits nowhere was refused %+v, want one refusal saying nothing changed", refused)
	}
	if got := written(s); len(got) != 0 {
		t.Fatalf("the refused surface wrote %v, want nothing", got)
	}
}

func TestAMoveBeforeItselfIsANoOpOnlyUnderItsOwnParent(t *testing.T) {
	kept := stored([3]string{"main", "", "a0"}, [3]string{"other", "", "a1"}, [3]string{"c1", "main", "a0"})
	cases := []struct {
		parent  string
		refused bool
	}{
		{"main", false},
		{"other", true},
	}
	for _, tc := range cases {
		s := Load(kept)
		refused := s.Apply(ops(t, `["move", "c1", "`+tc.parent+`", "c1"]`))
		if (len(refused) == 1) != tc.refused {
			t.Errorf("move c1 under %s before c1 was refused %+v, want refused %v", tc.parent, refused, tc.refused)
		}
		if got := written(s); len(got) != 0 {
			t.Errorf("move c1 under %s before c1 wrote %v, want nothing", tc.parent, got)
		}
	}
}
