package viewlang_test

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/viewlang"
	"github.com/victorarias/attn/internal/viewlang/catalog"
)

var update = flag.Bool("update", false, "rewrite each fixture's expected output")

func TestEveryViewOfLanguageVersion1ChecksClean(t *testing.T) {
	for _, path := range fixtures(t, "views") {
		t.Run(filepath.Base(path), func(t *testing.T) {
			checked := viewlang.Check(read(t, path), folderOf(path))
			if len(checked.Problems) > 0 {
				t.Fatalf("problems:\n%s", problems(checked))
			}
			parts, err := json.MarshalIndent(map[string]any{"language": checked.Language, "parts": checked.Parts}, "", "  ")
			if err != nil {
				t.Fatal(err)
			}
			expect(t, strings.TrimSuffix(path, ".md")+".json", string(parts)+"\n")
		})
	}
}

func TestEveryReferenceTileTheScriptPageShowsChecksClean(t *testing.T) {
	for _, path := range fixtures(t, "tiles") {
		t.Run(filepath.Base(path), func(t *testing.T) {
			if checked := viewlang.Check(read(t, path), folderOf(path)); len(checked.Problems) > 0 {
				t.Fatalf("problems:\n%s", problems(checked))
			}
		})
	}
}

func TestEachBrokenViewNamesItsProblemsLineAndFix(t *testing.T) {
	for _, path := range fixtures(t, "broken") {
		t.Run(filepath.Base(path), func(t *testing.T) {
			checked := viewlang.Check(read(t, path), folderOf(path))
			if len(checked.Problems) == 0 {
				t.Fatal("no problem")
			}
			expect(t, strings.TrimSuffix(path, ".md")+".want", problems(checked)+"\n"+placed(checked.Parts, ""))
		})
	}
}

func fixtures(t *testing.T, kind string) []string {
	paths, err := filepath.Glob(filepath.Join("testdata", fmt.Sprintf("v%d", catalog.Language), kind, "*.md"))
	if err != nil || len(paths) == 0 {
		t.Fatalf("no %s fixtures: %v", kind, err)
	}
	return paths
}

func folderOf(path string) viewlang.Folder {
	return viewlang.Folder{Scripts: func(file string) ([]byte, error) { return os.ReadFile(filepath.Join(filepath.Dir(path), file)) }}
}

func read(t *testing.T, path string) string {
	text, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return string(text)
}

func problems(checked viewlang.Checked) string {
	var out strings.Builder
	for _, p := range checked.Problems {
		fmt.Fprintf(&out, "line %d: %s\nfix: %s\n", p.Line, p.Text, p.Fix)
	}
	return out.String()
}

func placed(parts []protocol.ViewPart, indent string) string {
	var out strings.Builder
	for _, part := range parts {
		fmt.Fprintf(&out, "%s%s on line %d", indent, part.Name, part.Line)
		if part.Problem != nil {
			fmt.Fprintf(&out, " shows the problem of line %d", part.Problem.Line)
		}
		out.WriteString("\n")
		if part.Each != nil {
			out.WriteString(placed(part.Each.Blocks, indent+"  "))
		}
		if part.OneByOne != nil {
			out.WriteString(placed(part.OneByOne.Blocks, indent+"  "))
		}
	}
	return out.String()
}

