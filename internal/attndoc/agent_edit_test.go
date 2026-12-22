package attndoc_test

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/attndoc"
)

func TestPatchReplaceRefusesDroppingRichBlocksWithoutAllowDelete(t *testing.T) {
	doc, err := attndoc.ParseStrict([]byte(`{"v":1,"blocks":[
  {"id":"t1","t":"table","kids":[{"id":"r1","t":"tr","kids":[{"id":"c1","t":"td","c":["cell"]}]}]},
  {"id":"co","t":"callout","kids":[{"id":"im","t":"image","attrs":{"src":"a.png"}},{"id":"cp","t":"p","c":["inner"]}]}
]}`))
	if err != nil {
		t.Fatal(err)
	}
	cases := []struct {
		name  string
		patch attndoc.PatchOp
	}{
		{"table to callout", attndoc.PatchOp{Op: "replace", ID: "t1", Block: &attndoc.Block{T: attndoc.BlockCallout}}},
		{"callout with image to bare callout", attndoc.PatchOp{Op: "replace", ID: "co", Block: &attndoc.Block{T: attndoc.BlockCallout, Kids: []attndoc.Block{{ID: "cp", T: attndoc.BlockParagraph}}}}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := attndoc.PlanPatch(doc, []attndoc.PatchOp{tc.patch}, attndoc.Guard{})
			if !errors.Is(err, attndoc.ErrRichBlockDeleteRefused) {
				t.Fatalf("PlanPatch without allow_delete: err = %v, want ErrRichBlockDeleteRefused", err)
			}
			if _, err := attndoc.PlanPatch(doc, []attndoc.PatchOp{tc.patch}, attndoc.Guard{AllowDelete: true}); err != nil {
				t.Fatalf("PlanPatch with allow_delete: %v", err)
			}
		})
	}

	keep := attndoc.PatchOp{Op: "replace", ID: "co", Block: &attndoc.Block{T: attndoc.BlockCallout, Kids: []attndoc.Block{
		{ID: "im", T: attndoc.BlockImage},
		{ID: "cp", T: attndoc.BlockParagraph},
	}}}
	if _, err := attndoc.PlanPatch(doc, []attndoc.PatchOp{keep}, attndoc.Guard{}); err != nil {
		t.Fatalf("replace keeping every rich block was refused: %v", err)
	}
}

func TestStrReplaceKeepsMarksOfReplacedText(t *testing.T) {
	const docJSON = `{"v":1,"blocks":[{"id":"p1","t":"p","c":["Hello ",["world",[["b"]]]," and ",["docs",[["link","https://x"]]]]}]}`
	cases := []struct {
		name     string
		old, new string
		want     string
	}{
		{"bold word", "world", "there", `{"v":1,"blocks":[
  {"id":"p1","t":"p","c":["Hello ",["there",[["b"]]]," and ",["docs",[["link","https://x"]]]]}
]}`},
		{"link text", "docs", "pages", `{"v":1,"blocks":[
  {"id":"p1","t":"p","c":["Hello ",["world",[["b"]]]," and ",["pages",[["link","https://x"]]]]}
]}`},
		{"plain text after bold", " and ", " or ", `{"v":1,"blocks":[
  {"id":"p1","t":"p","c":["Hello ",["world",[["b"]]]," or ",["docs",[["link","https://x"]]]]}
]}`},
		{"deletion", "world", "", `{"v":1,"blocks":[
  {"id":"p1","t":"p","c":["Hello  and ",["docs",[["link","https://x"]]]]}
]}`},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			doc, err := attndoc.ParseStrict([]byte(docJSON))
			if err != nil {
				t.Fatal(err)
			}
			ops, err := attndoc.PlanStrReplace(doc, tc.old, tc.new, attndoc.Guard{})
			if err != nil {
				t.Fatal(err)
			}
			after, _, err := attndoc.ApplyOps(doc, ops)
			if err != nil {
				t.Fatal(err)
			}
			got, err := attndoc.MarshalCanonical(after)
			if err != nil {
				t.Fatal(err)
			}
			if string(got) != tc.want+"\n" {
				t.Fatalf("got:\n%s\nwant:\n%s", got, tc.want)
			}
		})
	}
}

func TestStrReplaceOfAPassageThatTakesABlankLineBetweenBlocks(t *testing.T) {
	doc, err := attndoc.ParseStrict([]byte(`{"v":1,"blocks":[
  {"id":"h","t":"h2","c":["Scope"]},
  {"id":"a","t":"p","c":[["First.",[["color","red"]]]]},
  {"id":"b","t":"p","c":[["Last.",[["color","blue"]]]]}
]}`))
	if err != nil {
		t.Fatal(err)
	}
	before, err := attndoc.BlockCanonicalValues(doc)
	if err != nil {
		t.Fatal(err)
	}
	cases := []struct {
		name      string
		old, new  string
		want      string
		untouched []string
	}{
		{"ends in one line end", "## Scope\n", "## Read first\n\nThe plan.\n\n## Scope\n", "## Read first\n\nThe plan.\n\n## Scope\n\nFirst.\n\nLast.\n", []string{"h", "a", "b"}},
		{"ends in the whole blank line", "First.\n\n", "Changed.\n\n", "## Scope\n\nChanged.\n\nLast.\n", []string{"h", "b"}},
		{"starts with one line end", "\nFirst.", "\nChanged.", "## Scope\n\nChanged.\n\nLast.\n", []string{"h", "b"}},
		{"starts with the whole blank line", "\n\nLast.", "\n\nChanged.", "## Scope\n\nFirst.\n\nChanged.\n", []string{"h", "a"}},
		{"removes a block with both blank lines", "\n\nFirst.\n\n", "\n\n", "## Scope\n\nLast.\n", []string{"h", "b"}},
		{"joins two blocks", ".\n\nLast", ". Last", "## Scope\n\nFirst. Last.\n", []string{"h"}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			ops, err := attndoc.PlanStrReplace(doc, tc.old, tc.new, attndoc.Guard{})
			if err != nil {
				t.Fatal(err)
			}
			next, _, err := attndoc.ApplyOps(doc, ops)
			if err != nil {
				t.Fatal(err)
			}
			if got := attndoc.ExportMarkdown(next); got != tc.want {
				t.Fatalf("got:\n%s\nwant:\n%s", got, tc.want)
			}
			after, err := attndoc.BlockCanonicalValues(next)
			if err != nil {
				t.Fatal(err)
			}
			for _, id := range tc.untouched {
				if after[id] != before[id] {
					t.Errorf("block %s changed from %s to %q", id, before[id], after[id])
				}
			}
		})
	}
}

