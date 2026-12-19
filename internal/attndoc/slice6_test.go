package attndoc

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
)

func TestImportAndExportWithSlicesByteIdenticalAndEdgeCases(t *testing.T) {
	cases := []struct {
		name string
		src  string
	}{
		{
			name: "mixed_markdown_with_setext_ref_links_fences_breaks_and_crlf",
			src: "Title Heading\r\n=============\r\n\r\n" +
				"See [the spec][spec] and *custom* formatting.\r\n\r\n" +
				"---\r\n\r\n" +
				"```go\r\nfmt.Println(\"hi\")\r\n```\r\n\r\n" +
				"- [ ] first task\r\n- [x] second task\r\n\r\n" +
				"| Name | Role |\r\n| --- | ---: |\r\n| Ada | Eng |\r\n\r\n" +
				"[spec]: https://example.com/spec \"Spec\"\r\n",
		},
		{
			name: "leading_comments_empty_fence_and_header_only_table",
			src:  "\n<!-- banner -->\n\n# Heading\n\n```\n```\n\n| A | B |\n|---|---|\n\n> [!WARNING]\n> Watch out\n\n* alpha\n* beta\n",
		},
		{
			name: "no_trailing_newline",
			src:  "# Solo\n\nParagraph without newline",
		},
		{
			name: "ref_link_before_thematic_break_and_empty_fence",
			src:  "See [spec][1].\n\n[1]: https://example.com\n\n---\n\n```\n```\n\nAfter.\n",
		},
		{
			name: "setext_starting_with_hash_and_blockquote_edge_cases",
			src:  "#tag\n====\n\n> Quoted Title\n> ============\n\n> ```\n> ```\n\n> Body\n> ---\n",
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			base := []byte(tc.src)
			doc, slices := ImportMarkdownWithSlices(base)
			if !SlicesValid(base, slices) {
				t.Fatalf("slices invalid: %+v", slices)
			}
			var reconstructed bytes.Buffer
			for _, s := range slices {
				reconstructed.Write(base[s.Start:s.End])
			}
			if !bytes.Equal(reconstructed.Bytes(), base) {
				t.Fatalf("slice concatenation diverged:\ngot:  %q\nwant: %q", reconstructed.String(), tc.src)
			}

			out, nextSlices, _ := ExportWithSlices(doc, base, slices)
			if !bytes.Equal(out, base) {
				t.Fatalf("zero-edit export not byte-identical:\ngot:  %q\nwant: %q", string(out), tc.src)
			}
			if !SlicesValid(out, nextSlices) {
				t.Fatalf("nextSlices invalid after zero-edit export")
			}
		})
	}
}

func TestExportWithSlicesPartialEditZeroLineNodesAndNilFallback(t *testing.T) {
	src := "See [spec][1].\n\n[1]: https://example.com\n\n---\n\n```\n```\n\n#tag\n====\n\n> Quoted Title\n> ============\n\nAfter.\n"
	base := []byte(src)
	doc, slices := ImportMarkdownWithSlices(base)
	for _, s := range slices {
		if s.Kind == SliceKindBlock {
			if strings.Contains(string(base[s.Start:s.End]), "[1]: https://example.com") {
				blk := findBlock(doc.Blocks, s.BlockID)
				if blk == nil || blk.T != BlockRawMD {
					t.Fatalf("ref link def slice attached to wrong block %+v", blk)
				}
			}
		}
	}

	var kept []Block
	for _, b := range doc.Blocks {
		if b.T != BlockDivider {
			kept = append(kept, b)
		}
	}
	edited := CloneDoc(doc)
	edited.Blocks = kept
	out, nextSlices, _ := ExportWithSlices(edited, base, slices)
	if !SlicesValid(out, nextSlices) {
		t.Fatalf("nextSlices invalid after deleting divider")
	}
	if !strings.Contains(string(out), "[1]: https://example.com") {
		t.Fatalf("deleting divider dropped preceding reference link definition:\n%s", string(out))
	}
	if strings.Contains(string(out), "\n---\n") {
		t.Fatalf("deleted divider remained in output:\n%s", string(out))
	}

	fallbackOut, fallbackSlices, _ := ExportWithSlices(edited, nil, nil)
	if !SlicesValid(fallbackOut, fallbackSlices) {
		t.Fatalf("nil-base fallback slices invalid")
	}
	if !strings.Contains(string(fallbackOut), "After.") {
		t.Fatalf("nil-base fallback missing content:\n%s", string(fallbackOut))
	}
}

