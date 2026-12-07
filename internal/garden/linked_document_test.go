package garden

import (
	"strings"
	"testing"
)

func TestValidateLinkedDocumentAcceptsEachKindAndRefusesTheRest(t *testing.T) {
	cases := []struct {
		name string
		in   LinkedDocument
		want string
	}{
		{name: "notebook", in: LinkedDocument{Kind: DocumentNotebook, NotebookDocumentID: "nb-7"}},
		{name: "markdown file", in: LinkedDocument{Kind: DocumentMarkdownFile, Path: "docs/plans/x.md"}},
		{
			name: "markdown file in a named repository",
			in:   LinkedDocument{Kind: DocumentMarkdownFile, Path: "docs/plans/x.md", Repository: "attn"},
		},
		{name: "repository path", in: LinkedDocument{Kind: DocumentRepository, Repository: "attn", Path: "internal/garden"}},
		{name: "url", in: LinkedDocument{Kind: DocumentURL, URL: "https://example.test/pr/1"}},
		{name: "trims to the same reference", in: LinkedDocument{Kind: " URL ", URL: "  https://example.test  "}},

		{name: "no kind", in: LinkedDocument{URL: "https://example.test"}, want: "needs a kind"},
		{name: "unknown kind", in: LinkedDocument{Kind: "gist", URL: "https://example.test"}, want: `"gist" is not a kind`},
		{name: "notebook with no id", in: LinkedDocument{Kind: DocumentNotebook}, want: "needs notebook_document_id"},
		{name: "markdown file with no path", in: LinkedDocument{Kind: DocumentMarkdownFile, Repository: "attn"}, want: "needs path"},
		{name: "repository with no path", in: LinkedDocument{Kind: DocumentRepository, Repository: "attn"}, want: "needs repository and path"},
		{name: "url with no url", in: LinkedDocument{Kind: DocumentURL}, want: "needs url"},
		{
			name: "notebook carrying a path too",
			in:   LinkedDocument{Kind: DocumentNotebook, NotebookDocumentID: "nb-7", Path: "x.md"},
			want: "carries notebook_document_id, not path",
		},
		{
			name: "url carrying a repository too",
			in:   LinkedDocument{Kind: DocumentURL, URL: "https://example.test", Repository: "attn"},
			want: "carries url, not repository",
		},
		{
			name: "a field carrying a document instead of pointing at one",
			in:   LinkedDocument{Kind: DocumentURL, URL: strings.Repeat("x", MaxLinkedDocumentFieldChars+1)},
			want: "max_linked_document_field_chars=2048, asked for 2049",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got, err := ValidateLinkedDocument(tc.in)
			if tc.want == "" {
				if err != nil {
					t.Fatalf("ValidateLinkedDocument(%+v) refused: %v", tc.in, err)
				}
				if got != tc.in.trimmed() {
					t.Fatalf("stored %+v, want the trimmed input %+v", got, tc.in.trimmed())
				}
				return
			}
			if err == nil {
				t.Fatalf("ValidateLinkedDocument(%+v) was accepted; wanted a refusal naming %q", tc.in, tc.want)
			}
			if !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("refusal %q does not name %q", err, tc.want)
			}
		})
	}
}

func TestCurrentLinkedDocumentsProjectsAttachMinusDetach(t *testing.T) {
	plan := LinkedDocument{Kind: DocumentMarkdownFile, Path: "docs/plans/plan.md"}
	notes := LinkedDocument{Kind: DocumentNotebook, NotebookDocumentID: "nb-7"}
	pr := LinkedDocument{Kind: DocumentURL, URL: "https://example.test/pr/1"}

	cases := []struct {
		name string
		log  []Note
		want []LinkedDocument
	}{
		{name: "an empty log has no linked documents"},
		{
			name: "a plain note carrying nothing",
			log:  []Note{{Kind: NoteKindNote, Body: "worked on it"}},
		},
		{
			name: "one attach",
			log:  []Note{{Kind: NoteKindAttach, Document: &plan}},
			want: []LinkedDocument{plan},
		},
		{
			name: "a detach removes the attach beneath it",
			log: []Note{
				{Kind: NoteKindDetach, Document: &plan},
				{Kind: NoteKindAttach, Document: &plan},
			},
		},
		{
			name: "a detach above an unrelated attach leaves it alone",
			log: []Note{
				{Kind: NoteKindDetach, Document: &plan},
				{Kind: NoteKindAttach, Document: &notes},
				{Kind: NoteKindAttach, Document: &plan},
			},
			want: []LinkedDocument{notes},
		},
		{
			name: "re-attaching after a detach brings it back once",
			log: []Note{
				{Kind: NoteKindAttach, Document: &plan},
				{Kind: NoteKindDetach, Document: &plan},
				{Kind: NoteKindAttach, Document: &plan},
			},
			want: []LinkedDocument{plan},
		},
		{
			name: "a detach naming nothing attached is inert",
			log:  []Note{{Kind: NoteKindDetach, Document: &pr}},
		},
		{
			name: "the set keeps the order things were attached in",
			log: []Note{
				{Kind: NoteKindAttach, Document: &pr},
				{Kind: NoteKindNote, Body: "meanwhile"},
				{Kind: NoteKindAttach, Document: &notes},
				{Kind: NoteKindAttach, Document: &plan},
			},
			want: []LinkedDocument{plan, notes, pr},
		},
		{
			name: "a repository tells two identical paths apart",
			log: []Note{
				{Kind: NoteKindDetach, Document: &LinkedDocument{Kind: DocumentMarkdownFile, Path: "plan.md", Repository: "other"}},
				{Kind: NoteKindAttach, Document: &LinkedDocument{Kind: DocumentMarkdownFile, Path: "plan.md", Repository: "other"}},
				{Kind: NoteKindAttach, Document: &LinkedDocument{Kind: DocumentMarkdownFile, Path: "plan.md", Repository: "attn"}},
			},
			want: []LinkedDocument{{Kind: DocumentMarkdownFile, Path: "plan.md", Repository: "attn"}},
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := CurrentLinkedDocuments(tc.log)
			if len(got) != len(tc.want) {
				t.Fatalf("projected %+v, want %+v", got, tc.want)
			}
			for i := range got {
				if got[i] != tc.want[i] {
					t.Fatalf("linked document %d is %+v, want %+v", i, got[i], tc.want[i])
				}
			}
		})
	}
}