func expect(t *testing.T, path, got string) {
	t.Helper()
	if *update {
		if err := os.WriteFile(path, []byte(got), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("%v; run the test with -update to write it", err)
	}
	if string(want) != got {
		t.Errorf("%s differs.\ngot:\n%s\nwant:\n%s", path, got, want)
	}
}

func TestViewlangSharedStoreDefaultAsLocalProgramsAndCallTokenization(t *testing.T) {
	cases := []struct {
		name        string
		markdown    string
		wantProblem string
		checkParts  func(t *testing.T, parts []protocol.ViewPart)
	}{
		{
			name: "shared store without as defaults to set name after slash",
			markdown: `:::data store="todo/items"
:::

:::list items
title: {text}
:::
`,
		},
		{
			name: "own command rejects absolute program path",
			markdown: `:::commands
bad: /bin/echo hi
:::
`,
			wantProblem: `outside the view's folder`,
		},
		{
			name: "own command rejects parent traversal program path",
			markdown: `:::commands
bad: ../outside.sh hi
:::
`,
			wantProblem: `outside the view's folder`,
		},
		{
			name: "own command accepts bare program name and local relative path",
			markdown: `:::commands
run-gh: gh pr list
run-local: scripts/rerun.sh {id}
run-dot: ./poke.sh {id}
:::
`,
		},
		{
			name: "call tokenizes quoted multi-word args and key=value args in entry, press, controls",
			markdown: `:::data store="items"
status: text
:::

:::entry set status "in progress"
Hint
:::

:::list items
title: {status}
press: set status "in progress"
controls: set status "a, b", set status key=val, remove
:::

:::controls
set status "done now"
:::
`,
			checkParts: func(t *testing.T, parts []protocol.ViewPart) {
				t.Helper()
				var entryArgs, pressArgs, controlsArgs []string
				var slotControls []protocol.ViewCommandCall
				for _, p := range parts {
					if p.Entry != nil {
						entryArgs = p.Entry.Command.Args
					}
					if p.List != nil {
						if p.List.Slots.Press != nil {
							pressArgs = p.List.Slots.Press.Args
						}
						slotControls = p.List.Slots.Controls
					}
					if p.Controls != nil && len(p.Controls.Controls) == 1 {
						controlsArgs = p.Controls.Controls[0].Args
					}
				}
				if got := strings.Join(entryArgs, "|"); got != "status|in progress" {
					t.Errorf("entry args = %v, want [status \"in progress\"]", entryArgs)
				}
				if got := strings.Join(pressArgs, "|"); got != "status|in progress" {
					t.Errorf("press args = %v, want [status \"in progress\"]", pressArgs)
				}
				if len(slotControls) != 3 {
					t.Fatalf("slot controls = %+v, want 3 calls", slotControls)
				}
				if got := strings.Join(slotControls[0].Args, "|"); got != "status|a, b" {
					t.Errorf("slot control 0 args = %v, want [status \"a, b\"]", slotControls[0].Args)
				}
				if got := strings.Join(slotControls[1].Args, "|"); got != "status|key=val" {
					t.Errorf("slot control 1 args = %v, want [status key=val]", slotControls[1].Args)
				}
				if got := strings.Join(controlsArgs, "|"); got != "status|done now" {
					t.Errorf("controls args = %v, want [status \"done now\"]", controlsArgs)
				}
			},
		},
		{
			name: "question refuses When: in views",
			markdown: `:::question mode
Which mode?
- [ ] Simple
- [ ] Custom
:::

:::question env
Which environment?
When: mode = Custom
- [ ] Staging
- [ ] Prod
:::
`,
			wantProblem: `When: is for asks; a view shows all its questions`,
		},
		{
			name: "views refuse :::question-int",
			markdown: `:::question-int workers
How many workers?
Min: 1
:::
`,
			wantProblem: `":::question-int" is for asks; views do not have numeric questions`,
		},
		{
			name: "views refuse :::question-number",
			markdown: `:::question-number ratio
What ratio?
:::
`,
			wantProblem: `":::question-number" is for asks; views do not have numeric questions`,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			checked := viewlang.Check(tc.markdown, viewlang.Folder{})
			if tc.wantProblem == "" {
				if len(checked.Problems) > 0 {
					t.Fatalf("unexpected problems:\n%s", problems(checked))
				}
				if tc.checkParts != nil {
					tc.checkParts(t, checked.Parts)
				}
				return
			}
			if len(checked.Problems) == 0 || !strings.Contains(problems(checked), tc.wantProblem) {
				t.Fatalf("problems = %q, want one containing %q", problems(checked), tc.wantProblem)
			}
		})
	}
}

func TestReferenceMatchesCatalogLanguageFixtures(t *testing.T) {
	dir := filepath.Join("testdata", fmt.Sprintf("v%d", catalog.Language))
	want, err := catalog.NewReference(os.DirFS(dir))
	if err != nil {
		t.Fatalf("build reference from %s: %v", dir, err)
	}
	got, err := viewlang.Reference()
	if err != nil {
		t.Fatalf("viewlang.Reference(): %v", err)
	}
	if got.Text() != want.Text() {
		t.Errorf("viewlang.Reference() does not match %s for catalog.Language=%d", dir, catalog.Language)
	}
	generated := read(t, "reference.md")
	_, body, ok := strings.Cut(generated, "\n\n")
	if !ok || body != want.Text() {
		t.Errorf("internal/viewlang/reference.md does not match %s for catalog.Language=%d; update Makefile generate-types and run make generate-types", dir, catalog.Language)
	}
}