func TestExportWithSlicesChainedCopyBack(t *testing.T) {
	src := "Setext Title\n============\n\n" +
		"First paragraph with [ref][1].\n\n" +
		"Second paragraph to edit.\n\n" +
		"***\n\n" +
		"Third paragraph stays verbatim *with stars*.\n\n" +
		"[1]: https://example.com\n"
	base := []byte(src)
	doc, slices := ImportMarkdownWithSlices(base)
	if len(doc.Blocks) != 6 {
		t.Fatalf("want 6 blocks, got %d: %+v", len(doc.Blocks), doc.Blocks)
	}
	plainDoc := ImportMarkdown(src)
	rawA, _ := MarshalCanonical(doc)
	rawB, _ := MarshalCanonical(plainDoc)
	if !bytes.Equal(rawA, rawB) {
		t.Fatalf("ImportMarkdownWithSlices diverged from ImportMarkdown")
	}

	doc.Blocks[2].C = []Run{{Text: "Second paragraph UPDATED."}}
	out1, slices1, _ := ExportWithSlices(doc, base, slices)
	want1 := "Setext Title\n============\n\n" +
		"First paragraph with [ref][1].\n\n" +
		"Second paragraph UPDATED.\n\n" +
		"***\n\n" +
		"Third paragraph stays verbatim *with stars*.\n\n" +
		"[1]: https://example.com\n"
	if string(out1) != want1 {
		t.Fatalf("first partial export mismatch:\ngot:\n%s\nwant:\n%s", string(out1), want1)
	}

	doc.Blocks[4].C = []Run{{Text: "Third paragraph ALSO UPDATED."}}
	out2, slices2, _ := ExportWithSlices(doc, out1, slices1)
	want2 := "Setext Title\n============\n\n" +
		"First paragraph with [ref][1].\n\n" +
		"Second paragraph UPDATED.\n\n" +
		"***\n\n" +
		"Third paragraph ALSO UPDATED.\n\n" +
		"[1]: https://example.com\n"
	if string(out2) != want2 {
		t.Fatalf("second chained export mismatch:\ngot:\n%s\nwant:\n%s", string(out2), want2)
	}

	out3, _, _ := ExportWithSlices(doc, out2, slices2)
	if !bytes.Equal(out3, out2) {
		t.Fatalf("no-op third export not byte-identical")
	}
}

func TestExportWithSlicesEditedBlockLeavesNeighbouringLines(t *testing.T) {
	setCell := func(d *Doc) { d.Blocks[1].Kids[1].Kids[0].C = []Run{{Text: "9"}} }
	cases := []struct {
		name string
		src  string
		want string
	}{
		{
			name: "table_right_under_a_text_line",
			src:  "Options:\n| a | b |\n|---|---|\n| 1 | 2 |\n",
			want: "Options:\n| a | b |\n| --- | --- |\n| 9 | 2 |\n",
		},
		{
			name: "table_right_under_a_text_line_with_crlf",
			src:  "Options:\r\n| a | b |\r\n|---|---|\r\n| 1 | 2 |\r\n\r\ntail\r\n",
			want: "Options:\r\n| a | b |\r\n| --- | --- |\r\n| 9 | 2 |\r\n\r\ntail\r\n",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			doc, slices := ImportMarkdownWithSlices([]byte(tc.src))
			setCell(&doc)
			out, _, _ := ExportWithSlices(doc, []byte(tc.src), slices)
			if string(out) != tc.want {
				t.Fatalf("copy back:\ngot:  %q\nwant: %q", out, tc.want)
			}
		})
	}
}

func TestExportWithSlicesRefusesToWriteInlineImagesAsLinks(t *testing.T) {
	appendTo := func(runs *[]Run) { *runs = append(*runs, Run{Text: " edited"}) }
	cases := []struct {
		name    string
		src     string
		edit    func(d *Doc)
		refused string
		want    string
	}{
		{
			name:    "edited_paragraph_with_an_image",
			src:     "See ![diagram](x.png) here.\n",
			edit:    func(d *Doc) { appendTo(&d.Blocks[0].C) },
			refused: "x.png",
		},
		{
			name:    "edited_list_with_a_linked_reference_badge",
			src:     "- [![badge][b]](https://ci.example.com) build status\n- second item\n\n[b]: b.svg\n",
			edit:    func(d *Doc) { appendTo(&d.Blocks[0].Kids[1].C) },
			refused: "b.svg",
		},
		{
			name:    "edited_table_with_an_image_cell",
			src:     "| a | b |\n|---|---|\n| ![i](i.png) | 2 |\n",
			edit:    func(d *Doc) { d.Blocks[0].Kids[1].Kids[1].C = []Run{{Text: "9"}} },
			refused: "i.png",
		},
		{
			name: "image_moved_into_a_new_block",
			src:  "See ![diagram](x.png) here.\n",
			edit: func(d *Doc) {
				d.Blocks = append(d.Blocks, Block{ID: "b_new", T: BlockParagraph, C: d.Blocks[0].C})
				d.Blocks[0].C = []Run{{Text: "Moved."}}
			},
			refused: "x.png",
		},
		{
			name: "another_block_edited",
			src:  "See ![diagram](x.png) here.\n\ntail\n",
			edit: func(d *Doc) { appendTo(&d.Blocks[1].C) },
			want: "See ![diagram](x.png) here.\n\ntail edited\n",
		},
		{
			name: "image_removed_from_the_edited_block",
			src:  "See ![diagram](x.png) here.\n",
			edit: func(d *Doc) { d.Blocks[0].C = []Run{{Text: "See here."}} },
			want: "See here.\n",
		},
		{
			name: "edited_standalone_image",
			src:  "![diagram](x.png)\n",
			edit: func(d *Doc) { d.Blocks[0].Attrs["alt"] = mustRawJSON("chart") },
			want: "![chart](x.png)\n",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			doc, slices := ImportMarkdownWithSlices([]byte(tc.src))
			tc.edit(&doc)
			out, _, err := ExportWithSlices(doc, []byte(tc.src), slices)
			if tc.refused != "" {
				if err == nil || !strings.Contains(err.Error(), tc.refused) || out != nil {
					t.Fatalf("want a refusal naming %q, got %q, %v", tc.refused, out, err)
				}
				return
			}
			if err != nil || string(out) != tc.want {
				t.Fatalf("copy back: got %q, %v; want %q", out, err, tc.want)
			}
		})
	}
}

