package attndoc

import (
	"bytes"
	"flag"
	"fmt"
	"os"
	"regexp"
	"strings"
	"testing"
	"unicode"

	"github.com/yuin/goldmark/util"
)

var updateVectors = flag.Bool("update-markdown-vectors", false, "rewrite testdata/markdown-vectors.json and rust/attn-markdown's goldmark tables from Go")

const (
	goldmarkTablesPath = "../../rust/attn-markdown/src/goldmark/tables.rs"
)

func TestRustGoldmarkTablesMatchGo(t *testing.T) {
	raw, err := os.ReadFile(goldmarkTablesPath)
	if err != nil {
		t.Fatal(err)
	}
	want := goldmarkTables(raw)
	if names := len(entityName.FindAll(want, -1)); names != goldmarkEntities {
		t.Fatalf("%s names %d entities, goldmark has %d; restore the missing names", goldmarkTablesPath, names, goldmarkEntities)
	}
	if *updateVectors {
		if err := os.WriteFile(goldmarkTablesPath, want, 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	if !bytes.Equal(raw, want) {
		t.Errorf("%s differs from goldmark's tables; run go test ./internal/attndoc -run TestRustGoldmarkTables -update-markdown-vectors", goldmarkTablesPath)
	}
}

// _html5entitiesLength in goldmark v1.8.6's util/html5entities.gen.go.
const goldmarkEntities = 2124

var entityName = regexp.MustCompile(`(?m)^\s+\(?\s*"([^"]+)",`)

func goldmarkTables(previous []byte) []byte {
	var b bytes.Buffer
	fmt.Fprintln(&b, "// Written from goldmark by TestRustGoldmarkTablesMatchGo in internal/attndoc/markdown_vectors_test.go.")
	fmt.Fprintln(&b, "#[rustfmt::skip]")
	fmt.Fprintln(&b, "pub(super) static PUNCT: &[(u32, u32)] = &[")
	start := rune(-1)
	for r := rune(0); r <= unicode.MaxRune+1; r++ {
		inside := r <= unicode.MaxRune && util.IsPunctRune(r)
		if inside && start < 0 {
			start = r
		}
		if !inside && start >= 0 {
			fmt.Fprintf(&b, "    (0x%x, 0x%x),\n", start, r-1)
			start = -1
		}
	}
	fmt.Fprintln(&b, "];")
	fmt.Fprintln(&b, "#[rustfmt::skip]")
	fmt.Fprintln(&b, "pub(super) static ENTITIES: &[(&str, &str)] = &[")
	for _, match := range entityName.FindAllSubmatch(previous, -1) {
		if entity, ok := util.LookUpHTML5EntityByName(string(match[1])); ok {
			fmt.Fprintf(&b, "    (%q, \"%s\"),\n", match[1], rustEscaped(string(entity.Characters)))
		}
	}
	fmt.Fprintln(&b, "];")
	fmt.Fprintln(&b, "#[rustfmt::skip]")
	fmt.Fprintln(&b, "pub(super) static CASE_FOLDINGS: &[(char, &str)] = &[")
	for r := rune(0x80); r <= unicode.MaxRune; r++ {
		if r >= 0xD800 && r <= 0xDFFF {
			continue
		}
		if folded := string(util.DoFullUnicodeCaseFolding([]byte(string(r)))); folded != string(r) {
			fmt.Fprintf(&b, "    ('\\u{%x}', \"%s\"),\n", r, rustEscaped(folded))
		}
	}
	fmt.Fprintln(&b, "];")
	return b.Bytes()
}

func rustEscaped(s string) string {
	var b strings.Builder
	for _, r := range s {
		fmt.Fprintf(&b, "\\u{%x}", r)
	}
	return b.String()
}
