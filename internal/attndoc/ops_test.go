package attndoc_test

import (
	"encoding/json"
	"strings"
	"testing"

	"pgregory.net/rapid"

	"github.com/victorarias/attn/internal/attndoc"
)

func TestGoldenBlockOTVectors(t *testing.T) {
	var corpus struct {
		Converge []struct {
			Name        string       `json:"name"`
			Initial     string       `json:"initial"`
			ClientOps   []attndoc.Op `json:"client_ops"`
			ServerOps   []attndoc.Op `json:"server_ops"`
			ClientFirst bool         `json:"client_first"`
			Bare        bool         `json:"client_sends_no_old_text"`
			Want        string       `json:"want"`
		} `json:"converge"`
		Rejected []struct {
			Name          string       `json:"name"`
			Initial       string       `json:"initial"`
			Ops           []attndoc.Op `json:"ops"`
			ErrorContains string       `json:"error_contains"`
		} `json:"rejected"`
	}
	if err := json.Unmarshal(readGolden(t, "block_ot_vectors.json"), &corpus); err != nil {
		t.Fatalf("unmarshal block_ot_vectors.json: %v", err)
	}

	for _, tc := range corpus.Converge {
		t.Run(tc.Name, func(t *testing.T) {
			base, err := attndoc.ParseStrict([]byte(tc.Initial))
			if err != nil {
				t.Fatalf("ParseStrict(initial): %v", err)
			}

			afterServer, committedServer, err := attndoc.ApplyOps(base, tc.ServerOps)
			if err != nil {
				t.Fatalf("ApplyOps(server): %v", err)
			}
			afterClient, committedClient, err := attndoc.ApplyOps(base, tc.ClientOps)
			if err != nil {
				t.Fatalf("ApplyOps(client): %v", err)
			}
			roundTripOps := func(label string, ops []attndoc.Op) []attndoc.Op {
				raw, err := json.Marshal(ops)
				if err != nil {
					t.Fatalf("marshal %s ops: %v", label, err)
				}
				var out []attndoc.Op
				if err := json.Unmarshal(raw, &out); err != nil {
					t.Fatalf("unmarshal %s ops: %v", label, err)
				}
				return out
			}
			committedServer = roundTripOps("server", committedServer)
			committedClient = roundTripOps("client", committedClient)
			for i := range committedClient {
				if tc.Bare {
					committedClient[i].OldText, committedClient[i].OldTexts = nil, nil
				}
			}
			transformedClient := attndoc.TransformOps(committedClient, committedServer, tc.ClientFirst)
			serverFirstDoc, _, err := attndoc.ApplyOps(afterServer, transformedClient)
			if err != nil {
				t.Fatalf("ApplyOps(transformedClient): %v", err)
			}
			gotServerFirst, err := attndoc.MarshalCanonical(serverFirstDoc)
			if err != nil {
				t.Fatalf("MarshalCanonical(serverFirst): %v", err)
			}
			if string(gotServerFirst) != tc.Want {
				t.Fatalf("server-first mismatch:\ngot:\n%s\nwant:\n%s", gotServerFirst, tc.Want)
			}

			transformedServer := attndoc.TransformOps(committedServer, committedClient, !tc.ClientFirst)
			clientFirstDoc, _, err := attndoc.ApplyOps(afterClient, transformedServer)
			if err != nil {
				t.Fatalf("ApplyOps(transformedServer): %v", err)
			}
			gotClientFirst, err := attndoc.MarshalCanonical(clientFirstDoc)
			if err != nil {
				t.Fatalf("MarshalCanonical(clientFirst): %v", err)
			}
			if string(gotClientFirst) != tc.Want {
				t.Fatalf("client-first TP1 divergence:\ngot:\n%s\nwant:\n%s", gotClientFirst, tc.Want)
			}
		})
	}

	for _, tc := range corpus.Rejected {
		t.Run("reject_"+tc.Name, func(t *testing.T) {
			base, err := attndoc.ParseStrict([]byte(tc.Initial))
			if err != nil {
				t.Fatalf("ParseStrict(initial): %v", err)
			}
			_, _, err = attndoc.ApplyOps(base, tc.Ops)
			if err == nil {
				t.Fatalf("expected error containing %q, got nil", tc.ErrorContains)
			}
			if !strings.Contains(strings.ToLower(err.Error()), strings.ToLower(tc.ErrorContains)) {
				t.Fatalf("error = %q, want substring %q", err.Error(), tc.ErrorContains)
			}
		})
	}
}