func blockOutline(blocks []Block) string {
	parts := make([]string, len(blocks))
	for i, b := range blocks {
		parts[i] = b.ID
		if b.T == BlockToggle && len(b.C) > 0 {
			parts[i] += "[" + RunsPlainText(b.C) + "]"
		}
		if b.T == BlockColumns || b.T == BlockColumn || b.T == BlockToggle {
			parts[i] += "(" + blockOutline(b.Kids) + ")"
		}
	}
	return strings.Join(parts, " ")
}

func blockIDs(blocks []Block) []string {
	var ids []string
	for _, b := range blocks {
		ids = append(ids, b.ID)
		ids = append(ids, blockIDs(b.Kids)...)
	}
	return ids
}

func TestRestoreFromSnapshotKeepsLayoutAroundMovedAndAddedBlocks(t *testing.T) {
	para := func(id, text string) Block { return Block{ID: id, T: BlockParagraph, C: []Run{{Text: text}}} }
	column := func(id string, w int, kids ...Block) Block {
		return Block{ID: id, T: BlockColumn, Attrs: map[string]json.RawMessage{"w": mustRawJSON(w)}, Kids: kids}
	}
	table := Block{
		ID: "tbl",
		T:  BlockTable,
		Attrs: map[string]json.RawMessage{
			"col_order": mustRawJSON([]string{"c1", "c2"}),
			"cols":      mustRawJSON(map[string]any{"c1": map[string]any{"w": 80}, "c2": map[string]any{"w": 20}}),
		},
		Kids: []Block{{
			ID:    "r0",
			T:     BlockTableRow,
			Attrs: map[string]json.RawMessage{"header": mustRawJSON(true)},
			Kids: []Block{
				{ID: "c00", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c1")}, C: []Run{{Text: "Item"}}},
				{ID: "c01", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c2")}, C: []Run{{Text: "Owner"}}},
			},
		}},
	}
	snapshot := Doc{V: SchemaVersion, Blocks: []Block{
		table,
		{ID: "cols", T: BlockColumns, Kids: []Block{
			column("col1", 60, para("left", "Left note")),
			column("col2", 40, para("right", "Right note")),
		}},
		{ID: "tog", T: BlockToggle, C: []Run{{Text: "Details"}}, Kids: []Block{
			para("one", "First inside"),
			para("two", "Second inside"),
			para("three", "Third inside"),
		}},
		para("last", "Closing words"),
		para("final", "Final words"),
		{ID: "tog2", T: BlockToggle, C: []Run{{Text: "More"}}, Kids: []Block{para("four", "Fourth inside")}},
	}}
	const (
		tableOutline  = "tbl"
		colsOutline   = "cols(col1(left) col2(right))"
		toggleOutline = "tog[Details](one two three)"
		tail          = " last final tog2[More](four)"
	)
	cases := []struct {
		name    string
		replace []string
		want    string
	}{
		{
			name:    "paragraph_moved_to_the_top",
			replace: []string{"| Item |", "Closing words\n\n| Item |", "\n\nClosing words\n", "\n"},
			want:    "last " + tableOutline + " " + colsOutline + " " + toggleOutline + " final tog2[More](four)",
		},
		{
			name:    "paragraph_added_inside_the_toggle",
			replace: []string{"First inside\n", "First inside\n\nBrand new\n"},
			want:    tableOutline + " " + colsOutline + " tog[Details](one NEW two three)" + tail,
		},
		{
			name:    "toggle_child_rewritten",
			replace: []string{"Second inside", "Utterly different"},
			want:    tableOutline + " " + colsOutline + " tog[Details](one NEW three)" + tail,
		},
		{
			name:    "paragraph_added_between_columns",
			replace: []string{"Left note\n", "Left note\n\nBrand new\n"},
			want:    tableOutline + " cols(col1(left NEW) col2(right)) " + toggleOutline + tail,
		},
		{
			name:    "paragraph_added_after_the_toggle",
			replace: []string{"Third inside\n", "Third inside\n\nBrand new\n"},
			want:    tableOutline + " " + colsOutline + " " + toggleOutline + " NEW" + tail,
		},
		{
			name:    "toggle_child_moved_to_the_top",
			replace: []string{"| Item |", "Third inside\n\n| Item |", "\n\nThird inside\n", "\n"},
			want:    "three " + tableOutline + " " + colsOutline + " tog[Details](one two)" + tail,
		},
		{
			name:    "column_child_moved_to_the_top",
			replace: []string{"| Item |", "Right note\n\n| Item |", "Left note\n\nRight note\n", "Left note\n"},
			want:    "right " + tableOutline + " cols(col1(left)) " + toggleOutline + tail,
		},
		{
			name:    "paragraph_moved_into_the_toggle",
			replace: []string{"\n\nClosing words\n", "\n", "First inside\n", "First inside\n\nClosing words\n"},
			want:    tableOutline + " " + colsOutline + " tog[Details](one last two three) final tog2[More](four)",
		},
		{
			name:    "toggle_child_moved_past_other_blocks",
			replace: []string{"Third inside\n\n", "", "Final words\n", "Final words\n\nThird inside\n"},
			want:    tableOutline + " " + colsOutline + " tog[Details](one two) last final three tog2[More](four)",
		},
		{
			name:    "toggle_child_moved_into_another_toggle",
			replace: []string{"Third inside\n\n", "", "Fourth inside\n", "Fourth inside\n\nThird inside\n"},
			want:    tableOutline + " " + colsOutline + " tog[Details](one two)" + tail + " three",
		},
		{
			name:    "toggle_child_moved_just_above_the_summary",
			replace: []string{"Second inside\n\nThird inside\n", "Second inside\n", "**Details**", "Third inside\n\n**Details**"},
			want:    tableOutline + " " + colsOutline + " three tog[Details](one two)" + tail,
		},
		{
			name:    "column_child_moved_past_other_blocks",
			replace: []string{"Right note\n\n", "", "Final words\n", "Final words\n\nRight note\n"},
			want:    tableOutline + " cols(col1(left)) " + toggleOutline + " last final right tog2[More](four)",
		},
		{
			name:    "columns_swapped",
			replace: []string{"Left note\n\nRight note", "Right note\n\nLeft note"},
			want:    tableOutline + " cols(col2(right) col1(left)) " + toggleOutline + tail,
		},
		{
			name:    "toggle_moved_to_the_top",
			replace: []string{"\n\n**More**\n\nFourth inside\n", "\n", "| Item |", "**More**\n\nFourth inside\n\n| Item |"},
			want:    "tog2[More](four) " + tableOutline + " " + colsOutline + " " + toggleOutline + " last final",
		},
		{
			name:    "summary_line_replaced_by_plain_text",
			replace: []string{"**Details**", "Details now"},
			want:    tableOutline + " " + colsOutline + " NEW tog(one two three)" + tail,
		},
		{
			name:    "paragraph_moved_under_the_toggle_title",
			replace: []string{"\n\nClosing words\n", "\n", "**Details**\n", "**Details**\n\nClosing words\n"},
			want:    tableOutline + " " + colsOutline + " tog[Details](last one two three) final tog2[More](four)",
		},
		{
			name:    "paragraphs_moved_after_the_first_child",
			replace: []string{"\n\nClosing words\n\nFinal words\n", "\n", "First inside\n", "First inside\n\nClosing words\n\nFinal words\n"},
			want:    tableOutline + " " + colsOutline + " tog[Details](one last final two three) tog2[More](four)",
		},
		{
			name:    "more_paragraphs_than_children_moved_under_a_title",
			replace: []string{"\n\nClosing words\n\nFinal words\n", "\n", "**More**\n", "**More**\n\nClosing words\n\nFinal words\n"},
			want:    tableOutline + " " + colsOutline + " " + toggleOutline + " tog2[More](last final four)",
		},
		{
			name:    "block_moved_into_the_first_column",
			replace: []string{"| Item | Owner |\n| --- | --- |\n\n", "", "Left note\n\n", "Left note\n\n| Item | Owner |\n| --- | --- |\n\n"},
			want:    "cols(col1(left tbl) col2(right)) " + toggleOutline + tail,
		},
		{
			name:    "two_children_moved_under_the_next_title",
			replace: []string{"Second inside\n\nThird inside\n\nClosing words\n\nFinal words\n\n", "", "**More**\n", "**More**\n\nSecond inside\n\nThird inside\n"},
			want:    tableOutline + " " + colsOutline + " tog[Details](one) tog2[More](two three four)",
		},
		{
			name:    "paragraph_moved_to_the_top_and_table_edited",
			replace: []string{"| Item | Owner |", "Closing words\n\n| Item | Owners |", "\n\nClosing words\n", "\n"},
			want:    "last " + tableOutline + " " + colsOutline + " " + toggleOutline + " final tog2[More](four)",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			exported := ExportMarkdown(snapshot)
			md := exported
			for i := 0; i < len(tc.replace); i += 2 {
				md = strings.Replace(md, tc.replace[i], tc.replace[i+1], 1)
			}
			restored := RestoreFromSnapshot(md, snapshot, exported)
			got := blockOutline(restored.Blocks)
			for _, id := range blockIDs(restored.Blocks) {
				if findBlock(snapshot.Blocks, id) == nil {
					got = strings.Replace(got, id, "NEW", 1)
				}
			}
			if got != tc.want {
				t.Fatalf("outline:\ngot:  %s\nwant: %s\nmarkdown:\n%s", got, tc.want, md)
			}
			if got := ExportMarkdown(restored); got != md {
				t.Fatalf("restored doc does not export the edited markdown:\ngot:  %q\nwant: %q", got, md)
			}
			var cols map[string]map[string]any
			_ = json.Unmarshal(findBlock(restored.Blocks, "tbl").Attrs["cols"], &cols)
			if cols["c1"]["w"] != float64(80) {
				t.Fatalf("table widths lost: %+v", cols)
			}
		})
	}
}

func TestRestoreFromSnapshotTable(t *testing.T) {
	richSnapshot := Doc{
		V:    SchemaVersion,
		Page: &Page{Width: "wide"},
		Blocks: []Block{
			{ID: "b_title", T: BlockHeading1, C: []Run{{Text: "Spec"}}},
			{
				ID: "b_cols",
				T:  BlockColumns,
				Kids: []Block{
					{
						ID:    "b_col1",
						T:     BlockColumn,
						Attrs: map[string]json.RawMessage{"w": mustRawJSON(60)},
						Kids: []Block{
							{ID: "b_left", T: BlockParagraph, C: []Run{{Text: "Left note", Marks: []Mark{{Tag: MarkBg, Args: []json.RawMessage{mustRawJSON("yellow")}}}}}},
						},
					},
					{
						ID:    "b_col2",
						T:     BlockColumn,
						Attrs: map[string]json.RawMessage{"w": mustRawJSON(40)},
						Kids: []Block{
							{ID: "b_right", T: BlockParagraph, C: []Run{{Text: "Right deleted later"}}},
						},
					},
				},
			},
			{
				ID: "b_tbl",
				T:  BlockTable,
				Attrs: map[string]json.RawMessage{
					"col_order": mustRawJSON([]string{"c1", "c2"}),
					"cols": mustRawJSON(map[string]any{
						"c1": map[string]any{"w": 30, "align": "left", "bg": "blue"},
						"c2": map[string]any{"w": 70, "align": "right"},
					}),
				},
				Kids: []Block{
					{
						ID:    "b_r0",
						T:     BlockTableRow,
						Attrs: map[string]json.RawMessage{"header": mustRawJSON(true)},
						Kids: []Block{
							{ID: "b_c00", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c1")}, C: []Run{{Text: "Item"}}},
							{ID: "b_c01", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c2")}, C: []Run{{Text: "Owner"}}},
						},
					},
					{
						ID: "b_r1",
						T:  BlockTableRow,
						Kids: []Block{
							{ID: "b_c10", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c1")}, C: []Run{{Text: "API"}}},
							{ID: "b_c11", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c2")}, C: []Run{{Text: "Alice"}}},
						},
					},
					{
						ID: "b_r2",
						T:  BlockTableRow,
						Kids: []Block{
							{ID: "b_c20", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c1")}, C: []Run{{Text: "Removed Row"}}},
							{ID: "b_c21", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c2")}, C: []Run{{Text: "Ghost"}}},
						},
					},
				},
			},
			{
				ID:    "b_tog",
				T:     BlockToggle,
				Attrs: map[string]json.RawMessage{"open": mustRawJSON(false)},
				C:     []Run{{Text: "Details"}},
				Kids: []Block{
					{ID: "b_tog_body", T: BlockParagraph, C: []Run{{Text: "Inside toggle"}}},
				},
			},
			{
				ID: "b_img",
				T:  BlockImage,
				Attrs: map[string]json.RawMessage{
					"src":     mustRawJSON("./arch.png"),
					"alt":     mustRawJSON("Architecture"),
					"width":   mustRawJSON(480),
					"caption": mustRawJSON("Overview"),
				},
			},
			{
				ID:    "b_callout",
				T:     BlockCallout,
				Attrs: map[string]json.RawMessage{"tone": mustRawJSON("warning")},
				Kids: []Block{
					{ID: "b_co1", T: BlockParagraph, C: []Run{{Text: "Keep callout mark", Marks: []Mark{{Tag: MarkBg, Args: []json.RawMessage{mustRawJSON("red")}}}}}},
					{ID: "b_co2", T: BlockParagraph, C: []Run{{Text: "Drop callout line"}}},
				},
			},
		},
	}

	cases := []struct {
		name     string
		snapshot Doc
		edit     func(exported string) string
		check    func(t *testing.T, restored Doc)
	}{
		{
			name:     "unedited_round_trip_verbatim",
			snapshot: richSnapshot,
			edit:     func(exported string) string { return exported },
			check: func(t *testing.T, restored Doc) {
				rawSnap, _ := MarshalCanonical(richSnapshot)
				rawGot, _ := MarshalCanonical(restored)
				if !bytes.Equal(rawGot, rawSnap) {
					t.Fatalf("unedited restore diverged")
				}
			},
		},
		{
			name:     "edited_preserves_columns_bg_toggle_image_callout_table_and_never_resurrects",
			snapshot: richSnapshot,
			edit: func(exported string) string {
				md := strings.Replace(exported, "Right deleted later\n\n", "", 1)
				md = strings.Replace(md, "| Removed Row | Ghost |\n", "", 1)
				md = strings.Replace(md, "| API | Alice |", "| API | Bob |", 1)
				md = strings.Replace(md, "![Architecture](./arch.png)", "![Updated alt](./arch.png)", 1)
				md = strings.Replace(md, "\n>\n> Drop callout line", "", 1)
				return md + "\nBrand new paragraph\n"
			},
			check: func(t *testing.T, restored Doc) {
				plain := PlainText(restored)
				for _, forbidden := range []string{"Right deleted later", "Removed Row", "Ghost", "Alice", "Drop callout line"} {
					if strings.Contains(plain, forbidden) {
						t.Fatalf("deleted or overwritten text %q resurfaced:\n%s", forbidden, plain)
					}
				}
				if restored.Page == nil || restored.Page.Width != "wide" {
					t.Fatalf("page width lost: %+v", restored.Page)
				}
				colsBlk := findBlock(restored.Blocks, "b_cols")
				if colsBlk == nil || colsBlk.T != BlockColumns || len(colsBlk.Kids) != 1 {
					t.Fatalf("columns structure not preserved cleanly: %+v", colsBlk)
				}
				if w, _ := colsBlk.Kids[0].AttrInt("w"); w != 60 {
					t.Fatalf("surviving column width lost: %+v", colsBlk.Kids[0])
				}
				leftBlk := findBlock(restored.Blocks, "b_left")
				if leftBlk == nil || len(leftBlk.C) != 1 || len(leftBlk.C[0].Marks) != 1 || leftBlk.C[0].Marks[0].Tag != MarkBg {
					t.Fatalf("surviving column block MarkBg lost: %+v", leftBlk)
				}
				togBlk := findBlock(restored.Blocks, "b_tog")
				if togBlk == nil || togBlk.T != BlockToggle || len(togBlk.Kids) != 1 {
					t.Fatalf("toggle structure lost: %+v", togBlk)
				}
				if openAttr, ok := togBlk.AttrBool("open"); !ok || openAttr {
					t.Fatalf("toggle open=false attr lost: %+v", togBlk.Attrs)
				}
				imgBlk := findBlock(restored.Blocks, "b_img")
				if imgBlk == nil {
					t.Fatalf("image block missing")
				}
				if w, _ := imgBlk.AttrInt("width"); w != 480 {
					t.Fatalf("image width lost: %+v", imgBlk.Attrs)
				}
				if capStr, _ := imgBlk.AttrString("caption"); capStr != "Overview" {
					t.Fatalf("image caption lost: %+v", imgBlk.Attrs)
				}
				if alt, _ := imgBlk.AttrString("alt"); alt != "Updated alt" {
					t.Fatalf("markdown image alt edit did not win: %+v", imgBlk.Attrs)
				}
				coBlk := findBlock(restored.Blocks, "b_callout")
				if coBlk == nil || len(coBlk.Kids) != 1 || len(coBlk.Kids[0].C[0].Marks) != 1 || coBlk.Kids[0].C[0].Marks[0].Tag != MarkBg {
					t.Fatalf("callout nested restore failed: %+v", coBlk)
				}
				tblBlk := findBlock(restored.Blocks, "b_tbl")
				if tblBlk == nil || len(tblBlk.Kids) != 2 {
					t.Fatalf("table rows wrong: %+v", tblBlk)
				}
				var cols map[string]map[string]any
				_ = json.Unmarshal(tblBlk.Attrs["cols"], &cols)
				if cols["c1"]["w"] != float64(30) || cols["c1"]["bg"] != "blue" {
					t.Fatalf("table cols layout lost: %+v", cols)
				}
			},
		},
		{
			name: "table_delete_first_column_and_add_new_column_unique_col_ids",
			snapshot: Doc{
				V: SchemaVersion,
				Blocks: []Block{{
					ID: "b_tbl",
					T:  BlockTable,
					Attrs: map[string]json.RawMessage{
						"col_order": mustRawJSON([]string{"c1", "c2"}),
						"cols": mustRawJSON(map[string]any{
							"c1": map[string]any{"w": 30},
							"c2": map[string]any{"w": 70, "bg": "green"},
						}),
					},
					Kids: []Block{
						{
							ID:    "r0",
							T:     BlockTableRow,
							Attrs: map[string]json.RawMessage{"header": mustRawJSON(true)},
							Kids: []Block{
								{ID: "c00", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c1")}, C: []Run{{Text: "A"}}},
								{ID: "c01", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c2")}, C: []Run{{Text: "B"}}},
							},
						},
						{
							ID: "r1",
							T:  BlockTableRow,
							Kids: []Block{
								{ID: "c10", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c1")}, C: []Run{{Text: "1"}}},
								{ID: "c11", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c2")}, C: []Run{{Text: "2"}}},
							},
						},
					},
				}},
			},
			edit: func(_ string) string {
				return "| B | C |\n| --- | --- |\n| 2 | 3 |\n"
			},
			check: func(t *testing.T, restored Doc) {
				tbl := findBlock(restored.Blocks, "b_tbl")
				order, _ := tbl.AttrStringSlice("col_order")
				if len(order) != 2 || order[0] == order[1] {
					t.Fatalf("duplicate or malformed col_order: %v", order)
				}
				reExported := ExportMarkdown(restored)
				if !strings.Contains(reExported, "| B | C |") || !strings.Contains(reExported, "| 2 | 3 |") {
					t.Fatalf("re-exported table lost column data:\n%s", reExported)
				}
			},
		},
		{
			name: "table_rename_and_reorder_columns_unique_col_ids",
			snapshot: Doc{
				V: SchemaVersion,
				Blocks: []Block{{
					ID: "b_tbl",
					T:  BlockTable,
					Attrs: map[string]json.RawMessage{
						"col_order": mustRawJSON([]string{"c1", "c2", "c3"}),
						"cols": mustRawJSON(map[string]any{
							"c1": map[string]any{"w": 20},
							"c2": map[string]any{"w": 30},
							"c3": map[string]any{"w": 50},
						}),
					},
					Kids: []Block{
						{
							ID:    "r0",
							T:     BlockTableRow,
							Attrs: map[string]json.RawMessage{"header": mustRawJSON(true)},
							Kids: []Block{
								{ID: "c00", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c1")}, C: []Run{{Text: "A"}}},
								{ID: "c01", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c2")}, C: []Run{{Text: "B"}}},
								{ID: "c02", T: BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawJSON("c3")}, C: []Run{{Text: "C"}}},
							},
						},
					},
				}},
			},
			edit: func(_ string) string {
				return "| C | X | B |\n| --- | --- | --- |\n| 3 | 9 | 2 |\n"
			},
			check: func(t *testing.T, restored Doc) {
				tbl := findBlock(restored.Blocks, "b_tbl")
				order, _ := tbl.AttrStringSlice("col_order")
				seen := map[string]bool{}
				for _, cid := range order {
					if seen[cid] {
						t.Fatalf("duplicate column ID %q in %v", cid, order)
					}
					seen[cid] = true
				}
				reExported := ExportMarkdown(restored)
				if !strings.Contains(reExported, "| C | X | B |") || !strings.Contains(reExported, "| 3 | 9 | 2 |") {
					t.Fatalf("re-exported table lost column data:\n%s", reExported)
				}
			},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			exported := ExportMarkdown(tc.snapshot)
			restored := RestoreFromSnapshot(tc.edit(exported), tc.snapshot, exported)
			raw, err := MarshalCanonical(restored)
			if err != nil {
				t.Fatalf("MarshalCanonical: %v", err)
			}
			if _, err := ParseStrict(raw); err != nil {
				t.Fatalf("ParseStrict: %v", err)
			}
			tc.check(t, restored)
		})
	}
}

func TestMergeTwoWayConflictTable(t *testing.T) {
	cases := []struct {
		name             string
		primary          Doc
		conflict         Doc
		wantConflictIDs  []string
		wantPlainStrings []string
		wantHasConflict  bool
	}{
		{
			name: "clean_disjoint_merge_zero_conflicts",
			primary: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b_h1", T: BlockHeading1, C: []Run{{Text: "Shared"}}},
					{ID: "b_p", T: BlockParagraph, C: []Run{{Text: "Primary addition"}}},
				},
			},
			conflict: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b_h1", T: BlockHeading1, C: []Run{{Text: "Shared"}}},
					{ID: "b_c", T: BlockParagraph, C: []Run{{Text: "Conflict addition"}}},
				},
			},
			wantConflictIDs:  nil,
			wantPlainStrings: []string{"Shared", "Primary addition", "Conflict addition"},
			wantHasConflict:  false,
		},
		{
			name: "leaf_conflict_and_container_recursive_merge",
			primary: Doc{
				V:    SchemaVersion,
				Page: &Page{Width: "wide"},
				Blocks: []Block{
					{ID: "b_h1", T: BlockHeading1, C: []Run{{Text: "Shared Title"}}},
					{ID: "b_p_only", T: BlockParagraph, C: []Run{{Text: "Added on primary"}}},
					{ID: "b_shared_edit", T: BlockParagraph, C: []Run{{Text: "Primary edit"}}},
					{
						ID: "b_list",
						T:  BlockBullet,
						Kids: []Block{
							{ID: "b_li1", T: BlockListItem, C: []Run{{Text: "Common item"}}},
							{ID: "b_li_p", T: BlockListItem, C: []Run{{Text: "Primary item"}}},
						},
					},
				},
			},
			conflict: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b_h1", T: BlockHeading1, C: []Run{{Text: "Shared Title"}}},
					{ID: "b_c_only", T: BlockParagraph, C: []Run{{Text: "Added on conflict device"}}},
					{ID: "b_shared_edit", T: BlockParagraph, C: []Run{{Text: "Conflict edit"}}},
					{
						ID: "b_list",
						T:  BlockBullet,
						Kids: []Block{
							{ID: "b_li1", T: BlockListItem, C: []Run{{Text: "Common item"}}},
							{ID: "b_li_c", T: BlockListItem, C: []Run{{Text: "Conflict item"}}},
						},
					},
				},
			},
			wantConflictIDs:  []string{"b_shared_edit_conflict"},
			wantPlainStrings: []string{"Shared Title", "Added on primary", "Added on conflict device", "Primary edit", "Conflict edit", "Common item", "Primary item", "Conflict item"},
			wantHasConflict:  true,
		},
		{
			name: "colliding_conflict_id_and_nested_sync_id_allocation",
			primary: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b_1", T: BlockParagraph, C: []Run{{Text: "Primary v1"}}},
					{ID: "b_1_conflict", T: BlockParagraph, C: []Run{{Text: "Existing prior conflict"}}},
					{ID: "b_kid", T: BlockParagraph, C: []Run{{Text: "Top-level b_kid"}}},
				},
			},
			conflict: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b_1", T: BlockParagraph, C: []Run{{Text: "Conflict v2"}}},
					{ID: "b_quote", T: BlockQuote, Kids: []Block{
						{ID: "b_kid", T: BlockParagraph, C: []Run{{Text: "Nested colliding b_kid"}}},
					}},
				},
			},
			wantConflictIDs:  []string{"b_1_conflict2"},
			wantPlainStrings: []string{"Primary v1", "Existing prior conflict", "Conflict v2", "Top-level b_kid", "Nested colliding b_kid"},
			wantHasConflict:  true,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			merged, conflictIDs := MergeTwoWayConflict(tc.primary, tc.conflict)
			raw, err := MarshalCanonical(merged)
			if err != nil {
				t.Fatalf("MarshalCanonical: %v", err)
			}
			if _, err := ParseStrict(raw); err != nil {
				t.Fatalf("ParseStrict: %v", err)
			}
			if len(conflictIDs) != len(tc.wantConflictIDs) {
				t.Fatalf("conflictIDs = %v, want %v", conflictIDs, tc.wantConflictIDs)
			}
			for i := range conflictIDs {
				if conflictIDs[i] != tc.wantConflictIDs[i] {
					t.Fatalf("conflictIDs[%d] = %q, want %q", i, conflictIDs[i], tc.wantConflictIDs[i])
				}
			}
			if HasSyncConflict(merged) != tc.wantHasConflict {
				t.Fatalf("HasSyncConflict = %v, want %v", HasSyncConflict(merged), tc.wantHasConflict)
			}
			plain := PlainText(merged)
			for _, want := range tc.wantPlainStrings {
				if !strings.Contains(plain, want) {
					t.Fatalf("merged doc dropped %q:\n%s", want, plain)
				}
			}
		})
	}
}

