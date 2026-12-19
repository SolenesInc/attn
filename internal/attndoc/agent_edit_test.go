package attndoc_test

import (
	"errors"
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