func TestBlockOTTP1ConvergenceProperty(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		initialText := rapid.StringOfN(rapid.SampledFrom([]rune{'a', 'b', 'c', '日', '🚀'}), 0, 8, -1).Draw(t, "text")
		base := attndoc.Doc{
			V: attndoc.SchemaVersion,
			Blocks: []attndoc.Block{
				{ID: "b1", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: initialText}}},
			},
		}
		if initialText == "" {
			base.Blocks[0].C = nil
		}

		boundaries := func(s string) []int {
			out := []int{0}
			for i := range s {
				if i > 0 {
					out = append(out, i)
				}
			}
			if len(s) > 0 {
				out = append(out, len(s))
			}
			return out
		}

		drawOps := func(label, splitID string) []attndoc.Op {
			bs := boundaries(initialText)
			kind := rapid.IntRange(0, 5).Draw(t, label+"_kind")
			switch kind {
			case 0:
				at := rapid.SampledFrom(bs).Draw(t, label+"_at")
				var delCandidates []int
				for _, b := range bs {
					if b >= at {
						delCandidates = append(delCandidates, b-at)
					}
				}
				del := rapid.SampledFrom(delCandidates).Draw(t, label+"_del")
				ins := rapid.StringOfN(rapid.SampledFrom([]rune{'x', 'y', '本', '🔥'}), 0, 3, -1).Draw(t, label+"_ins")
				return []attndoc.Op{{Op: attndoc.OpSplice, BlockID: "b1", At: at, Del: del, Ins: ins}}
			case 1:
				at := rapid.SampledFrom(bs).Draw(t, label+"_split_at")
				return []attndoc.Op{{Op: attndoc.OpSplit, BlockID: "b1", At: at, NewID: splitID, NewType: attndoc.BlockParagraph}}
			case 2:
				s := rapid.SampledFrom(bs).Draw(t, label+"_fmt_start")
				var ends []int
				for _, b := range bs {
					if b >= s {
						ends = append(ends, b)
					}
				}
				e := rapid.SampledFrom(ends).Draw(t, label+"_fmt_end")
				return []attndoc.Op{{Op: attndoc.OpFormat, BlockID: "b1", Start: s, End: e, Mark: &attndoc.Mark{Tag: attndoc.MarkBold}, Mode: attndoc.FormatAdd}}
			case 3:
				at := rapid.SampledFrom(bs).Draw(t, label+"_sj_at")
				return []attndoc.Op{
					{Op: attndoc.OpSplit, BlockID: "b1", At: at, NewID: splitID, NewType: attndoc.BlockParagraph},
					{Op: attndoc.OpJoin, TargetID: "b1", SourceID: splitID},
				}
			case 4:
				at := rapid.SampledFrom(bs).Draw(t, label+"_sej_at")
				ins := rapid.StringOfN(rapid.SampledFrom([]rune{'x', 'y', '本', '🔥'}), 1, 2, -1).Draw(t, label+"_sej_ins")
				return []attndoc.Op{
					{Op: attndoc.OpSplit, BlockID: "b1", At: at, NewID: splitID, NewType: attndoc.BlockParagraph},
					{Op: attndoc.OpSplice, BlockID: splitID, At: 0, Ins: ins},
					{Op: attndoc.OpJoin, TargetID: "b1", SourceID: splitID},
				}
			default:
				newText := rapid.StringOfN(rapid.SampledFrom([]rune{'a', 'b', 'c', 'z', '日', '🚀'}), 0, 8, -1).Draw(t, label+"_replace_text")
				newType := rapid.SampledFrom([]string{attndoc.BlockParagraph, attndoc.BlockHeading2}).Draw(t, label+"_replace_type")
				var runs []attndoc.Run
				if newText != "" {
					runs = []attndoc.Run{{Text: newText}}
				}
				return []attndoc.Op{{Op: attndoc.OpReplace, BlockID: "b1", Block: &attndoc.Block{ID: "b1", T: newType, C: runs}}}
			}
		}

		aOps := drawOps("a", "b_a")
		bOps := drawOps("b", "b_b")
		hasSplit := func(ops []attndoc.Op) bool {
			for _, op := range ops {
				if op.Op == attndoc.OpSplit {
					return true
				}
			}
			return false
		}
		if hasSplit(aOps) && hasSplit(bOps) {
			t.Skip("two concurrent splits create distinct sibling IDs")
		}
		aFirst := rapid.Bool().Draw(t, "aFirst")

		afterA, committedA, err := attndoc.ApplyOps(base, aOps)
		if err != nil {
			t.Fatalf("ApplyOps(a): %v", err)
		}
		afterB, committedB, err := attndoc.ApplyOps(base, bOps)
		if err != nil {
			t.Fatalf("ApplyOps(b): %v", err)
		}
		aThenB, _, err := attndoc.ApplyOps(afterA, attndoc.TransformOps(committedB, committedA, !aFirst))
		if err != nil {
			t.Fatalf("ApplyOps(a then b'): %v", err)
		}
		bThenA, _, err := attndoc.ApplyOps(afterB, attndoc.TransformOps(committedA, committedB, aFirst))
		if err != nil {
			t.Fatalf("ApplyOps(b then a'): %v", err)
		}
		rawAB, _ := attndoc.MarshalCanonical(aThenB)
		rawBA, _ := attndoc.MarshalCanonical(bThenA)
		if string(rawAB) != string(rawBA) {
			t.Fatalf("TP1 divergence:\nA->B':\n%s\nB->A':\n%s", rawAB, rawBA)
		}
	})
}
