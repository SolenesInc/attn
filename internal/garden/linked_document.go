package garden

import (
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	DocumentMarkdownFile = "markdown_file"
	DocumentNotebook     = "notebook"
	DocumentRepository   = "repository"
	DocumentURL          = "url"
)

var DocumentKinds = []string{DocumentMarkdownFile, DocumentNotebook, DocumentRepository, DocumentURL}

type LinkedDocument struct {
	Kind               string `json:"kind"`
	NotebookDocumentID string `json:"notebook_document_id,omitempty"`
	Repository         string `json:"repository,omitempty"`
	Path               string `json:"path,omitempty"`
	URL                string `json:"url,omitempty"`
}

const MaxLinkedDocumentFieldChars = 2048

func (a LinkedDocument) trimmed() LinkedDocument {
	return LinkedDocument{
		Kind:               strings.TrimSpace(strings.ToLower(a.Kind)),
		NotebookDocumentID: strings.TrimSpace(a.NotebookDocumentID),
		Repository:         strings.TrimSpace(a.Repository),
		Path:               strings.TrimSpace(a.Path),
		URL:                strings.TrimSpace(a.URL),
	}
}

func ValidateLinkedDocument(raw LinkedDocument) (LinkedDocument, error) {
	a := raw.trimmed()
	if a.Kind == "" {
		return LinkedDocument{}, protocol.Refuse(protocol.RefusalInvalidInput,
			"a linked document needs a kind; the kinds are %s", strings.Join(DocumentKinds, ", "))
	}
	if !slices.Contains(DocumentKinds, a.Kind) {
		return LinkedDocument{}, protocol.Refuse(protocol.RefusalInvalidInput,
			"%q is not a kind of linked document; the kinds are %s", raw.Kind, strings.Join(DocumentKinds, ", "))
	}
	for name, value := range map[string]string{
		"notebook_document_id": a.NotebookDocumentID,
		"repository":           a.Repository,
		"path":                 a.Path,
		"url":                  a.URL,
	} {
		if n := len(value); n > MaxLinkedDocumentFieldChars {
			return LinkedDocument{}, protocol.Refuse(protocol.RefusalLimit,
				"max_linked_document_field_chars=%d, asked for %d on %s; a reference points at a document, it does not carry one",
				MaxLinkedDocumentFieldChars, n, name)
		}
	}
	required, allowed := linkedDocumentFields(a.Kind)
	for _, field := range required {
		if a.field(field) == "" {
			return LinkedDocument{}, protocol.Refuse(protocol.RefusalInvalidInput,
				"a %s link needs %s", a.Kind, strings.Join(required, " and "))
		}
	}
	for _, field := range []string{"notebook_document_id", "repository", "path", "url"} {
		if a.field(field) != "" && !slices.Contains(allowed, field) {
			return LinkedDocument{}, protocol.Refuse(protocol.RefusalInvalidInput,
				"a %s link carries %s, not %s", a.Kind, strings.Join(allowed, " and "), field)
		}
	}
	return a, nil
}

func linkedDocumentFields(kind string) (required, allowed []string) {
	switch kind {
	case DocumentMarkdownFile:
		return []string{"path"}, []string{"path", "repository"}
	case DocumentNotebook:
		return []string{"notebook_document_id"}, []string{"notebook_document_id"}
	case DocumentRepository:
		return []string{"repository", "path"}, []string{"repository", "path"}
	case DocumentURL:
		return []string{"url"}, []string{"url"}
	}
	return nil, nil
}

func (a LinkedDocument) field(name string) string {
	switch name {
	case "notebook_document_id":
		return a.NotebookDocumentID
	case "repository":
		return a.Repository
	case "path":
		return a.Path
	case "url":
		return a.URL
	}
	return ""
}

func (a LinkedDocument) Label() string {
	switch {
	case a.Path != "":
		return a.Path
	case a.NotebookDocumentID != "":
		return a.NotebookDocumentID
	case a.URL != "":
		return a.URL
	case a.Repository != "":
		return a.Repository
	}
	return a.Kind
}

func (a LinkedDocument) Identity() string {
	return strings.Join([]string{a.Kind, a.Path, a.NotebookDocumentID, a.Repository, a.URL}, "\x00")
}

func DefaultNoteBody(kind string, a LinkedDocument) string {
	verb := "attached"
	if kind == NoteKindDetach {
		verb = "detached"
	}
	if a.Repository != "" && a.Path != "" {
		return fmt.Sprintf("%s %s (%s)", verb, a.Path, a.Repository)
	}
	return fmt.Sprintf("%s %s", verb, a.Label())
}

func CurrentLinkedDocuments(notes []Note) []LinkedDocument {
	current := map[string]LinkedDocument{}
	order := []string{}
	for i := len(notes) - 1; i >= 0; i-- {
		note := notes[i]
		if note.Document == nil {
			continue
		}
		key := note.Document.Identity()
		switch note.Kind {
		case NoteKindAttach:
			order = append(slices.DeleteFunc(order, func(held string) bool { return held == key }), key)
			current[key] = *note.Document
		case NoteKindDetach:
			delete(current, key)
		}
	}
	out := make([]LinkedDocument, 0, len(current))
	for _, key := range order {
		if document, held := current[key]; held {
			out = append(out, document)
		}
	}
	return out
}
