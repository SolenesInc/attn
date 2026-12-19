package attndoc

import (
	"strings"
	"testing"
)

const keptSourceMarkdown = "first https://example.com/x\n\nsecond <br> line\n\n> q1\n> q2\n\n- [ ] one\n- [x] two\n\nlast https://example.com/y\n"

func TestKeptSourceSurvivesUnchangedBlocksAndDropsOnEdits(t *testing.T) {
	doc := ImportMarkdownKeepingSource(keptSourceMarkdown)
	if got := ExportMarkdown(doc); got != keptSourceMarkdown {
		t.Fatalf("an unedited import must export its source:\ngot  %q\nwant %q", got, keptSourceMarkdown)
	}
	if got := ExportMarkdown(ImportMarkdown(keptSourceMarkdown)); got == keptSourceMarkdown {
		t.Fatalf("the plain import must stay lossy for this source, or the test proves nothing: %q", got)
	}

	second := doc.Blocks[1].ID
	edited, _, err := ApplyOps(doc, []Op{{Op: OpSplice, BlockID: second, At: 0, Del: 6, Ins: "SECOND"}})
	if err != nil {
		t.Fatal(err)
	}
	want := strings.Replace(keptSourceMarkdown, "second <br> line", "SECOND \\\n line", 1)
	if got := ExportMarkdown(edited); got != want {
		t.Fatalf("only the edited block may change:\ngot  %q\nwant %q", got, want)
	}

	moved, _, err := ApplyOps(doc, []Op{{Op: OpMove, BlockID: doc.Blocks[0].ID, ParentID: "", Index: 5}})
	if err != nil {
		t.Fatal(err)
	}
	wantMoved := "second <br> line\n\n> q1\n> q2\n\n- [ ] one\n- [x] two\n\nlast https://example.com/y\n\nfirst https://example.com/x\n"
	if got := ExportMarkdown(moved); got != wantMoved {
		t.Fatalf("a moved block keeps its source:\ngot  %q\nwant %q", got, wantMoved)
	}

	toggled, _, err := ApplyOps(doc, []Op{{Op: OpSetAttr, BlockID: doc.Blocks[3].ID, Key: "checked", Value: []byte("true")}})
	if err != nil {
		t.Fatal(err)
	}
	if got, want := ExportMarkdown(toggled), strings.Replace(keptSourceMarkdown, "- [ ] one", "- [x] one", 1); got != want {
		t.Fatalf("a toggled checklist item re-exports its list:\ngot  %q\nwant %q", got, want)
	}
}

func TestWholeDocDiffKeepsTheSourceOfUntouchedBlocks(t *testing.T) {
	doc := ImportMarkdownKeepingSource(keptSourceMarkdown)
	edited := strings.Replace(keptSourceMarkdown, "second <br> line", "second line", 1)
	ops, err := PlanWholeDocDiff(doc, edited, Guard{})
	if err != nil {
		t.Fatal(err)
	}
	next, _, err := ApplyOps(doc, ops)
	if err != nil {
		t.Fatal(err)
	}
	if got := ExportMarkdown(next); got != edited {
		t.Fatalf("a whole-body edit may change only the blocks it touched:\ngot  %q\nwant %q", got, edited)
	}
}

func TestStrReplaceMatchesTheTextAnAgentReadsFromAKeptSourceExport(t *testing.T) {
	const source = "intro\n\n|a|b|\n|-|-|\n|1|2|\n|3|4|\n\nline one<br>line two\n"
	doc := ImportMarkdownKeepingSource(source)
	for _, old := range []string{"|3|4|", "line one<br>line two"} {
		ops, err := PlanStrReplace(doc, old, "changed", Guard{AllowDelete: true})
		if err != nil {
			t.Fatalf("--old %q copied from the export was refused: %v", old, err)
		}
		next, _, err := ApplyOps(doc, ops)
		if err != nil {
			t.Fatal(err)
		}
		if got := ExportMarkdown(next); !strings.Contains(got, "changed") || !strings.HasPrefix(got, "intro\n\n") {
			t.Fatalf("--old %q produced %q", old, got)
		}
	}
}

func TestKeptSourceKeepsTheClosingFenceOfBlocksNotAtTopLevel(t *testing.T) {
	for name, source := range map[string]string{
		"list item":   "1. step\n\n   ```sh\n   cmd\n   ```\n\nNext https://x.y/z\n",
		"nested list": "- a\n  - b\n    ```\n    c\n    ```\n\nz https://x.y/z\n",
		"empty fence": "intro\n\n```\n```\n\npara https://a.b/c\n",
		"quote":       "> quoted\n>\n> ```\n> code\n> ```\n\nafter https://x.y/z\n",
	} {
		t.Run(name, func(t *testing.T) {
			doc := ImportMarkdownKeepingSource(source)
			exported := ExportMarkdown(doc)
			if plainExport(ImportMarkdown(exported).Blocks) != plainExport(ImportMarkdown(source).Blocks) {
				t.Fatalf("the export no longer parses to the source's blocks:\nsource %q\nexport %q", source, exported)
			}
			if !strings.Contains(exported, "https://") || strings.Contains(exported, "](") {
				t.Fatalf("the URL after the block should keep its source text: %q", exported)
			}
		})
	}
}

func TestKeptSourceGuardsContextDependentBoundaries(t *testing.T) {
	t.Run("unterminated_code_fence_does_not_swallow_appended_block", func(t *testing.T) {
		doc := ImportMarkdownKeepingSource("```go\nfmt.Println(1)\n")
		next, _, err := ApplyOps(doc, []Op{{
			Op:       OpInsert,
			ParentID: "",
			Index:    len(doc.Blocks),
			Block:    &Block{ID: "b_after", T: BlockHeading2, C: []Run{{Text: "Summary"}}},
		}})
		if err != nil {
			t.Fatal(err)
		}
		exported := ExportMarkdown(next)
		reparsed := ImportMarkdown(exported)
		if len(reparsed.Blocks) != 2 || reparsed.Blocks[0].T != BlockCode || reparsed.Blocks[1].T != BlockHeading2 {
			t.Fatalf("appended heading was swallowed by unterminated fence:\nexport:\n%s\nblocks: %+v", exported, reparsed.Blocks)
		}
	})

	t.Run("indented_code_block_does_not_merge_into_preceding_list", func(t *testing.T) {
		doc := ImportMarkdownKeepingSource("intro\n\n    indented()\n")
		next, _, err := ApplyOps(doc, []Op{
			{Op: OpDelete, BlockID: doc.Blocks[0].ID},
			{
				Op:       OpInsert,
				ParentID: "",
				Index:    0,
				Block:    &Block{ID: "b_list", T: BlockBullet, Kids: []Block{{ID: "b_li", T: BlockListItem, C: []Run{{Text: "item"}}}}},
			},
		})
		if err != nil {
			t.Fatal(err)
		}
		exported := ExportMarkdown(next)
		reparsed := ImportMarkdown(exported)
		if len(reparsed.Blocks) != 2 || reparsed.Blocks[0].T != BlockBullet || reparsed.Blocks[1].T != BlockCode {
			t.Fatalf("indented code merged into preceding list:\nexport:\n%s\nblocks: %+v", exported, reparsed.Blocks)
		}
	})
}
