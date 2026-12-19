package attndoc

import (
	"encoding/json"
	"testing"
)

func TestLazyGFMParserCoverage(t *testing.T) {
	md := "| Left | Center | Right |\n| :--- | :---: | ---: |\n| `a\\|b` | ~~old~~ | [x] |\n\n- [ ] todo\n- [x] done\n- [X] upper\n\nSee https://example.com/a(b), www.example.org/path., and dev@example.com!\n"
	doc := ImportMarkdown(md)
	if len(doc.Blocks) != 5 {
		t.Fatalf("expected 5 blocks (table + 3 todos + paragraph), got %d: %+v", len(doc.Blocks), doc.Blocks)
	}

	tbl := doc.Blocks[0]
	if tbl.T != BlockTable || len(tbl.Kids) != 2 {
		t.Fatalf("unexpected table block: %+v", tbl)
	}
	var cols map[string]struct {
		Align string `json:"align"`
	}
	if err := json.Unmarshal(tbl.Attrs["cols"], &cols); err != nil {
		t.Fatalf("unmarshal table cols: %v", err)
	}
	if cols["c1"].Align != "left" || cols["c2"].Align != "center" || cols["c3"].Align != "right" {
		t.Fatalf("unexpected table alignments: %+v", cols)
	}
	cell0 := tbl.Kids[1].Kids[0]
	if RunsPlainText(cell0.C) != "a|b" || len(cell0.C) != 1 || len(cell0.C[0].Marks) != 1 || cell0.C[0].Marks[0].Tag != MarkCode {
		t.Fatalf("escaped pipe inside code span mismatch: %+v", cell0.C)
	}
	cell1 := tbl.Kids[1].Kids[1]
	if RunsPlainText(cell1.C) != "old" || len(cell1.C) != 1 || len(cell1.C[0].Marks) != 1 || cell1.C[0].Marks[0].Tag != MarkStrike {
		t.Fatalf("strikethrough cell mismatch: %+v", cell1.C)
	}

	wantChecked := []bool{false, true, true}
	for i, want := range wantChecked {
		blk := doc.Blocks[1+i]
		got, ok := blk.AttrBool("checked")
		if blk.T != BlockTodo || !ok || got != want {
			t.Fatalf("todo %d mismatch: %+v (want checked=%v)", i, blk, want)
		}
	}

	para := doc.Blocks[4]
	var links []string
	for _, r := range para.C {
		for _, m := range r.Marks {
			if m.Tag == MarkLink && len(m.Args) > 0 {
				var href string
				if json.Unmarshal(m.Args[0], &href) == nil {
					links = append(links, href)
				}
			}
		}
	}
	wantLinks := []string{
		"https://example.com/a(b)",
		"http://www.example.org/path",
		"dev@example.com",
	}
	if len(links) != len(wantLinks) {
		t.Fatalf("linkify hrefs = %v, want %v", links, wantLinks)
	}
	for i := range wantLinks {
		if links[i] != wantLinks[i] {
			t.Fatalf("link %d = %q, want %q", i, links[i], wantLinks[i])
		}
	}
}
