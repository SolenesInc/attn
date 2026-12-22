package attndoc

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
)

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

func TestPlanDocDiffProducesCanonicalTarget(t *testing.T) {
	cases := []struct {
		name      string
		from      Doc
		to        Doc
		wantEmpty bool
		wantOp    OpKind
		checkOps  func(t *testing.T, ops []Op)
	}{
		{
			name:      "identical_docs_emit_no_ops",
			from:      Doc{V: SchemaVersion, Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}}},
			to:        Doc{V: SchemaVersion, Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}}},
			wantEmpty: true,
		},
		{
			name: "plain_text_change_same_id_emits_utf8_splice",
			from: Doc{V: SchemaVersion, Blocks: []Block{
				{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Café alpha"}}},
				{ID: "b2", T: BlockParagraph, C: []Run{{Text: "Untouched"}}},
			}},
			to: Doc{V: SchemaVersion, Blocks: []Block{
				{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Café beta"}}},
				{ID: "b2", T: BlockParagraph, C: []Run{{Text: "Untouched"}}},
			}},
			wantOp: OpSplice,
		},
		{
			name: "multibyte_utf8_shared_prefix_backtracks_to_rune_boundary",
			from: Doc{V: SchemaVersion, Blocks: []Block{
				{ID: "b1", T: BlockParagraph, C: []Run{{Text: "🚀a aé"}}},
			}},
			to: Doc{V: SchemaVersion, Blocks: []Block{
				{ID: "b1", T: BlockParagraph, C: []Run{{Text: "🔥a aè"}}},
			}},
			wantOp: OpSplice,
		},
		{
			name: "formatted_run_edit_emits_replace_not_splice",
			from: Doc{V: SchemaVersion, Blocks: []Block{
				{ID: "b1", T: BlockParagraph, C: []Run{{Text: "bold", Marks: []Mark{{Tag: MarkBold}}}}},
			}},
			to: Doc{V: SchemaVersion, Blocks: []Block{
				{ID: "b1", T: BlockParagraph, C: []Run{{Text: "italic", Marks: []Mark{{Tag: MarkItalic}}}}},
			}},
			wantOp: OpReplace,
		},
		{
			name: "clear_page_width_only",
			from: Doc{
				V:      SchemaVersion,
				Page:   &Page{Width: "wide"},
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			to: Doc{
				V:      SchemaVersion,
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			wantOp: OpSetAttr,
		},
		{
			name: "frontmatter_change_returns_nil_for_resync",
			from: Doc{
				V:      SchemaVersion,
				Extra:  map[string]json.RawMessage{"frontmatter": json.RawMessage(`"title: a\n"`)},
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			to: Doc{
				V:      SchemaVersion,
				Extra:  map[string]json.RawMessage{"frontmatter": json.RawMessage(`"title: b\n"`)},
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			wantEmpty: true,
		},
		{
			name: "unknown_doc_extra_change_with_page_width_returns_nil",
			from: Doc{
				V:      SchemaVersion,
				Page:   &Page{Width: "normal"},
				Extra:  map[string]json.RawMessage{"custom": json.RawMessage(`1`)},
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			to: Doc{
				V:      SchemaVersion,
				Page:   &Page{Width: "wide"},
				Extra:  map[string]json.RawMessage{"custom": json.RawMessage(`2`)},
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			wantEmpty: true,
		},
		{
			name: "page_extra_change_returns_nil_for_resync",
			from: Doc{
				V:      SchemaVersion,
				Page:   &Page{Width: "normal", Extra: map[string]json.RawMessage{"cover": json.RawMessage(`"a"`)}},
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			to: Doc{
				V:      SchemaVersion,
				Page:   &Page{Width: "normal", Extra: map[string]json.RawMessage{"cover": json.RawMessage(`"b"`)}},
				Blocks: []Block{{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Same"}}}},
			},
			wantEmpty: true,
		},
		{
			name: "delete_populates_committed_index_and_deleted_ids_for_ot",
			from: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Keep"}}},
					{ID: "b2", T: BlockToggle, C: []Run{{Text: "Drop"}}, Kids: []Block{{ID: "k1", T: BlockParagraph, C: []Run{{Text: "Child"}}}}},
				},
			},
			to: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Keep"}}},
				},
			},
			wantOp: OpDelete,
			checkOps: func(t *testing.T, ops []Op) {
				if len(ops) != 1 || ops[0].Index != 1 || len(ops[0].DeletedIDs) != 2 {
					t.Fatalf("committed delete op missing OT metadata: %+v", ops)
				}
			},
		},
		{
			name: "page_width_and_block_reorder_with_colliding_ids",
			from: Doc{
				V:    SchemaVersion,
				Page: &Page{Width: "normal"},
				Blocks: []Block{
					{ID: "b1", T: BlockParagraph, C: []Run{{Text: "One"}}},
					{ID: "b2", T: BlockParagraph, C: []Run{{Text: "Two"}}},
				},
			},
			to: Doc{
				V:    SchemaVersion,
				Page: &Page{Width: "wide"},
				Blocks: []Block{
					{ID: "b2", T: BlockParagraph, C: []Run{{Text: "Two"}}},
					{ID: "b1", T: BlockParagraph, C: []Run{{Text: "One"}}},
					{ID: "b3", T: BlockToggle, Attrs: map[string]json.RawMessage{"collapsed": json.RawMessage(`true`)}, C: []Run{{Text: "More"}}, Kids: []Block{{ID: "b4", T: BlockParagraph, C: []Run{{Text: "Inside"}}}}},
				},
			},
		},
		{
			name: "cross_block_nested_kid_swap_falls_back_cleanly",
			from: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b1", T: BlockToggle, C: []Run{{Text: "A"}}, Kids: []Block{{ID: "k1", T: BlockParagraph, C: []Run{{Text: "First"}}}}},
					{ID: "b2", T: BlockToggle, C: []Run{{Text: "B"}}, Kids: []Block{{ID: "k2", T: BlockParagraph, C: []Run{{Text: "Second"}}}}},
				},
			},
			to: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b1", T: BlockToggle, C: []Run{{Text: "A"}}, Kids: []Block{{ID: "k2", T: BlockParagraph, C: []Run{{Text: "Second"}}}}},
					{ID: "b2", T: BlockToggle, C: []Run{{Text: "B"}}, Kids: []Block{{ID: "k1", T: BlockParagraph, C: []Run{{Text: "First"}}}}},
				},
			},
		},
		{
			name: "unchanged_middle_blocks_between_two_edits_emit_no_replace_ops",
			from: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Start"}}},
					{ID: "b2", T: BlockParagraph, C: []Run{{Text: "Untouched plain"}}},
					{ID: "b3", T: BlockToggle, C: []Run{{Text: "Section"}}, Kids: []Block{{ID: "k1", T: BlockParagraph, C: []Run{{Text: "Inside"}}}}},
					{ID: "b4", T: BlockTodo, Attrs: map[string]json.RawMessage{"checked": json.RawMessage(`false`)}, C: []Run{{Text: "Task"}}},
					{ID: "b5", T: BlockQuote, C: []Run{{Text: "Quoted"}}},
					{ID: "b6", T: BlockParagraph, C: []Run{{Text: "End"}}},
				},
			},
			to: Doc{
				V: SchemaVersion,
				Blocks: []Block{
					{ID: "b1", T: BlockParagraph, C: []Run{{Text: "Start v2"}}},
					{ID: "b2", T: BlockParagraph, C: []Run{{Text: "Untouched plain"}}},
					{ID: "b3", T: BlockToggle, C: []Run{{Text: "Section"}}, Kids: []Block{{ID: "k1", T: BlockParagraph, C: []Run{{Text: "Inside"}}}}},
					{ID: "b4", T: BlockTodo, Attrs: map[string]json.RawMessage{"checked": json.RawMessage(`false`)}, C: []Run{{Text: "Task"}}},
					{ID: "b5", T: BlockQuote, C: []Run{{Text: "Quoted"}}},
					{ID: "b6", T: BlockParagraph, C: []Run{{Text: "End v2"}}},
				},
			},
			wantOp: OpSplice,
			checkOps: func(t *testing.T, ops []Op) {
				if len(ops) != 2 || ops[0].BlockID != "b1" || ops[1].BlockID != "b6" {
					t.Fatalf("expected only ops for b1 and b6, got %+v", ops)
				}
			},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			ops := PlanDocDiff(tc.from, tc.to)
			if tc.wantEmpty {
				if len(ops) != 0 {
					t.Fatalf("expected 0 ops, got %+v", ops)
				}
				return
			}
			if len(ops) == 0 {
				t.Fatalf("expected non-empty ops")
			}
			if tc.wantOp != "" && ops[0].Op != tc.wantOp {
				t.Fatalf("first op = %q, want %q (%+v)", ops[0].Op, tc.wantOp, ops)
			}
			if tc.checkOps != nil {
				tc.checkOps(t, ops)
			}
			applied, _, err := ApplyOps(tc.from, ops)
			if err != nil {
				t.Fatalf("ApplyOps(PlanDocDiff): %v", err)
			}
			gotRaw, err := MarshalCanonical(applied)
			if err != nil {
				t.Fatal(err)
			}
			wantRaw, err := MarshalCanonical(tc.to)
			if err != nil {
				t.Fatal(err)
			}
			if !bytes.Equal(gotRaw, wantRaw) {
				t.Fatalf("applied diff mismatch:\ngot:\n%s\nwant:\n%s", gotRaw, wantRaw)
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
