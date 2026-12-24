package livedoc_test

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"testing"
	"unicode"

	"github.com/victorarias/attn/internal/livedoc"
)

var update = flag.Bool("update", false, "rewrite testdata/transform-vectors.json from the property tests' generators")

const vectorsPath = "testdata/transform-vectors.json"

type vectors struct {
	Transforms  []transformCase `json:"transforms"`
	Documents   []scenario      `json:"documents"`
	Diffs       []diffCase      `json:"diffs"`
	WordClasses []classRange    `json:"word_classes"`
}

func TestTransformVectors(t *testing.T) {
	if *update {
		var v vectors
		for i := range 200 {
			v.Transforms = append(v.Transforms, transforms.Example(i))
		}
		for i := range 80 {
			v.Documents = append(v.Documents, scenarios.Example(i))
		}
		for _, c := range attributionCases {
			v.Documents = append(v.Documents, c.played())
		}
		for _, c := range transformCases {
			a, b := c[0], c[1]
			v.Transforms = append(v.Transforms, transformCase{A: a, B: b, AAfterB: livedoc.Transform(a, b), BAfterA: livedoc.Transform(b, a)})
		}
		for _, c := range diffCases {
			v.Diffs = append(v.Diffs, diffed(c[0], c[1]))
		}
		for i := range 400 {
			v.Diffs = append(v.Diffs, diffs.Example(i))
		}
		v.Diffs = append(v.Diffs, budgetCases(t)...)
		v.WordClasses = wordClasses()
		if err := os.WriteFile(vectorsPath, oneVectorPerLine(t, v), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	raw, err := os.ReadFile(vectorsPath)
	if err != nil {
		t.Fatal(err)
	}
	var v vectors
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	for i, tc := range v.Transforms {
		if got, want := marshal(livedoc.Transform(tc.A, tc.B)), marshal(tc.AAfterB); got != want {
			t.Errorf("transform %d: a after b is %s, the corpus says %s", i, got, want)
		}
		if got, want := marshal(livedoc.Transform(tc.B, tc.A)), marshal(tc.BAfterA); got != want {
			t.Errorf("transform %d: b after a is %s, the corpus says %s", i, got, want)
		}
	}
	for i, tc := range v.Diffs {
		if got, want := marshal(livedoc.Diff(tc.A, tc.B)), marshal(tc.Splices); got != want {
			t.Errorf("diff %d: %q to %q is %s, the corpus says %s", i, tc.A, tc.B, got, want)
		}
	}
	if marshal(wordClasses()) != marshal(v.WordClasses) {
		t.Errorf("the word classes of Unicode %s differ from the corpus", unicode.Version)
	}
	for i, sc := range v.Documents {
		doc := livedoc.NewDocument(sc.Start)
		for j, s := range sc.Steps {
			splices, err := s.run(doc)
			if (err != nil) != s.Fails || marshal(splices) != marshal(s.Splices) {
				t.Errorf("document %d step %d: error %v, splices %v; the corpus says fails %v, splices %v", i, j, err, splices, s.Fails, s.Splices)
			}
			if got, want := marshal(doc), marshal(s.After); got != want {
				t.Errorf("document %d step %d:\n got %s\nwant %s", i, j, got, want)
				break
			}
		}
	}
}

func marshal(v any) string {
	raw, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	return string(raw)
}

func oneVectorPerLine(t *testing.T, v vectors) []byte {
	var b bytes.Buffer
	section := func(name string, items []string, last bool) {
		fmt.Fprintf(&b, "  %q: [\n", name)
		for i, item := range items {
			b.WriteString("    " + item)
			if i < len(items)-1 {
				b.WriteString(",")
			}
			b.WriteString("\n")
		}
		b.WriteString("  ]")
		if !last {
			b.WriteString(",")
		}
		b.WriteString("\n")
	}
	var transformLines, documentLines, diffLines, classLines []string
	for _, tc := range v.Transforms {
		transformLines = append(transformLines, marshal(tc))
	}
	for _, sc := range v.Documents {
		documentLines = append(documentLines, marshal(sc))
	}
	for _, c := range v.Diffs {
		diffLines = append(diffLines, marshal(c))
	}
	for _, c := range v.WordClasses {
		classLines = append(classLines, marshal(c))
	}
	b.WriteString("{\n")
	section("transforms", transformLines, false)
	section("documents", documentLines, false)
	section("diffs", diffLines, false)
	section("word_classes", classLines, true)
	b.WriteString("}\n")
	if !json.Valid(b.Bytes()) {
		t.Fatal("the corpus is not valid JSON")
	}
	return b.Bytes()
}