func TestPlanWholeDocDiff(t *testing.T) {
	fullRaw, err := os.ReadFile(filepath.Join("testdata", "golden", "full.attndoc"))
	if err != nil {
		t.Fatal(err)
	}
	baseDoc, err := attndoc.ParseStrict(fullRaw)
	if err != nil {
		t.Fatal(err)
	}
	baseExport := attndoc.ExportMarkdown(baseDoc)
	baseCanonical, err := attndoc.BlockCanonicalValues(baseDoc)
	if err != nil {
		t.Fatal(err)
	}

	todoDoc, err := attndoc.ParseStrict([]byte(`{"v":1,"blocks":[
  {"id":"h1","t":"h1","c":["Tasks"]},
  {"id":"c1","t":"callout","attrs":{"tone":"info"},"kids":[{"id":"cp","t":"p","c":["Keep callout"]}]},
  {"id":"t1","t":"todo","attrs":{"checked":false},"c":["First"]},
  {"id":"t2","t":"todo","attrs":{"checked":true},"c":["Second"]}
]}`))
	if err != nil {
		t.Fatal(err)
	}
	todoExport := attndoc.ExportMarkdown(todoDoc)

	cases := []struct {
		name            string
		doc             attndoc.Doc
		nextMD          string
		guard           attndoc.Guard
		wantErr         error
		wantNoOps       bool
		wantContains    []string
		wantPreservedID []string
	}{
		{
			name:      "unchanged export emits no ops",
			doc:       baseDoc,
			nextMD:    baseExport,
			wantNoOps: true,
		},
		{
			name:      "CRLF unchanged export emits no ops",
			doc:       baseDoc,
			nextMD:    strings.ReplaceAll(baseExport, "\n", "\r\n"),
			wantNoOps: true,
		},
		{
			name: "edits both before and after rich blocks exercise anchor splitting and preserve every rich block",
			doc:  baseDoc,
			nextMD: strings.Replace(
				strings.Replace(baseExport, "# Relay reconnect design", "# Relay reconnect v2\n\nAdded intro paragraph.", 1),
				"## Options",
				"## Options Revised",
				1,
			) + "\nTrailing summary paragraph.\n",
			wantContains:    []string{"# Relay reconnect v2", "Added intro paragraph.", "## Options Revised", "Trailing summary paragraph."},
			wantPreservedID: []string{"b_04", "b_05", "b_06", "b_07", "b_08", "b_09"},
		},
		{
			name: "consecutive todos stay grouped after rich callout",
			doc:  todoDoc,
			nextMD: strings.Replace(
				strings.Replace(todoExport, "# Tasks", "# Sprint Tasks", 1),
				"- [ ] First",
				"- [x] First updated\n- [ ] Third",
				1,
			),
			wantContains: []string{"# Sprint Tasks", "- [x] First updated", "- [ ] Third", "Keep callout"},
		},
		{
			name:    "deleting rich block refused without AllowDelete",
			doc:     baseDoc,
			nextMD:  "# Relay reconnect design\n\nOnly prose remains.\n",
			wantErr: attndoc.ErrRichBlockDeleteRefused,
		},
		{
			name:         "deleting rich block allowed with AllowDelete",
			doc:          baseDoc,
			nextMD:       "# Relay reconnect design\n\nOnly prose remains.\n",
			guard:        attndoc.Guard{AllowDelete: true},
			wantContains: []string{"Only prose remains."},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			ops, err := attndoc.PlanWholeDocDiff(tc.doc, tc.nextMD, tc.guard)
			if tc.wantErr != nil {
				if !errors.Is(err, tc.wantErr) {
					t.Fatalf("PlanWholeDocDiff err = %v, want %v", err, tc.wantErr)
				}
				return
			}
			if err != nil {
				t.Fatalf("PlanWholeDocDiff unexpected err: %v", err)
			}
			if tc.wantNoOps {
				if len(ops) != 0 {
					t.Fatalf("expected 0 ops, got %d: %+v", len(ops), ops)
				}
				return
			}
			after, _, err := attndoc.ApplyOps(tc.doc, ops)
			if err != nil {
				t.Fatalf("ApplyOps failed: %v", err)
			}
			exported := attndoc.ExportMarkdown(after)
			for _, sub := range tc.wantContains {
				if !strings.Contains(exported, sub) {
					t.Fatalf("exported markdown missing %q:\n%s", sub, exported)
				}
			}
			if len(tc.wantPreservedID) > 0 {
				afterCanonical, err := attndoc.BlockCanonicalValues(after)
				if err != nil {
					t.Fatal(err)
				}
				for _, id := range tc.wantPreservedID {
					if afterCanonical[id] != baseCanonical[id] {
						t.Fatalf("rich block %s changed:\ngot:  %s\nwant: %s", id, afterCanonical[id], baseCanonical[id])
					}
				}
			}
		})
	}
}
