package surface

import (
	"encoding/json"
	"fmt"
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

func chain(prefix string, n int) In {
	node := In{ID: fmt.Sprintf("%s%d", prefix, n), Kind: "col"}
	for i := n - 1; i >= 1; i-- {
		node = In{ID: fmt.Sprintf("%s%d", prefix, i), Kind: "col", Children: []In{node}}
	}
	return node
}

func TestNestingPastMaxDepthIsRefusedAcrossAddMoveAndReplace(t *testing.T) {
	t.Run("add", func(t *testing.T) {
		s := Load(nil)
		var list []string
		for i := 1; i <= MaxDepth; i++ {
			parent := "null"
			if i > 1 {
				parent = fmt.Sprintf("%q", fmt.Sprintf("n%d", i-1))
			}
			list = append(list, fmt.Sprintf(`["add", "n%d", %s, null, {"k": "col"}]`, i, parent))
		}
		if refused := s.Apply(ops(t, list...)); len(refused) != 0 {
			t.Fatalf("adding %d nested nodes was refused: %+v", MaxDepth, refused)
		}

		s2 := Load(nil)
		raw64, _ := json.Marshal([]any{"add", "n1", nil, nil, chain("n", MaxDepth)})
		if refused := s2.Apply([]json.RawMessage{raw64}); len(refused) != 0 {
			t.Fatalf("adding a subtree of depth %d was refused: %+v", MaxDepth, refused)
		}
		refused := s2.Apply(ops(t, fmt.Sprintf(`["add", "too-deep", "n%d", null, {"k": "col"}]`, MaxDepth)))
		if len(refused) != 1 || !strings.Contains(refused[0].Reason, "depth") {
			t.Fatalf("adding past MaxDepth was refused %+v, want depth refusal", refused)
		}
		if _, ok := s2.Node("too-deep"); ok {
			t.Fatalf("refused node too-deep was added to the surface")
		}

		s3 := Load(nil)
		raw65, _ := json.Marshal([]any{"add", "n1", nil, nil, chain("n", MaxDepth+1)})
		refused = s3.Apply([]json.RawMessage{raw65})
		if len(refused) != 1 || !strings.Contains(refused[0].Reason, "depth") {
			t.Fatalf("adding a subtree of depth %d was refused %+v, want depth refusal", MaxDepth+1, refused)
		}
		if got := written(s3); len(got) != 0 {
			t.Fatalf("refused subtree add wrote %v, want nothing", got)
		}
	})

	t.Run("move", func(t *testing.T) {
		build := func(aLen, bLen int) *Surface {
			s := Load(nil)
			rawA, _ := json.Marshal([]any{"add", "a1", nil, nil, chain("a", aLen)})
			rawB, _ := json.Marshal([]any{"add", "b1", nil, nil, chain("b", bLen)})
			if refused := s.Apply([]json.RawMessage{rawA, rawB}); len(refused) != 0 {
				t.Fatalf("setup refused: %+v", refused)
			}
			return s
		}
		half := MaxDepth / 2
		okSurface := build(half, MaxDepth-half)
		if refused := okSurface.Apply(ops(t, fmt.Sprintf(`["move", "b1", "a%d", null]`, half))); len(refused) != 0 {
			t.Fatalf("moving to exact MaxDepth was refused: %+v", refused)
		}

		deepSurface := build(half+1, MaxDepth-half)
		before := deepSurface.Changes("board")
		refused := deepSurface.Apply(ops(t, fmt.Sprintf(`["move", "b1", "a%d", null]`, half+1)))
		if len(refused) != 1 || !strings.Contains(refused[0].Reason, "depth") {
			t.Fatalf("moving past MaxDepth was refused %+v, want depth refusal", refused)
		}
		if len(deepSurface.Changes("board")) != len(before) {
			t.Fatalf("refused move changed the surface")
		}
		if b1, ok := deepSurface.Node("b1"); !ok || b1.Parent != Root {
			t.Fatalf("b1 moved despite refusal: %+v", b1)
		}
	})

	t.Run("replace", func(t *testing.T) {
		s := Load(nil)
		raw64, _ := json.Marshal([]In{chain("n", MaxDepth)})
		if refused := s.Replace(raw64); len(refused) != 0 {
			t.Fatalf("Replace at MaxDepth was refused: %+v", refused)
		}
		if _, ok := s.Node(fmt.Sprintf("n%d", MaxDepth)); !ok {
			t.Fatalf("n%d missing after Replace at MaxDepth", MaxDepth)
		}

		s2 := Load(nil)
		raw65, _ := json.Marshal([]In{chain("n", MaxDepth+1)})
		refused := s2.Replace(raw65)
		if len(refused) != 1 || refused[0].ID != fmt.Sprintf("n%d", MaxDepth+1) || !strings.Contains(refused[0].Reason, "depth") {
			t.Fatalf("Replace past MaxDepth was refused %+v, want refusal for n%d naming depth", refused, MaxDepth+1)
		}
		if _, ok := s2.Node(fmt.Sprintf("n%d", MaxDepth)); !ok {
			t.Fatalf("n%d missing after Replace", MaxDepth)
		}
		if _, ok := s2.Node(fmt.Sprintf("n%d", MaxDepth+1)); ok {
			t.Fatalf("n%d past MaxDepth was kept after Replace", MaxDepth+1)
		}
	})
}
