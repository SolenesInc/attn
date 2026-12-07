package notebook

import (
	"reflect"
	"testing"
)

func TestParseRoundTrip(t *testing.T) {
	tests := []struct {
		name     string
		raw      string
		wantFM   map[string]any
		wantBody string
	}{
		{
			name:     "no frontmatter",
			raw:      "# Title\n\nbody text\n",
			wantFM:   nil,
			wantBody: "# Title\n\nbody text\n",
		},
		{
			name:     "frontmatter and body",
			raw:      "---\ntype: note\ntitle: Foo\n---\n# Foo\n\nbody\n",
			wantFM:   map[string]any{"type": "note", "title": "Foo"},
			wantBody: "# Foo\n\nbody\n",
		},
		{
			name:     "frontmatter preserves blank line before body",
			raw:      "---\ntype: note\n---\n\n# Foo\n",
			wantFM:   map[string]any{"type": "note"},
			wantBody: "\n# Foo\n",
		},
		{
			name:     "empty body",
			raw:      "---\ntype: journal\n---\n",
			wantFM:   map[string]any{"type": "journal"},
			wantBody: "",
		},
		{
			name:     "no closing fence is body",
			raw:      "---\nnot really frontmatter\nstill body\n",
			wantFM:   nil,
			wantBody: "---\nnot really frontmatter\nstill body\n",
		},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			doc, err := Parse([]byte(tc.raw))
			if err != nil {
				t.Fatalf("Parse: %v", err)
			}
			if !reflect.DeepEqual(doc.Frontmatter, tc.wantFM) {
				t.Fatalf("Frontmatter = %#v, want %#v", doc.Frontmatter, tc.wantFM)
			}
			if doc.Body != tc.wantBody {
				t.Fatalf("Body = %q, want %q", doc.Body, tc.wantBody)
			}
			reparsed, err := Parse(doc.Bytes())
			if err != nil {
				t.Fatalf("reparse: %v", err)
			}
			if !reflect.DeepEqual(reparsed.Frontmatter, doc.Frontmatter) || reparsed.Body != doc.Body {
				t.Fatalf("round-trip mismatch: got (%#v, %q), want (%#v, %q)",
					reparsed.Frontmatter, reparsed.Body, doc.Frontmatter, doc.Body)
			}
		})
	}
	t.Run("byte-faithful round-trip", func(t *testing.T) {
		raw := "---\ntype: note\nticket: 007\nver: 1.10\n# a human note\nzeta: last\nalpha: first\n---\n\n# Body\n"
		doc, err := Parse([]byte(raw))
		if err != nil {
			t.Fatalf("Parse: %v", err)
		}
		if out := string(doc.Bytes()); doc.Type() != "note" || out != raw {
			t.Fatalf("got type=%q bytes=%q, want note and %q", doc.Type(), out, raw)
		}
	})
	t.Run("malformed YAML permissive fallback", func(t *testing.T) {
		raw := "---\ntype: note\n  bad: : indentation\n: nope\n---\nbody\n"
		if _, err := Parse([]byte(raw)); err == nil {
			t.Fatal("Parse should report malformed YAML as an error")
		}
		doc := ParsePermissive([]byte(raw))
		if doc.Frontmatter != nil || doc.Body != raw {
			t.Fatalf("permissive parse = (%#v, %q), want (nil, %q)", doc.Frontmatter, doc.Body, raw)
		}
	})
	t.Run("accessors and legacy kind", func(t *testing.T) {
		doc, _ := Parse([]byte("---\ntype: note\nsummary: S\nupdated: 2026-06-13T00:00:00Z\n---\n# T\n\nbody\n"))
		if doc.Type() != "note" || doc.Title() != "T" || doc.Summary() != "S" || doc.Updated() != "2026-06-13T00:00:00Z" {
			t.Fatalf("accessors = (%q,%q,%q,%q)", doc.Type(), doc.Title(), doc.Summary(), doc.Updated())
		}
		legacy, _ := Parse([]byte("---\nkind: memory\n---\n"))
		both, _ := Parse([]byte("---\ntype: note\nkind: memory\n---\n"))
		if legacy.Type() != "memory" || both.Type() != "note" || (Document{}).Type() != "" || (Document{}).Title() != "" {
			t.Fatalf("types = (%q, %q)", legacy.Type(), both.Type())
		}
	})
}

func TestTitleFromH1(t *testing.T) {
	cases := []struct {
		name string
		body string
		want string
	}{
		{"first line heading", "# Hello world\n\nbody", "Hello world"},
		{"heading after prose", "intro line\n\n# The title\n\nmore", "The title"},
		{"no h1 returns empty", "## Only an h2\n\nbody", ""},
		{"empty body", "", ""},
		{"trailing hashes stripped", "# F# notes ##\n", "F# notes"},
		{"hash without space is not a heading", "#nope\n# yes\n", "yes"},
		{"up to three leading spaces", "   # Indented\n", "Indented"},
		{"four spaces is a code block, not a heading", "    # Not a heading\n# Real\n", "Real"},
		{"h1 inside a fenced block is skipped", "```\n# fake\n```\n# Real one\n", "Real one"},
		{"tilde fence is also skipped", "~~~\n# fake\n~~~\n# Real\n", "Real"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			doc := Document{Body: c.body}
			if got := doc.Title(); got != c.want {
				t.Fatalf("Title() = %q, want %q", got, c.want)
			}
		})
	}
}