func TestUnifiedDiffTable(t *testing.T) {
	cases := []struct {
		name         string
		before       string
		after        string
		wantContains []string
		wantEmpty    bool
	}{
		{
			name:      "equal_is_empty",
			before:    "same\n",
			after:     "same\n",
			wantEmpty: true,
		},
		{
			name:         "single_hunk",
			before:       "line1\nline2\nline3\n",
			after:        "line1\nline2 changed\nline3\n",
			wantContains: []string{"--- a/README.md", "+++ b/README.md", "-line2\n+line2 changed\n"},
		},
		{
			name:         "multi_hunk",
			before:       "a\n1\n2\n3\n4\n5\n6\n7\n8\nz\n",
			after:        "A\n1\n2\n3\n4\n5\n6\n7\n8\nZ\n",
			wantContains: []string{"-a\n+A\n", "-z\n+Z\n"},
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			diff := UnifiedDiff(tc.before, tc.after, "README.md")
			if tc.wantEmpty {
				if diff != "" {
					t.Fatalf("expected empty diff, got %q", diff)
				}
				return
			}
			for _, sub := range tc.wantContains {
				if !strings.Contains(diff, sub) {
					t.Fatalf("diff missing %q:\n%s", sub, diff)
				}
			}
		})
	}
}

func TestMarkdownFrontmatterAndAdjacentMarkExport(t *testing.T) {
	t.Run("yaml_frontmatter_round_trips_losslessly", func(t *testing.T) {
		src := "---\ntitle: Quarterly Plan\ntags:\n  - roadmap\n  - q4\n---\n\n# Quarterly Plan\n\nBody paragraph.\n"
		doc := ImportMarkdown(src)
		if len(doc.Blocks) != 2 || doc.Blocks[0].T != BlockHeading1 || doc.Blocks[1].T != BlockParagraph {
			t.Fatalf("unexpected blocks after peeling frontmatter: %+v", doc.Blocks)
		}
		if got := ExportMarkdown(doc); got != src {
			t.Fatalf("frontmatter round-trip mismatch:\ngot:\n%q\nwant:\n%q", got, src)
		}

		slicedDoc, slices := ImportMarkdownWithSlices([]byte(src))
		exported, _, _ := ExportWithSlices(slicedDoc, []byte(src), slices)
		if string(exported) != src {
			t.Fatalf("sliced frontmatter export mismatch:\ngot:\n%q\nwant:\n%q", string(exported), src)
		}
	})

	t.Run("leading_horizontal_rule_is_not_frontmatter", func(t *testing.T) {
		src := "---\n\n# Heading\n\n---\n"
		doc := ImportMarkdown(src)
		if len(doc.Blocks) != 3 || doc.Blocks[0].T != BlockDivider || doc.Blocks[1].T != BlockHeading1 || doc.Blocks[2].T != BlockDivider {
			t.Fatalf("horizontal rule misclassified as frontmatter: %+v", doc.Blocks)
		}
	})

	t.Run("adjacent_runs_sharing_outer_marks_export_clean_delimiters", func(t *testing.T) {
		cases := []struct {
			name   string
			input  string
			wantMD string
		}{
			{name: "bold_with_inline_code", input: "**bold `code`**\n", wantMD: "**bold `code`**\n"},
			{name: "strike_with_inline_code", input: "~~old `code`~~\n", wantMD: "~~old `code`~~\n"},
			{name: "bold_wrapping_italic", input: "**a *b* c**\n", wantMD: "**a *b* c**\n"},
			{name: "link_wrapping_bold", input: "[**click** here](https://example.com)\n", wantMD: "[**click** here](https://example.com)\n"},
		}
		for _, tc := range cases {
			t.Run(tc.name, func(t *testing.T) {
				doc := ImportMarkdown(tc.input)
				got := ExportMarkdown(doc)
				if got != tc.wantMD {
					t.Fatalf("export mismatch:\ngot:  %q\nwant: %q", got, tc.wantMD)
				}
				reimported := ImportMarkdown(got)
				if got2 := ExportMarkdown(reimported); got2 != tc.wantMD {
					t.Fatalf("second round-trip drifted:\ngot:  %q\nwant: %q", got2, tc.wantMD)
				}
			})
		}
	})

	t.Run("trailing_space_inside_bold_stays_outside_delimiter", func(t *testing.T) {
		doc := Doc{
			V: SchemaVersion,
			Blocks: []Block{{
				ID: "b1",
				T:  BlockParagraph,
				C: []Run{
					{Text: "hello ", Marks: []Mark{{Tag: MarkBold}}},
					{Text: "world"},
				},
			}},
		}
		got := ExportMarkdown(doc)
		if got != "**hello** world\n" {
			t.Fatalf("got %q, want %q", got, "**hello** world\n")
		}
	})

	t.Run("str_replace_matches_merged_styled_runs", func(t *testing.T) {
		doc := ImportMarkdown("See **bold `code`** now.\n")
		ops, err := PlanStrReplace(doc, "**bold `code`**", "**strong `fn`**", Guard{})
		if err != nil {
			t.Fatalf("PlanStrReplace: %v", err)
		}
		next, _, err := ApplyOps(doc, ops)
		if err != nil {
			t.Fatalf("ApplyOps: %v", err)
		}
		if got := ExportMarkdown(next); got != "See **strong `fn`** now.\n" {
			t.Fatalf("got %q, want %q", got, "See **strong `fn`** now.\n")
		}
	})
}

func findBlock(blocks []Block, id string) *Block {
	for i := range blocks {
		if blocks[i].ID == id {
			return &blocks[i]
		}
		if found := findBlock(blocks[i].Kids, id); found != nil {
			return found
		}
	}
	return nil
}
